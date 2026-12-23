//! Encaminhador local de proxy.
//!
//! O Chromium não aceita usuário e senha em `--proxy-server`. Cada navegador aberto fala com um
//! proxy HTTP em 127.0.0.1, sem senha, e este módulo repassa ao proxy real já autenticado. Se o
//! proxy real cair, a conexão falha: só saem direto, com o IP verdadeiro, os endereços que a pessoa pôs na lista dela.
//!
//! É também aqui que o tráfego é contado e que os sites das listas de bloqueio são barrados.

use crate::{blocklist::Blocklist, direct::Direct, model::*, traffic::{Counted, Meter}, wireguard::{self, Tunnel}, bail, ensure, t};
use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde_json::Value;
use std::{collections::HashMap, sync::{Arc, LazyLock, Mutex, RwLock, Weak}, time::{Duration, Instant}};
use tokio::{
    io::{copy_bidirectional, AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::watch,
    time::timeout,
};
use windows::{core::{w, PCWSTR}, Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RRF_RT_REG_SZ}};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_HEAD: usize = 64 * 1024;

/// Por onde o tráfego sai.
pub enum Route {
    /// Conexão normal do computador. Só para perfis sem proxy que usam as listas de bloqueio.
    Direct,
    Proxy(Box<Proxy>),
    Wireguard(Arc<Tunnel>),
    /// O proxy que a pessoa configurou no Windows. Os navegadores já o seguem num perfil sem proxy; com as listas de bloqueio, quem
    /// precisa segui-lo é o encaminhador.
    System(Box<System>),
    /// O mesmo, relido enquanto o perfil está aberto: ele pode ser ligado ou desligado no meio, como quando se fecha uma VPN.
    Windows(Box<Windows>),
}

type Reader = Box<dyn Fn() -> Option<Route> + Send + Sync>;
pub struct Windows {
    last: Mutex<(Instant, Arc<Route>)>,
    read: Reader,
    every: Duration,
}

impl Windows {
    pub fn new(first: Route, read: impl Fn() -> Option<Route> + Send + Sync + 'static) -> Self {
        Self { last: Mutex::new((Instant::now(), Arc::new(first))), read: Box::new(read), every: Duration::from_secs(2) }
    }

    fn now(&self) -> Arc<Route> {
        let mut last = self.last.lock().unwrap();
        if last.0.elapsed() >= self.every {
            last.0 = Instant::now();
            // Se virou um script, fica o último caminho conhecido.
            if let Some(r) = (self.read)() {
                last.1 = Arc::new(r);
            }
        }
        last.1.clone()
    }
}

pub struct System {
    http: Route,
    https: Route,
    /// Os endereços que saem direto.
    bypass: Vec<String>,
}

impl System {
    fn route(&self, r: &Request) -> &Route {
        let host = r.host.to_lowercase();
        let here = host == "localhost" || host.parse::<std::net::IpAddr>().is_ok_and(|ip| ip.is_loopback());
        let skips = |rule: &String| if rule == "<local>" { !host.contains(['.', ':']) } else { fits(rule, &host) || fits(rule, &format!("{host}:{}", r.port)) };
        if here || self.bypass.iter().any(skips) { &Route::Direct } else if r.connect { &self.https } else { &self.http }
    }
}

/// `*` vale por qualquer pedaço, como em `*.empresa.com` e `10.*`.
fn fits(rule: &str, text: &str) -> bool {
    match rule.split_once('*') {
        None => rule == text,
        Some((start, rest)) => text.strip_prefix(start).is_some_and(|t| t.char_indices().map(|(i, _)| i).chain([t.len()]).any(|i| fits(rest, &t[i..]))),
    }
}

/// O caminho de um perfil sem proxy. `None` quando só o navegador sabe qual é: o Windows usa um script, ou algo que não se entende aqui.
pub fn system() -> Option<Route> {
    let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Internet Settings");
    let text = |name: PCWSTR| {
        let mut buf = vec![0u16; 16 * 1024];
        let mut size = (buf.len() * 2) as u32;
        // SAFETY: `size` traz o tamanho do buffer, que vive durante a chamada.
        let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr() as _), Some(&mut size)) };
        if r.is_ok() { String::from_utf16_lossy(&buf[..(size as usize / 2).saturating_sub(1)]) } else { String::new() }
    };
    let (mut on, mut size) = (0u32, 4u32);
    // SAFETY: `size` traz o tamanho de `on`, e os dois vivem durante a chamada.
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, w!("ProxyEnable"), RRF_RT_REG_DWORD, None, Some(&raw mut on as _), Some(&mut size)) };
    system_route(r.is_ok() && on != 0, &text(w!("ProxyServer")), &text(w!("ProxyOverride")), &text(w!("AutoConfigURL")))
}

/// Entende `host:porta`, para tudo, e `http=host:porta;https=host:porta;socks=host:porta`.
fn system_route(on: bool, server: &str, bypass: &str, script: &str) -> Option<Route> {
    if !script.trim().is_empty() {
        return None;
    }
    let all: Vec<(&str, &str)> = server.split([';', ' ']).filter(|t| !t.is_empty()).map(|t| t.split_once('=').unwrap_or(("", t))).collect();
    if !on || all.is_empty() {
        return Some(Route::Direct);
    }
    let of = |kind: &str| {
        let find = |k: &str| all.iter().find(|(name, _)| name.eq_ignore_ascii_case(k));
        let Some((name, address)) = find(kind).or_else(|| find("")).or_else(|| find("socks")) else { return Some(Route::Direct) };
        let socks = name.eq_ignore_ascii_case("socks") && !address.contains("://");
        let proxy = parse_line(&format!("{}{address}", if socks { "socks5://" } else { "" })).ok()?;
        Some(Route::Proxy(Box::new(proxy)))
    };
    let rule = |t: &str| {
        let t = t.split_once("://").map_or(t, |(_, r)| r).to_lowercase();
        if t.starts_with('.') { format!("*{t}") } else { t }
    };
    let bypass = bypass.split(|c: char| c == ';' || c.is_whitespace()).filter(|t| !t.is_empty()).map(rule).collect();
    Some(Route::System(Box::new(System { http: of("http")?, https: of("https")?, bypass })))
}

