//! Sincronizador: repete nas outras janelas o que o usuário faz na principal.

use crate::{
    games::window_id,
    model::{AppEvent, SyncOptions},
    reach::{pick, Place, FIND},
    session::{FocusBy, Page, PageEvent, Session, SYNC_BINDING},
    sites, vars, ensure, t,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed},
        Arc, Mutex, RwLock,
    },
    time::{Duration, Instant},
};
use tokio::{
    sync::{broadcast, mpsc},
    task::JoinSet,
};

const WORLD: &str = "colmeia";
/// Quanto uma aba que a principal já fechou ainda fica aberta nas outras: um login pode terminar antes numa que noutra.
const ORPHAN_LIMIT: Duration = Duration::from_secs(10);
/// Quanto a aba de um link pode demorar para nascer: com Shift é uma janela nova, lenta no Firefox.
const LINK_OPENS: Duration = Duration::from_secs(10);

pub struct Sync {
    followers: Vec<Arc<Follower>>,
    task: tokio::task::JoinHandle<()>,
    watch: tokio::task::JoinHandle<()>,
    master: Arc<Session>,
    scripts: Vec<(String, Value)>,
    control: Arc<Control>,
}

struct Follower {
    session: Arc<Session>,
    /// Fora por enquanto, a pedido da pessoa.
    out: AtomicBool,
    /// Abas que a principal já fechou e que aqui continuam abertas, e desde quando.
    orphans: Mutex<Vec<(String, Instant)>>,
    /// Abas que "Igualar abas" pôs no lugar das que um link abriu na principal. Aqui foi o app que as abriu, mas valem como as do link.
    linked: Mutex<Vec<String>>,
    /// Abas em que o sincronizador ligou o foco emulado, pela sessão.
    focused: Mutex<Vec<String>>,
}

impl Follower {
    /// As abas que correspondem às da principal, na mesma ordem.
    fn pages(&self) -> Vec<Page> {
        in_step(self.session.pages(), &mut self.orphans.lock().unwrap())
    }

    /// Uma órfã passou do tempo e não se fechou.
    fn has_leftover(&self) -> bool {
        self.pages(); // esquece as que já fecharam
        self.orphans.lock().unwrap().iter().any(|(_, since)| since.elapsed() > ORPHAN_LIMIT)
    }

    /// Faz a aba agir como a que está em uso: a janela não está na frente, e os campos não aceitariam digitação.
    fn focus(&self, sid: &str) {
        let mut mine = self.focused.lock().unwrap();
        // Saiu enquanto a ação esperava: ninguém desligaria depois.
        if self.out.load(Relaxed) {
            return;
        }
        // Mesmo se já estiver ligado: pedir de novo devolve o cursor à página no Firefox.
        let _ = self.session.emulate_focus(FocusBy::Sync, sid, true);
        if !mine.iter().any(|x| x == sid) {
            mine.push(sid.into());
        }
    }

    /// Sem isto as páginas seguiriam se dizendo visíveis e desenhando, mesmo com a janela escondida.
    fn unfocus(&self) {
        for sid in std::mem::take(&mut *self.focused.lock().unwrap()) {
            let _ = self.session.emulate_focus(FocusBy::Sync, &sid, false);
        }
    }
}

/// Uma ação que já estava em curso pode ligar o foco depois de o sincronizador parar. Quando este some, ela já acabou.
impl Drop for Follower {
    fn drop(&mut self) {
        self.unfocus();
    }
}

#[derive(Default)]
struct Control {
    paused: AtomicBool,
    /// Quantas digitações em todas as janelas estão em curso; enquanto isso, nada é repetido.
    quiet: AtomicUsize,
    /// As que já terminaram, mas com avisos da principal ainda na fila: numa janela lenta, eles são lidos bem depois.
    leaving: AtomicUsize,
    options: RwLock<SyncOptions>,
    /// Janelas que ficaram diferentes da principal, e em quê.
    lost: Mutex<HashMap<String, String>>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub master: String,
    pub followers: Vec<String>,
    pub paused: bool,
    pub out: Vec<String>,
    pub lost: HashMap<String, String>,
}

/// O que cada janela recebe ao digitar em várias.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextMode {
    Same,
    /// Uma linha por janela, na ordem.
    Lines,
    /// Uma linha sorteada.
    Random,
    /// Um número sorteado num intervalo como `1-100`.
    Number,
}

pub struct Quiet(Arc<Control>, broadcast::Sender<PageEvent>, Instant);
impl Drop for Quiet {
    fn drop(&mut self) {
        self.0.leaving.fetch_add(1, Relaxed);
        self.0.quiet.fetch_sub(1, Relaxed);
        if self.1.send(PageEvent::Acted { since: self.2, until: Instant::now() }).is_err() {
            self.0.leaving.store(0, Relaxed);
        }
    }
}

