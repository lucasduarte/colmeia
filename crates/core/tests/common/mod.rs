//! O que os testes com navegadores reais têm em comum.
#![allow(dead_code)]

use axum::{extract::Request, response::{Html, IntoResponse}, Router};
use colmeia_core::{app::App, model::*, session::Session};
use serde_json::{json, Value};
use std::{path::PathBuf, sync::{atomic::{AtomicUsize, Ordering}, Arc, Mutex}, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream}};

pub const PAGE: &str = r#"<!doctype html><title>teste</title><body style="margin:0;height:3000px">
<input id=campo style="position:absolute;left:20px;top:20px;width:300px;height:30px">
<button id=botao style="position:absolute;left:20px;top:80px;width:200px;height:40px" onclick="this.textContent='clicado '+(++n)">ir</button>
<script>let n=0; addEventListener('scroll',()=>window.rolou=scrollY)</script>"#;

/// Conta quadros e temporizadores, e anota tudo que a página percebe sobre a própria visibilidade.
pub const GAME: &str = r#"<!doctype html><title>jogo</title><canvas id=c width=400 height=300></canvas><script>
window.n={quadros:0,timers:0};window.ev=[];const x=c.getContext('2d');
(function f(){n.quadros++;x.fillStyle='hsl('+n.quadros+',80%,50%)';x.fillRect(0,0,400,300);requestAnimationFrame(f)})();setInterval(()=>n.timers++,16);
document.addEventListener('visibilitychange',()=>ev.push(document.visibilityState));for(const e of ['focus','blur'])addEventListener(e,()=>ev.push(e));</script>"#;

/// Um componente com DOM próprio, um quadro do mesmo site com outro dentro, e um quadro de outro site.
pub const FRAMES: &str = r#"<!doctype html><title>quadros</title><meta charset=utf-8><body style="margin:0"><h1>Fora</h1>
<script>customElements.define('meu-campo',class extends HTMLElement{connectedCallback(){this.attachShadow({mode:'open'}).innerHTML='<input id=sombra><button onclick="this.textContent=`foi`">Na sombra</button>'}})</script>
<meu-campo></meu-campo><div style="height:300px"></div>
<iframe id=perto src="/dentro?perto" style="border:7px solid;padding:5px 9px;margin:20px;width:560px;height:420px"></iframe><script>
document.write(`<iframe name=longe src="http://localhost:${location.port}/dentro?longe" style="margin-left:40px;width:560px;height:200px"></iframe>`)</script>"#;
pub const INSIDE: &str = r#"<!doctype html><title>dentro</title><meta charset=utf-8><body style="margin:0;height:900px"><script>const eu=location.search.slice(1)</script>
<h2 id=tecla>nada</h2><input id=campo onkeydown="if(event.key==='Enter')tecla.textContent='enter '+eu"><select id=op onchange="tecla.dataset.op=this.value"><option>um<option>dois</select>
<button id=b onclick="this.textContent='clicado '+eu">Ir</button><input type=file id=arq><p id=escondido hidden>x</p><script>
if(eu==='perto')document.write(`<iframe id=fundo src="http://localhost:${location.port}/dentro?fundo" style="margin:11px;width:480px;height:160px"></iframe>`)</script>"#;
/// Campos e botões que costumam enganar quem automatiza.
pub const FIELDS: &str = r##"<!doctype html><title>campos</title><meta charset=utf-8><body style="margin:0"><script>const log=[];const diz=(t)=>log.push(t)</script>
<label id=rotulo>Nome <input id=nome></label><input id=data type=date onchange="diz('data '+this.value)"><input id=hora type=time><input id=cor type=color><input id=fixo readonly value=fixo>
<button id=tarde disabled onclick="diz('tarde')">Tarde</button><button id=nunca disabled>Nunca</button>
<div style="position:relative;height:40px"><button id=coberto style="position:absolute;left:0;top:0;width:200px;height:40px" onclick="diz('coberto')">Coberto</button>
<div id=aviso style="position:absolute;left:0;top:0;width:300px;height:40px;background:#ccc">aviso</div></div>
<div style="position:relative;height:40px"><button id=preso style="width:200px;height:40px">Preso</button><div id=capa style="position:absolute;inset:0"></div></div>
<p style="width:120px;font:16px monospace">aaaaaaaa <a id=quebrado href="#foi">um link quebrado</a></p><p id=oculto style="display:none">Comprar</p>
<select id=estado onchange="setTimeout(()=>cidade.innerHTML='<option>Recife<option>Olinda',900)"><option>--<option>PE</select><select id=cidade></select>
<div class=item><b>A</b></div><div class=item><b>B</b></div><div style="height:4000px"></div><script>
setTimeout(()=>tarde.disabled=false,1500);setTimeout(()=>aviso.remove(),1500);addEventListener('keydown',e=>diz('tecla '+e.key))</script>"##;