impl Route {
    /// A do Windows depende do site e do tipo do pedido.
    fn of(&self, r: &Request) -> &Self {
        if let Self::System(s) = self { s.route(r) } else { self }
    }

    pub async fn through(proxy: &Proxy) -> Result<Self> {
        Ok(match proxy.kind {
            ProxyKind::Wireguard => Self::Wireguard(tunnel(&proxy.password).await?),
            _ => Self::Proxy(Box::new(proxy.clone())),
        })
    }
}

/// O servidor só aceita um túnel por chave: perfis com a mesma configuração dividem o mesmo.
type Shared = Arc<tokio::sync::Mutex<Weak<Tunnel>>>;
static TUNNELS: LazyLock<Mutex<HashMap<String, Shared>>> = LazyLock::new(Default::default);

async fn tunnel(conf: &str) -> Result<Arc<Tunnel>> {
    // Um servidor que não responde só atrasa quem usa a mesma configuração.
    let place = {
        let mut open = TUNNELS.lock().unwrap();
        open.retain(|_, t| Arc::strong_count(t) > 1 || t.try_lock().is_ok_and(|t| t.strong_count() > 0));
        open.entry(conf.to_string()).or_default().clone()
    };
    let mut place = place.lock().await;
    if let Some(t) = place.upgrade().filter(|t| !t.is_closed()) {
        return Ok(t);
    }
    let t = Arc::new(Tunnel::start(wireguard::parse(conf)?).await?);
    *place = Arc::downgrade(&t);
    Ok(t)
}

/// Uma configuração WireGuard vira um proxy; o endereço do servidor fica visível, as chaves não.
pub fn from_wireguard(conf: &str, name: &str) -> Result<Proxy> {
    let (host, port) = wireguard::parse(conf)?.endpoint;
    let name = if name.trim().is_empty() { format!("{host}:{port}") } else { name.trim().to_string() };
    Ok(Proxy { id: new_id(), name, kind: ProxyKind::Wireguard, host, port, password: conf.trim().to_string(), ..Default::default() })
}

#[derive(Default)]
pub struct Filter {
    /// Compartilhado com o app: trocar a lista vale na hora para os navegadores abertos.
    pub block: Option<Arc<RwLock<Option<Arc<Blocklist>>>>>,
    pub meter: Option<Arc<Meter>>,
    /// Os endereços que nunca usam proxy. Mudar a lista também vale na hora.
    pub direct: Option<watch::Receiver<Arc<Direct>>>,
}

impl Filter {
    fn skips_proxy(&self, host: &str) -> bool {
        self.direct.as_ref().is_some_and(|d| d.borrow().covers(host))
    }

    /// Volta quando a lista passa a mandar este endereço por outro caminho.
    async fn rerouted(&self, host: &str, was: bool) {
        let Some(mut list) = self.direct.clone() else { return std::future::pending().await };
        while list.changed().await.is_ok() {
            if list.borrow().covers(host) != was {
                return;
            }
        }
        std::future::pending().await
    }
}

trait Io: AsyncRead + AsyncWrite + Unpin + Send {}
impl<T: AsyncRead + AsyncWrite + Unpin + Send> Io for T {}