#[derive(Debug, Clone)]
enum Action {
    /// Posição como fração da área da página, para janelas de tamanhos diferentes.
    Mouse { page: usize, kind: &'static str, x: f64, y: f64, ev: Value },
    Key { page: usize, down: bool, ev: Value },
    Text { page: usize, text: String },
    /// A lista aberta de um campo de opções é do navegador, e o clique nela não chega à página.
    Choose { page: usize, selector: String, value: String },
    Navigate { page: usize, url: String },
    Open,
    CloseTab { page: usize },
    /// Fechou uma aba que outra página tinha aberto. `left`: quantas sobraram na principal.
    LeaveTab { page: usize, left: usize },
    Show { page: usize },
}

impl Sync {
    pub async fn start(master: Arc<Session>, followers: Vec<Arc<Session>>, options: SyncOptions, app: broadcast::Sender<AppEvent>) -> Result<Self> {
        ensure!(!followers.is_empty(), "abra pelo menos duas janelas para sincronizar");
        let events = master.events.subscribe();
        let mut scripts = vec![];
        for sid in master.input_sessions() {
            if let Ok(r) = capture(&master, &sid).await {
                scripts.push((sid, r));
            }
        }
        ensure!(!scripts.is_empty(), "não foi possível acompanhar a janela principal");
        let followers: Vec<_> = followers.into_iter().map(|session| Arc::new(Follower { session, out: Default::default(), orphans: Default::default(), linked: Default::default(), focused: Default::default() })).collect();
        let control = Arc::new(Control { options: RwLock::new(options), ..Default::default() });
        let task = tokio::spawn(run(master.clone(), followers.clone(), control.clone(), events));
        let watch = tokio::spawn(watch(master.clone(), followers.clone(), control.clone(), app));
        Ok(Self { followers, task, watch, master, scripts, control })
    }

    pub fn status(&self) -> SyncStatus {
        let ids = |keep: &dyn Fn(&Follower) -> bool| self.followers.iter().filter(|f| keep(f)).map(|f| f.session.profile_id.clone()).collect();
        SyncStatus {
            master: self.master.profile_id.clone(),
            followers: ids(&|_| true),
            paused: self.control.paused.load(Relaxed),
            out: ids(&|f| f.out.load(Relaxed)),
            lost: self.control.lost.lock().unwrap().clone(),
        }
    }

    pub fn configure(&self, options: SyncOptions) {
        *self.control.options.write().unwrap() = options;
    }

    /// `None` inverte. Devolve como ficou.
    pub fn pause(&self, paused: Option<bool>) -> bool {
        let paused = paused.unwrap_or(!self.control.paused.load(Relaxed));
        self.control.paused.store(paused, Relaxed);
        paused
    }

    /// Enquanto o retorno existir, o que acontece na principal não é repetido.
    pub fn quiet(&self) -> Quiet {
        self.control.quiet.fetch_add(1, Relaxed);
        Quiet(self.control.clone(), self.master.events.clone(), Instant::now())
    }

    /// Para o app agir ele mesmo nestes perfis: cala só se a principal e alguma das outras estão entre eles. Devolve quem é a principal.
    pub fn quiet_for(&self, ids: &[String]) -> Option<(String, Quiet)> {
        let has = |s: &Session| ids.contains(&s.profile_id);
        let both = has(&self.master) && self.followers.iter().any(|f| !f.out.load(Relaxed) && has(&f.session));
        both.then(|| (self.master.profile_id.clone(), self.quiet()))
    }

    pub fn member(&self, id: &str, on: bool) -> Result<()> {
        let f = self.followers.iter().find(|f| f.session.profile_id == id).context(t!("esta janela não está no sincronizador"))?;
        f.out.store(!on, Relaxed);
        if !on {
            f.unfocus();
        }
        self.control.lost.lock().unwrap().remove(id);
        Ok(())
    }

    /// A janela fechou. Devolve se o sincronizador acabou com isso.
    pub fn leave(&mut self, id: &str) -> bool {
        self.followers.retain(|f| f.session.profile_id != id);
        self.control.lost.lock().unwrap().remove(id);
        self.master.profile_id == id || self.followers.is_empty()
    }