/// A busca de uma enciclopédia: dois campos com o mesmo nome, e o do topo muda a dica depois de carregar e é trocado por outro ao
/// receber o foco.
pub const WIKI: &str = r##"<!doctype html><title>busca</title><meta charset=utf-8>
<form id=topo action=/busca><div><div><input name=q title="Pesquisar [alt-f]" accesskey=f></div></div><button>Ir</button></form>
<form id=meio action=/busca><input name=q title="Pesquisar no texto"></form>
<script>
const topo = document.querySelector('#topo input'); setTimeout(() => { document.querySelector('#topo input').title = 'Pesquisar [Alt+Shift+f]'; }, 900);
topo.onfocus = () => setTimeout(() => { const n = topo.cloneNode(); n.title = 'Pesquisar [Alt+Shift+f]'; n.value = topo.value; topo.parentNode.replaceWith(n); n.focus(); n.select(); }, 130);
</script>"##;

/// Campos que a página troca por outros ao receber o foco, e campos que mudam o que se digita.
pub const SWAPS: &str = r##"<!doctype html><title>trocas</title><meta charset=utf-8>
<input id=marca><input id=vazio><input id=solto><input id=telefone><input id=etiqueta><p id=lista></p>
<script>
const swap = (id, carry) => { const e = document.getElementById(id); e.onfocus = () => setTimeout(() => { const n = e.cloneNode(); n.value = e.value; e.replaceWith(n); carry(n); }, 130); };
swap('marca', (n) => { n.focus(); n.select(); });
swap('vazio', (n) => { n.value = ''; n.focus(); });
swap('solto', () => {});
let teclas = 0; telefone.onkeydown = (e) => { if (e.key.length === 1) teclas++; }; telefone.oninput = () => { telefone.value = telefone.value.replace(/\D/g, ''); };
etiqueta.oninput = () => { if (etiqueta.value.endsWith(',')) { lista.textContent += etiqueta.value; etiqueta.value = ''; } };
</script>"##;

/// Perguntas em seguida, texto repetido num script e texto dentro de um elemento sem lugar próprio na página.
pub const ASKS: &str = r##"<!doctype html><title>avisos</title><meta charset=utf-8><div><script type=application/json>{"nome":"Esgotado"}</script><p>Em estoque</p></div>
<button onclick="r.textContent+=confirm('Tem certeza?')?'sim ':'não '">Apagar</button><button onclick="alert('feito');r.textContent+='ok '">Avisar</button>
<button onclick="r.textContent+='['+prompt('Nome?','Ana')+'] '">Perguntar</button><p id=r></p>
<a href="#leve" style="display:none"><span>Comprar agora</span></a><a href="#certo"><span style="display:contents">Comprar agora</span></a>"##;

pub struct Env {
    pub app: Arc<App>,
    pub port: u16,
    // Por último: os campos são liberados em ordem, e a pasta só pode sumir com o banco fechado.
    pub dir: Dir,
}
pub struct Dir(PathBuf);
impl std::ops::Deref for Dir {
    type Target = PathBuf;
    fn deref(&self) -> &PathBuf { &self.0 }
}
impl Drop for Dir {
    fn drop(&mut self) {
        // O navegador segura a pasta por um instante depois de fechar.
        for _ in 0..40 {
            if std::fs::remove_dir_all(&self.0).is_ok() || !self.0.exists() { return; }
            std::thread::sleep(Duration::from_millis(250));
        }
        eprintln!("sobrou {}", self.0.display());
    }
}

/// Quantas vezes o link de `/convite` foi usado.
pub static INVITES: AtomicUsize = AtomicUsize::new(0);