pub struct Forwarder {
    pub port: u16,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Forwarder {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Forwarder {
    pub async fn start(route: Route, filter: Filter) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0").await?;
        let port = listener.local_addr()?.port();
        let way = Arc::new((route, filter));
        let task = tokio::spawn(async move {
            // As conexões vivem neste conjunto: ao fechar o navegador, todas caem junto.
            let mut conns = tokio::task::JoinSet::new();
            loop {
                tokio::select! {
                    accepted = listener.accept() => match accepted {
                        Ok((client, _)) => {
                            let way = way.clone();
                            conns.spawn(async move {
                                if let Err(e) = serve(client, &way.0, &way.1).await {
                                    tracing::debug!("encaminhador: {e:#}");
                                }
                            });
                        }
                        Err(_) => tokio::time::sleep(Duration::from_millis(50)).await,
                    },
                    Some(_) = conns.join_next() => {}
                }
            }
        });
        Ok(Self { port, task })
    }
}

async fn serve(mut client: TcpStream, route: &Route, filter: &Filter) -> Result<()> {
    let (head, rest) = read_head(&mut client).await?;
    let request = parse_request(&head)?;
    let list = filter.block.as_ref().and_then(|b| b.read().unwrap().clone());
    if list.is_some_and(|l| l.blocks(&request.host)) {
        client.write_all(b"HTTP/1.1 403 Blocked\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await?;
        return Ok(());
    }
    let fresh = if let Route::Windows(w) = route { Some(w.now()) } else { None };
    let route = fresh.as_deref().unwrap_or(route);
    let direct = filter.skips_proxy(&request.host);
    let route = if direct { &Route::Direct } else { route.of(&request) };
    let mut upstream = match timeout(CONNECT_TIMEOUT, open_upstream(route, &request)).await {
        // Só conta o que gasta o proxy.
        Ok(Ok(inner)) => Counted { inner, count: filter.meter.as_ref().filter(|_| !direct).map(|m| m.site(&request.host)) },
        failed => {
            let _ = client.write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
            return match failed {
                Ok(Err(e)) => Err(e),
                _ => bail!("tempo esgotado"),
            };
        }
    };
    if request.connect {
        client.write_all(b"HTTP/1.1 200 Connection established\r\n\r\n").await?;
    } else {
        upstream.write_all(&rewrite_plain(&request, route)).await?;
    }
    upstream.write_all(&rest).await?;
    tokio::select! {
        done = copy_bidirectional(&mut client, &mut upstream) => drop(done?),
        // O navegador guarda conexões abertas por minutos: esta continuaria no caminho antigo.
        () = filter.rerouted(&request.host, direct) => {}
    }
    Ok(())
}

struct Request {
    connect: bool,
    method: String,
    target: String,
    host: String,
    port: u16,
    version: String,
    headers: Vec<(String, String)>,
}

fn parse_request(head: &[u8]) -> Result<Request> {
    let text = std::str::from_utf8(head)?;
    let mut lines = text.split("\r\n");
    let mut first = lines.next().context(t!("requisição vazia"))?.split(' ');
    let (method, target, version) =
        (first.next().unwrap_or(""), first.next().unwrap_or(""), first.next().unwrap_or("HTTP/1.1"));
    let headers = lines
        .filter_map(|l| l.split_once(':'))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .collect();
    let connect = method.eq_ignore_ascii_case("CONNECT");
    let (host, port) = if connect {
        split_host_port(target).context(t!("destino inválido"))?
    } else {
        let url = url::Url::parse(target).context(t!("o encaminhador só aceita URLs completas"))?;
        ensure!(url.scheme() == "http", "esquema não suportado");
        (url.host_str().context(t!("URL sem host"))?.trim_matches(['[', ']']).to_string(), url.port_or_known_default().unwrap_or(80))
    };
    Ok(Request { connect, method: method.into(), target: target.into(), host, port, version: version.into(), headers })
}

/// Requisição HTTP simples: uma por conexão, para a autenticação nunca faltar nas seguintes.
fn rewrite_plain(r: &Request, route: &Route) -> Vec<u8> {
    let http = match route {
        Route::Proxy(p) if p.kind == ProxyKind::Http => Some(p),
        _ => None,
    };
    let target = match http {
        Some(_) => r.target.clone(),
        None => match url::Url::parse(&r.target) {
            Ok(u) => u.query().map_or(u.path().to_string(), |q| format!("{}?{q}", u.path())),
            Err(_) => "/".into(),
        },
    };
    let mut out = format!("{} {} {}\r\n", r.method, target, r.version);
    for (k, v) in &r.headers {
        if !["connection", "proxy-connection", "proxy-authorization"].contains(&k.to_lowercase().as_str()) {
            out += &format!("{k}: {v}\r\n");
        }
    }
    if let Some(proxy) = http {
        out += &auth_header(proxy);
    }
    out += "Connection: close\r\n\r\n";
    out.into_bytes()
}

fn auth_header(proxy: &Proxy) -> String {
    if proxy.username.is_empty() && proxy.password.is_empty() {
        return String::new();
    }
    format!("Proxy-Authorization: Basic {}\r\n", B64.encode(format!("{}:{}", proxy.username, proxy.password)))
}

async fn open_upstream(route: &Route, r: &Request) -> Result<Box<dyn Io>> {
    let proxy = match route {
        Route::Proxy(p) => p,
        Route::Wireguard(t) => return Ok(Box::new(t.connect(&r.host, r.port).await?)),
        Route::System(_) | Route::Windows(_) => bail!("faltou escolher o proxy do Windows"),
        Route::Direct => {
            let s = TcpStream::connect((r.host.as_str(), r.port)).await.context(t!("o site não respondeu"))?;
            s.set_nodelay(true)?;
            return Ok(Box::new(s));
        }
    };
    let mut s = TcpStream::connect((proxy.host.as_str(), proxy.port)).await.context(t!("o proxy não respondeu"))?;
    s.set_nodelay(true)?;
    match proxy.kind {
        ProxyKind::Http if r.connect => {
            let host = if r.host.contains(':') { format!("[{}]", r.host) } else { r.host.clone() };
            let req = format!("CONNECT {host}:{p} HTTP/1.1\r\nHost: {host}:{p}\r\n{}\r\n", auth_header(proxy), p = r.port);
            s.write_all(req.as_bytes()).await?;
            let (head, _) = read_head(&mut s).await?;
            let status = String::from_utf8_lossy(&head).split(' ').nth(1).unwrap_or("").to_string();
            match status.as_str() {
                "200" => {}
                "407" => bail!("o proxy recusou o usuário ou a senha"),
                other => bail!("o proxy respondeu {other}"),
            }
        }
        ProxyKind::Http => {}
        ProxyKind::Socks5 => socks5(&mut s, proxy, &r.host, r.port).await?,
        ProxyKind::Wireguard => bail!("o túnel WireGuard não foi aberto"),
    }
    Ok(Box::new(s))
}

/// O nome do site vai para o proxy resolver; nenhuma consulta DNS sai deste computador.
async fn socks5(s: &mut TcpStream, proxy: &Proxy, host: &str, port: u16) -> Result<()> {
    let auth = !proxy.username.is_empty();
    s.write_all(if auth { &[5, 2, 0, 2] } else { &[5, 1, 0] }).await?;
    let mut reply = [0u8; 2];
    s.read_exact(&mut reply).await?;
    ensure!(reply[0] == 5, "o servidor não fala SOCKS5");
    match reply[1] {
        0 => {}
        2 if auth => {
            let (u, p) = (proxy.username.as_bytes(), proxy.password.as_bytes());
            ensure!(u.len() < 256 && p.len() < 256, "usuário ou senha longos demais para SOCKS5");
            let mut msg = vec![1, u.len() as u8];
            msg.extend_from_slice(u);
            msg.push(p.len() as u8);
            msg.extend_from_slice(p);
            s.write_all(&msg).await?;
            s.read_exact(&mut reply).await?;
            ensure!(reply[1] == 0, "o proxy recusou o usuário ou a senha");
        }
        _ => bail!("o proxy exige outra forma de autenticação"),
    }
    let mut msg = vec![5, 1, 0];
    match host.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(ip)) => { msg.push(1); msg.extend_from_slice(&ip.octets()); }
        Ok(std::net::IpAddr::V6(ip)) => { msg.push(4); msg.extend_from_slice(&ip.octets()); }
        Err(_) => {
            ensure!(host.len() < 256, "nome de host longo demais");
            msg.push(3);
            msg.push(host.len() as u8);
            msg.extend_from_slice(host.as_bytes());
        }
    }
    msg.extend_from_slice(&port.to_be_bytes());
    s.write_all(&msg).await?;
    let mut head = [0u8; 4];
    s.read_exact(&mut head).await?;
    ensure!(head[1] == 0, "o proxy SOCKS5 não conseguiu conectar (código {})", head[1]);
    let skip = match head[3] {
        1 => 4,
        4 => 16,
        3 => s.read_u8().await? as usize,
        _ => bail!("resposta SOCKS5 inválida"),
    } + 2;
    let mut rest = vec![0u8; skip];
    s.read_exact(&mut rest).await?;
    Ok(())
}