    pub async fn match_tabs(&self) -> Result<()> {
        let wanted = self.master.pages();
        let front = self.master.active_page().await?.target_id;
        let front = self.master.pages().iter().position(|p| p.target_id == front).unwrap_or(0);
        let jobs = self.followers.iter().filter(|f| !f.out.load(Relaxed)).map(|f| match_one(f, &wanted, front));
        futures_util::future::join_all(jobs).await.into_iter().collect()
    }
}

async fn match_one(f: &Follower, wanted: &[Page], front: usize) -> Result<()> {
    let s = &f.session;
    let (all, have) = (s.pages(), f.pages());
    let orphans = all.iter().filter(|p| !have.iter().any(|h| h.target_id == p.target_id));
    for (i, Page { url, .. }) in wanted.iter().enumerate() {
        match have.get(i) {
            Some(p) if p.url == *url => {}
            Some(p) => drop(s.go(&p.session_id, url)?),
            None => drop(s.open_tab(url, json!({})).await?),
        }
    }
    for p in orphans.chain(have.iter().skip(wanted.len())) {
        s.close_tab(p).await?;
    }
    let now = f.pages();
    *f.linked.lock().unwrap() = now.iter().zip(wanted).filter(|(_, w)| w.opener.is_some()).map(|(p, _)| p.target_id.clone()).collect();
    if let Some(p) = now.get(front) {
        s.cdp.call("Target.activateTarget", json!({"targetId": p.target_id}), None).await?;
    }
    Ok(())
}

/// Aponta quem saiu do passo. Uma diferença só conta quando dura duas conferências seguidas: logo
/// depois de um clique é normal uma janela estar na frente da outra.
async fn watch(master: Arc<Session>, followers: Vec<Arc<Follower>>, control: Arc<Control>, app: broadcast::Sender<AppEvent>) {
    let mut before: HashMap<String, String> = HashMap::new();
    loop {
        tokio::time::sleep(Duration::from_secs(3)).await;
        if control.paused.load(Relaxed) {
            continue;
        }
        let Ok(front) = master.active_page().await else { continue };
        let pages = master.pages();
        let index = pages.iter().position(|p| p.target_id == front.target_id).unwrap_or(0);
        let seen: HashMap<String, String> = followers
            .iter()
            .filter(|f| !f.out.load(Relaxed) && !f.session.cdp.is_closed())
            .filter_map(|f| {
                let leftover = || f.has_leftover().then(|| t!("continua com uma aba que a principal já fechou"));
                Some((f.session.profile_id.clone(), difference(&pages, index, &f.pages()).or_else(leftover)?))
            })
            .collect();
        let lost: HashMap<_, _> = seen.iter().filter(|(id, _)| before.contains_key(*id)).map(|(k, v)| (k.clone(), v.clone())).collect();
        before = seen;
        let changed = {
            let mut now = control.lost.lock().unwrap();
            std::mem::replace(&mut *now, lost.clone()) != lost
        };
        if changed {
            let _ = app.send(AppEvent { kind: "sync".into(), payload: json!({}) });
        }
    }
}

/// Compara a quantidade de abas e o site da que está em uso. O resto do endereço costuma trazer o
/// código de cada conta, então não serve de sinal.
fn difference(master: &[Page], index: usize, follower: &[Page]) -> Option<String> {
    if master.len() != follower.len() {
        return Some(t!("{} abas; a principal tem {}", follower.len(), master.len()));
    }
    let (a, b) = (sites::host(&master.get(index)?.url), sites::host(&follower.get(index)?.url));
    (a != b).then(|| if b.is_empty() { t!("página em branco") } else { t!("está em {b}") })
}

/// Tira as órfãs da conta e esquece as que já fecharam.
fn in_step(pages: Vec<Page>, orphans: &mut Vec<(String, Instant)>) -> Vec<Page> {
    orphans.retain(|(id, _)| pages.iter().any(|p| p.target_id == *id));
    pages.into_iter().filter(|p| !orphans.iter().any(|(id, _)| *id == p.target_id)).collect()
}

/// A aba que corresponde à que a principal fechou, se ela ainda está aqui. Só serve uma que também foi aberta por outra
/// página, ou uma de `linked`: as que a pessoa abriu nesta janela não são deixadas para trás.
fn left_behind<'a>(pages: &'a [Page], index: usize, left: usize, linked: &[String]) -> Option<&'a Page> {
    // Com a mesma quantidade, a janelinha daqui já se fechou sozinha. Com mais de uma a mais, a janela já estava diferente da
    // principal, e a que sobrou pode ser outra.
    let one_more = left > 0 && pages.len() == left + 1;
    pages.get(index..).filter(|_| one_more)?.iter().find(|p| p.opener.is_some() || linked.contains(&p.target_id))
}

/// Fecha a órfã que continuar aberta. A que tem a janela só para ela fica: pode ser um login que nesta conta ainda pede algo
/// à pessoa, como um código.
async fn close_orphan(f: Arc<Follower>, control: Arc<Control>, page: Page) {
    tokio::time::sleep(ORPHAN_LIMIT).await;
    let tabs = control.options.read().unwrap().tabs;
    if !tabs || control.paused.load(Relaxed) || f.out.load(Relaxed) {
        return;
    }
    let s = &f.session;
    let Ok(here) = window_id(s, &page.target_id, &page.session_id).await else { return };
    for p in f.pages() {
        if window_id(s, &p.target_id, &p.session_id).await.is_ok_and(|w| w == here) {
            let _ = s.close_tab(&page).await;
            return;
        }
    }
}

impl Drop for Sync {
    fn drop(&mut self) {
        self.task.abort();
        self.watch.abort();
        self.followers.iter().for_each(|f| f.unfocus());
        for (sid, id) in &self.scripts {
            let _ = self.master.cdp.send("Page.removeScriptToEvaluateOnNewDocument", json!({"identifier": id}), Some(sid));
        }
        // Sem o canal, o script que ficou na página atual não envia mais nada.
        for sid in self.master.input_sessions() {
            let _ = self.master.cdp.send("Runtime.removeBinding", json!({"name": SYNC_BINDING}), Some(&sid));
            let _ = self.master.cdp.send("Runtime.disable", json!({}), Some(&sid));
        }
    }
}

async fn capture(master: &Session, sid: &str) -> Result<Value> {
    // O canal só é instalado em páginas novas com este domínio ativo. Fica ligado apenas na
    // principal e enquanto sincroniza, porque alguns sites conseguem percebê-lo.
    master.cdp.call("Runtime.enable", json!({}), Some(sid)).await?;
    master.cdp.call("Runtime.addBinding", json!({"name": SYNC_BINDING, "executionContextName": WORLD}), Some(sid)).await?;
    let r = master
        .cdp
        .call(
            "Page.addScriptToEvaluateOnNewDocument",
            json!({"source": format!("({})({FIND}, {})", include_str!("sync.js"), pick()), "worldName": WORLD, "runImmediately": true}),
            Some(sid),
        )
        .await?;
    Ok(r["identifier"].clone())
}

