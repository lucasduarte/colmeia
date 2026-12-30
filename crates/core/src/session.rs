//! Um navegador aberto: processo, conexão de controle, abas e cookies.

use crate::{
    bar::Walk,
    ahead, bidi,
    cdp::{Cdp, CdpEvent, silent, Reply},
    cookies, desk,
    eco::{self, Eco},
    extensions,
    fingerprint::{Resolved, Versions},
    firefox,
    layout::{self, Rect},
    model::*,
    place,
    proxy::Forwarder,
    secret, sites,
    sound::{self, Everyone, Sound},
    store::Store,
    zone::Zone, bail, ensure, t,
};
use anyhow::{Context, Result};
use futures_util::{stream::FuturesUnordered, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque},
    fs,
    future::Future,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{
    process::{Child, Command},
    sync::{broadcast, mpsc, oneshot, watch, Notify},
    task::JoinHandle,
    time::{Interval, MissedTickBehavior},
};
use windows::{
    Wdk::System::Threading::{NtQueryInformationProcess, ProcessCommandLineInformation},
    Win32::{
        Foundation::{CloseHandle, HANDLE, UNICODE_STRING, WAIT_OBJECT_0},
        System::{
            JobObjects::*,
            Threading::{OpenProcess, TerminateProcess, WaitForSingleObject, PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE, PROCESS_TERMINATE},
        },
    },
};

pub const SYNC_BINDING: &str = "colmeiaSync";
pub const RECORD_BINDING: &str = "colmeiaRec";

/// Quem precisa que uma página aja como a que está em uso. Cada um só desliga o que é seu.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FocusBy {
    Sync,
    Game,
    Script,
    Typing,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub target_id: String,
    #[serde(skip)]
    pub session_id: String,
    pub url: String,
    pub title: String,
    /// A aba que abriu esta. `None` se foi a pessoa ou uma extensão.
    #[serde(skip)]
    pub opener: Option<String>,
    /// Endereço que ainda está abrindo numa aba em branco.
    #[serde(skip)]
    pub wanted: Option<String>,
    /// Numa janela anônima: nada dela pode ser lembrado.
    #[serde(skip)]
    pub private: bool,
    /// Limite de quadros só desta aba, que vale mais que o do perfil; 0 é sem limite.
    pub own_eco: Option<u32>,
    /// O limite que vale agora, e se ele vem do eco automático. Preenchidos para mostrar na tela.
    pub eco: u32,
    pub resting: bool,
    /// Sem som, pela escolha feita no app.
    pub muted: bool,
}

/// Iframe de outro site: o Chromium o põe em outro processo, com sessão própria.
#[derive(Debug, Clone)]
pub struct Frame {
    pub id: String,
    pub session: String,
    /// Sessão da aba ou do iframe em que ele está.
    pub parent: String,
}

#[derive(Debug, Clone)]
pub enum PageEvent {
    /// `by_page`: aberta por outra página (link ou script), não pelo usuário. `born`: quando o navegador a criou; o aviso só sai
    /// com ela preparada, o que pode demorar.
    Created { target: String, by_page: bool, born: Instant },
    /// `by_page` diz como ela foi aberta, não quem a fechou. `left`: quantas sobraram.
    Closed { target: String, index: usize, by_page: bool, left: usize },
    Url { target: String },
    Title,
    /// Iframe de outro site, que tem sessão própria.
    Frame { session: String },
    Input { session: String, payload: String },
    Record { session: String, payload: String },
    /// O app terminou de agir ele mesmo nas janelas, o que começou em `since`: o que veio antes disto foi dele, e não da pessoa.
    Acted { since: Instant, until: Instant },
}

/// Quais abas continuam ativas fora da tela.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Alive {
    on: bool,
    sites: Vec<String>,
}

impl Alive {
    pub fn of(p: &Profile) -> Self {
        Self { on: p.keep_alive, sites: p.keep_alive_sites.clone() }
    }

    fn covers(&self, url: &str) -> bool {
        self.on && (self.sites.is_empty() || self.sites.iter().any(|s| sites::matches(s, url)))
    }
}

/// Abas já conferidas, pela sessão.
#[derive(Default)]
struct Settled {
    seen: Vec<String>,
    /// As que estão sendo mantidas ativas.
    held: Vec<String>,
    /// Última ordem de uso que o navegador informou, pela aba.
    order: Vec<String>,
}

pub struct Session {
    pub profile_id: String,
    pub pid: u32,
    pub port: u16,
    /// Endereço para outros programas controlarem a janela. O Firefox não divide o controle.
    pub ws_url: Option<String>,
    pub cdp: Arc<Cdp>,
    pub started_at: String,
    pub headless: bool,
    /// O fuso escolhido na abertura, que vale até fechar.
    pub(crate) timezone: Option<String>,
    /// O que não deu certo na abertura, sem impedir o perfil de abrir.
    pub problems: Mutex<Vec<String>>,
    pub events: broadcast::Sender<PageEvent>,
    pages: Mutex<Vec<Page>>,
    frames: Mutex<Vec<Frame>>,
    /// Os balões e painéis de extensões que o sincronizador acompanha. Não são abas.
    popups: Mutex<Vec<Page>>,
    /// Os que se pediu para acompanhar e ainda não foram anunciados.
    popups_asked: Mutex<HashMap<String, bool>>,
    finding_popups: tokio::sync::Mutex<()>,
    /// Sessões que o navegador abriu e ainda não encerrou. Uma aba pode sumir enquanto é preparada.
    attached: Mutex<HashSet<String>>,
    /// Quadros e workers que já receberam a identidade, pelo alvo. Os de uma página guardada na memória voltam em outra sessão.
    prepared: Mutex<HashSet<String>>,
    /// Contexto das janelas comuns, o da primeira aba. As anônimas têm outro.
    context: Mutex<Option<String>>,
    /// Quadros carregando agora: sessão e quadro.
    loading: Mutex<Vec<(String, String)>>,
    pub(crate) zone: Arc<Zone>,
    /// Uma página acabou de pedir outra aba, que ainda não apareceu.
    opening: Mutex<Option<Instant>>,
    /// Abas com o foco emulado, pela sessão.
    focused: Mutex<Vec<(FocusBy, String)>>,
    alive: watch::Sender<Alive>,
    /// Limite de quadros do perfil; 0 é sem limite.
    eco_limit: watch::Sender<u32>,
    /// Limite de quem está fora da frente; 0 quando está em uso.
    resting: AtomicU32,
    /// Só as janelas deste perfil estão escondidas.
    pub(crate) hidden: AtomicBool,
    /// Desde quando está fora da frente.
    left: Mutex<Option<Instant>>,
    eco: Eco,
    /// Só os processos deste navegador.
    group: Arc<Job>,
    settled: tokio::sync::Mutex<Settled>,
    /// Uma foto por vez; quem espera e de qual aba.
    shooting: tokio::sync::Mutex<()>,
    photo: Mutex<Option<(String, oneshot::Sender<String>)>>,
    http: reqwest::Client,
    cookies_file: PathBuf,
    /// `None` até os cookies salvos voltarem ao navegador: antes disso, a cópia no disco é a que vale.
    last_cookies: tokio::sync::Mutex<Option<Vec<Value>>>,
    /// Uma página terminou de carregar: pode haver um login novo.
    loaded: Notify,
    /// Os sites começaram a abrir: daqui em diante há o que apagar ao fechar.
    visited: AtomicBool,
    tabs_file: PathBuf,
    tabs: Mutex<Tabs>,
    saving_tabs: Mutex<()>,
    /// As abas fixadas de antes voltaram a ficar fixadas.
    pinned: AtomicBool,
    /// Quantos roteiros estão usando a janela agora.
    automating: AtomicUsize,
    opened: Instant,
    exited: watch::Receiver<bool>,
    _forwarder: Option<Forwarder>,
    pub(crate) sound: Sound,
    /// A pasta de dados do app.
    pub(crate) data_dir: PathBuf,
    /// A do navegador neste perfil.
    browser_dir: PathBuf,
}

pub struct Launch<'a> {
    pub store: &'a Store,
    pub job: &'a Job,
    pub profile: &'a Profile,
    pub engine: &'a Engine,
    pub forwarder: Option<Forwarder>,
    pub resolved: Resolved,
    pub bounds: Option<Rect>,
    /// Sem janela, para tarefas em segundo plano.
    pub headless: bool,
    /// O eco automático está ligado: as páginas já nascem prontas para ele.
    pub auto_eco: bool,
    pub everyone: Arc<Everyone>,
    /// Recebe os processos do navegador assim que ele nasce, muito antes de ele responder.
    pub started: &'a Mutex<Option<Arc<Job>>>,
}

impl Session {
    /// `on_exit` roda depois que o navegador liberou a pasta do perfil e antes de `close` voltar. Recebe se algum site chegou a abrir e
    /// se o navegador tentou se reiniciar sozinho.
    pub async fn launch<F>(mut l: Launch<'_>, on_exit: impl FnOnce(bool, bool) -> F + Send + 'static) -> Result<Arc<Self>>
    where
        F: Future<Output = ()> + Send + 'static,
    {
        let base = l.store.profile_dir(&l.profile.id);
        // Uma pasta por família: um perfil do Brave aberto no Edge corromperia os dados. Ao trocar
        // de motor, os cookies salvos são levados para a pasta nova.
        let data = base.join(format!("data-{}", serde_json::to_value(l.engine.kind)?.as_str().unwrap_or("x")));
        let cookies_file = base.join("cookies.bin");
        let inject_cookies = needs_cookies(l.profile, l.engine) && cookies_file.exists();
        // De outra pasta, o que foi apagado lá não pode voltar do que esta ainda guarda.
        let replace = inject_cookies && l.profile.cookies_from.is_some_and(|k| k != l.engine.kind);
        let (downloads, elsewhere) = reachable(download_dir(l.store, l.profile), &base)?;
        // O motor leve não tem extensões.
        let ext_dirs = if l.engine.kind == EngineKind::Light { vec![] } else { extensions::materialize(l.store, l.profile, l.engine.kind)? };
        let port = free_port()?;
        let proxy_port = l.forwarder.as_ref().map(|f| f.port);
        let is_firefox = l.engine.kind == EngineKind::Firefox;
        let guessed = !is_firefox && l.headless && l.resolved.user_agent.is_none();
        let program = (l.engine.path.clone(), crate::engines::file_version(Path::new(&l.engine.path)).unwrap_or_else(|| l.engine.version.clone()));
        let mut pinned = vec![];
        let mut args = if is_firefox {
            firefox::prepare(&data, l.profile, &l.resolved, &downloads, proxy_port)?;
            firefox::arguments(l.profile, &data, port, l.headless)
        } else {
            prepare_data_dir(&data, l.engine.kind, l.profile, &l.resolved, &downloads)?;
            pinned = take_pinned(&data)?;
            if guessed {
                // Sem janela, o navegador se apresentaria como `HeadlessChrome`.
                let version = known_chromium(&program).unwrap_or_else(|| program.1.clone());
                present(&mut l.resolved, l.engine.kind, &version, &program.1);
            }
            let mut args = arguments(l.profile, l.engine.kind, &l.resolved, &data, port, proxy_port, l.bounds);
            // O navegador precisa achar sozinho o servidor de uma VPN que a pessoa ligou neste perfil: sem isso, nenhum site abriria.
            if l.engine.kind != EngineKind::Light && has_vpn(&extensions::for_profile(&l.store.extensions()?, l.profile)) {
                args.retain(|a| a != NO_LOOKUPS);
            }
            args.extend(l.headless.then(|| "--headless=new".into()));
            // Vale também para os workers que atendem a várias abas e para os pedidos deles, onde o controle por aba não chega.
            args.extend(l.resolved.user_agent.as_ref().map(|ua| format!("--user-agent={ua}")));
            // Sem janela não há quem devolva o som depois; e o motor leve não aceita a extensão que muda o som.
            args.extend((l.engine.kind == EngineKind::Light || l.headless && l.profile.mute).then(|| "--mute-audio".into()));
            args.extend(saves_proxy(l.profile, l.engine.kind, &l.store.settings()?).then(|| "--disable-component-update".into()));
            args
        };
        let timezone = l.resolved.timezone.clone();
        // As extensões entram depois, com as abas já sob controle. Na partida, só nos motores que não as aceitam de outro jeito.
        let takes_flag = !ext_dirs.is_empty() && l.engine.loads_extensions_by_flag();
        let load_flag = format!("--load-extension={}", ext_dirs.iter().map(|(_, d)| d.to_string_lossy()).collect::<Vec<_>>().join(","));
        let mut flagged = takes_flag && ONLY_BY_FLAG.lock().unwrap().contains(&program);
        if flagged {
            args.push(load_flag.clone());
        }
        // Serve às extensões e ao som.
        if !is_firefox && l.engine.kind != EngineKind::Light {
            // Pela porta. Com o canal próprio para isso (`--remote-debugging-pipe`), o navegador se declara automatizado.
            args.push("--enable-unsafe-extension-debugging".into());
        }
        args.push("about:blank".into());

        let environment = is_firefox.then(|| firefox::environment(&l.resolved));
        let start = |args: &[String]| {
            let mut command = Command::new(&l.engine.path);
            if let Some(own) = &environment {
                for name in firefox::foreign_environment() {
                    command.env_remove(name);
                }
                command.envs(own.clone());
            }
            let child = command.args(args).spawn().context(t!("iniciar o navegador"))?;
            l.job.add(&child);
            let group = Arc::new(Job::new(false)?);
            group.add(&child);
            *l.started.lock().unwrap() = Some(group.clone());
            anyhow::Ok((child, group))
        };
        let (mut child, mut group) = start(&args)?;
        if guessed {
            let version = match wait_for_port(port, &mut child).await {
                Ok((_, _, product)) => product.rsplit('/').next().unwrap_or_default().to_string(),
                Err(e) => {
                    group.end().await;
                    return Err(e);
                }
            };
            let agent = usual_agent(l.engine.kind, &version);
            if agent.is_some() && agent != l.resolved.user_agent {
                // Vivaldi, Opera e outros têm numeração própria, e os sites veriam um Chrome que não existe. Nenhum foi aberto ainda.
                CHROMIUMS.lock().unwrap().insert(program.clone(), version.clone());
                let old = format!("--user-agent={}", l.resolved.user_agent.take().unwrap_or_default());
                present(&mut l.resolved, l.engine.kind, &version, &program.1);
                args.retain(|a| *a != old);
                args.insert(0, format!("--user-agent={}", l.resolved.user_agent.as_deref().unwrap_or_default()));
                group.end().await;
                (child, group) = start(&args)?;
            }
        }

        let started = async {
            let (ws_url, cdp, events) = if is_firefox {
                // Ele aceita um controle por vez, e é o nosso: não há endereço para passar a outros programas.
                let url = format!("ws://127.0.0.1:{port}/session");
                let connect = async |limit| {
                    match Cdp::connect_firefox(&url, &l.profile.name, limit).await {
                        Ok(found) => Some(Some(found)),
                        Err(e) => e.is::<bidi::Stuck>().then_some(None),
                    }
                };
                let mut found = until_ready(&mut child, || connect(bidi::START)).await?;
                if found.is_none() {
                    // Nada foi aberto ainda, então começar de novo não perde nada.
                    tracing::warn!("{}: {}; abrindo de novo", l.profile.name, bidi::Stuck);
                    group.end().await;
                    (child, group) = start(&args)?;
                    found = until_ready(&mut child, || connect(bidi::START_AGAIN)).await?;
                }
                let (cdp, events) = found.ok_or(bidi::Stuck)?;
                // A identidade já foi dada na abertura e vale para o navegador inteiro.
                l.resolved = Resolved::default();
                (None, cdp, events)
            } else {
                let (mut ws_url, user_agent, product) = wait_for_port(port, &mut child).await?;
                if l.headless && l.resolved.user_agent.is_none() {
                    // Sem janela, o navegador se apresenta aos sites com outro nome.
                    l.resolved.user_agent = Some(user_agent.replace("Headless", ""));
                }
                if l.resolved.user_agent.is_some() {
                    l.resolved.versions = Some(full_versions(l.engine.kind, &ws_url, &product).await);
                }
                let (mut cdp, mut events) = Cdp::connect(&ws_url).await?;
                if takes_flag && !flagged && cdp.call("Extensions.getExtensions", json!({}), None).await.is_err_and(|e| refuses(&e)) && !cdp.is_closed() {
                    // Um motor antigo não conhece estes comandos. Nenhum site foi aberto, e ele começa de novo já com as extensões.
                    ONLY_BY_FLAG.lock().unwrap().insert(program.clone());
                    flagged = true;
                    args.insert(0, load_flag.clone());
                    group.end().await;
                    (child, group) = start(&args)?;
                    ws_url = wait_for_port(port, &mut child).await?.0;
                    (cdp, events) = Cdp::connect(&ws_url).await?;
                }
                (Some(ws_url), cdp, events)
            };
            if l.headless {
                // Não há a quem perguntar onde salvar.
                cdp.call("Browser.setDownloadBehavior", json!({"behavior": "allow", "downloadPath": downloads}), None).await?;
            }
            // No Firefox a identidade já vale, e as extensões podem entrar.
            let problems = if is_firefox { load_extensions(&cdp, &ext_dirs).await } else { vec![] };
            // O processo que abrimos pode ter passado o bastão para outro; pergunta ao navegador.
            let info = cdp.call("SystemInfo.getProcessInfo", json!({}), None).await?;
            let pid = info["processInfo"].as_array().into_iter().flatten().find(|p| p["type"] == "browser");
            let pid = pid.and_then(|p| p["id"].as_u64()).or(child.id().map(u64::from)).context(t!("processo do navegador"))? as u32;
            anyhow::Ok((ws_url, cdp, events, pid, problems))
        }
        .await;
        let (ws_url, cdp, events, pid, problems) = match started {
            Ok(s) => s,
            Err(e) => {
                // Só o processo que iniciamos não basta: o verdadeiro pode ser outro, e seguraria a pasta do perfil.
                group.end().await;
                return Err(e);
            }
        };

        let (exit_tx, exited) = watch::channel(false);
        let session = Arc::new(Self {
            profile_id: l.profile.id.clone(),
            pid,
            port,
            ws_url,
            zone: Zone::new(cdp.clone(), l.resolved.timezone.clone()),
            cdp,
            started_at: now(),
            headless: l.headless,
            timezone,
            problems: Mutex::new(elsewhere.into_iter().chain(problems).collect()),
            events: broadcast::channel(4096).0,
            pages: Default::default(),
            frames: Default::default(),
            popups: Default::default(),
            popups_asked: Default::default(),
            finding_popups: Default::default(),
            attached: Default::default(),
            prepared: Default::default(),
            context: Default::default(),
            loading: Default::default(),
            opening: Default::default(),
            focused: Default::default(),
            alive: watch::channel(Alive::of(l.profile)).0,
            eco_limit: watch::channel(l.profile.eco_limit()).0,
            resting: Default::default(),
            hidden: Default::default(),
            left: Default::default(),
            eco: Eco::default(),
            group,
            settled: Default::default(),
            shooting: Default::default(),
            photo: Default::default(),
            http: reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(3)).build()?,
            cookies_file,
            last_cookies: Default::default(),
            loaded: Default::default(),
            visited: Default::default(),
            tabs_file: base.join("tabs.bin"),
            tabs: Default::default(),
            saving_tabs: Default::default(),
            pinned: Default::default(),
            automating: Default::default(),
            opened: Instant::now(),
            exited,
            _forwarder: l.forwarder,
            sound: Sound::new(l.everyone, l.profile.mute, l.engine.kind == EngineKind::Light),
            data_dir: l.store.dir().to_path_buf(),
            browser_dir: data.clone(),
        });
        session.eco.get_ready(l.auto_eco);
        if let (true, Some(b), Some(w)) = (is_firefox, l.bounds, session.window()) {
            let _ = layout::place(w, b);
        }
        ahead::spawn(session.zone.clone().hold(session.exited.clone()));
        tokio::spawn(watch_use(session.clone()));
        let attending = ahead::spawn(attend(session.clone(), Arc::new(l.resolved), events));
        // Ao se reiniciar, o Firefox perde a pasta da linha de comando. O motor dele é o Camoucat, que não é o navegador de ninguém.
        let mark = if is_firefox { l.engine.path.clone() } else { data.to_string_lossy().into_owned() };
        tokio::spawn(run(session.clone(), attending, child, (data.clone(), mark), exit_tx, on_exit));