/// Lê até o fim dos cabeçalhos. Devolve o cabeçalho e o que já chegou do corpo.
async fn read_head(s: &mut TcpStream) -> Result<(Vec<u8>, Vec<u8>)> {
    let mut buf = Vec::with_capacity(2048);
    let mut from = 0;
    loop {
        if let Some(i) = buf[from..].windows(4).position(|w| w == b"\r\n\r\n") {
            let rest = buf.split_off(from + i + 4);
            buf.truncate(from + i);
            return Ok((buf, rest));
        }
        from = buf.len().saturating_sub(3);
        ensure!(buf.len() < MAX_HEAD, "cabeçalho grande demais");
        ensure!(s.read_buf(&mut buf).await? > 0, "conexão encerrada");
    }
}

fn split_host_port(s: &str) -> Option<(String, u16)> {
    let (h, p) = s.rsplit_once(':')?;
    let host = h.trim_matches(['[', ']']);
    (!host.is_empty()).then_some(())?;
    Some((host.to_string(), p.parse().ok()?))
}

/// Aceita `host:porta`, `host:porta:usuario:senha`, `usuario:senha@host:porta`, com ou sem `esquema://`.
/// No fim, entre colchetes, pode vir o link que troca o IP: `host:porta:usuario:senha[https://…]`.
pub fn parse_line(line: &str) -> Result<Proxy> {
    let mut line = line.trim();
    let mut change_url = String::new();
    if let Some((rest, link)) = line.strip_suffix(']').and_then(|l| l.rsplit_once('[')).filter(|(_, l)| l.starts_with("http")) {
        change_url = check_link(link)?;
        line = rest.trim_end();
    }
    let (kind, rest) = match line.split_once("://") {
        // Vendedores chamam de "https" o proxy HTTP que aceita CONNECT.
        Some(("http" | "https", r)) => (ProxyKind::Http, r),
        Some(("socks5" | "socks5h" | "socks", r)) => (ProxyKind::Socks5, r),
        Some((other, _)) => bail!("tipo de proxy não suportado: {other}"),
        None => (ProxyKind::Http, line),
    };
    let rest = rest.trim_end_matches('/');
    let at = rest.rsplit_once('@');
    let (user, pass, host, port) = if let Some((cred, (h, port))) = at.and_then(|(cred, addr)| Some((cred, split_host_port(addr)?))) {
        let (u, p) = cred.split_once(':').unwrap_or((cred, ""));
        (u.to_string(), p.to_string(), h, port)
    } else {
        // splitn: a senha pode conter ':', e também '@'.
        let parts: Vec<&str> = rest.splitn(4, ':').collect();
        let wrong = if at.is_some() { t!("endereço inválido") } else { t!("use host:porta ou host:porta:usuario:senha") };
        let port = parts.get(1).filter(|_| at.is_none() || parts.len() == 4).and_then(|p| p.parse().ok()).context(wrong)?;
        let get = |i: usize| parts.get(i).unwrap_or(&"").to_string();
        (get(2), get(3), parts[0].to_string(), port)
    };
    ensure!(!host.is_empty() && port > 0, "endereço inválido");
    Ok(Proxy { id: new_id(), name: format!("{host}:{port}"), kind, host, port, username: user, password: pass, change_url, last_check: None })
}

pub fn check_link(link: &str) -> Result<String> {
    let link = link.trim();
    let ok = link.is_empty() || url::Url::parse(link).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host());
    ensure!(ok, "o link de troca de IP precisa começar com http:// ou https://");
    Ok(link.to_string())
}

/// Chama o link do fornecedor e espera o proxy voltar com outro IP. Devolve o novo teste.
pub async fn change_ip(proxy: &Proxy, limit: Duration, pause: Duration) -> Result<ProxyCheck> {
    ensure!(!proxy.change_url.is_empty(), "este proxy não tem link de troca de IP");
    // O IP pode ter mudado sozinho desde o último teste; comparar com o antigo daria um falso acerto.
    let current = check(proxy).await;
    let old = if current.ok { current.ip } else { proxy.last_check.as_ref().map(|c| c.ip.clone()).unwrap_or_default() };
    let http = reqwest::Client::builder().timeout(Duration::from_secs(90)).build()?;
    // `without_url`: o link costuma levar a chave da conta no fornecedor.
    let answer = http.get(&proxy.change_url).send().await.map_err(|e| e.without_url()).context(t!("o link de troca não respondeu"))?;
    ensure!(answer.status().is_success(), "o link de troca respondeu {}", answer.status());
    let started = Instant::now();
    loop {
        let c = check(proxy).await;
        if c.ok && c.ip != old {
            return Ok(c);
        }
        if started.elapsed() > limit {
            ensure!(c.ok, "o proxy não voltou depois da troca: {}", c.error);
            bail!("o fornecedor aceitou o pedido, mas o IP continua {old}");
        }
        tokio::time::sleep(pause).await;
    }
}