pub async fn site() -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let router = Router::new().fallback(|req: Request| async move {
        match req.uri().path() {
            "/w.js" => ([("content-type", "text/javascript")], "postMessage({tz:Intl.DateTimeFormat().resolvedOptions().timeZone,cores:navigator.hardwareConcurrency,mem:navigator.deviceMemory,lang:navigator.language})").into_response(),
            "/lang" => req.headers().get("accept-language").map(|v| v.to_str().unwrap().to_string()).unwrap_or_default().into_response(),
            "/loja" => {
                // Devagar como um site de verdade: o passo depois do clique não pode pegar a página antiga.
                tokio::time::sleep(Duration::from_millis(600)).await;
                Html(shop(req.uri().query() == Some("p=2"))).into_response()
            }
            "/jogo" => Html(GAME).into_response(),
            "/ritmo" => Html(PACE).into_response(),
            "/ritmo/dentro" => Html(PACE_INSIDE).into_response(),
            "/marcas" => Html(MARKS).into_response(),
            "/quadros" => Html(FRAMES).into_response(),
            "/dentro" => Html(INSIDE).into_response(),
            "/wiki" | "/busca" => Html(WIKI).into_response(),
            "/trocas" => Html(SWAPS).into_response(),
            "/avisos" => Html(ASKS).into_response(),
            "/campos" => Html(FIELDS).into_response(),
            "/devagar" => {
                tokio::time::sleep(Duration::from_millis(2500)).await;
                Html(PAGE).into_response()
            }
            "/arquivo" => ([("content-type", "application/octet-stream"), ("content-disposition", "attachment; filename=nota.bin")], "nota").into_response(),
            "/lento" => {
                tokio::time::sleep(Duration::from_millis(2500)).await;
                Html("<!doctype html><title>lento</title><p id=onde>página lenta</p>").into_response()
            }
            // Um link que só vale uma vez: na segunda, leva a outra página.
            "/convite" => axum::response::Redirect::to(if INVITES.fetch_add(1, Ordering::Relaxed) == 0 { "/lento" } else { "/campos" }).into_response(),
            _ => Html(PAGE).into_response(),
        }
    });
    tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
    port
}

/// Conta os quadros da página, de um iframe do mesmo site, de um de outro site e de um worker. Guarda a função antes de usar, como muitos jogos.
const PACE: &str = r#"<!doctype html><meta charset=utf-8><title>Ritmo</title><p>ritmo</p><iframe src="/ritmo/dentro?1" height=60></iframe><iframe id=outro height=60></iframe><script>
const raf = window.requestAnimationFrame.bind(window), n = [0, 0, 0, 0];
(function f() { n[0]++; raf(f); })();
outro.src = `http://localhost:${location.port}/ritmo/dentro?2`;
onmessage = (e) => { if (e.data.i) n[e.data.i] = e.data.n; };
const w = new Worker(URL.createObjectURL(new Blob(['let n=0;(function f(){n++;requestAnimationFrame(f)})();setInterval(()=>postMessage(n),50)'])));
w.onmessage = (e) => { n[3] = e.data; };
window.counts = () => [...n];
</script>"#;
const PACE_INSIDE: &str = "<!doctype html><title>dentro</title><script>let n=0;(function f(){n++;requestAnimationFrame(f)})();setInterval(()=>top.postMessage({i:+location.search.slice(1),n},'*'),50)</script>";
/// Um desenho igual feito na página, num quadro de outro site e num worker. `marks()` devolve o que cada um lê dele.
const MARKS: &str = r#"<!doctype html><meta charset=utf-8><title>Marcas</title><p>marcas</p><script>
const mark = () => { const x = new OffscreenCanvas(80, 40).getContext('2d'); x.fillStyle = '#e0a526'; x.fillRect(3, 3, 60, 30); x.fillStyle = '#234'; x.fillRect(20, 8, 30, 20); return x.getImageData(0, 0, 80, 40).data.reduce((h, v) => Math.imul(h ^ v, 16777619), 7); };
if (window === top) {
  const f = document.createElement('iframe'), w = new Worker(URL.createObjectURL(new Blob([`const mark=${mark};onmessage=()=>postMessage(mark())`])));
  f.src = `http://localhost:${location.port}/marcas`;
  document.body.append(f);
  const ask = (from, to) => new Promise((r) => { from.addEventListener('message', (e) => r(e.data), { once: true }); to(); });
  window.marks = async () => [mark(), await ask(window, () => f.contentWindow.postMessage(1, '*')), await ask(w, () => w.postMessage(1))];
} else onmessage = () => top.postMessage(mark(), '*');
</script>"#;