        let extensions: &[(String, PathBuf)] = if is_firefox || flagged { &[] } else { &ext_dirs };
        // Uma aba nova nasceria fora da janela anônima, se a pessoa pediu uma.
        let warned = !l.headless && !is_private(&args) && args.iter().any(|a| a == NO_LOOKUPS);
        if let Err(e) = session.start_pages(l.profile, (inject_cookies, replace), &pinned, extensions, &data, warned).await {
            session.close().await;
            return Err(e);
        }
        Ok(session)
    }

    async fn start_pages(self: &Arc<Self>, profile: &Profile, (inject_cookies, replace): (bool, bool), pinned: &[String], extensions: &[(String, PathBuf)], data: &Path, warned: bool) -> Result<()> {
        // Sem isto o navegador não avisa quando uma aba muda de endereço ou título.
        self.cdp.call("Target.setDiscoverTargets", json!({"discover": true, "filter": [{"type": "page"}]}), None).await?;
        self.cdp.call("Target.setAutoAttach", auto_attach(true), None).await?;
        let mut first = self.wait_first_page().await?;
        if warned {
            first = self.swap_first(first).await;
        }
        // Nenhum site abre num navegador que se declara automatizado, seja qual for o motivo.
        let confesses = self.cdp.eval(&first.session_id, "navigator.webdriver === true || /headless/i.test(navigator.userAgent)").await?;
        ensure!(confesses == false, "este navegador se declara automatizado para os sites, e por isso o app não o usa");
        // Um fuso escrito errado seria ignorado, e os sites veriam o do computador.
        if let Some(zone) = &self.timezone {
            let known = if self.cdp.is_firefox() {
                self.cdp.eval(&first.session_id, &format!("(() => {{ try {{ return !!new Intl.DateTimeFormat('en', {{timeZone: {}}}) }} catch {{ return false }} }})()", json!(zone))).await? == true
            } else {
                // As páginas aceitam nomes que o navegador não aplica, como `asia/tokyo`: quem responde é ele.
                self.cdp.call("Emulation.setTimezoneOverride", json!({"timezoneId": zone}), Some(&first.session_id)).await.is_ok()
            };
            ensure!(known, "o fuso horário “{zone}” não existe; use um nome como America/Sao_Paulo");
        }
        // Continuar de onde parou inclui os logins que o navegador esqueceria ao fechar.
        if inject_cookies || profile.reopen_tabs && self.cookies_file.exists() {
            match cookies::read(&self.cookies_file) {
                Ok(mut saved) => {
                    saved.retain(|c| inject_cookies || cookies::is_session(c));
                    if replace {
                        self.cdp.call("Storage.clearCookies", json!({}), None).await.context(t!("restaurar cookies"))?;
                    }
                    self.set_cookies(&saved).await.context(t!("restaurar cookies"))?;
                }
                // Os logins se perderam, mas o perfil ainda serve.
                Err(e) => self.problems.lock().unwrap().push(t!("não foi possível ler os cookies salvos: {e:#}")),
            }
        }
        *self.last_cookies.lock().await = Some(vec![]);
        // Antes de carregar os sites, para um perfil mudo não soltar som nenhum.
        self.forget_old_helper().await;
        if let Err(e) = self.apply_sound().await {
            self.problems.lock().unwrap().push(crate::lang::chain(&e));
        }
        self.visited.store(true, Ordering::Relaxed);
        // Só agora: uma extensão pode abrir uma página ao entrar, e antes ela veria o fuso e a CPU do computador.
        let refused = load_extensions(&self.cdp, extensions).await;
        self.problems.lock().unwrap().extend(refused);
        self.keep_extensions(extensions).await;
        let mut urls: Vec<String> = if profile.reopen_tabs { read_tabs(&self.tabs_file) } else { vec![] };
        if !urls.is_empty() {
            self.tabs.lock().unwrap().saved = Some(urls.clone());
        } else {
            urls = profile.start_urls.iter().map(|u| normalize_url(u)).filter(|u| !u.is_empty()).collect();
        }
        // As fixadas que não estão na lista vêm na frente. Duas podem ter o mesmo endereço.
        let (mut had, mut missing) = (urls.clone(), vec![]);
        for url in pinned {
            match had.iter().position(|h| h == url) {
                Some(i) => drop(had.remove(i)),
                None => missing.push(url.clone()),
            }
        }
        urls.splice(0..0, missing);
        let (mut left, mut pins, mut rest) = (pinned.to_vec(), vec![], vec![]);
        for (i, url) in urls.into_iter().enumerate() {
            let target = if i == 0 {
                self.send_to(&first, &url)?;
                first.target_id.clone()
            } else {
                let target = self.new_tab(&url, json!({"background": true})).await?;
                rest.push((target.clone(), url.clone()));
                target
            };
            if let Some(i) = left.iter().position(|p| *p == url) {
                left.remove(i);
                pins.push(target);
            }
        }
        if !pins.is_empty() {
            match tokio::time::timeout(Duration::from_secs(8), self.pin(&pins)).await {
                Ok(Ok(())) => self.pinned.store(true, Ordering::Relaxed),
                _ => self.problems.lock().unwrap().push(t!("as abas fixadas voltaram, mas sem ficar fixadas")),
            }
        }
        // As de fundo podem demorar a ficar prontas, e o perfil não espera por elas.
        let (s, data, pinned) = (self.clone(), data.to_path_buf(), pinned.to_vec());
        tokio::spawn(async move {
            let all = futures_util::future::join_all(rest.iter().map(|(target, url)| s.fill_tab(target, url))).await;
            // A pessoa pode ter fechado uma ainda vazia. Se foi o navegador inteiro, valem as listas do disco.
            if s.cdp.is_closed() {
                return;
            }
            if let Some(e) = all.into_iter().find_map(Result::err) {
                tracing::warn!("abas de {}: {e:#}", s.profile_id);
            }
            s.tabs.lock().unwrap().ready = true;
            // Antes disto o navegador as anotaria vazias.
            if s.pinned.load(Ordering::Relaxed) {
                let _ = Pins { back: true, urls: pinned }.write(&data);
            }
        });
        Ok(())
    }

    /// Logo depois de abrir, o navegador ainda arruma as extensões e pode desligar uma que acabou de entrar. Uma que a pessoa
    /// desligou aparece do mesmo jeito e não pode atrasar a abertura, que só espera a primeira conferência.
    async fn keep_extensions(self: &Arc<Self>, all: &[(String, PathBuf)]) {
        if all.is_empty() {
            return;
        }
        let dirs: Vec<PathBuf> = all.iter().map(|(_, dir)| dir.clone()).collect();
        self.revive(&dirs).await;
        let s = self.clone();
        tokio::spawn(async move {
            for _ in 0..4 {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                if s.cdp.is_closed() {
                    return;
                }
                s.revive(&dirs).await;
            }
        });
    }

    /// Carrega de novo as que estiverem desligadas.
    async fn revive(&self, dirs: &[PathBuf]) {
        let Ok(all) = self.cdp.call("Extensions.getExtensions", json!({}), None).await else { return };
        let off = |dir: &Path| all["extensions"].as_array().into_iter().flatten().any(|e| e["enabled"] == false && e["path"].as_str().is_some_and(|p| Path::new(p) == dir));
        let off: Vec<&PathBuf> = dirs.iter().filter(|d| off(d.as_path())).collect();
        for dir in off {
            let _ = self.cdp.call("Extensions.loadUnpacked", json!({"path": dir}), None).await;
        }
    }

    /// O navegador avisa na primeira aba, e só nela, que `NO_LOOKUPS` não tem suporte. Uma aba nova no lugar dela sai limpa.
    /// Se ela demorar, com o computador ocupado, fica a primeira: o aviso não estraga nada, e o perfil precisa abrir.
    async fn swap_first(&self, old: Page) -> Page {
        // Por trás: quando a da frente fecha, o navegador passa para ela e deixa o cursor na barra de endereço, como numa janela nova.
        let Ok(target) = self.new_tab("", json!({"background": true})).await else { return old };
        let since = Instant::now();
        while since.elapsed() < Duration::from_secs(10) && !self.cdp.is_closed() {
            if let Some(new) = self.pages().into_iter().find(|p| p.target_id == target) {
                // Só falha se a pessoa a fechou antes.
                let _ = self.close_tab(&old).await;
                return new;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        let _ = self.cdp.send("Target.closeTarget", json!({"targetId": target}), None);
        old
    }

    async fn wait_first_page(&self) -> Result<Page> {
        for _ in 0..200 {
            if let Some(p) = self.pages().into_iter().next() {
                return Ok(p);
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        bail!("o navegador abriu sem nenhuma aba")
    }

    /// Leva uma aba a outro endereço sem levar junto o fuso das que dividem o processo com ela.
    pub fn go(&self, sid: &str, url: &str) -> Result<Reply> {
        self.zone.pass(sid);
        self.cdp.send("Page.navigate", json!({"url": url}), Some(sid))
    }

    /// Em tela cheia, o Chromium recusa qualquer outro tamanho. Um navegador travado não segura os outros.
    pub(crate) async fn leave_fullscreen(&self) {
        if self.cdp.is_firefox() {
            return;
        }
        let work = async {
            let page = self.active_page().await?;
            let w = self.cdp.call("Browser.getWindowForTarget", json!({"targetId": page.target_id}), None).await?;
            if w["bounds"]["windowState"] == "fullscreen" {
                self.cdp.call("Browser.setWindowBounds", json!({"windowId": w["windowId"], "bounds": {"windowState": "normal"}}), None).await?;
            }
            anyhow::Ok(())
        };
        let _ = tokio::time::timeout(Duration::from_secs(2), work).await;
    }

    /// O Edge também dá por página as caixas dele, como a de um pedido de permissão, e nem o endereço elas têm ao nascer. O que as
    /// distingue é que só uma aba está numa janela do navegador.
    async fn is_tab(&self, target: &str) -> bool {
        if self.cdp.is_firefox() {
            return true;
        }
        // Uma aba pode ser avisada um instante antes de entrar na janela.
        for wait in [0, 100, 400] {
            tokio::time::sleep(Duration::from_millis(wait)).await;
            match self.cdp.call("Browser.getWindowForTarget", json!({"targetId": target}), None).await {
                Err(e) if format!("{e:#}").contains("window not found") => {}
                _ => return true,
            }
        }
        false
    }

    /// Fecha uma aba sem levar o fuso das que dividem o processo com ela.
    pub async fn close_tab(&self, page: &Page) -> Result<()> {
        self.zone.pass(&page.session_id);
        self.cdp.call("Target.closeTarget", json!({"targetId": page.target_id}), None).await.map(drop)
    }

    /// Abre um endereço numa aba nova, com o que mais `Target.createTarget` aceitar, e devolve o alvo dela, já na lista.
    ///
    /// Ela nasce vazia e só navega depois de preparada: criada já no endereço, com o computador ocupado, o navegador diz que a
    /// segurou, mas a página chega a rodar antes de a identidade valer. No Firefox a identidade é do navegador inteiro.
    pub async fn open_tab(self: &Arc<Self>, url: &str, how: Value) -> Result<String> {
        let target = self.new_tab(url, how).await?;
        self.fill_tab(&target, url).await?;
        Ok(target)
    }

    /// A primeira metade de `open_tab`: cria a aba, ainda vazia.
    async fn new_tab(&self, url: &str, mut how: Value) -> Result<String> {
        how["url"] = json!(if self.cdp.is_firefox() { url } else { "about:blank" });
        Ok(self.cdp.call("Target.createTarget", how, None).await?["targetId"].as_str().context(t!("a aba não abriu"))?.to_string())
    }

    /// Guarda para onde uma aba ainda em branco vai: com uma conexão lenta, o perfil pode fechar antes de a página entrar.
    fn note_wanted(&self, target: &str, url: Option<&str>) {
        self.pages.lock().unwrap().iter_mut().filter(|p| p.target_id == target).for_each(|p| p.wanted = url.map(String::from));
    }

    /// Leva uma aba nova ao endereço dela. O retorno diz se a página entrou.
    fn send_to(self: &Arc<Self>, page: &Page, url: &str) -> Result<JoinHandle<bool>> {
        self.note_wanted(&page.target_id, Some(url));
        let gone = self.cdp.send("Page.navigate", json!({"url": url, "transitionType": OPENED}), Some(&page.session_id))?;
        let (s, target) = (self.clone(), page.target_id.clone());
        Ok(tokio::spawn(async move {
            match gone.wait(Duration::from_secs(120)).await {
                // Era um arquivo para baixar: a aba fica vazia, e não é para baixar de novo a cada abertura.
                Ok(r) if r["errorText"] == "net::ERR_ABORTED" => { s.note_wanted(&target, None); false }
                r => r.is_ok(),
            }
        }))
    }

    /// A segunda metade: espera a identidade valer e vai ao endereço.
    async fn fill_tab(self: &Arc<Self>, target: &str, url: &str) -> Result<()> {
        let begun = Instant::now();
        let page = loop {
            if let Some(p) = self.pages().into_iter().find(|p| p.target_id == target) {
                break p;
            }
            ensure!(begun.elapsed() < Duration::from_secs(90) && !self.cdp.is_closed(), "a aba não abriu");
            tokio::time::sleep(Duration::from_millis(10)).await;
        };
        if self.cdp.is_firefox() {
            // Já nasceu a caminho, e talvez já se saiba no que deu.
            if page.url == "about:blank" && page.wanted.is_none() && url != page.url {
                self.note_wanted(target, Some(url));
            }
        } else if url != "about:blank" {
            let (gone, cdp) = (self.send_to(&page, url)?, self.cdp.clone());
            tokio::spawn(async move {
                if !gone.await.unwrap_or(false) {
                    return;
                }
                // Sem isto, Voltar levaria à página vazia. Enquanto a nova está entrando, o navegador recusa os dois pedidos.
                for _ in 0..40 {
                    let past = cdp.call("Page.getNavigationHistory", json!({}), Some(&page.session_id)).await.unwrap_or_default();
                    match past["entries"].as_array().map(Vec::as_slice) {
                        Some([blank, _]) if blank["url"] == "about:blank" => drop(cdp.call("Page.resetNavigationHistory", json!({}), Some(&page.session_id)).await),
                        Some([blank]) if blank["url"] == "about:blank" => {}
                        None if !cdp.is_closed() => {}
                        _ => return,
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            });
        }
        Ok(())
    }

    pub fn pages(&self) -> Vec<Page> {
        self.pages.lock().unwrap().clone()
    }

    /// Sessões que recebem eventos do usuário: abas e iframes de outros sites.
    pub fn input_sessions(&self) -> Vec<String> {
        let mut all: Vec<String> = self.pages().into_iter().map(|p| p.session_id).collect();
        all.extend(self.frames.lock().unwrap().iter().map(|f| f.session.clone()));
        all
    }

    #[doc(hidden)]
    pub fn popups(&self) -> Vec<Page> {
        self.popups.lock().unwrap().clone()
    }

    /// Procura os balões e painéis de extensões abertos e passa a acompanhá-los. O navegador não avisa quando um abre, e um balão
    /// acompanhado não se fecha mais ao clicar fora dele.
    pub(crate) async fn find_popups(&self) -> Result<Vec<Page>> {
        if self.cdp.is_firefox() {
            return Ok(vec![]);
        }
        let _one = self.finding_popups.lock().await;
        let list = self.cdp.call("Target.getTargets", json!({"filter": [{"type": "page"}]}), None).await?;
        for t in list["targetInfos"].as_array().into_iter().flatten() {
            let (target, url) = (t["targetId"].as_str().unwrap_or("").to_string(), t["url"].as_str().unwrap_or("").to_string());
            // Uma aba já está acompanhada desde que nasceu.
            if t["attached"] == true || !url.starts_with("chrome-extension://") {
                continue;
            }
            // Quem o põe na lista é o aviso de que foi acompanhado: ele pode se fechar logo em seguida, e o fim viria antes da resposta.
            self.popups_asked.lock().unwrap().insert(target.clone(), true);
            if self.cdp.call("Target.attachToTarget", json!({"targetId": target, "flatten": true}), None).await.is_err() {
                self.popups_asked.lock().unwrap().remove(&target);
            }
            // O aviso já chegou, mas quem o lê é outra tarefa.
            for _ in 0..40 {
                if !self.popups_asked.lock().unwrap().contains_key(&target) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
        Ok(self.popups())
    }

    pub(crate) fn release_popups(&self) {
        // Os que ainda não responderam são soltos ao responder.
        self.popups_asked.lock().unwrap().values_mut().for_each(|wanted| *wanted = false);
        for p in std::mem::take(&mut *self.popups.lock().unwrap()) {
            let _ = self.cdp.send("Target.detachFromTarget", json!({"sessionId": p.session_id}), None);
        }
    }

    /// As extensões do perfil: o código e o nome, que pode mudar com a língua. `None` se o navegador não conta.
    pub(crate) async fn extensions(&self) -> Option<Vec<(String, String)>> {
        let all = self.cdp.call("Extensions.getExtensions", json!({}), None).await.ok()?;
        let text = |v: &Value| v.as_str().unwrap_or("").to_string();
        // A que o app usa para silenciar abas entra e sai conforme o som.
        let own = self.data_dir.join("som");
        let mut found: Vec<_> = all["extensions"].as_array()?.iter().filter(|e| e["path"].as_str().is_none_or(|p| Path::new(p) != own)).map(|e| (text(&e["id"]), text(&e["name"]))).collect();
        // O navegador só conta as que o app pôs. As da loja têm cada uma a sua pasta.
        for dir in std::fs::read_dir(self.browser_dir.join("Default/Extensions")).into_iter().flatten().flatten() {
            let id = dir.file_name().to_string_lossy().to_string();
            if id.len() == 32 && !found.iter().any(|(f, _)| *f == id) {
                found.push((id, String::new()));
            }
        }
        found.sort();
        Some(found)
    }

    /// Volta, avança, recarrega ou para de carregar sem a barra.
    pub(crate) async fn walk(&self, sid: &str, to: Walk) -> Result<()> {
        let step = match to {
            Walk::Stop if self.cdp.is_firefox() => return Ok(()),
            Walk::Stop => return self.cdp.call("Page.stopLoading", json!({}), Some(sid)).await.map(drop),
            Walk::Reload => return self.cdp.call("Page.reload", json!({}), Some(sid)).await.map(drop),
            Walk::Back => -1,
            Walk::Forward => 1,
        };
        if self.cdp.is_firefox() {
            return self.cdp.call("Colmeia.walk", json!({"delta": step}), Some(sid)).await.map(drop);
        }
        let h = self.cdp.call("Page.getNavigationHistory", json!({}), Some(sid)).await?;
        let at = usize::try_from(h["currentIndex"].as_i64().unwrap_or(0) + step).ok();
        if let Some(id) = at.and_then(|i| h["entries"][i]["id"].as_i64()) {
            self.cdp.call("Page.navigateToHistoryEntry", json!({"entryId": id}), Some(sid)).await?;
        }
        Ok(())
    }

    /// Sessão do quadro, se ele tiver uma própria.
    pub fn frame_session(&self, frame: &str) -> Option<String> {
        self.frames.lock().unwrap().iter().find(|f| f.id == frame).map(|f| f.session.clone())
    }

    /// O quadro de fora de uma sessão: o da aba, ou o que tem sessão própria.
    pub fn root_frame(&self, sid: &str) -> Option<String> {
        let own = self.frames.lock().unwrap().iter().find(|f| f.session == sid).map(|f| f.id.clone());
        own.or_else(|| self.pages.lock().unwrap().iter().find(|p| p.session_id == sid).map(|p| p.target_id.clone()))
    }

    /// Do quadro com esta sessão até a aba: os quadros no caminho, do de dentro para o de fora, e ela.
    pub fn page_of(&self, sid: &str) -> Option<(Vec<Frame>, Page)> {
        let frames = self.frames.lock().unwrap();
        let (mut at, mut path) = (sid.to_string(), vec![]);
        while let Some(f) = frames.iter().find(|f| f.session == at && path.len() < 20) {
            at = f.parent.clone();
            path.push(f.clone());
        }
        let page = self.pages.lock().unwrap().iter().find(|p| p.session_id == at).cloned()?;
        Some((path, page))
    }

    /// Aba que está na frente. Com a janela minimizada, a última que esteve.
    pub async fn active_page(&self) -> Result<Page> {
        let mut settled = self.settled.lock().await;
        self.last_used(&mut settled.order).await.into_iter().next().context(t!("nenhuma aba aberta"))
    }

    /// As abas, da usada por último para a mais antiga.
    async fn last_used(&self, order: &mut Vec<String>) -> Vec<Page> {
        let pages = self.pages();
        let fresh = if let Some(known) = self.cdp.firefox_tabs() {
            Ok(known)
        } else if pages.len() > 1 {
            // Só esta lista vem ordenada por uso; a do protocolo, não.
            let list = async {
                let url = format!("http://127.0.0.1:{}/json/list", self.port);
                let list = self.http.get(url).send().await?.json::<Vec<Value>>().await?;
                anyhow::Ok(list.iter().filter_map(|t| t["id"].as_str().map(String::from)).collect())
            };
            list.await.inspect_err(|e| tracing::warn!("ordem das abas de {}: {e:#}", self.profile_id))
        } else {
            Ok(order.clone())
        };
        by_use(pages, order, fresh)
    }

    /// As que se dizem visíveis. Uma página travada não responde e fica de fora.
    async fn visible(&self, pages: &[Page]) -> Vec<Page> {
        let asks = pages.iter().map(|p| async move {
            let expr = json!({"expression": "document.visibilityState", "returnByValue": true});
            let r = self.cdp.send("Runtime.evaluate", expr, Some(&p.session_id)).ok()?.wait(Duration::from_secs(1)).await.ok()?;
            (r["result"]["value"] == "visible").then(|| p.clone())
        });
        futures_util::future::join_all(asks).await.into_iter().flatten().collect()
    }

    /// Faz a página agir como se a janela dela estivesse em uso, sem tirar a pessoa de onde está. Desligar só vale quando ninguém
    /// mais precisa.
    pub fn emulate_focus(&self, by: FocusBy, sid: &str, on: bool) -> Result<()> {
        {
            let mut focused = self.focused.lock().unwrap();
            focused.retain(|(b, f)| *b != by || f != sid);
            if on {
                focused.push((by, sid.to_string()));
            }
        }
        // Pedir de novo devolve o cursor à página no Firefox: quem só está saindo não pode fazer isso.
        if !on && self.emulates_focus(sid) {
            return Ok(());
        }
        self.send_focus(sid, on)
    }

    fn send_focus(&self, sid: &str, on: bool) -> Result<()> {
        self.cdp.send("Emulation.setFocusEmulationEnabled", json!({"enabled": on}), Some(sid)).map(drop)
    }

    pub fn emulates_focus(&self, sid: &str) -> bool {
        self.is_kept(sid) || self.focused.lock().unwrap().iter().any(|(_, f)| f == sid)
    }

    /// Se o modo ativo vale para esta aba, no endereço em que ela está.
    fn is_kept(&self, sid: &str) -> bool {
        let url = self.pages.lock().unwrap().iter().find(|p| p.session_id == sid).map(|p| p.url.clone());
        url.is_some_and(|u| self.alive.borrow().covers(&u))
    }

    /// Muda o modo ativo. Quem aplica é a tarefa que acompanha o navegador.
    pub fn keep_alive(&self, new: Alive) {
        let changed = self.alive.send_if_modified(|now| {
            let changed = *now != new;
            *now = new;
            changed
        });
        // O eco automático não mexe nas abas mantidas ativas.
        self.eco_limit.send_if_modified(|_| changed);
    }

    /// Muda o limite de quadros do perfil. As abas que tinham escolha própria voltam a seguir o perfil.
    pub fn set_eco(&self, limit: u32) {
        let changed = self.eco_limit.send_if_modified(|now| std::mem::replace(now, limit) != limit);
        if changed {
            // Fora do aviso: quem mexe nas abas também avisa, e um esperaria pelo outro para sempre.
            self.follow_eco();
        }
    }

    /// As abas com escolha própria voltam a seguir o perfil.
    pub fn follow_eco(&self) {
        self.pages.lock().unwrap().iter_mut().for_each(|p| p.own_eco = None);
        self.eco_limit.send_if_modified(|_| true);
    }

    /// Limite só desta aba, enquanto ela estiver aberta. `None` volta a seguir o perfil.
    pub async fn set_tab_eco(&self, target: &str, limit: Option<u32>) -> Result<()> {
        self.pages.lock().unwrap().iter_mut().find(|p| p.target_id == target).context(t!("a aba já foi fechada"))?.own_eco = limit.map(|n| n.min(eco::MAX_FPS));
        self.apply_eco().await;
        Ok(())
    }

    /// Eco automático: no máximo `auto` quadros por segundo enquanto o navegador está fora da frente; 0 é desligado.
    /// Voltar vale na hora; sair só conta depois de `after`, para uma troca rápida não mexer em nada. Devolve se mudou.
    pub fn rest(&self, auto: u32, in_use: bool, after: Duration) -> bool {
        if self.eco.get_ready(auto > 0) {
            self.eco_limit.send_if_modified(|_| true);
        }
        let limit = if in_use { 0 } else { auto };
        let mut left = self.left.lock().unwrap();
        if limit == 0 {
            *left = None;
        } else if left.get_or_insert_with(Instant::now).elapsed() < after {
            return false;
        }
        drop(left);
        let changed = self.resting.swap(limit, Ordering::Relaxed) != limit;
        if changed {
            self.eco_limit.send_if_modified(|_| true);
        }
        changed
    }

    /// O limite que vale na aba, e se ele vem do eco automático. O automático não mexe nas abas mantidas ativas nem nas
    /// que a pessoa deixou sem eco de propósito.
    fn eco_of(&self, own: Option<u32>, url: &str) -> (u32, bool) {
        let chosen = own.unwrap_or(*self.eco_limit.borrow());
        let rest = self.resting.load(Ordering::Relaxed);
        let applies = rest > 0 && own != Some(0) && (chosen == 0 || rest < chosen) && !self.alive.borrow().covers(url);
        if applies { (rest, true) } else { (chosen, false) }
    }

    /// O limite que vale na aba onde esta sessão está, e a sessão da aba.
    fn eco_at(&self, session: &str) -> (u32, String) {
        match self.page_of(session) {
            Some((_, p)) => (self.eco_of(p.own_eco, &p.url).0, p.session_id),
            None => (*self.eco_limit.borrow(), String::new()),
        }
    }

    /// Se o Windows deve poupar este navegador.
    fn saves_power(&self) -> bool {
        *self.eco_limit.borrow() > 0 || (self.resting.load(Ordering::Relaxed) > 0 && *self.alive.borrow() == Alive::default())
    }

    /// As abas, com o que a tela mostra de cada uma.
    pub fn shown_pages(&self) -> Vec<Page> {
        let mut pages = self.pages();
        for p in &mut pages {
            (p.eco, p.resting) = self.eco_of(p.own_eco, &p.url);
            p.muted = self.sound.is_quiet(&p.target_id);
        }
        pages
    }

    async fn apply_eco(&self) {
        self.eco.apply(&self.cdp, |spot| self.eco_at(if spot.parent.is_empty() { &spot.session } else { &spot.parent })).await;
    }

    /// Confere as abas novas e deixa todas como o modo ativo pede.
    async fn settle(self: &Arc<Self>) -> Result<()> {
        let mut settled = self.settled.lock().await;
        let Settled { seen, held, order } = &mut *settled;
        let pages = self.pages();
        for list in [&mut *seen, &mut *held] {
            list.retain(|sid| pages.iter().any(|p| p.session_id == *sid));
        }
        let new: Vec<Page> = pages.iter().filter(|p| !seen.contains(&p.session_id)).cloned().collect();
        if self.cdp.is_firefox() {
            // Ele conta a ordem de uso por conta própria.
            seen.extend(new.into_iter().map(|p| p.session_id));
        } else if !new.is_empty() {
            // Uma aba leva um instante para aparecer; sem emular o foco, ela diz a verdade.
            let started = Instant::now();
            let mut visible = self.visible(&new).await;
            while visible.is_empty() && started.elapsed() < Duration::from_millis(300) {
                tokio::time::sleep(Duration::from_millis(50)).await;
                visible = self.visible(&new).await;
            }
            order.splice(0..0, visible.iter().map(|p| p.target_id.clone()));
            if visible.len() < new.len() {
                let front = match visible.pop() {
                    Some(p) => Some(p),
                    None => self.last_used(order).await.into_iter().find(|p| seen.contains(&p.session_id)),
                };
                if let Some(p) = front {
                    self.raise(&p.session_id)?;
                }
            }
            seen.extend(new.into_iter().map(|p| p.session_id));
        }
        for p in &pages {
            let sid = &p.session_id;
            match (self.is_kept(sid), held.iter().position(|h| h == sid)) {
                (true, None) => {
                    self.send_focus(sid, true)?;
                    self.hold(sid, 480)?;
                    held.push(sid.clone());
                    eco::wake(&self.group.pids());
                }
                (false, Some(i)) => {
                    held.remove(i);
                    self.cdp.send("Page.stopScreencast", json!({}), Some(sid))?;
                    self.send_focus(sid, self.emulates_focus(sid))?;
                }
                _ => {}
            }
        }
        Ok(())
    }

    /// Uma aba aberta atrás entra na ordem de uso como a mais recente. Emular o foco da que está
    /// mesmo na frente a devolve ao topo. Minimizada ou escondida isso não funciona, e a página perceberia.
    fn raise(&self, sid: &str) -> Result<()> {
        if self.is_concealed() || self.window().is_some_and(layout::is_minimized) {
            return Ok(());
        }
        let on = self.emulates_focus(sid);
        self.send_focus(sid, !on)?;
        self.send_focus(sid, on)
    }

    /// Enquanto alguém captura a aba, o navegador continua desenhando ela. As imagens não são
    /// confirmadas, então ele para de mandá-las depois das primeiras.
    fn hold(self: &Arc<Self>, sid: &str, width: u32) -> Result<()> {
        let small = json!({"format": "jpeg", "quality": 60, "maxWidth": width, "maxHeight": width * 4 / 3});
        let mut asked = self.cdp.send("Page.startScreencast", small.clone(), Some(sid))?;
        if self.cdp.is_firefox() {
            return Ok(());
        }
        let (s, sid) = (Arc::downgrade(self), sid.to_string());
        tokio::spawn(async move {
            // Com a página trocando, o navegador recusa. Sem pedir de novo, a aba ativa ficaria quase parada.
            let mut pause = Duration::from_millis(50);
            while asked.wait(Duration::from_secs(60)).await.is_err() {
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(Duration::from_secs(5));
                let Some(s) = s.upgrade() else { return };
                let settled = s.settled.lock().await;
                if s.cdp.is_closed() || !s.is_kept(&sid) || !settled.held.contains(&sid) {
                    return;
                }
                let Ok(again) = s.cdp.send("Page.startScreencast", small.clone(), Some(&sid)) else { return };
                asked = again;
            }
        });
        Ok(())
    }

    /// Miniatura da aba da frente em JPEG, base64. A página não percebe, e funciona com a janela minimizada.
    pub async fn photo(self: &Arc<Self>, page: &Page, width: u32) -> Result<String> {
        let _one = self.shooting.lock().await;
        let sid = page.session_id.as_str();
        let (tx, rx) = oneshot::channel();
        *self.photo.lock().unwrap() = Some((sid.to_string(), tx));
        // Só uma captura recomeçada traz a imagem de agora.
        self.cdp.send("Page.stopScreencast", json!({}), Some(sid))?;
        self.hold(sid, width)?;
        let image = tokio::time::timeout(Duration::from_secs(2), rx).await;
        if !self.settled.lock().await.held.iter().any(|h| h == sid) {
            self.cdp.send("Page.stopScreencast", json!({}), Some(sid))?;
        }
        image.ok().and_then(|r| r.ok()).context(t!("a aba não respondeu"))
    }

    /// Foto de uma aba que está atrás de outra. Ela continua atrás e se vendo escondida. Vai em tamanho
    /// real: pedir um recorte menor faria a página notar a janela mudando de tamanho.
    pub async fn still(&self, page: &Page) -> Result<String> {
        let ask = json!({"format": "jpeg", "quality": 50, "optimizeForSpeed": true});
        let mut asked = FuturesUnordered::new();
        // O navegador às vezes só desenha a aba escondida quando chega outro pedido.
        for wait in [150, 300, 600, 1200] {
            asked.push(self.cdp.call("Page.captureScreenshot", ask.clone(), Some(&page.session_id)));
            if let Ok(Some(r)) = tokio::time::timeout(Duration::from_millis(wait), asked.next()).await {
                return r?["data"].as_str().map(String::from).context(t!("a aba não devolveu a imagem"));
            }
        }
        bail!("a aba não respondeu")
    }

    /// Fora da vista a pedido da pessoa, sozinho ou com todos.
    pub(crate) fn is_concealed(&self) -> bool {
        self.hidden.load(Ordering::Relaxed) || self.sound.all_hidden()
    }

    /// Uma janela escondida não conta.
    pub fn window(&self) -> Option<isize> {
        layout::window_of(self.pid)
    }

    pub async fn cookies(&self) -> Result<Vec<Value>> {
        let mut r = self.cdp.call("Storage.getCookies", json!({}), None).await?;
        Ok(serde_json::from_value(r["cookies"].take())?)
    }

    pub async fn set_cookies(&self, cookies: &[Value]) -> Result<usize> {
        let clean: Vec<Value> = cookies.iter().filter_map(cookies::clean).collect();
        if clean.is_empty() || self.cdp.call("Storage.setCookies", json!({"cookies": clean}), None).await.is_ok() {
            return Ok(clean.len());
        }
        // Um cookie inválido derruba o lote inteiro; tenta um por um e aproveita os bons.
        let mut ok = 0;
        for c in clean {
            ok += usize::from(self.cdp.call("Storage.setCookies", json!({"cookies": [c]}), None).await.is_ok());
        }
        Ok(ok)
    }

    /// Guarda uma cópia dos cookies que sobrevive à troca de motor ou de computador.
    pub async fn snapshot_cookies(&self) -> Result<()> {
        let mut last = self.last_cookies.lock().await;
        let Some(last) = last.as_mut() else { return Ok(()) };
        let now = self.cookies().await?;
        if *last != now {
            cookies::write(&self.cookies_file, &now)?;
            *last = now;
        }
        Ok(())
    }

    fn save_tabs(&self, urls: Vec<String>) {
        // Uma gravação por vez, sem prender `tabs`: quem atende uma aba que fecha espera por ela, e o disco pode demorar.
        let _one = self.saving_tabs.lock().unwrap();
        {
            let tabs = self.tabs.lock().unwrap();
            if !tabs.ready {
                return;
            }
            // Logo ao abrir, as abas ainda estão carregando: fechar nessa hora não pode apagar a lista.
            let loading = self.opened.elapsed() < Duration::from_secs(10);
            if tabs.saved.as_ref().is_some_and(|s| *s == urls || (loading && urls.len() < s.len())) {
                return;
            }
        }
        // Os endereços podem conter códigos de acesso, por isso também ficam cifrados.
        match serde_json::to_vec(&urls).map_err(Into::into).and_then(|b| secret::write_file(&self.tabs_file, &b)) {
            Ok(()) => self.tabs.lock().unwrap().saved = Some(urls),
            Err(e) => tracing::warn!("abas de {}: {e:#}", self.profile_id),
        }
    }

    /// Pergunta os endereços e títulos ao navegador, que nem sempre avisa quando um título muda.
    pub async fn refresh_pages(&self) -> Result<()> {
        let r = self.cdp.call("Target.getTargets", json!({}), None).await?;
        r["targetInfos"].as_array().into_iter().flatten().for_each(|info| self.update_page(info));
        Ok(())
    }

    fn update_page(&self, info: &Value) {
        let mut pages = self.pages.lock().unwrap();
        let Some(p) = pages.iter_mut().find(|p| info["targetId"] == p.target_id.as_str()) else { return };
        let text = |v: &Value| v.as_str().unwrap_or("").to_string();
        p.private |= info["private"] == true;
        let (title, url) = (text(&info["title"]), text(&info["url"]));
        // O Firefox diz para onde a aba vai. Sem isso, vale o que o app pediu, até a página entrar.
        p.wanted = info["wantedUrl"].as_str().map(String::from).or(p.wanted.take().filter(|_| url.is_empty() || url == "about:blank"));
        let (retitled, moved) = (p.title != title, p.url != url);
        (p.title, p.url) = (title, url);
        let (target, sid) = (p.target_id.clone(), p.session_id.clone());
        drop(pages);
        if retitled {
            let _ = self.events.send(PageEvent::Title);
        }
        if moved {
            // Com regras por site, o endereço novo pode mudar o que esta aba deve fazer.
            self.alive.send_if_modified(|a| !a.sites.is_empty());
            self.eco.moved(&sid);
            self.eco_limit.send_if_modified(|_| true);
            let _ = self.events.send(PageEvent::Url { target });
        }
    }

    /// A página está carregando ou abrindo outra aba. Anúncios e outros quadros internos não contam.
    pub fn is_loading(&self, page: &Page) -> bool {
        // Um bloqueador pode impedir a aba nova; não espera por ela para sempre.
        self.opening.lock().unwrap().is_some_and(|t| t.elapsed() < Duration::from_secs(3))
            || self.is_busy(page)
    }

    /// Só a própria página: é quando o botão de recarregar vira o de parar.
    pub(crate) fn is_busy(&self, page: &Page) -> bool {
        self.loading.lock().unwrap().iter().any(|(sid, frame)| *sid == page.session_id && *frame == page.target_id)
    }

    /// Enquanto o retorno existir, avisos da página ("alert", "confirm") são aceitos sozinhos:
    /// parados na tela, eles travariam o roteiro.
    pub fn automate(self: &Arc<Self>) -> Automating {
        self.automating.fetch_add(1, Ordering::Relaxed);
        Automating(self.clone())
    }

    pub async fn close(&self) {
        self.save_tabs(web_urls(&self.pages()));
        if !matches!(tokio::time::timeout(Duration::from_secs(10), self.snapshot_cookies()).await, Ok(Ok(()))) {
            tracing::warn!("os cookies de {} não foram lidos ao fechar", self.profile_id);
        }
        self.drop_helper().await;
        let _ = self.cdp.send("Browser.close", json!({}), None);
        // Um navegador travado não atende ao pedido e prenderia para sempre quem espera.
        if tokio::time::timeout(Duration::from_secs(20), self.gone()).await.is_err() {
            kill(self.pid);
            self.gone().await;
        }
    }

    /// Espera o navegador terminar e os dados dele serem arrumados.
    pub async fn gone(&self) {
        let _ = self.exited.clone().wait_for(|e| *e).await;
    }

    /// Um roteiro está usando esta janela.
    pub fn is_automated(&self) -> bool {
        self.automating.load(Ordering::Relaxed) > 0
    }
}

pub struct Automating(Arc<Session>);
impl Drop for Automating {
    fn drop(&mut self) {
        self.0.automating.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Este motor pode não ter os logins mais novos: a cópia dos cookies veio de um backup, ou do último usado, que era outro.
fn needs_cookies(p: &Profile, e: &Engine) -> bool {
    p.restore_cookies || p.cookies_from != Some(e.kind) || p.cookies_engine.as_ref().is_some_and(|id| *id != e.id)
}

/// As abas na ordem de uso. Um navegador ocupado não pode derrubar um roteiro: sem a resposta dele, vale a última ordem conhecida.
fn by_use(mut pages: Vec<Page>, order: &mut Vec<String>, fresh: Result<Vec<String>>) -> Vec<Page> {
    if let Ok(fresh) = fresh {
        *order = fresh;
    }
    pages.sort_by_key(|p| order.iter().position(|id| *id == p.target_id).unwrap_or(usize::MAX));
    pages
}

/// O navegador não conhece o comando. Uma demora não quer dizer isso: só a recusa conta.
fn refuses(e: &anyhow::Error) -> bool {
    !format!("{e:#}").contains(&silent())
}

/// Põe as extensões no navegador. Uma que ele recusa não impede o perfil de abrir: devolve o que dizer dela.
async fn load_extensions(cdp: &Cdp, all: &[(String, PathBuf)]) -> Vec<String> {
    let mut refused = vec![];
    for (name, dir) in all {
        let done = cdp.call("Extensions.loadUnpacked", json!({"path": dir}), None).await;
        refused.extend(done.err().map(|e| t!("o navegador não aceitou a extensão {name}: {e:#}")));
    }
    refused
}

/// As batidas de `run`. Depois de o computador dormir vem uma só, e não todas as que faltaram.
fn beat() -> Interval {
    let mut tick = tokio::time::interval(Duration::from_secs(5));
    tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
    tick
}

/// O menor tempo entre duas cópias dos cookies.
const COOKIES_REST: Duration = Duration::from_secs(3);

/// Copiar os cookies agora? Um login costuma acabar numa página que carrega, e a pessoa pode fechar a janela logo depois.
fn copy_is_due(since: Duration, loaded: bool) -> bool {
    since > Duration::from_secs(20) || loaded && since >= COOKIES_REST
}

/// Espera o navegador terminar. Um que não sai no prazo é encerrado: com ele gravando, cifrar ou apagar os dados os estragaria.
///
/// Ele também pode ter se reiniciado, a pedido da pessoa numa página de opções. O novo já nasceu, grava nos mesmos dados e está sem
/// a identidade do perfil e fora do app: é encerrado. `mark` é o que a linha de comando dele tem. Devolve se foi o caso.
async fn finish(pid: u32, group: &Job, mark: &str, limit: Duration) -> bool {
    if !tokio::task::spawn_blocking(move || wait_exit(pid, limit)).await.unwrap_or(false) {
        tracing::warn!("o navegador {pid} não terminou no prazo e foi encerrado");
        group.end().await;
        return false;
    }
    let (since, mut restarted, mut ended) = (Instant::now(), false, HashSet::new());
    loop {
        // Só os deste perfil: um programa baixado pode ter aberto o navegador da própria pessoa, que não é nosso para encerrar.
        let ours: Vec<(u32, bool)> = group.pids().into_iter().filter_map(|p| Some((p, is_main(&command_line(p)?, mark)?))).collect();
        restarted |= ours.iter().any(|(_, main)| *main);
        if !restarted || ours.is_empty() || since.elapsed() > Duration::from_secs(10) {
            break;
        }
        for (p, _) in ours {
            kill(p);
            ended.insert(p);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    // Quem sai da lista ainda pode estar terminando, com arquivos presos.
    let _ = tokio::task::spawn_blocking(move || ended.into_iter().all(|p| wait_exit(p, Duration::from_secs(5)))).await;
    restarted
}

/// Se o processo é deste perfil: `true` para o navegador em si, `false` para os de apoio dele.
fn is_main(line: &str, mark: &str) -> Option<bool> {
    // O Firefox repete o caminho como foi chamado, e um motor adicionado à mão pode ter vindo com a outra barra.
    let plain = |t: &str| t.to_lowercase().replace('/', "\\");
    let line = plain(line);
    line.contains(&plain(mark)).then(|| !line.contains("--type=") && !line.contains("-contentproc"))
}

/// Acompanha o navegador até ele fechar.
async fn run<F: Future<Output = ()> + Send>(
    s: Arc<Session>,
    mut attending: JoinHandle<()>,
    mut child: Child,
    (data, mark): (PathBuf, String),
    exit_tx: watch::Sender<bool>,
    on_exit: impl FnOnce(bool, bool) -> F + Send,
) {
    let mut tick = beat();
    let (mut last_snapshot, mut loaded) = (Instant::now(), false);
    let mut empty_since: Option<Instant> = None;
    let mut had_page = false;
    let mut alive = s.alive.subscribe();
    let mut eco_limit = s.eco_limit.subscribe();
    let mut saving = false;
    loop {
        tokio::select! {
            _ = eco_limit.changed() => {
                let s = s.clone();
                if s.saves_power() != saving {
                    tick.reset_immediately();
                }
                tokio::spawn(async move { s.apply_eco().await });
            }
            _ = alive.changed() => {
                let s = s.clone();
                tokio::spawn(async move { s.settle().await });
            }
            _ = &mut attending => break,
            _ = s.loaded.notified() => loaded = true,
            _ = tokio::time::sleep_until((last_snapshot + COOKIES_REST).into()), if loaded => {}
            _ = tick.tick() => {
                let save = s.saves_power();
                if save || saving {
                    // Repetido porque surgem processos novos e o navegador muda os que vão para a frente.
                    eco::save_power(&s.group.pids(), save);
                    saving = save;
                }
                if s.pages().iter().any(|p| s.is_kept(&p.session_id)) {
                    eco::wake(&s.group.pids());
                }
                let fresh = s.clone();
                tokio::spawn(async move { fresh.refresh_pages().await });
                let pages = s.pages();
                let empty = pages.is_empty();
                let closing = s.tabs.lock().unwrap().closing.as_ref().is_some_and(|(at, _)| at.elapsed() < Duration::from_secs(2));
                if !empty && !closing {
                    s.save_tabs(web_urls(&pages));
                }
                had_page |= !empty;
                if !empty { empty_since = None; }
                else if had_page && empty_since.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(4) {
                    // O usuário fechou a última janela, mas o processo ficou em segundo plano.
                    let _ = s.cdp.send("Browser.close", json!({}), None);
                }
            }
        }
        if copy_is_due(last_snapshot.elapsed(), loaded) {
            (last_snapshot, loaded) = (Instant::now(), false);
            let s = s.clone();
            tokio::spawn(async move { let _ = s.snapshot_cookies().await; });
        }
    }
    // A pasta do perfil só é liberada quando o processo termina de verdade.
    let ended = match tokio::time::timeout(Duration::from_secs(10), child.wait()).await {
        Ok(status) => status.is_ok_and(|s| s.success()),
        Err(_) => {
            let _ = child.kill().await;
            false
        }
    };
    let restarted = finish(s.pid, &s.group, &mark, Duration::from_secs(60)).await;
    // O usuário fechou a janela pelo X: vale o que estava aberto antes de as abas sumirem.
    if s.pages().is_empty() {
        let before = s.tabs.lock().unwrap().closing.take();
        if let Some((_, urls)) = before {
            s.save_tabs(urls);
        }
    }
    // Só ao fechar direito o navegador anota as abas fixadas, com o que a pessoa mudou nelas.
    if ended && read_json(&data.join("Default/Preferences"))["profile"]["exit_type"] == "Normal" {
        let open = Some(s.tabs.lock().unwrap()).filter(|t| t.ready).map(|t| t.saved.clone().unwrap_or_default());
        if let Some(open) = open {
            // As que voltaram sem ficar fixadas ele não anota; das que a pessoa fechou, nada fica.
            let mut pins = Pins::read(&data);
            pins.urls.retain(|u| !s.pinned.load(Ordering::Relaxed) && open.contains(u));
            let _ = pins.write(&data);
        }
    }
    s.pages.lock().unwrap().clear();
    if s.cdp.is_firefox() {
        firefox::tidy();
    }
    // Uma cópia dos cookies ainda sendo gravada cairia numa pasta já apagada ou cifrada.
    *s.last_cookies.lock().await = None;
    on_exit(s.visited.load(Ordering::Relaxed), restarted).await;
    let _ = exit_tx.send(true);
}

/// Acompanha qual aba está em uso, mas só enquanto alguma divide o processo com outra.
async fn watch_use(s: Arc<Session>) {
    let (mut exited, mut order) = (s.exited.clone(), vec![]);
    loop {
        // Fora da frente, ninguém troca de aba com o mouse nem com o teclado.
        let pause = if desk::foreground_pid() == s.pid { 250 } else { 1000 };
        tokio::select! {
            _ = tokio::time::sleep(Duration::from_millis(pause)) => {}
            _ = exited.wait_for(|x| *x) => return,
        }
        if s.zone.is_shared() {
            s.zone.used(s.last_used(&mut order).await.into_iter().map(|p| p.target_id).collect());
        }
    }
}

/// Atende o que o navegador avisa. Fica fora de `run`, que grava em disco e não pode atrasar a identidade de uma aba nova.
async fn attend(s: Arc<Session>, resolved: Arc<Resolved>, mut events: mpsc::UnboundedReceiver<CdpEvent>) {
    while let Some(ev) = events.recv().await {
        handle(&s, &resolved, ev);
    }
}

fn handle(s: &Arc<Session>, resolved: &Arc<Resolved>, ev: CdpEvent) {
    let info = &ev.params["targetInfo"];
    let text = |v: &Value| v.as_str().unwrap_or("").to_string();
    match ev.method.as_str() {
        "Target.attachedToTarget" => {
            let (sid, kind, target) = (text(&ev.params["sessionId"]), text(&info["type"]), text(&info["targetId"]));
            let asked = s.popups_asked.lock().unwrap().remove(&target);
            if let Some(wanted) = asked {
                if wanted {
                    let page = Page { target_id: target, session_id: sid, url: text(&info["url"]), title: String::new(), opener: None, wanted: None, private: false, own_eco: None, eco: 0, resting: false, muted: false };
                    s.popups.lock().unwrap().push(page);
                } else {
                    let _ = s.cdp.send("Target.detachFromTarget", json!({"sessionId": sid}), None);
                }
                return;
            }
            let (s, resolved, born) = (s.clone(), resolved.clone(), Instant::now());
            let (url, title) = (text(&info["url"]), text(&info["title"]));
            let opener = info["openerId"].as_str().map(String::from);
            let parent = ev.session.unwrap_or_default();
            let private = {
                let mut usual = s.context.lock().unwrap();
                info["browserContextId"].as_str().is_some_and(|c| usual.get_or_insert_with(|| c.into()) != c)
            };
            s.attached.lock().unwrap().insert(sid.clone());
            s.zone.arrived(&sid, &parent, info);
            let known = !s.prepared.lock().unwrap().insert(target.clone());
            let fresh = !known || ev.params["waitingForDebugger"] == true;
            tokio::spawn(async move {
                let worker = kind.contains("worker");
                let limit = if worker || matches!(kind.as_str(), "page" | "iframe") { s.eco_at(&parent).0 } else { 0 };
                let begun = s.eco.begin(&s.cdp, &sid, worker, limit);
                let (_, tab) = tokio::join!(resolved.apply(&s.cdp, &sid, &kind, fresh, auto_attach(false)), async { kind == "page" && s.is_tab(&target).await });
                let by_page = opener.is_some();
                {
                    // Fica preso até ela entrar na lista: se fechasse neste instante, não sairia mais.
                    let attached = s.attached.lock().unwrap();
                    match kind.as_str() {
                        _ if !attached.contains(&sid) => return,
                        // Só entra depois de preparada: ninguém navega antes da identidade valer.
                        "page" if tab && !url.starts_with("devtools://") && !url.ends_with(sound::PAGE) => {
                            s.pages.lock().unwrap().push(Page { target_id: target.clone(), session_id: sid.clone(), url, title, opener, wanted: None, private, own_eco: None, eco: 0, resting: false, muted: false });
                        }
                        "iframe" => s.frames.lock().unwrap().push(Frame { id: target.clone(), session: sid.clone(), parent: parent.clone() }),
                        _ if worker => {}
                        _ => return,
                    }
                }
                s.eco.track(&sid, &parent, worker, limit, begun).await;
                // O limite pode ter mudado enquanto a aba era preparada.
                s.apply_eco().await;
                if worker {
                    return;
                }
                if kind == "iframe" {
                    let _ = s.events.send(PageEvent::Frame { session: sid });
                    return;
                }
                *s.opening.lock().unwrap() = None;
                let _ = s.events.send(PageEvent::Created { target, by_page, born });
                s.sound_changed();
                // No Firefox, uma aba descarregada volta com o mesmo código, e ninguém ainda pediu nada a esta.
                s.settled.lock().await.held.retain(|h| *h != sid);
                let _ = s.settle().await;
            });
        }
        "Target.detachedFromTarget" => {
            let sid = text(&ev.params["sessionId"]);
            s.attached.lock().unwrap().remove(&sid);
            s.zone.gone(&sid);
            s.helper_gone(&sid);
            s.frames.lock().unwrap().retain(|f| f.session != sid);
            s.popups.lock().unwrap().retain(|p| p.session_id != sid);
            s.loading.lock().unwrap().retain(|(l, _)| *l != sid);
            {
                let (s, sid) = (s.clone(), sid.clone());
                tokio::spawn(async move { s.eco.spots.lock().await.retain(|x| x.session != sid) });
            }
            let mut pages = s.pages.lock().unwrap();
            if let Some(index) = pages.iter().position(|p| p.session_id == sid) {
                s.tabs.lock().unwrap().closed(&pages);
                let gone = pages.remove(index);
                let _ = s.events.send(PageEvent::Closed { target: gone.target_id, index, by_page: gone.opener.is_some(), left: pages.len() });
            }
        }
        "Target.targetInfoChanged" => s.update_page(info),
        "Page.frameStartedLoading" | "Page.frameStoppedLoading" => {
            let entry = (ev.session.unwrap_or_default(), text(&ev.params["frameId"]));
            let mut loading = s.loading.lock().unwrap();
            loading.retain(|e| *e != entry);
            if ev.method == "Page.frameStartedLoading" {
                loading.push(entry);
            } else if s.pages().iter().any(|p| p.target_id == entry.1) {
                // A página terminou de carregar: o título dela já é o definitivo.
                s.loaded.notify_one();
                if s.cdp.is_firefox() && s.eco.used() {
                    // Um quadro que ainda nascia quando o limite mudou pode ter ficado com o de antes.
                    s.eco.moved(&entry.0);
                    s.eco_limit.send_if_modified(|_| true);
                }
                let s = s.clone();
                tokio::spawn(async move { s.refresh_pages().await });
            }
        }
        "Page.screencastFrame" => {
            let mut photo = s.photo.lock().unwrap();
            if photo.as_ref().is_some_and(|(sid, _)| ev.session.as_ref() == Some(sid)) {
                if let Some((_, tx)) = photo.take() {
                    let _ = tx.send(text(&ev.params["data"]));
                }
            }
        }
        "Page.frameStartedNavigating" if !ev.params["navigationType"].as_str().unwrap_or_default().ends_with("ameDocument") => {
            s.zone.starting(ev.session.as_deref().unwrap_or_default(), &ev.params["frameId"]);
        }
        "Page.frameNavigated" => {
            s.zone.moved(ev.session.as_deref().unwrap_or_default(), &ev.params["frame"]);
            // Os workers de uma página guardada na memória só voltam a ser vistos quando se pede de novo. Numa página que está
            // carregando, pedir de novo faria o navegador largar um quadro que ainda está parado, e ele não carregaria nunca.
            if ev.params["type"] == "BackForwardCacheRestore" && ev.params["frame"]["parentId"].is_null() && s.eco.used() {
                let _ = s.cdp.send("Target.setAutoAttach", auto_attach(false), ev.session.as_deref());
            }
        }
        "Page.windowOpen" => *s.opening.lock().unwrap() = Some(Instant::now()),
        "Page.javascriptDialogOpening" if s.automating.load(Ordering::Relaxed) > 0 => {
            let _ = s.cdp.send("Page.handleJavaScriptDialog", json!({"accept": true}), ev.session.as_deref());
        }
        "Runtime.bindingCalled" => {
            if let Some(session) = ev.session {
                let payload = text(&ev.params["payload"]);
                let _ = match ev.params["name"].as_str() {
                    Some(SYNC_BINDING) => s.events.send(PageEvent::Input { session, payload }),
                    Some(RECORD_BINDING) => s.events.send(PageEvent::Record { session, payload }),
                    _ => return,
                };
            }
        }
        _ => {}
    }
}

fn auto_attach(browser: bool) -> Value {
    let kinds: &[&str] = if browser {
        &["page", "service_worker", "shared_worker"]
    } else {
        &["iframe", "worker", "shared_worker", "service_worker"]
    };
    json!({
        "autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true,
        "filter": kinds.iter().map(|k| json!({"type": k})).collect::<Vec<_>>(),
    })
}

/// O Edge entra sozinho na conta do Windows num perfil novo e traz senhas, favoritos, histórico e
/// extensões dela. Desligar a sincronização é a segunda barreira, caso o Edge volte a entrar na conta.
/// Ele também importa por conta própria o histórico do Internet Explorer.
const EDGE_ISOLATION: [&str; 2] = ["--allow-browser-signin=false", "--disable-sync"];
const EDGE_FEATURES: &str =
    "msImplicitSignin,msAllowMSAPrtSSOForNonMSAProfile,msAutoToggleMSAPrtSSOForNonMSAProfile,msAutoToggleAADPrtSSOForNonAADProfile,msEdgeOnRampImport";

/// O Chrome baixa uns 40 MB de modelos de sugestão em cada perfil novo, e com proxy pago isso sai caro.
const CHROME_FEATURES: &str = "OptimizationGuideModelDownloading,OptimizationHintsFetching,OptimizationTargetPrediction,OptimizationHints";

/// A transmissão para TVs e Chromecast: com ela, o navegador procura esses aparelhos na rede da casa, por fora do proxy.
const CASTING: &str = "MediaRouter";

/// Quem procura os nomes é o proxy. A parte de chamadas não passa por ele: por ela, um site faria o navegador procurar um nome
/// no DNS deste computador. Sem achar nada sozinho, ele entrega o nome ao proxy. O DNS seguro não serve: ela não o respeita.
const NO_LOOKUPS: &str = "--host-resolver-rules=MAP * ^NOTFOUND,EXCLUDE localhost,EXCLUDE *.localhost,EXCLUDE 127.0.0.1,EXCLUDE ::1,EXCLUDE [::1]";

/// Opções que o app controla. Mudá-las quebraria o isolamento, a saída pelo proxy ou o controle da janela.
const RESERVED_ARGS: [&str; 25] = [
    "--user-data-dir", "--profile-directory", "--remote-", "--proxy-", "--no-proxy-server", "--load-extension", "--disable-extensions-except",
    "--host-resolver-rules", "--host-rules", "--enable-automation", "--headless", "--allow-browser-signin", "--enable-sync", "--window-name",
    "--webrtc-ip-handling-policy", "--force-webrtc-ip-handling-policy",
    // O navegador iria ao site ao nascer, antes de a identidade valer.
    "--app",
    // Do Firefox.
    "--profile", "--no-remote", "--new-instance", "--marionette", "--migration", "--safe-mode", "--createprofile", "--setdefaultbrowser",
];

pub fn check_args(args: &[String]) -> Result<()> {
    for a in args {
        ensure!(a.starts_with("--") && a.len() > 2, "a opção de abertura precisa começar com --: {a}");
        // O navegador não distingue maiúsculas no nome da opção.
        let low = a.to_lowercase();
        let ours = RESERVED_ARGS.iter().any(|r| low.starts_with(r)) || low == "--p" || (low.starts_with("--enable-features") && EDGE_FEATURES.split(',').any(|f| low.contains(&f.to_lowercase())))
            || (low.starts_with("--enable-blink-features") && low.contains("automationcontrolled"));
        ensure!(!ours, "esta opção é controlada pelo app: {a}");
    }
    Ok(())
}

/// O navegador só considera a última de cada uma destas opções, em maiúsculas ou não: a da pessoa não pode anular a nossa.
fn join_features(args: &mut Vec<String>) {
    for flag in ["--disable-features", "--disable-blink-features"] {
        let (ours, rest): (Vec<_>, Vec<_>) = args.drain(..).partition(|a| a.split('=').next().is_some_and(|name| name.eq_ignore_ascii_case(flag)));
        *args = rest;
        let all: Vec<&str> = ours.iter().filter_map(|a| a.split_once('=')).map(|(_, v)| v).filter(|v| !v.is_empty()).collect();
        if !all.is_empty() {
            args.push(format!("{flag}={}", all.join(",")));
        }
    }
}

/// Como o navegador se apresenta aos sites quando tem janela: só o primeiro número da versão é o de verdade.
/// A versão do Chromium de cada programa que tem numeração própria, pelo caminho e pela versão dele.
static CHROMIUMS: Mutex<BTreeMap<(String, String), String>> = Mutex::new(BTreeMap::new());

/// Os programas que não aceitam extensões pelo controle, para as próximas aberturas já as levarem na partida.
static ONLY_BY_FLAG: Mutex<BTreeSet<(String, String)>> = Mutex::new(BTreeSet::new());

fn known_chromium(program: &(String, String)) -> Option<String> {
    CHROMIUMS.lock().unwrap().get(program).cloned()
}

/// Sem janela, dá ao navegador o nome com que ele se apresenta quando tem uma. `own` é a versão do programa.
fn present(r: &mut Resolved, engine: EngineKind, version: &str, own: &str) {
    r.user_agent = usual_agent(engine, version);
    let major = |v: &str| v.split('.').next().unwrap_or_default().to_string();
    r.brand = match engine {
        EngineKind::Brave => Some("Brave"),
        // O Chromium puro não diz que é o Chrome. Um que tem numeração própria é outro navegador.
        EngineKind::Chromium if major(version) == major(own) => Some("Chromium"),
        _ => None,
    };
}

fn usual_agent(engine: EngineKind, version: &str) -> Option<String> {
    let major = version.split('.').next().filter(|m| !m.is_empty() && m.chars().all(|c| c.is_ascii_digit()))?;
    let edge = if engine == EngineKind::Edge { format!(" Edg/{major}.0.0.0") } else { String::new() };
    Some(format!("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{major}.0.0.0 Safari/537.36{edge}"))
}

/// Quase tudo o que o Brave baixa sozinho são as listas do bloqueador dele, mas a de certificados revogados vem junto:
/// por isso a opção começa desligada. Sem proxy, o download não custa nada.
fn saves_proxy(p: &Profile, engine: EngineKind, s: &Settings) -> bool {
    s.brave_saves_proxy && engine == EngineKind::Brave && p.proxy_id.is_some()
}

/// Se alguma das extensões do perfil leva a navegação deste Chromium por outro caminho. O motor leve não carrega nenhuma.
fn has_vpn(on: &[Extension]) -> bool {
    on.iter().any(|e| e.controls_proxy && !e.firefox_only)
}

fn is_private(args: &[String]) -> bool {
    args.iter().any(|a| ["--incognito", "--inprivate", "--guest", "--tor"].iter().any(|o| a.to_lowercase().starts_with(o)))
}

fn arguments(p: &Profile, engine: EngineKind, r: &Resolved, data: &Path, port: u16, proxy_port: Option<u16>, bounds: Option<Rect>) -> Vec<String> {
    let mut a = vec![
        format!("--user-data-dir={}", data.display()),
        format!("--remote-debugging-port={port}"),
        "--no-first-run".into(),
        "--no-default-browser-check".into(),
        "--hide-crash-restore-bubble".into(),
        // Deixa de fora as extensões que outros programas registram no Windows para todo navegador.
        "--disable-default-apps".into(),
        // Uma janela atrás de outra continua ativa, para a automação e o sincronizador.
        "--disable-backgrounding-occluded-windows".into(),
        // Sem isto ele descarta os cliques e as teclas que chegam antes de a página aparecer na tela.
        "--allow-pre-commit-input".into(),
        format!("--window-name={}", p.name.replace('"', "'")),
    ];
    if p.keep_alive {
        // Vale desde o primeiro instante; ligado depois, quem cuida é `eco::wake`.
        a.push("--disable-renderer-backgrounding".into());
    }
    if engine != EngineKind::Light {
        a.push(format!("--disable-features={CASTING}"));
    }
    if engine == EngineKind::Edge {
        a.extend(EDGE_ISOLATION.map(String::from));
        a.push(format!("--disable-features={EDGE_FEATURES}"));
    }
    if matches!(engine, EngineKind::Chrome | EngineKind::Chromium) {
        a.push(format!("--disable-features={CHROME_FEATURES}"));
    }
    if engine == EngineKind::Light {
        // Sem isto ele diz a todo site que é automatizado. Os outros motores já não dizem.
        a.push("--disable-blink-features=AutomationControlled".into());
        a.extend(p.block_images.then(|| "--blink-settings=imagesEnabled=false".into()));
    }
    if let Some(port) = proxy_port {
        a.push(format!("--proxy-server=http://127.0.0.1:{port}"));
        if p.proxy_id.is_some() && p.fingerprint.webrtc != WebRtc::Real {
            // O motor leve não lê as preferências do perfil e só entende a opção com o outro nome.
            let name = if engine == EngineKind::Light { "force-webrtc" } else { "webrtc" };
            a.push(format!("--{name}-ip-handling-policy=disable_non_proxied_udp"));
            a.push(NO_LOOKUPS.into());
        }
    }
    if let Some(first) = r.languages.first() {
        a.push(format!("--lang={first}"));
        a.push(format!("--accept-lang={}", r.languages.join(",")));
    }
    if let Some(b) = bounds {
        a.push(format!("--window-position={},{}", b.x, b.y));
        a.push(format!("--window-size={},{}", b.w, b.h));
    }
    a.extend(p.launch_args.iter().cloned());
    join_features(&mut a);
    a
}

pub fn download_dir(store: &Store, p: &Profile) -> PathBuf {
    match p.download_dir.as_deref().map(str::trim).filter(|d| !d.is_empty()) {
        Some(d) => d.into(),
        None => store.profile_dir(&p.id).join("downloads"),
    }
}

/// A pasta de downloads que dá para usar agora, já criada, e o que dizer se não é a escolhida: ela pode ser de um disco desligado, ou de
/// outro computador, e a escolha fica para quando ela voltar. `base` é a pasta do perfil.
fn reachable(chosen: PathBuf, base: &Path) -> Result<(PathBuf, Option<String>)> {
    let (downloads, elsewhere) = match fs::create_dir_all(&chosen) {
        Ok(()) => (chosen, None),
        Err(_) => (base.join("downloads"), Some(t!("a pasta de downloads escolhida não está acessível ({}); por enquanto, os arquivos vão para a pasta do perfil", chosen.display()))),
    };
    fs::create_dir_all(&downloads).with_context(|| t!("a pasta de downloads não está acessível: {}", downloads.display()))?;
    Ok((downloads, elsewhere))
}

fn prepare_data_dir(data: &Path, engine: EngineKind, p: &Profile, r: &Resolved, downloads: &Path) -> Result<()> {
    fs::create_dir_all(data.join("Default"))?;
    // Quem reabre as abas é este app. O Brave reabre a última sessão por conta própria e ignora a
    // preferência que desligaria isso; sem descartar o registro dele, as abas dobrariam.
    let sessions = data.join("Default").join("Sessions");
    if sessions.exists() {
        fs::remove_dir_all(&sessions).context(t!("limpar a sessão anterior do navegador"))?;
    }
    let only_proxied = r.webrtc != WebRtc::Real && p.proxy_id.is_some();
    let policy = if only_proxied { "disable_non_proxied_udp" } else { "default" };
    let prefs = data.join("Default").join("Preferences");
    if !prefs.exists() {
        // O Brave pergunta onde salvar cada arquivo; a pessoa ainda pode ligar isso nas opções dele.
        merge_json(&prefs, json!({"download": {"prompt_for_download": false}}))?;
    }
    if engine == EngineKind::Brave {
        // Par de `CASTING`: sem isto, as opções do Brave diriam que a transmissão está ligada e pediriam para reiniciá-lo.
        merge_json(&prefs, json!({"media_router": {"enable_media_router": false}, "brave": {"enable_media_router_on_restart": false}}))?;
    }
    if engine == EngineKind::Edge {
        // Par de `EDGE_ISOLATION`: sem os dois, o Edge entrega a conta do Windows aos sites da Microsoft.
        merge_json(&prefs, json!({
            "signin": {"allowed": false, "allowed_on_next_startup": false},
            "edge": {
                "msa_sso_info": {"allow_for_non_msa_profile": false, "set_by_user": true},
                "profile_sso_info": {"allow_msa_sso_login_hint": false, "allow_sso_login_hint": false, "set_by_user": true},
                "profile_sso_option": 0,
            },
        }))?;
    }
    merge_json(&prefs, json!({
        "webrtc": {
            "ip_handling_policy": policy,
            "multiple_routes_enabled": !only_proxied,
            "nonproxied_udp_enabled": !only_proxied,
        },
        "profile": {
            "name": p.name, "exit_type": "Normal", "exited_cleanly": true,
            // 1 carrega as imagens, 2 bloqueia.
            "default_content_setting_values": {"images": if p.block_images { 2 } else { 1 }},
        },
        "download": {"default_directory": downloads, "directory_upgrade": true},
        "savefile": {"default_directory": downloads},
    }))?;
    if p.proxy_id.is_some() {
        // Quem procura os nomes é o proxy. O DNS seguro não seria usado, mas o navegador o testa ao abrir, por fora do proxy.
        merge_json(&data.join("Local State"), json!({"dns_over_https": {"mode": "off"}}))?;
        // Num endereço que não abre, a página de erro testaria o DNS deste computador e o do Google.
        merge_json(&prefs, json!({"alternate_error_pages": {"enabled": false}}))?;
    }
    merge_json(&data.join("Local State"), json!({"background_mode": {"enabled": false}}))
}

/// As abas fixadas que o app tirou das preferências. Se o navegador cair, ele não as anota de volta, e esta é a única lista delas.
#[derive(Default, serde::Serialize, serde::Deserialize)]
struct Pins {
    /// Já voltaram a ficar fixadas: o que o navegador anotar daí em diante é mais novo.
    back: bool,
    urls: Vec<String>,
}

impl Pins {
    fn read(data: &Path) -> Self {
        fs::read(data.join(PINNED)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    fn write(&self, data: &Path) -> Result<()> {
        let file = data.join(PINNED);
        if !self.urls.is_empty() {
            secret::replace(&file, &serde_json::to_vec(self)?)
        } else if file.exists() {
            Ok(fs::remove_file(&file)?)
        } else {
            Ok(())
        }
    }
}

/// Tira as abas fixadas das preferências e as devolve. O Chrome as abriria sozinho antes de a identidade valer.
fn take_pinned(data: &Path) -> Result<Vec<String>> {
    let kept = Pins::read(data);
    let (mut noted, mut without) = (vec![], vec![]);
    for name in ["Secure Preferences", "Preferences"] {
        let path = data.join("Default").join(name);
        let mut all = read_json(&path);
        let Some(list) = all.as_object_mut().and_then(|o| o.remove("pinned_tabs")) else { continue };
        noted.push(list.as_array().into_iter().flatten().filter_map(|t| t["url"].as_str()).filter(|u| u.contains("://")).map(String::from).collect::<Vec<_>>());
        without.push((path, all));
    }
    let mut found = if kept.back && !noted.is_empty() { vec![] } else { kept.urls };
    for list in noted {
        // A mesma aba pode estar nas duas listas, e duas abas fixadas podem ter o mesmo endereço.
        let mut had = found.clone();
        for url in list {
            match had.iter().position(|h| *h == url) {
                Some(i) => drop(had.remove(i)),
                None => found.push(url),
            }
        }
    }
    let pins = Pins { back: false, urls: found };
    pins.write(data)?;
    for (path, all) in without {
        secret::replace(&path, &serde_json::to_vec(&all)?)?;
    }
    Ok(pins.urls)
}

/// O que houver de JSON no arquivo, ou nulo.
fn read_json(path: &Path) -> Value {
    fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Mescla valores num JSON do navegador preservando o resto. Arquivo ilegível fica como está.
fn merge_json(path: &Path, patch: Value) -> Result<()> {
    fn merge(into: &mut Value, from: Value) {
        match (into, from) {
            (Value::Object(a), Value::Object(b)) => {
                for (k, v) in b {
                    merge(a.entry(k).or_insert(Value::Null), v);
                }
            }
            (a, b) => *a = b,
        }
    }
    // Só um arquivo que não existe vale como vazio: gravar por cima de um que não deu para ler apagaria a chave dos logins.
    let read = place::retry(|| match fs::read(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        r => r.map(Some),
    });
    let mut current = match read.context(t!("não foi possível ler os dados do perfil; tente de novo"))? {
        Some(bytes) => match serde_json::from_slice(&bytes) {
            Ok(v) => v,
            Err(_) => return Ok(()),
        },
        None => json!({}),
    };
    let before = current.clone();
    merge(&mut current, patch);
    if current == before && path.exists() {
        return Ok(());
    }
    // É aqui que o navegador guarda a chave dos logins: um arquivo pela metade os perderia.
    crate::secret::replace(path, &serde_json::to_vec(&current)?).context(t!("preparar o perfil do navegador"))
}

/// Devolve o endereço de controle e o nome com que o navegador se apresenta aos sites.
async fn wait_for_port(port: u16, child: &mut Child) -> Result<(String, String, String)> {
    let http = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(2)).build()?;
    let ask = || async {
        let v = http.get(format!("http://127.0.0.1:{port}/json/version")).send().await.ok()?.json::<Value>().await.ok()?;
        Some((v["webSocketDebuggerUrl"].as_str()?.into(), v["User-Agent"].as_str()?.into(), v["Browser"].as_str()?.into()))
    };
    until_ready(child, ask).await
}

/// `product` é como `Chrome/159.0.8154.60`. O do Edge só traz a versão dele; a do Chromium está na página que mostra as duas.
async fn full_versions(engine: EngineKind, ws_url: &str, product: &str) -> Versions {
    let own = product.rsplit('/').next().unwrap_or_default().to_string();
    if engine != EngineKind::Edge {
        return Versions { edge: None, chromium: own };
    }
    let ask = async {
        // Por outra conexão, para esta página não entrar na lista de abas.
        let (cdp, _events) = Cdp::connect(ws_url).await?;
        let page = cdp.call("Target.createTarget", json!({"url": "chrome://version", "hidden": true}), None).await?["targetId"].take();
        let sid = cdp.call("Target.attachToTarget", json!({"targetId": page, "flatten": true}), None).await?["sessionId"].as_str().context(t!("versão"))?.to_string();
        let look = format!("(document.body?.innerText.match(/\\b\\d+\\.0\\.[1-9]\\d*\\.\\d+\\b/g) ?? []).find(v => v !== '{own}') ?? ''");
        let mut found = String::new();
        for _ in 0..60 {
            found = cdp.eval(&sid, &look).await.ok().and_then(|v| v.as_str().map(String::from)).unwrap_or_default();
            if !found.is_empty() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        cdp.call("Target.closeTarget", json!({"targetId": page}), None).await?;
        ensure!(!found.is_empty(), "o Edge não mostrou a versão do Chromium");
        anyhow::Ok(found)
    };
    let chromium = match tokio::time::timeout(Duration::from_secs(5), ask).await {
        Ok(Ok(v)) => v,
        _ => own.clone(),
    };
    Versions { edge: Some(own), chromium }
}

/// Tenta até o navegador recém-aberto atender.
async fn until_ready<T, F: Future<Output = Option<T>>>(child: &mut Child, attempt: impl Fn() -> F) -> Result<T> {
    let deadline = Instant::now() + Duration::from_secs(40);
    let mut exited = None;
    while Instant::now() < deadline {
        if let Some(found) = attempt().await {
            return Ok(found);
        }
        // O Edge pode encerrar este processo e continuar em outro; só desiste se ninguém atender.
        if child.try_wait()?.is_some() && exited.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(6) {
            bail!("o navegador fechou logo ao abrir; o perfil pode estar aberto em outra janela");
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    bail!("o navegador demorou demais para abrir")
}

/// Porta fixa e diferente de zero: com `=0` o Chromium se declara automatizado para os sites.
fn free_port() -> Result<u16> {
    // As últimas escolhidas podem ainda não estar em uso: o navegador demora a abrir a dele.
    static GIVEN: Mutex<VecDeque<u16>> = Mutex::new(VecDeque::new());
    let mut given = GIVEN.lock().unwrap();
    // Fora da faixa que o Windows entrega às conexões comuns: dela, outro programa poderia pegar a porta antes do navegador.
    for _ in 0..1000 {
        let mut b = [0u8; 2];
        getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!(t!("sortear a porta: {e}")))?;
        let port = 20_000 + u16::from_le_bytes(b) % 15_000;
        if !given.contains(&port) && std::net::TcpListener::bind(("127.0.0.1", port)).is_ok() {
            given.push_back(port);
            if given.len() > 100 {
                given.pop_front();
            }
            return Ok(port);
        }
    }
    bail!("nenhuma porta livre para controlar o navegador")
}

/// A linha de comando de um processo vivo.
fn command_line(pid: u32) -> Option<String> {
    // O maior texto que cabe num `UNICODE_STRING`, depois dele. Em `u64`, por causa do alinhamento.
    let mut buf = vec![0u64; 0x2010];
    // SAFETY: `buf` tem o tamanho informado, e o texto que o Windows devolve fica dentro dele; o handle é nosso e fechado uma única vez.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let read = NtQueryInformationProcess(h, ProcessCommandLineInformation, buf.as_mut_ptr().cast(), size_of_val(&buf[..]) as u32, &mut 0);
        let _ = CloseHandle(h);
        read.ok().ok()?;
        let text = buf.as_ptr().cast::<UNICODE_STRING>().read();
        (!text.Buffer.is_null()).then(|| String::from_utf16_lossy(std::slice::from_raw_parts(text.Buffer.0, text.Length as usize / 2)))
    }
}

fn kill(pid: u32) {
    // SAFETY: o handle é nosso e fechado uma única vez.
    unsafe {
        if let Ok(process) = OpenProcess(PROCESS_TERMINATE, false, pid) {
            let _ = TerminateProcess(process, 1);
            let _ = CloseHandle(process);
        }
    }
}

pub fn normalize_url(url: &str) -> String {
    let url = url.trim();
    if url.is_empty() || url.contains("://") || url.starts_with("about:") || url.starts_with("data:") {
        url.to_string()
    } else {
        format!("https://{url}")
    }
}

/// O que não é endereço abriria uma página de erro, todas as vezes.
pub fn check_url(text: &str) -> Result<()> {
    let is_script = text.trim().to_lowercase().starts_with("javascript:");
    ensure!(!is_script && url::Url::parse(&normalize_url(text)).is_ok(), "“{}” não é um endereço de site", text.trim());
    Ok(())
}

// Abas -----------------------------------------------------------------------

fn read_tabs(path: &Path) -> Vec<String> {
    secret::read_file(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Páginas internas e de extensões ficam de fora: abri-las de novo não faria sentido.
fn web_urls(pages: &[Page]) -> Vec<String> {
    let web = |u: &&String| u.starts_with("http://") || u.starts_with("https://");
    pages.iter().filter(|p| !p.private).filter_map(|p| Some(&p.url).filter(web).or(p.wanted.as_ref().filter(web))).cloned().collect()
}

/// Na pasta de dados do navegador: as abas fixadas que o app tirou dele e ainda não foram anotadas de volta.
const PINNED: &str = "abas-fixadas.json";
/// Como o navegador marca uma aba que já nasce num endereço. Sem isto valeria como digitado pela pessoa, e o sincronizador o
/// levaria às outras janelas, com o código de acesso que houver nele.
const OPENED: &str = "auto_toplevel";

/// Lembra as abas que estavam abertas logo antes de a janela começar a fechar.
#[derive(Default)]
struct Tabs {
    /// As abas de antes já foram todas abertas. Até lá, a lista no disco é a que vale.
    ready: bool,
    saved: Option<Vec<String>>,
    /// Quando a última aba fechou e o que estava aberto antes dela. Fechar a janela derruba todas
    /// as abas em poucos milissegundos; fechar uma a uma, não.
    closing: Option<(Instant, Vec<String>)>,
}

impl Tabs {
    fn closed(&mut self, before: &[Page]) {
        let burst = self.closing.take().filter(|(at, _)| at.elapsed() < Duration::from_millis(500));
        self.closing = Some((Instant::now(), burst.map_or_else(|| web_urls(before), |(_, urls)| urls)));
    }
}

// Processo -------------------------------------------------------------------

/// Se o app cair, o Windows fecha os navegadores: sem ele, fuso e idioma voltariam aos reais.
pub struct Job(HANDLE);
// SAFETY: um HANDLE de job pode ser usado de qualquer thread.
unsafe impl Send for Job {}
unsafe impl Sync for Job {}

impl Job {
    /// Com `kill`, fechar o job encerra os processos dele.
    pub fn new(kill: bool) -> Result<Self> {
        // SAFETY: `info` tem o tamanho informado e vive durante a chamada.
        unsafe {
            let job = Self(CreateJobObjectW(None, None)?);
            if !kill {
                return Ok(job);
            }
            let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, &info as *const _ as _, size_of_val(&info) as u32)?;
            Ok(job)
        }
    }

    /// Os processos vivos do job.
    pub(crate) fn pids(&self) -> Vec<u32> {
        // Dois contadores de 32 bits, que cabem no primeiro item, e depois a lista.
        let mut list = vec![0usize; 1 + 2048];
        // SAFETY: o tamanho informado é o do vetor, alinhado como a estrutura pede.
        let ok = unsafe { QueryInformationJobObject(Some(self.0), JobObjectBasicProcessIdList, list.as_mut_ptr() as _, size_of_val(&list[..]) as u32, None) };
        let count = if ok.is_ok() { list[0] >> 32 } else { 0 };
        list[1..].iter().take(count).map(|p| *p as u32).collect()
    }

    /// Encerra todos e espera eles soltarem a porta e os arquivos: quem sai da lista do job ainda pode estar terminando.
    pub(crate) async fn end(&self) {
        let all = self.pids();
        // SAFETY: o handle é nosso e está aberto.
        let _ = unsafe { TerminateJobObject(self.0, 1) };
        let _ = tokio::task::spawn_blocking(move || all.into_iter().for_each(|pid| { wait_exit(pid, Duration::from_secs(10)); })).await;
    }

    pub(crate) fn add(&self, child: &Child) {
        if let Some(h) = child.raw_handle() {
            // SAFETY: `child` está vivo, então o handle é válido.
            if let Err(e) = unsafe { AssignProcessToJobObject(self.0, HANDLE(h as _)) } {
                tracing::warn!("job: {e}");
            }
        }
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        // SAFETY: o handle é nosso e fechado uma única vez.
        unsafe { let _ = CloseHandle(self.0); }
    }
}

/// O Edge às vezes troca de processo ao abrir: o que iniciamos termina logo, e o verdadeiro ainda
/// segura a pasta do perfil por um instante depois de fechar. Devolve se ele terminou, ou se já não existia.
fn wait_exit(pid: u32, limit: Duration) -> bool {
    // SAFETY: o handle é nosso, usado só aqui e fechado uma única vez.
    unsafe {
        let Ok(h) = OpenProcess(PROCESS_SYNCHRONIZE, false, pid) else { return true };
        let ended = WaitForSingleObject(h, limit.as_millis() as u32) == WAIT_OBJECT_0;
        let _ = CloseHandle(h);
        ended
    }
}

/// Uma sessão sem navegador, para os testes: quem atende é o de `cdp::fake`.
#[cfg(test)]
pub(crate) mod fake {
    use super::*;

    pub fn page(id: &str, url: &str, opener: Option<&str>) -> Page {
        Page { target_id: id.into(), session_id: id.into(), url: url.into(), title: String::new(), opener: opener.map(String::from), wanted: None, private: false, own_eco: None, eco: 0, resting: false, muted: false }
    }

    pub fn close(s: &Session, target: &str) {
        s.pages.lock().unwrap().retain(|p| p.target_id != target);
    }

    /// Em `dir` ficam a pasta do app, `app`, e a do navegador, `data`. O segundo retorno diz que ele fechou.
    pub fn session(cdp: Arc<Cdp>, dir: &Path, pages: Vec<Page>) -> (Arc<Session>, watch::Sender<bool>) {
        let (exit, exited) = watch::channel(false);
        let session = Session {
            profile_id: new_id(),
            pid: 0,
            port: 0,
            ws_url: None,
            zone: Zone::new(cdp.clone(), None),
            cdp,
            started_at: now(),
            headless: true,
            timezone: None,
            problems: Default::default(),
            events: broadcast::channel(64).0,
            pages: Mutex::new(pages),
            frames: Default::default(),
            popups: Default::default(),
            popups_asked: Default::default(),
            finding_popups: Default::default(),
            attached: Default::default(),
            prepared: Default::default(),
            context: Default::default(),
            loading: Default::default(),
            opening: Default::default(),
            focused: Default::default(),
            alive: watch::channel(Alive::default()).0,
            eco_limit: watch::channel(0).0,
            resting: Default::default(),
            hidden: Default::default(),
            left: Default::default(),
            eco: Eco::default(),
            group: Arc::new(Job::new(false).unwrap()),
            settled: Default::default(),
            shooting: Default::default(),
            photo: Default::default(),
            http: reqwest::Client::builder().no_proxy().build().unwrap(),
            cookies_file: dir.join("cookies.bin"),
            last_cookies: Default::default(),
            loaded: Default::default(),
            visited: Default::default(),
            tabs_file: dir.join("tabs.bin"),
            tabs: Default::default(),
            saving_tabs: Default::default(),
            pinned: Default::default(),
            automating: Default::default(),
            opened: Instant::now(),
            exited,
            _forwarder: None,
            sound: Sound::new(Default::default(), false, false),
            data_dir: dir.join("app"),
            browser_dir: dir.join("data"),
        };
        (Arc::new(session), exit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::Temp;

    #[test]
    fn nenhum_motor_se_declara_automatizado() {
        let args = |engine, extra: &[&str]| {
            let p = Profile { launch_args: extra.iter().map(|a| a.to_string()).collect(), ..Default::default() };
            arguments(&p, engine, &Resolved::default(), Path::new("d"), 20_001, None, None)
        };
        // Só a última vale: a opção da pessoa se junta à nossa.
        assert!(args(EngineKind::Light, &["--disable-blink-features=Outra"]).contains(&"--disable-blink-features=AutomationControlled,Outra".to_string()));
        // Nos outros seria preciso para nada, e o navegador mostraria um aviso.
        assert!(!args(EngineKind::Chrome, &[]).iter().any(|a| a.contains("Automation")));
        assert!(check_args(&["--enable-blink-features=AutomationControlled".into()]).is_err());
        assert_eq!(usual_agent(EngineKind::Edge, "159.0.1.2").unwrap(), "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/159.0.0.0 Safari/537.36 Edg/159.0.0.0");
        assert!(usual_agent(EngineKind::Chrome, "").is_none());
    }

    #[test]
    fn fixadas_valem_pela_lista_mais_nova() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        fs::create_dir_all(dir.join("Default")).unwrap();
        let noted = |urls: &[&str]| fs::write(dir.join("Default/Secure Preferences"), json!({"pinned_tabs": urls.iter().map(|u| json!({"url": u})).collect::<Vec<_>>(), "outra": 1}).to_string()).unwrap();
        let (a, a1, b) = ("https://a.com/", "https://a.com/1", "https://b.com/");
        // Duas abas fixadas no mesmo endereço continuam duas.
        noted(&[a, a, b]);
        assert_eq!(take_pinned(&dir).unwrap(), [a, a, b]);
        assert!(read_json(&dir.join("Default/Secure Preferences")).get("pinned_tabs").is_none() && read_json(&dir.join("Default/Secure Preferences"))["outra"] == 1);
        // A abertura falhou antes de elas voltarem: a lista guardada vale, e o que foi anotado se junta a ela sem repetir.
        noted(&[a, b, a1]);
        assert_eq!(take_pinned(&dir).unwrap(), [a, a, b, a1]);
        // Voltaram, e o navegador anotou outra coisa depois: só esta vale.
        Pins { back: true, urls: vec![a.into(), b.into()] }.write(&dir).unwrap();
        noted(&[a1]);
        assert_eq!(take_pinned(&dir).unwrap(), [a1]);
        // Voltaram e o navegador caiu sem anotar.
        Pins { back: true, urls: vec![a1.into()] }.write(&dir).unwrap();
        assert_eq!(take_pinned(&dir).unwrap(), [a1]);
        // A pessoa desafixou todas.
        Pins { back: true, urls: vec![a1.into()] }.write(&dir).unwrap();
        noted(&[]);
        assert!(take_pinned(&dir).unwrap().is_empty() && !dir.join(PINNED).exists());
    }

    #[test]
    fn fechar_a_janela_guarda_todas_as_abas() {
        let page = |url: &str| Page { target_id: url.into(), session_id: url.into(), url: url.into(), title: String::new(), opener: None, wanted: None, private: false, own_eco: None, eco: 0, resting: false, muted: false };
        let mut open = vec![page("https://a.com/"), page("chrome://newtab/"), page("https://b.com/x")];
        let mut tabs = Tabs::default();
        while !open.is_empty() {
            tabs.closed(&open);
            open.remove(0);
        }
        assert_eq!(tabs.closing.take().unwrap().1, ["https://a.com/", "https://b.com/x"]);
        // Fechar uma aba e só depois a janela: a primeira não volta.
        tabs.closing = Some((Instant::now() - Duration::from_secs(1), vec!["https://a.com/".into()]));
        tabs.closed(&[page("https://b.com/x")]);
        assert_eq!(tabs.closing.unwrap().1, ["https://b.com/x"]);
    }

    #[test]
    fn opcoes_da_pessoa_nao_quebram_o_isolamento() {
        let p = Profile { launch_args: vec!["--force-dark-mode".into(), "--disable-features=X".into()], mute: true, ..Default::default() };
        assert!(check_args(&p.launch_args).is_ok());
        for bad in ["--user-data-dir=C:\\x", "--proxy-server=a", "--Remote-debugging-port=1", "--enable-features=msImplicitSignin", "--Enable-Features=msImplicitSignin", "--Enable-Blink-Features=AutomationControlled", "site.com", "--"] {
            assert!(check_args(&[bad.to_string()]).is_err(), "{bad}");
        }
        // Um site aberto antes de a identidade valer, e o IP real pelo WebRTC.
        for bad in ["--app=https://x.com", "--App=https://x.com", "--webrtc-ip-handling-policy=default", "--force-webrtc-ip-handling-policy=default"] {
            assert!(check_args(&[bad.to_string()]).is_err(), "{bad}");
        }
        let a = arguments(&p, EngineKind::Edge, &Resolved::default(), Path::new("x"), 1, None, None);
        let features: Vec<_> = a.iter().filter(|a| a.starts_with("--disable-features")).collect();
        assert!(features.len() == 1 && features[0].contains("msImplicitSignin") && features[0].ends_with(",X"), "{features:?}");
        let chrome = arguments(&p, EngineKind::Chrome, &Resolved::default(), Path::new("x"), 1, None, None);
        assert!(chrome.contains(&format!("--disable-features={CASTING},{CHROME_FEATURES},X")), "{chrome:?}");
        // Escrita de outro jeito, a da pessoa anularia a nossa sem aviso.
        for (typed, joined) in [("", ""), ("--disable-features=X", ",X"), ("--Disable-Features=X", ",X"), ("--disable-features", ""), ("--DISABLE-FEATURES=", "")] {
            let p = Profile { launch_args: vec![typed.into()], ..Default::default() };
            let brave = arguments(&p, EngineKind::Brave, &Resolved::default(), Path::new("x"), 1, None, None);
            let features: Vec<_> = brave.iter().filter(|a| a.to_lowercase().starts_with("--disable-features")).collect();
            assert_eq!(features, [&format!("--disable-features={CASTING}{joined}")], "{typed}");
        }
        assert!(a.contains(&"--force-dark-mode".to_string()));
    }

    #[test]
    fn poupa_o_proxy_so_no_brave_com_proxy() {
        let (direct, proxied) = (Profile::default(), Profile { proxy_id: Some("px".into()), ..Default::default() });
        let (off, on) = (Settings::default(), Settings { brave_saves_proxy: true, ..Default::default() });
        assert!(saves_proxy(&proxied, EngineKind::Brave, &on));
        assert!(!saves_proxy(&proxied, EngineKind::Brave, &off), "começa desligado");
        assert!(!saves_proxy(&direct, EngineKind::Brave, &on) && !saves_proxy(&proxied, EngineKind::Chrome, &on));
    }

    #[test]
    fn modo_ativo_por_site() {
        let all = Alive { on: true, sites: vec![] };
        let some = Alive { on: true, sites: vec!["jogo.com".into()] };
        assert!(all.covers("about:blank") && some.covers("https://www.jogo.com/sala") && !some.covers("https://loja.com/"));
        assert!(!Alive { on: false, ..some }.covers("https://jogo.com/"));
    }

    #[test]
    fn urls() {
        assert_eq!(normalize_url(" site.com/a "), "https://site.com/a");
        assert_eq!(normalize_url("http://x"), "http://x");
        assert_eq!(normalize_url("about:blank"), "about:blank");
    }

    #[test]
    fn preferencias_preservam_o_resto() {
        let f = std::env::temp_dir().join(format!("colmeia-{}.json", new_id()));
        fs::write(&f, r#"{"a":{"b":1},"c":2}"#).unwrap();
        merge_json(&f, json!({"a":{"d":3}})).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&fs::read(&f).unwrap()).unwrap(), json!({"a":{"b":1,"d":3},"c":2}));
        fs::remove_file(f).unwrap();
    }

    /// Um arquivo preso não dá para ler, mas dá para trocar por outro: valendo como vazio, a chave dos logins sumiria.
    #[test]
    fn preferencias_que_nao_deram_para_ler_ficam_como_estavam() {
        let f = std::env::temp_dir().join(format!("colmeia-{}.json", new_id()));
        let text = r#"{"os_crypt":{"encrypted_key":"chave"}}"#;
        fs::write(&f, text).unwrap();
        let held = fs::File::open(&f).unwrap();
        held.lock().unwrap();
        let e = merge_json(&f, json!({"background_mode": {"enabled": false}})).unwrap_err();
        assert!(e.to_string().contains("tente de novo"), "{e:#}");
        drop(held);
        assert_eq!(fs::read_to_string(&f).unwrap(), text);
        // Sem arquivo não há o que perder: ele é criado.
        fs::remove_file(&f).unwrap();
        merge_json(&f, json!({"a": 1})).unwrap();
        assert_eq!(read_json(&f), json!({"a": 1}));
        fs::remove_file(f).unwrap();
    }

    /// O `ping` faz o papel de um navegador que demora a sair.
    #[tokio::test]
    async fn quem_nao_sai_no_prazo_e_encerrado_antes_de_arrumar() {
        let job = Job::new(false).unwrap();
        let child = Command::new("ping").args(["-n", "30", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        job.add(&child);
        let (pid, short) = (child.id().unwrap(), Duration::from_millis(100));
        assert!(!wait_exit(pid, short), "ele ainda está rodando");
        assert!(!finish(pid, &job, r"C:\nada", short).await);
        assert!(wait_exit(pid, short) && job.pids().is_empty(), "os dados seriam arrumados com ele gravando");
    }

    /// O navegador que se reiniciou é encerrado com os processos dele; o da própria pessoa, aberto por um programa baixado, não.
    #[tokio::test]
    async fn o_navegador_que_se_reinicia_e_encerrado_e_mais_nenhum() {
        let data = std::env::temp_dir().join(new_id()).join("data-chrome");
        let start = |job: &Job, secs: u32, what: &str| {
            let child = Command::new("cmd").args(["/c", &format!("ping -n {secs} 127.0.0.1 >nul & rem {what}")]).kill_on_drop(true).spawn().unwrap();
            job.add(&child);
            child
        };
        let (dir, quick) = (data.to_string_lossy().to_uppercase(), Duration::from_secs(3));
        for again in [false, true] {
            let job = Job::new(false).unwrap();
            let main = start(&job, 2, &format!("--user-data-dir={dir}"));
            let helper = start(&job, 60, &format!("--type=renderer --user-data-dir={dir}"));
            let other = start(&job, 60, r"--single-argument C:\outro\downloads\pagina.html");
            let new = again.then(|| start(&job, 60, &format!("--restart --user-data-dir={}", dir.replace('\\', "/"))));
            assert_eq!(finish(main.id().unwrap(), &job, &data.to_string_lossy(), Duration::from_secs(20)).await, again);
            assert!(new.is_none_or(|n| wait_exit(n.id().unwrap(), quick)), "o reiniciado ficou");
            assert_eq!(wait_exit(helper.id().unwrap(), Duration::ZERO), again, "os de apoio saem sozinhos, menos os do reiniciado");
            assert!(!wait_exit(other.id().unwrap(), Duration::ZERO), "o navegador da pessoa foi junto");
            job.end().await;
        }
    }

    #[tokio::test]
    async fn depois_de_dormir_vem_uma_batida_so() {
        assert_eq!(beat().missed_tick_behavior(), MissedTickBehavior::Delay);
    }

    #[test]
    fn copia_os_cookies_logo_depois_de_uma_pagina_carregar() {
        let due = |secs: u64, loaded| copy_is_due(Duration::from_secs(secs), loaded);
        assert!(!due(1, true), "páginas seguidas não viram uma cópia cada");
        assert!(due(4, true));
        assert!(!due(10, false));
        assert!(due(21, false));
    }

    #[test]
    fn os_cookies_vao_junto_ao_trocar_de_motor() {
        let engine = |id: &str, kind| Engine { id: id.into(), name: id.into(), kind, path: String::new(), version: "1".into(), origin: "custom".into() };
        let last = |id: Option<&str>| Profile { cookies_from: Some(EngineKind::Chromium), cookies_engine: id.map(String::from), ..Default::default() };
        let new = engine("cft-159", EngineKind::Chromium);
        assert!(!needs_cookies(&last(Some("cft-159")), &new), "o mesmo motor já os tem");
        assert!(needs_cookies(&last(Some("cft-159")), &engine("cft-140", EngineKind::Chromium)));
        assert!(needs_cookies(&last(Some("vivaldi")), &engine("opera", EngineKind::Chromium)));
        assert!(needs_cookies(&last(Some("cft-159")), &engine("brave", EngineKind::Brave)));
        assert!(!needs_cookies(&last(None), &new), "um perfil de antes, que não anotava o motor");
        assert!(needs_cookies(&Profile { restore_cookies: true, ..last(Some("cft-159")) }, &new), "restaurado de um backup");
    }

    /// Sem uma destas opções, o DNS, as chamadas ou a conta do Windows contariam aos sites quem é a pessoa. Os textos estão escritos à
    /// mão: iguais às constantes do código, não notariam uma mudança nelas.
    #[test]
    fn o_navegador_nasce_preso_ao_proxy_e_isolado() {
        const NAMES: &str = "--host-resolver-rules=MAP * ^NOTFOUND,EXCLUDE localhost,EXCLUDE *.localhost,EXCLUDE 127.0.0.1,EXCLUDE ::1,EXCLUDE [::1]";
        let (direct, proxied) = (Profile::default(), Profile { proxy_id: Some("px".into()), ..Default::default() });
        let real = Profile { fingerprint: Fingerprint { webrtc: WebRtc::Real, ..Default::default() }, ..proxied.clone() };
        for engine in [EngineKind::Chrome, EngineKind::Chromium, EngineKind::Edge, EngineKind::Brave, EngineKind::Light] {
            let calls = if engine == EngineKind::Light { "--force-webrtc-ip-handling-policy=disable_non_proxied_udp" } else { "--webrtc-ip-handling-policy=disable_non_proxied_udp" };
            for (p, proxy, wanted) in [(&proxied, Some(81), [true; 3]), (&real, Some(81), [true, false, false]), (&direct, Some(81), [true, false, false]), (&proxied, None, [false; 3])] {
                let a = arguments(p, engine, &Resolved { webrtc: p.fingerprint.webrtc, ..Default::default() }, Path::new("d"), 20_001, proxy, None);
                let has = |x: &str| a.iter().any(|a| a == x);
                assert_eq!(["--proxy-server=http://127.0.0.1:81", calls, NAMES].map(has), wanted, "{engine:?}: {a:?}");
                assert_eq!(["--proxy-", "--host-", "ip-handling-policy"].map(|x| a.iter().filter(|a| a.contains(x)).count()), wanted.map(usize::from), "{engine:?}: {a:?}");
                for x in ["--user-data-dir=d", "--remote-debugging-port=20001", "--disable-default-apps", "--allow-pre-commit-input", "--disable-backgrounding-occluded-windows"] {
                    assert!(has(x), "{engine:?} sem {x}");
                }
                assert!(!has("--enable-automation") && !has("--remote-debugging-pipe") && !has("--disable-renderer-backgrounding"));
            }
            let a = arguments(&Profile { keep_alive: true, block_images: true, ..Default::default() }, engine, &Resolved::default(), Path::new("d"), 20_001, None, None);
            assert!(a.iter().any(|a| a == "--disable-renderer-backgrounding"));
            // Só o motor leve precisa: os outros leem isso das preferências.
            assert_eq!(a.iter().any(|a| a == "--blink-settings=imagesEnabled=false"), engine == EngineKind::Light);
            let account = ["--allow-browser-signin=false", "--disable-sync"].map(|x| a.iter().any(|a| a == x));
            assert_eq!(account, [engine == EngineKind::Edge; 2]);
            let off: Vec<_> = a.iter().filter_map(|a| a.strip_prefix("--disable-features=")).collect();
            assert_eq!(off.len(), usize::from(engine != EngineKind::Light), "o navegador só lê o último: {off:?}");
            if engine == EngineKind::Edge {
                for x in ["MediaRouter", "msImplicitSignin", "msAllowMSAPrtSSOForNonMSAProfile", "msAutoToggleMSAPrtSSOForNonMSAProfile", "msAutoToggleAADPrtSSOForNonAADProfile", "msEdgeOnRampImport"] {
                    assert!(off[0].split(',').any(|o| o == x), "{x}");
                }
            }
        }
    }

    #[test]
    fn a_pasta_do_navegador_e_preparada_antes_de_abrir() {
        let temp = Temp::new();
        let base = temp.0.clone();
        let downloads = base.join("baixados");
        let (direct, proxied) = (Profile::default(), Profile { proxy_id: Some("px".into()), ..Default::default() });
        let open = |name: &str, engine, p: &Profile| {
            let dir = base.join(name);
            prepare_data_dir(&dir, engine, p, &Resolved { webrtc: p.fingerprint.webrtc, ..Default::default() }, &downloads).unwrap();
            (read_json(&dir.join("Default/Preferences")), read_json(&dir.join("Local State")))
        };

        let (prefs, state) = open("brave", EngineKind::Brave, &direct);
        assert_eq!((&prefs["download"]["prompt_for_download"], &prefs["download"]["default_directory"], &prefs["savefile"]["default_directory"]), (&json!(false), &json!(downloads), &json!(downloads)));
        assert_eq!((&prefs["media_router"]["enable_media_router"], &prefs["brave"]["enable_media_router_on_restart"]), (&json!(false), &json!(false)), "procuraria aparelhos na rede da casa");
        assert_eq!((&state["background_mode"]["enabled"], &state["dns_over_https"], &prefs["alternate_error_pages"]), (&json!(false), &Value::Null, &Value::Null));
        assert_eq!((&prefs["webrtc"]["ip_handling_policy"], &prefs["webrtc"]["nonproxied_udp_enabled"]), (&json!("default"), &json!(true)));

        // Com proxy, nem as chamadas nem as buscas de nomes saem por fora dele.
        let (prefs, state) = open("chrome", EngineKind::Chrome, &proxied);
        assert_eq!((&state["dns_over_https"]["mode"], &prefs["alternate_error_pages"]["enabled"]), (&json!("off"), &json!(false)));
        assert_eq!(prefs["webrtc"], json!({"ip_handling_policy": "disable_non_proxied_udp", "multiple_routes_enabled": false, "nonproxied_udp_enabled": false}));
        let real = Profile { fingerprint: Fingerprint { webrtc: WebRtc::Real, ..Default::default() }, ..proxied.clone() };
        assert_eq!(open("chrome", EngineKind::Chrome, &real).0["webrtc"]["ip_handling_policy"], "default", "a pessoa mudou de ideia");

        // O Edge não entrega a conta do Windows.
        let (prefs, _) = open("edge", EngineKind::Edge, &direct);
        assert_eq!((&prefs["signin"]["allowed"], &prefs["signin"]["allowed_on_next_startup"], &prefs["edge"]["profile_sso_option"]), (&json!(false), &json!(false), &json!(0)));
        assert_eq!((&prefs["edge"]["msa_sso_info"]["allow_for_non_msa_profile"], &prefs["edge"]["profile_sso_info"]["allow_msa_sso_login_hint"]), (&json!(false), &json!(false)));

        // O que a pessoa escolheu no navegador fica, e as abas de antes, que quem reabre é o app, não.
        let old = base.join("usado/Default");
        fs::create_dir_all(old.join("Sessions")).unwrap();
        fs::write(old.join("Sessions/Tabs_1"), "abas").unwrap();
        fs::write(old.join("Preferences"), r#"{"download":{"prompt_for_download":true},"da_pessoa":{"a":1},"profile":{"exit_type":"Crashed"}}"#).unwrap();
        fs::write(base.join("usado/Local State"), r#"{"os_crypt":{"encrypted_key":"chave"}}"#).unwrap();
        let (prefs, state) = open("usado", EngineKind::Brave, &proxied);
        assert_eq!((&prefs["download"]["prompt_for_download"], &prefs["da_pessoa"], &prefs["profile"]["exit_type"]), (&json!(true), &json!({"a": 1}), &json!("Normal")));
        assert_eq!((&state["os_crypt"]["encrypted_key"], &state["dns_over_https"]["mode"]), (&json!("chave"), &json!("off")));
        assert!(!old.join("Sessions").exists(), "o Brave reabriria as abas, e elas dobrariam");
    }

    /// Escritas de outro jeito, algumas passavam. A lista está escrita à mão para notar uma que saia da do código.
    #[test]
    fn nenhuma_opcao_reservada_passa() {
        for bad in [
            "--profile=x", "--P", "--p", "--no-remote", "--new-instance", "--marionette", "--migration", "--safe-mode", "--createprofile=x", "--setdefaultbrowser", "--no-proxy-server",
            "--proxy-bypass-list=*", "--proxy-pac-url=x", "--host-resolver-rules=x", "--host-rules=x", "--user-data-dir=x", "--profile-directory=x", "--load-extension=x", "--disable-extensions-except=x",
            "--remote-debugging-pipe", "--headless", "--enable-automation", "--enable-sync", "--allow-browser-signin=true", "--window-name=x",
        ] {
            assert!(check_args(&["--disable-gpu".into(), bad.into()]).is_err(), "{bad}");
        }
        for good in ["--force-dark-mode", "--disable-gpu", "--password-store=basic", "--incognito", "--lang=pt"] {
            assert!(check_args(&[good.into()]).is_ok(), "{good}");
        }
    }

    /// Perfis abertos juntos sorteavam a mesma porta, e um navegador respondia pelo outro.
    #[test]
    fn portas_sorteadas_juntas_nao_se_repetem() {
        // Sem a conferência, 3000 sorteios em 15 mil portas só escapariam por acaso uma vez em 100 mil.
        let ports: Vec<u16> = (0..3000).map(|_| free_port().unwrap()).collect();
        assert!(ports.iter().all(|p| (20_000..35_000).contains(p)), "fora dela, o Windows poderia dar a porta a outro programa");
        // O app lembra as 100 últimas, e outros testes sorteiam ao mesmo tempo.
        let twice = ports.iter().enumerate().find(|(i, p)| ports[i.saturating_sub(60)..*i].contains(p));
        assert_eq!(twice, None);
    }

    /// Gravadas a cada abertura e por cima, uma queda no meio as deixava pela metade, sem a chave das senhas.
    #[test]
    fn preferencias_iguais_nao_sao_regravadas_e_a_troca_e_inteira() {
        use std::{os::windows::fs::OpenOptionsExt, time::SystemTime};
        let temp = Temp::new();
        let dir = temp.0.clone();
        fs::create_dir_all(&dir).unwrap();
        let f = dir.join("Local State");
        fs::write(&f, r#"{"os_crypt":{"encrypted_key":"chave"},"background_mode":{"enabled":false}}"#).unwrap();
        let old = SystemTime::now() - Duration::from_secs(3600);
        fs::File::options().write(true).open(&f).unwrap().set_modified(old).unwrap();
        let (written, before) = (|| fs::metadata(&f).unwrap().modified().unwrap(), fs::read(&f).unwrap());
        let old = written();
        merge_json(&f, json!({"background_mode": {"enabled": false}})).unwrap();
        assert_eq!(written(), old, "nada mudou, e foi gravado");
        // Quem o prende assim deixa ler e gravar, mas não trocar: uma gravação por cima daria certo.
        let held = fs::File::options().read(true).share_mode(3).open(&f).unwrap();
        assert!(merge_json(&f, json!({"dns_over_https": {"mode": "off"}})).is_err(), "gravou por cima");
        assert_eq!(fs::read(&f).unwrap(), before);
        drop(held);
        merge_json(&f, json!({"dns_over_https": {"mode": "off"}})).unwrap();
        assert_eq!(read_json(&f), json!({"os_crypt": {"encrypted_key": "chave"}, "background_mode": {"enabled": false}, "dns_over_https": {"mode": "off"}}));
    }

    /// Com uma VPN só do Firefox, o Chromium perdia a regra que deixa os nomes com o proxy.
    #[test]
    fn vpn_e_janela_anonima_na_abertura() {
        let ext = |controls_proxy, firefox_only| Extension { controls_proxy, firefox_only, ..Default::default() };
        assert!(has_vpn(&[ext(false, false), ext(true, false)]));
        assert!(!has_vpn(&[ext(true, true), ext(false, false), ext(false, true)]) && !has_vpn(&[]));
        for private in ["--incognito", "--Incognito", "--inprivate", "--guest", "--tor"] {
            assert!(is_private(&["--no-first-run".into(), private.into()]), "{private}");
        }
        for engine in [EngineKind::Chrome, EngineKind::Edge, EngineKind::Light] {
            assert!(!is_private(&arguments(&Profile::default(), engine, &Resolved::default(), Path::new("d"), 20_001, Some(81), None)), "{engine:?}");
        }
    }

    /// Um arquivo estragado, ou de outro usuário do Windows, impedia o perfil de abrir.
    #[tokio::test]
    async fn cookies_ilegiveis_viram_aviso_e_nao_erro() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        fs::create_dir_all(&dir).unwrap();
        let file = dir.join("cookies.bin");
        let p = Profile { reopen_tabs: true, ..Default::default() };
        // O que chegou ao navegador, e quantos avisos ficaram na tela.
        let open = async |how: (bool, bool)| {
            let (mut browser, cdp, _events) = crate::cdp::fake::open(|ask| Some(if ask["method"] == "Runtime.evaluate" { json!({"result": {"value": false}}) } else { json!({}) })).await;
            let (s, _exit) = fake::session(cdp.clone(), &dir, vec![fake::page("a", "about:blank", None)]);
            s.start_pages(&p, how, &[], &[], &dir, false).await.unwrap();
            let sent = browser.so_far(&cdp).await.into_iter().filter(|a| a["method"].as_str().unwrap().starts_with("Storage."));
            let sent = sent.map(|a| (a["method"].as_str().unwrap()[8..].to_string(), a["params"]["cookies"].as_array().into_iter().flatten().map(|c| c["name"].as_str().unwrap().to_string()).collect::<Vec<_>>()));
            let problems = s.problems.lock().unwrap().len();
            (sent.collect::<Vec<_>>(), problems)
        };
        let sent = |what: &str, names: &[&str]| (what.to_string(), names.iter().map(|n| n.to_string()).collect::<Vec<_>>());
        assert_eq!(open((false, false)).await, (vec![], 0), "sem arquivo");
        fs::write(&file, "isto o Windows não decifra").unwrap();
        // Os que o navegador ainda tem também não podem ser apagados.
        assert_eq!(open((true, true)).await, (vec![], 1));
        cookies::write(&file, &[json!({"name": "lembrado", "value": "1", "domain": "x.com", "expires": 2e9}), json!({"name": "da-sessao", "value": "2", "domain": "x.com"})]).unwrap();
        assert_eq!(open((true, true)).await, (vec![sent("clearCookies", &[]), sent("setCookies", &["lembrado", "da-sessao"])], 0));
        assert_eq!(open((false, false)).await, (vec![sent("setCookies", &["da-sessao"])], 0), "os outros ele mesmo lembra");
    }

    /// Tida por aba, a caixa do Edge em que um site pede permissão abria uma em branco nas outras janelas em sincronia, e o pedido
    /// delas caía. Uma aba que só entra na janela um instante depois de nascer continua sendo uma.
    #[tokio::test]
    async fn a_caixa_de_um_pedido_nao_e_uma_aba() {
        let temp = Temp::new();
        let mut early = 0;
        let (_browser, cdp, _events) = crate::cdp::fake::open(move |ask| {
            let of = |id: &str| ask["method"] == "Browser.getWindowForTarget" && ask["params"]["targetId"] == id;
            early += usize::from(of("atrasada"));
            Some(if of("caixa") || of("atrasada") && early == 1 { json!({"erro": "Browser window not found"}) } else { json!({"windowId": 1}) })
        }).await;
        let (s, _exit) = fake::session(cdp, &temp.0, vec![]);
        let mut told = s.events.subscribe();
        for id in ["caixa", "atrasada", "aba"] {
            let params = json!({"sessionId": id, "waitingForDebugger": true, "targetInfo": {"type": "page", "targetId": id, "url": "", "title": ""}});
            handle(&s, &Default::default(), CdpEvent { method: "Target.attachedToTarget".into(), params, session: None });
        }
        tokio::time::sleep(Duration::from_millis(1500)).await;
        assert_eq!(s.pages().iter().map(|p| p.target_id.as_str()).collect::<Vec<_>>(), ["aba", "atrasada"]);
        handle(&s, &Default::default(), CdpEvent { method: "Target.detachedFromTarget".into(), params: json!({"sessionId": "caixa"}), session: None });
        while let Ok(e) = told.try_recv() { assert!(!matches!(&e, PageEvent::Created { target, .. } | PageEvent::Closed { target, .. } if target == "caixa"), "avisou da caixa"); }
        assert_eq!(s.pages().len(), 2);
    }

    /// Com o pendrive dela desligado, o perfil não abria.
    #[test]
    fn pasta_de_downloads_que_sumiu_nao_impede_de_abrir() {
        let temp = Temp::new();
        let base = temp.0.clone();
        let (own, good, file) = (base.join("downloads"), base.join("escolhida/nova"), base.join("arquivo"));
        fs::create_dir_all(&base).unwrap();
        fs::write(&file, "").unwrap();
        let gone = file.join("pasta");
        let (dir, told) = reachable(gone.clone(), &base).unwrap();
        assert!(dir == own && own.is_dir() && told.unwrap().contains(&*gone.to_string_lossy()));
        assert_eq!(reachable(good.clone(), &base).unwrap(), (good.clone(), None));
        assert_eq!(reachable(own.clone(), &base).unwrap(), (own, None));
        assert!(good.is_dir());
    }

    #[test]
    fn sem_resposta_vale_a_ultima_ordem_das_abas() {
        let (mut order, all) = (vec![], |ids: &str| ids.split(' ').map(|id| fake::page(id, "", None)).collect::<Vec<_>>());
        let mut used = |open: &str, fresh: Result<&str>| by_use(all(open), &mut order, fresh.map(|f| f.split(' ').map(String::from).collect())).iter().map(|p| p.target_id.clone()).collect::<Vec<_>>().join(" ");
        assert_eq!(used("a b c", Ok("b a c")), "b a c");
        assert_eq!(used("a b c", Err(anyhow::anyhow!("ocupado"))), "b a c", "voltaria à ordem em que nasceram");
        // Uma que fechou e uma que ele ainda não conhece.
        assert_eq!(used("nova a c", Err(anyhow::anyhow!("ocupado"))), "a c nova");
        assert_eq!(used("nova a c", Ok("nova c a")), "nova c a");
    }

    /// O navegador não conta as da loja, e elas eram procuradas na pasta do app: com perfis de extensões diferentes tidos por iguais, o
    /// sincronizador podia apertar a errada.
    #[tokio::test]
    async fn as_extensoes_da_loja_entram_na_conta() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let (from_app, from_store) = ("a".repeat(32), "b".repeat(32));
        for path in [format!("data/Default/Extensions/{from_store}/1.0"), format!("data/Default/Extensions/{from_app}/2.0"), "data/Default/Extensions/Temp".into()] {
            fs::create_dir_all(dir.join(path)).unwrap();
        }
        let list = json!({"extensions": [{"id": from_app, "name": "Carteira", "path": dir.join("app/extensions/x")}, {"id": "c".repeat(32), "name": "Som", "path": dir.join("app/som")}]});
        let (_browser, cdp, _events) = crate::cdp::fake::open(move |_| Some(list.clone())).await;
        let (s, _exit) = fake::session(cdp, &dir, vec![]);
        assert_eq!(s.extensions().await.unwrap(), [(from_app, "Carteira".to_string()), (from_store, String::new())]);
    }

    /// Num computador ocupado, a abertura recomeçava com as extensões na partida, como num navegador antigo.
    #[tokio::test]
    async fn demora_nao_e_recusa() {
        let (mut browser, cdp, _events) = crate::cdp::fake::open(|_| None).await;
        let ask = || cdp.send("Extensions.getExtensions", json!({}), None).unwrap();
        assert!(!refuses(&ask().wait(Duration::from_millis(1)).await.unwrap_err()));
        browser.next().await;
        let refused = ask();
        let asked = browser.next().await;
        browser.refuse(&asked, "'Extensions.getExtensions' wasn't found");
        assert!(refuses(&refused.wait(Duration::from_secs(2)).await.unwrap_err()));
    }
}