/// Se o servidor do proxy aceita conexão, sem conferir senha nem país.
pub async fn answers(proxy: &Proxy) -> bool {
    matches!(timeout(Duration::from_secs(3), TcpStream::connect((proxy.host.as_str(), proxy.port))).await, Ok(Ok(_)))
}

/// Testa o caminho completo (encaminhador + proxy) e descobre IP, país, fuso e localização.
pub async fn check(proxy: &Proxy) -> ProxyCheck {
    let started = Instant::now();
    let mut result = match lookup(proxy).await {
        Ok(c) => c,
        Err(e) => ProxyCheck { error: crate::plain::reason(&e), ..Default::default() },
    };
    result.checked_at = now();
    if result.latency_ms == 0 {
        result.latency_ms = started.elapsed().as_millis() as u64;
    }
    result
}

async fn lookup(proxy: &Proxy) -> Result<ProxyCheck> {
    // O mesmo túnel serve às duas rotas; a primeira o mantém aberto até o fim do teste.
    let route = Route::through(proxy).await?;
    let fwd = Forwarder::start(Route::through(proxy).await?, Filter::default()).await?;
    let client = reqwest::Client::builder()
        .proxy(reqwest::Proxy::all(format!("http://127.0.0.1:{}", fwd.port))?)
        .timeout(Duration::from_secs(15))
        .build()?;
    // Um erro de conexão ou senha aparece aqui com a mensagem real, em vez de um "502" genérico.
    let probe = Request { connect: true, method: String::new(), target: String::new(), host: "ipwho.is".into(), port: 443, version: String::new(), headers: vec![] };
    let started = Instant::now();
    timeout(CONNECT_TIMEOUT, open_upstream(&route, &probe)).await.map_err(|_| anyhow::anyhow!(t!("tempo esgotado ao conectar no proxy")))??;
    let latency_ms = started.elapsed().as_millis() as u64;
    let first = async { anyhow::Ok(client.get("https://ipwho.is/").send().await?.error_for_status()?.json::<Value>().await?) }.await;
    if let Some(c) = first.ok().and_then(|v| parse_geo(&v)) {
        return Ok(ProxyCheck { latency_ms, ..c });
    }
    let v: Value = client.get("http://ip-api.com/json/").send().await.context(t!("o proxy conectou, mas não abriu nenhum site"))?.json().await?;
    let c = parse_geo(&v).context(t!("não foi possível descobrir a localização do IP"))?;
    Ok(ProxyCheck { latency_ms, ..c })
}