async fn run(master: Arc<Session>, followers: Vec<Arc<Follower>>, control: Arc<Control>, mut events: broadcast::Receiver<PageEvent>) {
    // Uma fila por janela: uma página lenta não atrasa as outras nem embaralha a ordem.
    let mut tasks = JoinSet::new();
    let queues: Vec<_> = followers
        .into_iter()
        .map(|f| {
            let (tx, rx) = mpsc::unbounded_channel();
            tasks.spawn(follow(f.clone(), control.clone(), rx));
            (f, tx)
        })
        .collect();
    let mut origin: Option<(f64, f64)> = None;
    let mut size = (1.0, 1.0);
    let mut current = 0;
    let mut typed = Typed::default();
    // As teclas e os botões que as outras janelas receberam apertados.
    let mut held: HashSet<String> = HashSet::new();
    // Links repetidos que abrem outra aba, à espera da que nasce na principal.
    let mut links: Vec<Instant> = vec![];
    // Quando o app agiu por último: o aviso de uma aba que ele abriu só sai com ela preparada, e pode ficar para depois.
    let mut ours: Option<(Instant, Instant)> = None;
    // A aba que as outras janelas têm à frente, pelo que já foi repetido.
    let mut front: Option<String> = None;
    loop {
        let ev = match events.recv().await {
            Ok(e) => e,
            Err(broadcast::error::RecvError::Lagged(_)) => {
                // O fim de alguma pode ter se perdido junto, e o sincronizador ficaria calado para sempre.
                control.leaving.store(0, Relaxed);
                continue;
            }
            Err(_) => return,
        };
        let mut used: Option<String> = None;
        let action = match ev {
            PageEvent::Input { session, payload } => {
                let Ok(mut v) = serde_json::from_str::<Value>(&payload) else { continue };
                if v["t"] == "nolink" {
                    links.pop();
                    continue;
                }
                if let Some((_, page)) = master.page_of(&session) {
                    if ["show", "down", "key", "text", "select", "wheel"].contains(&v["t"].as_str().unwrap_or("")) {
                        used = Some(page.target_id.clone());
                    }
                    current = master.pages().iter().position(|p| p.target_id == page.target_id).unwrap_or(current);
                    if let Some(path) = v["f"].as_array() {
                        let path: Vec<u64> = path.iter().filter_map(Value::as_u64).collect();
                        v["s"] = match master.name_frame(&page.session_id, &path).await {
                            Ok(name) => json!(format!("{name}{}", v["s"].as_str().unwrap_or(""))),
                            Err(_) if v["t"] == "select" => continue,
                            Err(_) => Value::Null, // o clique ainda vale pela posição
                        };
                    }
                }
                match translate(&v, current, &mut origin, &mut size) {
                    Some(a) => a,
                    None => continue,
                }
            }
            PageEvent::Url { target } => {
                let pages = master.pages();
                let Some(i) = pages.iter().position(|p| p.target_id == target) else { continue };
                match typed.new_url(&master, &pages[i]).await {
                    Some(url) => Action::Navigate { page: i, url },
                    None => continue,
                }
            }
            PageEvent::Created { target, by_page, born } => {
                if let Some(p) = master.pages().iter().find(|p| p.target_id == target) {
                    let _ = capture(&master, &p.session_id).await;
                }
                if ours.is_some_and(|(since, until)| (since..=until).contains(&born)) {
                    continue;
                }
                links.retain(|at| born.saturating_duration_since(*at) < LINK_OPENS);
                if links.pop().is_some() || by_page {
                    continue; // o clique repetido já abre a aba nas outras janelas
                }
                used = Some(target);
                Action::Open
            }
            PageEvent::Frame { session } => {
                let _ = capture(&master, &session).await;
                continue;
            }
            PageEvent::Acted { since, until } => {
                ours = Some((since, until));
                let _ = control.leaving.fetch_update(Relaxed, Relaxed, |n| n.checked_sub(1));
                continue;
            }
            PageEvent::Title | PageEvent::Record { .. } => continue,
            // Não se sabe quem a fechou. Um pop-up de login se fecha sozinho, e nas outras janelas ele pode ainda não ter terminado.
            PageEvent::Closed { index, by_page: true, left, .. } => Action::LeaveTab { page: index, left },
            PageEvent::Closed { index, .. } => Action::CloseTab { page: index },
        };
        let what = match &action {
            Action::Key { ev, .. } => Some(format!("tecla {}", ev["c"])),
            Action::Mouse { kind: "mousePressed" | "mouseReleased", ev, .. } => Some(format!("botão {}", ev["b"])),
            _ => None,
        };
        let up = matches!(action, Action::Key { down: false, .. } | Action::Mouse { kind: "mouseReleased", .. });
        // O que as outras têm apertado precisa ser solto, mesmo em pausa.
        let frees = up && what.as_ref().is_some_and(|w| held.remove(w));
        if !frees && (control.paused.load(Relaxed) || control.quiet.load(Relaxed) + control.leaving.load(Relaxed) > 0 || !allowed(&action, &control.options.read().unwrap())) {
            continue;
        }
        if let (false, Some(w)) = (up, what) {
            held.insert(w);
        }
        if let Action::Mouse { ev, .. } | Action::Key { ev, .. } = &action {
            if ev["l"] == 1 {
                links.push(Instant::now());
            }
        }
        // A página que ainda abria quando a aba veio à frente não chega a avisar: a primeira ação nela mostra a aba nas outras.
        let show = used.as_ref().filter(|u| front.as_ref().is_some_and(|f| f != *u) && !matches!(action, Action::Show { .. } | Action::Open));
        let show = show.map(|_| Action::Show { page: current }).filter(|a| allowed(a, &control.options.read().unwrap()));
        front = used.or(front);
        // Uma aba que ficou atrás por um instante só volta à frente sem que a página dela perceba: o Firefox demora a escondê-la.
        let back = match &action {
            Action::CloseTab { .. } | Action::LeaveTab { .. } => master.cdp.firefox_tabs().and_then(|order| master.pages().iter().position(|p| order.first() == Some(&p.target_id))),
            _ => None,
        };
        let back = back.map(|page| Action::Show { page }).filter(|a| allowed(a, &control.options.read().unwrap()));
        for (f, queue) in &queues {
            // O mesmo roteiro rodando nas duas janelas já faz tudo em cada uma; repetir faria em dobro.
            let twice = master.is_automated() && f.session.is_automated();
            if !f.out.load(Relaxed) && !twice {
                [show.as_ref(), Some(&action), back.as_ref()].into_iter().flatten().for_each(|a| drop(queue.send(a.clone())));
            }
        }
    }
}