pub fn shop(second: bool) -> String {
    let items = if second { [("Mesa", "R$ 1.250,00"), ("Lápis", "R$ 2,50")] } else { [("Caneta", "R$ 4,90"), ("Cadeira", "R$ 899,00")] };
    let cards: String = items.iter().map(|(n, p)| format!("<div class=produto><h2>{n}</h2><a href='/item/{n}'>ver</a><span class=preco>por {p} à vista</span></div>")).collect();
    let next = if second { "" } else { "<a href='/loja?p=2'>Próxima</a>" };
    format!(
        "<!doctype html><meta charset=utf-8><title>Loja {}</title><body><p id=oculto style='display:none'>Enviar</p>{cards}{next}\
         <select id=ordem onchange=\"document.title='ordem '+this.value\"><option value=a>Mais novos<option value=b>Menor preço</select>\
         <input id=nome value=antigo><input type=file id=arq><button onclick=\"alert('ok');this.textContent='enviado '+arq.files[0].name\">Enviar arquivo</button>\
         <button onclick=\"document.title='enviado'\">Enviar</button><a id=nova target=_blank href='/item/aba'>abre outra aba</a>",
        if second { 2 } else { 1 }
    )
}

/// Proxy HTTP com senha que manda qualquer host para o site de teste e anota os pedidos.
pub async fn fake_proxy(site: u16) -> (u16, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let log = Arc::new(Mutex::new(vec![]));
    let seen = log.clone();
    tokio::spawn(async move {
        loop {
            let (mut c, _) = l.accept().await.unwrap();
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buf = vec![];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    if c.read_buf(&mut buf).await.unwrap_or(0) == 0 { return; }
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                let line = text.lines().next().unwrap_or("").to_string();
                // "ana:123" em base64
                if !text.contains("Proxy-Authorization: Basic YW5hOjEyMw==") || line.starts_with("CONNECT") {
                    let _ = c.write_all(b"HTTP/1.1 502 X\r\nContent-Length: 0\r\n\r\n").await;
                    return;
                }
                seen.lock().unwrap().push(line.clone());
                let url = url::Url::parse(line.split(' ').nth(1).unwrap()).unwrap();
                let mut up = TcpStream::connect(("127.0.0.1", site)).await.unwrap();
                up.write_all(text.replacen(url.as_str(), url.path(), 1).as_bytes()).await.unwrap();
                let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
            });
        }
    });
    (port, log)
}

pub async fn env() -> Env {
    // SAFETY: chamada sem ponteiros; falha se já estiver definido, o que não importa.
    unsafe { let _ = windows::Win32::UI::HiDpi::SetProcessDpiAwarenessContext(windows::Win32::UI::HiDpi::DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2); }
    let dir = std::env::temp_dir().join(format!("colmeia-real-{}", new_id()));
    let app = App::new(&dir).unwrap();
    if let Some(path) = std::env::var_os("CAMOUCAT") {
        let path = path.into_string().unwrap();
        app.store.save_engine(&Engine { id: "firefox".into(), name: "Firefox".into(), kind: EngineKind::Firefox, path, version: "159.0".into(), origin: "custom".into() }).unwrap();
    }
    // O motor leve: `LEVE` traz o caminho do `chrome-headless-shell.exe`.
    if let Some(path) = std::env::var_os("LEVE") {
        let path = path.into_string().unwrap();
        app.store.save_engine(&Engine { id: "leve".into(), name: "Motor leve".into(), kind: EngineKind::Light, path, version: "159.0".into(), origin: "custom".into() }).unwrap();
    }
    Env { app, port: site().await, dir: Dir(dir) }
}

/// Navegador dos testes que servem a qualquer um: `MOTOR=firefox cargo test ...`.
/// O Firefox precisa também de `CAMOUCAT`, com o caminho do `camoucat.exe`.
pub fn motor() -> String {
    std::env::var("MOTOR").unwrap_or_else(|_| "brave".into())
}