/// Entende as respostas do ipwho.is e do ip-api.com.
fn parse_geo(v: &Value) -> Option<ProxyCheck> {
    let s = |keys: &[&str]| keys.iter().find_map(|k| v.pointer(k).and_then(Value::as_str)).unwrap_or("").to_string();
    let f = |keys: &[&str]| keys.iter().find_map(|k| v.pointer(k).and_then(Value::as_f64));
    let ip = s(&["/ip", "/query"]);
    let timezone = s(&["/timezone/id", "/timezone"]);
    (!ip.is_empty() && !timezone.is_empty()).then_some(())?;
    Some(ProxyCheck {
        ok: true,
        ip,
        timezone,
        country: s(&["/country"]),
        country_code: s(&["/country_code", "/countryCode"]),
        city: s(&["/city"]),
        latitude: f(&["/latitude", "/lat"])?,
        longitude: f(&["/longitude", "/lon"])?,
        ..Default::default()
    })
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::sync::Mutex;

    /// Proxy falso que também é o serviço de localização e o link de troca de IP. Nada sai do computador.
    pub(crate) async fn geo_proxy(ip: &str, country: &str) -> (u16, Arc<Mutex<(String, String)>>) {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let place = Arc::new(Mutex::new((ip.to_string(), country.to_string())));
        let shared = place.clone();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = l.accept().await.unwrap();
                let place = shared.clone();
                tokio::spawn(async move {
                    let Ok((head, _)) = read_head(&mut s).await else { return };
                    let head = String::from_utf8(head).unwrap();
                    if head.starts_with("CONNECT") {
                        // Aceita e desliga: obriga o teste a usar o serviço sem TLS.
                        let _ = s.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await;
                        return;
                    }
                    if head.starts_with("GET /trocar") {
                        // Como um modem de verdade, só muda um pouco depois de responder.
                        let later = place.clone();
                        tokio::spawn(async move {
                            tokio::time::sleep(Duration::from_millis(250)).await;
                            later.lock().unwrap().0 = "9.9.9.9".into();
                        });
                    }
                    let (ip, country) = place.lock().unwrap().clone();
                    let body = format!(r#"{{"query":"{ip}","country":"{country}","countryCode":"{country}","city":"X","lat":1.0,"lon":2.0,"timezone":"Asia/Tokyo"}}"#);
                    let _ = s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await;
                });
            }
        });
        (port, place)
    }

    #[tokio::test]
    async fn troca_de_ip_espera_o_ip_novo() {
        let (port, _) = geo_proxy("1.1.1.1", "BR").await;
        let link = |path: &str| Proxy { host: "127.0.0.1".into(), port, change_url: format!("http://127.0.0.1:{port}/{path}"), ..Default::default() };
        let pause = Duration::from_millis(60);
        // O link responde, mas o IP não muda.
        let e = change_ip(&link("nada"), Duration::from_millis(150), pause).await.unwrap_err();
        assert!(e.to_string().contains("continua 1.1.1.1"), "{e:#}");
        assert_eq!(change_ip(&link("trocar"), Duration::from_secs(10), pause).await.unwrap().ip, "9.9.9.9");
        let dead = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        let secret = Proxy { change_url: format!("http://127.0.0.1:{dead}/?chave=segredo"), ..link("") };
        let e = format!("{:#}", change_ip(&secret, Duration::from_millis(10), pause).await.unwrap_err());
        assert!(e.contains("não respondeu") && !e.contains("segredo"), "{e}");
    }

    #[test]
    fn formatos_de_proxy() {
        let p = parse_line("1.2.3.4:8080:ana:se:nha").unwrap();
        assert_eq!((p.host.as_str(), p.port, p.username.as_str(), p.password.as_str()), ("1.2.3.4", 8080, "ana", "se:nha"));
        let p = parse_line("socks5://ana:s@nha@proxy.com:1080").unwrap();
        assert_eq!((p.kind, p.host.as_str(), p.password.as_str()), (ProxyKind::Socks5, "proxy.com", "s@nha"));
        for (line, kind, link) in [("1.2.3.4:8080:ana:p@ss", ProxyKind::Http, ""), ("socks5://1.2.3.4:8080:ana:p@ss", ProxyKind::Socks5, ""), ("1.2.3.4:8080:ana:p@ss[https://f.com/t]", ProxyKind::Http, "https://f.com/t")] {
            let p = parse_line(line).unwrap();
            assert_eq!((p.kind, p.host.as_str(), p.port, p.username.as_str(), p.password.as_str(), p.change_url.as_str()), (kind, "1.2.3.4", 8080, "ana", "p@ss", link));
        }
        for bad in ["ana:123@proxy.com", "ana:80:x@proxy.com"] {
            assert!(parse_line(bad).unwrap_err().to_string().contains("endereço inválido"), "{bad}");
        }
        assert_eq!(parse_line("proxy.com:3128").unwrap().username, "");
        assert!(parse_line("proxy.com").is_err());
        assert!(parse_line("ftp://a:1").is_err());
        let p = parse_line("1.2.3.4:80:ana:123[https://fornecedor.com/troca?chave=a:b]").unwrap();
        assert_eq!((p.password.as_str(), p.change_url.as_str()), ("123", "https://fornecedor.com/troca?chave=a:b"));
        assert_eq!(parse_line("[2001:db8::1]:80").ok().map(|p| p.change_url), None);
        assert!(check_link("ftp://x").is_err() && check_link("").is_ok());
    }

    /// Proxy falso que exige senha e responde ele mesmo ao pedido final.
    async fn fake_http_proxy() -> u16 {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = l.accept().await.unwrap();
                tokio::spawn(async move {
                    let (head, _) = read_head(&mut s).await.unwrap();
                    let head = String::from_utf8(head).unwrap();
                    let ok = head.contains(&format!("Proxy-Authorization: Basic {}", B64.encode("ana:123")));
                    if !ok {
                        s.write_all(b"HTTP/1.1 407 X\r\n\r\n").await.unwrap();
                        return;
                    }
                    if head.starts_with("CONNECT") {
                        s.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
                        read_head(&mut s).await.unwrap();
                    }
                    s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\noi").await.unwrap();
                });
            }
        });
        port
    }

    async fn talk(port: u16, msg: &str) -> String {
        let mut c = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
        c.write_all(msg.as_bytes()).await.unwrap();
        let mut out = String::new();
        let _ = timeout(Duration::from_secs(5), c.read_to_string(&mut out)).await;
        out
    }

    fn proxy(kind: ProxyKind, port: u16, password: &str) -> Proxy {
        Proxy { kind, host: "127.0.0.1".into(), port, username: "ana".into(), password: password.into(), ..Default::default() }
    }

    #[tokio::test]
    async fn encaminha_http_com_senha() {
        let up = fake_http_proxy().await;
        let f = Forwarder::start(Route::Proxy(Box::new(proxy(ProxyKind::Http, up, "123"))), Filter::default()).await.unwrap();
        assert!(talk(f.port, "GET http://site.test/a HTTP/1.1\r\nHost: site.test\r\n\r\n").await.ends_with("oi"));
        let r = talk(f.port, "CONNECT site.test:443 HTTP/1.1\r\n\r\nGET / HTTP/1.1\r\n\r\n").await;
        assert!(r.starts_with("HTTP/1.1 200 Connection established") && r.ends_with("oi"), "{r}");
    }

    #[tokio::test]
    async fn senha_errada_ou_proxy_fora_nao_sai_direto() {
        let up = fake_http_proxy().await;
        let f = Forwarder::start(Route::Proxy(Box::new(proxy(ProxyKind::Http, up, "errada"))), Filter::default()).await.unwrap();
        assert!(talk(f.port, "CONNECT site.test:443 HTTP/1.1\r\n\r\n").await.starts_with("HTTP/1.1 502"));
        // Porta reservada e liberada em seguida: ninguém escuta nela.
        let dead = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        let f = Forwarder::start(Route::Proxy(Box::new(proxy(ProxyKind::Http, dead, "123"))), Filter::default()).await.unwrap();
        assert!(talk(f.port, "GET http://site.test/ HTTP/1.1\r\n\r\n").await.starts_with("HTTP/1.1 502"));
    }

    #[tokio::test]
    async fn socks5_com_senha_e_dns_remoto() {
        let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = l.local_addr().unwrap().port();
        let seen = tokio::spawn(async move {
            let (mut s, _) = l.accept().await.unwrap();
            let mut b = [0u8; 4];
            s.read_exact(&mut b).await.unwrap();
            s.write_all(&[5, 2]).await.unwrap();
            let mut auth = [0u8; 9]; // 1 + len + "ana" + len + "123"
            s.read_exact(&mut auth).await.unwrap();
            assert_eq!(&auth[..], b"\x01\x03ana\x03123");
            s.write_all(&[1, 0]).await.unwrap();
            let mut h = [0u8; 5];
            s.read_exact(&mut h).await.unwrap();
            let mut host = vec![0u8; h[4] as usize + 2];
            s.read_exact(&mut host).await.unwrap();
            s.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).await.unwrap();
            let (head, _) = read_head(&mut s).await.unwrap();
            s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\noi").await.unwrap();
            (String::from_utf8_lossy(&host[..host.len() - 2]).into_owned(), String::from_utf8(head).unwrap())
        });
        let f = Forwarder::start(Route::Proxy(Box::new(proxy(ProxyKind::Socks5, port, "123"))), Filter::default()).await.unwrap();
        assert!(talk(f.port, "GET http://site.test/a?b=1 HTTP/1.1\r\nHost: site.test\r\n\r\n").await.ends_with("oi"));
        let (host, head) = seen.await.unwrap();
        assert_eq!(host, "site.test");
        assert!(head.starts_with("GET /a?b=1 HTTP/1.1"), "{head}");
    }

    #[tokio::test]
    async fn conta_o_trafego_e_barra_os_bloqueados() {
        let up = fake_http_proxy().await;
        let (meter, block) = (Arc::new(Meter::default()), Arc::new(RwLock::new(Some(Arc::new(Blocklist::new("anuncio.com", &[]))))));
        let f = Forwarder::start(Route::Proxy(Box::new(proxy(ProxyKind::Http, up, "123"))), Filter { block: Some(block.clone()), meter: Some(meter.clone()), direct: None }).await.unwrap();
        assert!(talk(f.port, "GET http://a.site.test/ HTTP/1.1\r\n\r\n").await.ends_with("oi"));
        assert!(talk(f.port, "CONNECT x.anuncio.com:443 HTTP/1.1\r\n\r\n").await.starts_with("HTTP/1.1 403"));
        let seen = meter.take();
        assert!(seen.len() == 1 && seen[0].0 == "site.test" && seen[0].1 > 50 && seen[0].2 > 40, "{seen:?}");
        assert!(meter.take().is_empty());
        *block.write().unwrap() = None;
        assert!(talk(f.port, "GET http://anuncio.com/ HTTP/1.1\r\n\r\n").await.ends_with("oi"), "trocar a lista vale na hora");
        // Sem proxy, o encaminhador sai direto e entrega o pedido no formato que um site espera.
        let site = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = site.local_addr().unwrap().port();
        let seen = tokio::spawn(async move {
            let (mut s, _) = site.accept().await.unwrap();
            let (head, _) = read_head(&mut s).await.unwrap();
            s.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\noi").await.unwrap();
            String::from_utf8(head).unwrap()
        });
        let f = Forwarder::start(Route::Direct, Filter::default()).await.unwrap();
        assert!(talk(f.port, &format!("GET http://127.0.0.1:{port}/a HTTP/1.1\r\nHost: x\r\n\r\n")).await.ends_with("oi"));
        assert!(seen.await.unwrap().starts_with("GET /a HTTP/1.1\r\nHost: x"));
    }

    #[tokio::test]
    async fn sem_proxy_segue_o_do_windows() {
        let way = |server: &str, bypass: &str, host: &str, connect: bool| {
            let r = Request { connect, method: String::new(), target: String::new(), host: host.into(), port: if connect { 443 } else { 80 }, version: String::new(), headers: vec![] };
            match system_route(true, server, bypass, "").unwrap().of(&r) {
                Route::Proxy(p) => format!("{:?} {}", p.kind, p.name),
                _ => "direto".to_string(),
            }
        };
        for (server, plain, tls) in [
            ("127.0.0.1:7890", "Http 127.0.0.1:7890", "Http 127.0.0.1:7890"), ("http=a:1;https=b:2", "Http a:1", "Http b:2"),
            ("socks=c:3", "Socks5 c:3", "Socks5 c:3"), ("http=a:1", "Http a:1", "direto"), ("", "direto", "direto"),
        ] {
            assert_eq!((way(server, "", "site.com", false), way(server, "", "site.com", true)), (plain.to_string(), tls.to_string()), "{server}");
        }
        let bypass = "<local>;*.Empresa.com; 10.*;https://banco.com:443;.interno.net";
        for host in ["intranet", "x.empresa.com", "10.0.0.5", "banco.com", "a.interno.net", "localhost", "127.0.0.1"] {
            assert_eq!(way("a:1", bypass, host, true), "direto", "{host}");
        }
        for host in ["empresa.com.br", "site.com", "110.0.0.5", "www.banco.com"] {
            assert_eq!(way("a:1", bypass, host, true), "Http a:1", "{host}");
        }
        assert!(matches!(system_route(false, "a:1", "", ""), Some(Route::Direct)));
        assert!(system_route(true, "a:1", "", "http://x/proxy.pac").is_none() && system_route(true, "a", "", "").is_none());

        let up = fake_http_proxy().await;
        let block = Arc::new(RwLock::new(Some(Arc::new(Blocklist::new("anuncio.com", &[])))));
        let route = system_route(true, &format!("ana:123@127.0.0.1:{up}"), "<local>", "").unwrap();
        let f = Forwarder::start(route, Filter { block: Some(block), ..Default::default() }).await.unwrap();
        assert!(talk(f.port, "GET http://site.test/ HTTP/1.1\r\n\r\n").await.ends_with("oi"));
        assert!(talk(f.port, "CONNECT site.test:443 HTTP/1.1\r\n\r\nGET / HTTP/1.1\r\n\r\n").await.ends_with("oi"));
        assert!(talk(f.port, "CONNECT anuncio.com:443 HTTP/1.1\r\n\r\n").await.starts_with("HTTP/1.1 403"));
    }

    /// A pessoa fecha a VPN, ou o programa que punha um proxy no Windows, com o perfil aberto.
    #[tokio::test]
    async fn proxy_do_windows_que_muda_com_o_perfil_aberto() {
        let up = fake_http_proxy().await;
        let dead = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        let to = |port: u16| system_route(true, &format!("ana:123@127.0.0.1:{port}"), "", "");
        let state = Arc::new(Mutex::new(Some(dead)));
        let now = state.clone();
        let read = move || now.lock().unwrap().and_then(to);
        let f = Forwarder::start(Route::Windows(Box::new(Windows { every: Duration::ZERO, ..Windows::new(to(dead).unwrap(), read) })), Filter::default()).await.unwrap();
        assert!(talk(f.port, "GET http://site.test/ HTTP/1.1\r\n\r\n").await.starts_with("HTTP/1.1 502"));
        *state.lock().unwrap() = Some(up);
        assert!(talk(f.port, "GET http://site.test/ HTTP/1.1\r\n\r\n").await.ends_with("oi"));
        *state.lock().unwrap() = None;
        assert!(talk(f.port, "CONNECT site.test:443 HTTP/1.1\r\n\r\nGET / HTTP/1.1\r\n\r\n").await.ends_with("oi"), "um script não pode tirar o caminho que funcionava");
    }

    #[tokio::test]
    async fn enderecos_da_lista_saem_direto_e_mudam_na_hora() {
        // Um site de verdade, que diz por onde chegaram a ele e segura a conexão aberta.
        let site = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = site.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let (mut s, _) = site.accept().await.unwrap();
                tokio::spawn(async move {
                    while let Ok((head, _)) = read_head(&mut s).await {
                        let head = String::from_utf8(head).unwrap();
                        let direct = head.starts_with("GET /a HTTP");
                        s.write_all(format!("HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\n{}", if direct { "direto" } else { "outros" }).as_bytes()).await.unwrap();
                        if head.contains("Connection: close") { return; }
                    }
                });
            }
        });
        let up = fake_http_proxy().await;
        let (list, meter) = (watch::channel(Arc::new(Direct::default())).0, Arc::new(Meter::default()));
        let set = |t: &[&str]| list.send_replace(Arc::new(Direct::new(&t.iter().map(|s| s.to_string()).collect::<Vec<_>>())));
        let f = Forwarder::start(Route::Proxy(Box::new(proxy(ProxyKind::Http, up, "123"))), Filter { meter: Some(meter.clone()), direct: Some(list.subscribe()), block: None }).await.unwrap();
        let connect = format!("CONNECT 127.0.0.1:{port} HTTP/1.1\r\n\r\nGET /a HTTP/1.1\r\n\r\n");
        assert!(talk(f.port, &connect).await.ends_with("oi"), "fora da lista, vai pelo proxy");
        assert_eq!(meter.take().len(), 1);

        set(&["127.0.0.1"]);
        let mut c = TcpStream::connect(("127.0.0.1", f.port)).await.unwrap();
        c.write_all(connect.as_bytes()).await.unwrap();
        let mut seen = vec![0u8; 4096];
        let mut n = 0;
        while !String::from_utf8_lossy(&seen[..n]).ends_with("direto") {
            let got = timeout(Duration::from_secs(5), c.read(&mut seen[n..])).await.expect("o site não respondeu").unwrap();
            assert!(got > 0, "{}", String::from_utf8_lossy(&seen[..n]));
            n += got;
        }
        assert!(meter.take().is_empty(), "o que não passa pelo proxy não conta no consumo dele");
        // Um endereço a mais não derruba quem já estava certo.
        set(&["127.0.0.1", "outro.com"]);
        assert!(timeout(Duration::from_millis(200), c.read(&mut seen)).await.is_err());
        // Tirado da lista: a conexão aberta cai, e a próxima volta ao proxy.
        set(&[]);
        assert_eq!(timeout(Duration::from_secs(5), c.read(&mut seen)).await.expect("a conexão continuou no caminho antigo").unwrap_or(0), 0);
        assert!(talk(f.port, &connect).await.ends_with("oi"));
        // O pedido simples também sai no formato que um site espera.
        set(&["127.0.0.1"]);
        let r = talk(f.port, &format!("GET http://127.0.0.1:{port}/a HTTP/1.1\r\nHost: x\r\n\r\n")).await;
        assert!(r.ends_with("direto"), "{r}");
        // Fora do ar, o site da lista falha: nem ele nem os outros trocam de caminho sozinhos.
        let dead = TcpListener::bind("127.0.0.1:0").await.unwrap().local_addr().unwrap().port();
        assert!(talk(f.port, &format!("CONNECT 127.0.0.1:{dead} HTTP/1.1\r\n\r\n")).await.starts_with("HTTP/1.1 502"));
    }

    #[test]
    fn entende_os_dois_servicos_de_ip() {
        let a = serde_json::json!({"ip":"1.1.1.1","country":"Japan","country_code":"JP","city":"Tokyo","latitude":35.6,"longitude":139.7,"timezone":{"id":"Asia/Tokyo"}});
        let b = serde_json::json!({"query":"1.1.1.1","country":"Japan","countryCode":"JP","city":"Tokyo","lat":35.6,"lon":139.7,"timezone":"Asia/Tokyo"});
        assert_eq!(parse_geo(&a), parse_geo(&b));
        assert_eq!(parse_geo(&a).unwrap().timezone, "Asia/Tokyo");
    }
}