fn allowed(action: &Action, o: &SyncOptions) -> bool {
    match action {
        Action::Mouse { kind: "mouseWheel", .. } => o.scroll,
        Action::Mouse { .. } => o.mouse,
        Action::Key { .. } | Action::Text { .. } => o.keyboard,
        Action::Choose { .. } => o.mouse || o.keyboard,
        Action::Navigate { .. } => o.urls,
        Action::Open | Action::CloseTab { .. } | Action::Show { .. } => o.tabs,
        // O clique repetido abriu a aba com ou sem `tabs`, e a posição das outras depende de saber que ela sobrou.
        Action::LeaveTab { .. } => true,
    }
}

/// Endereços que o usuário digitou ou abriu dos favoritos. Redirecionamentos ficam de fora: podem
/// levar o código de login de uma conta para as outras.
#[derive(Default)]
pub(crate) struct Typed(HashMap<String, (Value, String)>);

impl Typed {
    /// `None` também quando é o mesmo pedido de antes: mapas e filtros trocam o endereço da página sem
    /// que ela deixe de ter vindo do que foi digitado.
    pub async fn new_url(&mut self, s: &Session, page: &Page) -> Option<String> {
        let (entry, url) = typed_url(s, page).await?;
        let now = (entry, url.clone());
        let before = self.0.insert(page.target_id.clone(), now.clone());
        // O Firefox não numera as entradas, mas já esquece o que foi digitado quando a página troca o endereço.
        (now.0.is_null() || before != Some(now)).then_some(url)
    }
}

async fn typed_url(master: &Session, page: &Page) -> Option<(Value, String)> {
    let h = master.cdp.call("Page.getNavigationHistory", json!({}), Some(&page.session_id)).await.ok()?;
    let entry = &h["entries"][h["currentIndex"].as_u64()? as usize];
    let typed = ["typed", "address_bar", "auto_bookmark", "generated", "keyword"].contains(&entry["transitionType"].as_str()?);
    let url = entry["userTypedURL"].as_str().filter(|u| u.contains("://"))?;
    typed.then(|| (entry["id"].clone(), url.to_string()))
}

fn translate(v: &Value, page: usize, origin: &mut Option<(f64, f64)>, size: &mut (f64, f64)) -> Option<Action> {
    let f = |k: &str| v[k].as_f64();
    let kind = match v["t"].as_str()? {
        "move" => "mouseMoved",
        "down" => "mousePressed",
        "up" => "mouseReleased",
        "wheel" => "mouseWheel",
        "key" => return Some(Action::Key { page, down: true, ev: v.clone() }),
        "keyup" => return Some(Action::Key { page, down: false, ev: v.clone() }),
        "text" => return Some(Action::Text { page, text: v["s"].as_str()?.to_string() }),
        "select" => return Some(Action::Choose { page, selector: v["s"].as_str()?.into(), value: v["v"].as_str()?.into() }),
        "show" => return Some(Action::Show { page }),
        _ => return None,
    };
    let (sx, sy) = (f("sx")?, f("sy")?);
    if let (Some(x), Some(y), Some(w), Some(h)) = (f("x"), f("y"), f("w"), f("h")) {
        *origin = Some((sx - x, sy - y));
        *size = (w.max(1.0), h.max(1.0));
    }
    let (ox, oy) = (*origin)?;
    Some(Action::Mouse { page, kind, x: (sx - ox) / size.0, y: (sy - oy) / size.1, ev: v.clone() })
}