/// Conta os pacotes UDP que chegam pelo endereço de rede deste computador: é por aí que o WebRTC escaparia do proxy.
pub fn udp_trap() -> (std::net::SocketAddr, Arc<std::sync::atomic::AtomicUsize>) {
    use std::{net::UdpSocket, sync::atomic::{AtomicUsize, Ordering}};
    let route = UdpSocket::bind("0.0.0.0:0").unwrap();
    // Só escolhe a rota; nada é enviado.
    route.connect("192.0.2.1:9").unwrap();
    let trap = UdpSocket::bind((route.local_addr().unwrap().ip(), 0)).unwrap();
    let at = trap.local_addr().unwrap();
    let seen = Arc::new(AtomicUsize::new(0));
    let count = seen.clone();
    std::thread::spawn(move || { let mut b = [0; 2048]; while trap.recv_from(&mut b).is_ok() { count.fetch_add(1, Ordering::Relaxed); } });
    UdpSocket::bind((at.ip(), 0)).unwrap().send_to(b"x", at).unwrap();
    for _ in 0..50 { if seen.swap(0, Ordering::Relaxed) == 1 { return (at, seen); } std::thread::sleep(Duration::from_millis(20)); }
    panic!("a armadilha não recebe nada em {at}");
}

pub fn profile(engine: &str, name: &str) -> Profile {
    Profile { name: name.into(), engine_id: Some(engine.into()), ..Default::default() }
}

pub async fn js(s: &Session, expr: &str) -> Value {
    let page = s.active_page().await.unwrap();
    s.cdp.eval(&page.session_id, expr).await.unwrap()
}

pub async fn until(s: &Session, expr: &str) -> Value {
    let mut last = Value::Null;
    for _ in 0..60 {
        if let Ok(p) = s.active_page().await {
            last = s.cdp.eval(&p.session_id, expr).await.unwrap_or(Value::Null);
            if last != Value::Null && last != json!(false) && last != json!("") { return last; }
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    panic!("não aconteceu: {expr} (último valor: {last})");
}

pub async fn finished(app: &Arc<App>) -> colmeia_core::automation::Run {
    // Mais que o prazo de um passo: assim, na falha, aparece o motivo dele.
    for _ in 0..1800 {
        let r = app.runs().remove(0);
        if r.finished_at.is_some() { return r; }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("a execução não terminou: {:?}", app.runs().remove(0));
}

/// O roteiro no formato que a tela e a API mandam.
pub fn script(app: &App, name: &str, steps: Value) -> Script {
    app.save_script(serde_json::from_value(json!({"name": name, "steps": steps})).unwrap()).unwrap()
}

pub async fn tab(s: &Session, path: &str) -> colmeia_core::session::Page {
    for _ in 0..100 {
        if let Some(p) = s.pages().into_iter().find(|p| p.url.ends_with(path)) { return p; }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("a aba {path} não abriu: {:?}", s.pages());
}

/// Os processos que nasceram deste, em qualquer grau.
pub fn born_from(root: u32) -> Vec<u32> {
    use windows::Win32::{Foundation::CloseHandle, System::Diagnostics::ToolHelp::*};
    let mut all: Vec<(u32, u32)> = vec![];
    // SAFETY: a estrutura diz o próprio tamanho, e o handle é fechado uma única vez.
    unsafe {
        let h = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).unwrap();
        let mut p = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(h, &mut p).is_ok();
        while more {
            all.push((p.th32ProcessID, p.th32ParentProcessID));
            more = Process32NextW(h, &mut p).is_ok();
        }
        let _ = CloseHandle(h);
    }
    let mut found = vec![root];
    while let Some((id, _)) = all.iter().find(|(id, parent)| found.contains(parent) && !found.contains(id)) {
        found.push(*id);
    }
    found.split_off(1)
}

/// Quantos processos do navegador estão com a menor prioridade do Windows.
pub fn idle_processes(browser: u32) -> usize {
    use windows::Win32::{Foundation::CloseHandle, System::Threading::*};
    // SAFETY: o handle é fechado uma única vez.
    born_from(browser).into_iter().filter(|pid| unsafe {
        let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, *pid) else { return false };
        let idle = GetPriorityClass(h) == IDLE_PRIORITY_CLASS.0;
        let _ = CloseHandle(h);
        idle
    }).count()
}

pub async fn wait(what: &str, mut ok: impl FnMut() -> bool) {
    for _ in 0..300 {
        if ok() { return; }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("não aconteceu: {what}");
}