async fn follow(follower: Arc<Follower>, control: Arc<Control>, mut rx: mpsc::UnboundedReceiver<Action>) {
    let f = follower.session.clone();
    // Acabam junto com o sincronizador.
    let mut closing = JoinSet::new();
    let mut acted: Option<Instant> = None;
    let mut viewport: Option<(String, f64, f64, Instant)> = None;
    let mut focused: Option<String> = None;
    // Enquanto o botão está apertado: quem recebe o mouse e quanto o elemento está deslocado nesta janela.
    let mut hold: Option<(String, f64, f64)> = None;
    let mut pressed = false;
    while let Some(action) = rx.recv().await {
        if f.cdp.is_closed() {
            return;
        }
        // Só o começo de cada gesto espera: soltar o botão ou mover o mouse segue o ritmo da principal.
        if matches!(action, Action::Mouse { kind: "mousePressed", .. } | Action::Key { down: true, .. } | Action::Text { .. } | Action::Navigate { .. }) {
            let (min, max) = { let o = control.options.read().unwrap(); (o.delay_min_ms, o.delay_max_ms) };
            if max > 0 {
                tokio::time::sleep(Duration::from_millis(min + vars::random(max - min + 1))).await;
            }
        }
        // Fora do sincronizador, do que estava na fila só sai o que solta uma tecla ou um botão ainda apertado.
        let out = follower.out.load(Relaxed);
        if out && !matches!(action, Action::Key { down: false, .. }) && !(matches!(action, Action::Mouse { kind: "mouseReleased", .. }) && pressed) {
            continue;
        }
        if matches!(action, Action::Mouse { kind: "mouseReleased", .. } | Action::Key { down: true, .. }) {
            acted = Some(Instant::now());
        }
        let index = match &action {
            Action::Mouse { page, .. } | Action::Key { page, .. } | Action::Text { page, .. } => *page,
            Action::Choose { page, .. } | Action::Navigate { page, .. } | Action::CloseTab { page } | Action::Show { page } => *page,
            Action::Open => {
                // Só volta com a aba na lista: senão a próxima ação cairia na aba errada.
                let _ = f.open_tab("about:blank", json!({})).await;
                continue;
            }
            Action::LeaveTab { page, left } => {
                let mut pages = follower.pages();
                // O clique que a abre pode ter acabado de sair daqui, e ela ainda não ter aparecido.
                while pages.len() <= *left && acted.is_some_and(|t| t.elapsed() < Duration::from_secs(2)) {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                    pages = follower.pages();
                }
                let linked = follower.linked.lock().unwrap().clone();
                if let Some(p) = left_behind(&pages, *page, *left, &linked) {
                    follower.orphans.lock().unwrap().push((p.target_id.clone(), Instant::now()));
                    closing.spawn(close_orphan(follower.clone(), control.clone(), p.clone()));
                }
                continue;
            }
        };
        let pages = follower.pages();
        let Some(page) = pages.get(index) else { continue };
        let sid = Some(page.session_id.as_str());
        if !out && (focused.as_ref() != Some(&page.session_id) || !f.emulates_focus(&page.session_id)) {
            follower.focus(&page.session_id);
            focused = Some(page.session_id.clone());
        }
        match action {
            Action::Mouse { kind, x, y, ev, .. } => {
                let stale = viewport.as_ref().is_none_or(|(s, _, _, at)| *s != page.session_id || at.elapsed() > Duration::from_secs(3));
                if stale {
                    if let Ok(m) = f.cdp.call("Page.getLayoutMetrics", json!({}), sid).await {
                        let v = &m["cssLayoutViewport"];
                        if let (Some(w), Some(h)) = (v["clientWidth"].as_f64(), v["clientHeight"].as_f64()) {
                            viewport = Some((page.session_id.clone(), w, h, Instant::now()));
                        }
                    }
                }
                let Some((_, w, h, _)) = &viewport else { continue };
                let button = match (kind, ev["b"].as_i64()) {
                    ("mousePressed" | "mouseReleased", Some(1)) => "middle",
                    ("mousePressed" | "mouseReleased", Some(2)) => "right",
                    ("mousePressed" | "mouseReleased", _) => "left",
                    ("mouseMoved", _) if ev["bs"] == 1 => "left",
                    _ => "none",
                };
                let (x, y) = (x * w, y * h);
                if kind == "mousePressed" {
                    hold = land(&f, page, x, y, &ev).await.map(|(to, at_x, at_y)| (to, at_x - x, at_y - y));
                    // Saiu do sincronizador enquanto a página não respondia.
                    if follower.out.load(Relaxed) {
                        hold = None;
                        continue;
                    }
                }
                let (to, dx, dy) = match &hold {
                    Some((to, dx, dy)) if kind != "mouseWheel" => (Some(to.clone()), *dx, *dy),
                    _ => (None, 0.0, 0.0),
                };
                let to = to.as_deref().or(sid);
                let (x, y) = (x + dx, y + dy);
                if kind == "mousePressed" && (dx, dy) != (0.0, 0.0) {
                    let _ = f.cdp.send("Input.dispatchMouseEvent", json!({"type": "mouseMoved", "x": x, "y": y, "button": "none", "modifiers": ev["m"]}), to);
                }
                if kind == "mouseReleased" {
                    hold = None;
                }
                let mut p = json!({"type": kind, "x": x, "y": y, "button": button, "modifiers": ev["m"], "buttons": ev["bs"]});
                if matches!(kind, "mousePressed" | "mouseReleased") {
                    pressed = kind == "mousePressed";
                    p["clickCount"] = json!(ev["n"].as_i64().unwrap_or(1).max(1));
                }
                if kind == "mouseWheel" {
                    p["deltaX"] = ev["dx"].clone();
                    p["deltaY"] = ev["dy"].clone();
                }
                let _ = f.cdp.send("Input.dispatchMouseEvent", p, to);
            }
            Action::Key { down, ev, .. } => {
                let _ = f.cdp.send("Input.dispatchKeyEvent", key_event(&ev, down), sid);
            }
            Action::Text { text, .. } => type_text(&f, &page.session_id, &text),
            Action::Choose { selector, value, .. } => {
                if let Ok(at) = f.reach(&page.session_id, &selector).await {
                    // Sair do campo fecha a lista que o clique repetido abriu.
                    let _ = f.act(&at, &format!("choose({}, true)", json!(value))).await;
                }
            }
            Action::Navigate { url, .. } => {
                let _ = f.go(&page.session_id, &url);
            }
            Action::CloseTab { .. } => {
                // Nunca fecha a última aba: isso encerraria a janela toda.
                if pages.len() > 1 {
                    f.zone.pass(&page.session_id);
                    let _ = f.cdp.send("Target.closeTarget", json!({"targetId": page.target_id}), None);
                    // A próxima ação já conta sem ela, como na principal.
                    follower.orphans.lock().unwrap().push((page.target_id.clone(), Instant::now()));
                }
            }
            Action::Show { .. } => {
                let _ = f.cdp.send("Target.activateTarget", json!({"targetId": page.target_id}), None);
            }
            Action::Open | Action::LeaveTab { .. } => {}
        }
    }
}

/// Onde fica, nesta janela, o elemento em que se clicou na principal. `None` deixa valer a posição. Uma página
/// que ainda está abrindo ganha um tempo: cada janela pode ter uma internet diferente.
async fn land(f: &Session, page: &Page, x: f64, y: f64, ev: &Value) -> Option<(String, f64, f64)> {
    let selector = ev["s"].as_str()?;
    let started = Instant::now();
    loop {
        let waiting = f.is_loading(page) && started.elapsed() < Duration::from_secs(8);
        // Pronta e carregando ao mesmo tempo é a página antiga, que está para sair.
        if waiting && f.cdp.eval(&page.session_id, "document.readyState").await.is_ok_and(|s| s == "complete") {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        }
        let found = async {
            let mut at = f.reach(&page.session_id, selector).await?;
            let land = |at: &Place| format!("land({}, {}, {}, {})", x - at.x, y - at.y, ev["rx"], ev["ry"]);
            let mut v = f.act(&at, &land(&at)).await?;
            let moved = v["x"].as_f64().is_some_and(|to| (to - (x - at.x)).abs() > 0.5) || v["y"].as_f64().is_some_and(|to| (to - (y - at.y)).abs() > 0.5);
            // O quadro inteiro pode estar fora da tela, e mostrá-lo muda o canto dele. No Firefox não se sabe onde
            // o quadro está na página, e a coincidência não prova nada.
            let hidden = at.framed() && (moved || f.cdp.is_firefox());
            if hidden {
                f.act(&at, "show()").await?;
            }
            if hidden || v["rolled"] == true {
                // Até desenhar a página rolada, o navegador entrega o mouse a quem estava ali antes.
                tokio::time::sleep(Duration::from_millis(80)).await;
                at = f.reach(&page.session_id, selector).await?;
                v = f.act(&at, &land(&at)).await?;
            }
            anyhow::Ok(v["x"].as_f64().zip(v["y"].as_f64()).map(|(x, y)| (at.mouse, at.x + x, at.y + y)))
        };
        let found = found.await.ok().flatten();
        if found.is_some() || !waiting {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

fn key_event(ev: &Value, down: bool) -> Value {
    let key = ev["k"].as_str().unwrap_or("");
    let mut p = json!({
        "type": if down { "rawKeyDown" } else { "keyUp" },
        "key": key, "code": ev["c"], "windowsVirtualKeyCode": ev["v"], "modifiers": ev["m"],
    });
    if down && key == "Enter" {
        p["type"] = json!("keyDown");
        p["text"] = json!("\r");
    }
    if down {
        let command = match (ev["m"].as_i64(), key.to_lowercase().as_str()) {
            (Some(2), "a") => json!(["selectAll"]),
            // Só apaga: a área de transferência é uma para o computador, e nela tem de ficar o que a principal recortou. Sem nada
            // selecionado, `delete` não executa e a tecla recortaria do mesmo jeito; `useCSS`, que não muda nada, sempre executa.
            (Some(2), "x") | (Some(8), "delete") => json!(["useCSS", "delete"]),
            (Some(2), "z") => json!(["undo"]),
            (Some(2), "y") => json!(["redo"]),
            _ => return p,
        };
        p["commands"] = command;
    }
    p
}

/// Letras simples geram eventos de tecla, que alguns sites exigem; o resto entra como texto.
pub fn type_text(s: &Session, sid: &str, text: &str) {
    for c in text.chars() {
        let sent = if c.is_ascii_graphic() || c == ' ' {
            let mut p = json!({"type": "keyDown", "text": c.to_string(), "key": c.to_string()});
            if c.is_ascii_alphanumeric() {
                p["windowsVirtualKeyCode"] = json!(c.to_ascii_uppercase() as u32);
                p["code"] = json!(if c.is_ascii_digit() { format!("Digit{c}") } else { format!("Key{}", c.to_ascii_uppercase()) });
            }
            let _ = s.cdp.send("Input.dispatchKeyEvent", p.clone(), Some(sid));
            p["type"] = json!("keyUp");
            p.as_object_mut().unwrap().remove("text");
            s.cdp.send("Input.dispatchKeyEvent", p, Some(sid))
        } else {
            s.cdp.send("Input.insertText", json!({"text": c.to_string()}), Some(sid))
        };
        if sent.is_err() {
            return;
        }
    }
}

/// Digita como uma pessoa, com pausas irregulares, e só volta quando o navegador recebeu tudo.
pub async fn type_slowly(s: &Session, sid: &str, text: &str, delay_ms: u64) -> Result<()> {
    for c in text.chars().filter(|c| *c != '\r') {
        type_text(s, sid, c.encode_utf8(&mut [0; 4]));
        if delay_ms > 0 {
            tokio::time::sleep(Duration::from_millis(delay_ms / 2 + vars::random(delay_ms + 1))).await;
        }
    }
    s.cdp.eval(sid, "0").await.map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clique_em_iframe_usa_a_posicao_na_tela() {
        let (mut origin, mut size) = (None, (1.0, 1.0));
        let frame = json!({"t":"down","sx":350.0,"sy":400.0});
        assert!(translate(&frame, 0, &mut origin, &mut size).is_none(), "sem referência ainda");
        translate(&json!({"t":"move","sx":110.0,"sy":220.0,"x":10.0,"y":20.0,"w":1000.0,"h":500.0}), 0, &mut origin, &mut size);
        match translate(&frame, 0, &mut origin, &mut size) {
            Some(Action::Mouse { x, y, kind, .. }) => assert_eq!((x, y, kind), (0.25, 0.4, "mousePressed")),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn quem_saiu_do_passo() {
        let page = |url: &str| Page { target_id: url.into(), session_id: url.into(), url: url.into(), title: String::new(), opener: None, wanted: None, private: false, own_eco: None, eco: 0, resting: false, muted: false };
        let master = [page("https://loja.com/conta/1"), page("https://x.com/")];
        assert_eq!(difference(&master, 0, &[page("https://www.loja.com/conta/2"), page("about:blank")]), None);
        assert_eq!(difference(&master, 1, &[page("https://loja.com/"), page("https://y.com/")]).unwrap(), "está em y.com");
        assert_eq!(difference(&master, 0, &[page("https://loja.com/")]).unwrap(), "1 abas; a principal tem 2");
        let o = SyncOptions { keyboard: false, scroll: false, ..Default::default() };
        let mouse = |kind| Action::Mouse { page: 0, kind, x: 0.0, y: 0.0, ev: json!({}) };
        assert!(!allowed(&Action::Text { page: 0, text: "a".into() }, &o) && !allowed(&mouse("mouseWheel"), &o) && allowed(&mouse("mousePressed"), &o));
    }

    #[test]
    fn atalhos() {
        assert_eq!(key_event(&json!({"k":"a","m":2}), true)["commands"], json!(["selectAll"]));
        assert_eq!(key_event(&json!({"k":"Enter","m":0}), true)["text"], "\r");
        assert!(key_event(&json!({"k":"Tab","m":0}), true).get("text").is_none());
        // Recortar numa janela não pode trocar o que a principal recortou.
        for cut in [json!({"k":"x","m":2}), json!({"k":"Delete","m":8})] {
            assert_eq!(key_event(&cut, true)["commands"], json!(["useCSS", "delete"]));
        }
        assert!(key_event(&json!({"k":"Delete","m":0}), true).get("commands").is_none() && key_event(&json!({"k":"x","m":2}), false).get("commands").is_none());
    }

    #[test]
    fn aba_que_a_principal_fechou_sai_da_conta() {
        let page = |id: &str, by_page: bool| Page { target_id: id.into(), session_id: id.into(), url: String::new(), title: String::new(), opener: by_page.then(|| "a".into()), wanted: None, private: false, own_eco: None, eco: 0, resting: false, muted: false };
        let ids = |pages: &[Page]| pages.iter().map(|p| p.target_id.clone()).collect::<Vec<_>>();
        let behind = |pages: &[Page], index, left| left_behind(pages, index, left, &[]).map(|p| p.target_id.clone());
        let mut orphans = vec![];

        // A pessoa leu a página de um link e a fechou na principal: a daqui sobra, e a próxima aba toma o lugar dela.
        let mut open = vec![page("a", false), page("link", true)];
        assert_eq!(behind(&in_step(open.clone(), &mut orphans), 1, 1).as_deref(), Some("link"));
        orphans.push(("link".to_string(), Instant::now()));
        open.push(page("outro", true));
        assert_eq!(ids(&in_step(open.clone(), &mut orphans)), ["a", "outro"]);
        // Ctrl+T depois disso, e o segundo link fechado com a primeira órfã ainda aberta.
        open.push(page("nova", false));
        assert_eq!(behind(&in_step(open.clone(), &mut orphans), 1, 2).as_deref(), Some("outro"));
        orphans.push(("outro".to_string(), Instant::now()));
        assert_eq!(ids(&in_step(open.clone(), &mut orphans)), ["a", "nova"]);
        // As que fecharam são esquecidas.
        open.retain(|p| p.target_id != "link");
        in_step(open, &mut orphans);
        assert_eq!(orphans.len(), 1);

        // A janelinha daqui já se fechou sozinha: nada a deixar para trás, nem a aba que a pessoa abriu.
        assert_eq!(behind(&[page("a", false)], 1, 1), None);
        assert_eq!(behind(&[page("a", false), page("nova", false)], 1, 2), None);
        assert_eq!(behind(&[page("a", false), page("nova", false)], 1, 1), None);
        // A do link que "Igualar abas" abriu aqui não tem quem a abriu, e mesmo assim é ela que sobra.
        let matched = [page("a", false), page("igualada", false), page("nova", false)];
        assert_eq!(left_behind(&matched, 1, 2, &["igualada".to_string()]).map(|p| p.target_id.as_str()), Some("igualada"));
        assert!(left_behind(&matched, 2, 2, &["igualada".to_string()]).is_none(), "a aba da pessoa não sobra");
        // Já havia uma aba a mais, que a pessoa abriu aqui por um link.
        assert_eq!(behind(&[page("a", false), page("extra", true), page("link", true)], 1, 1), None);
        // Só restou ela: sem outra, a janela inteira fecharia.
        assert_eq!(behind(&[page("link", true)], 0, 0), None);
        // Ver a aba sobrando não depende de repetir abas.
        assert!(allowed(&Action::LeaveTab { page: 1, left: 1 }, &SyncOptions { tabs: false, ..Default::default() }));
    }
}
