//! Sincronizador: repete nas outras janelas o que o usuário faz na principal.

use crate::{
    bar::{self, Bubble, Click, Spot, Tap, Walk},
    cdp,
    games::{window_id, window_of},
    model::{AppEvent, SyncOptions},
    reach::{pick, Place, FIND},
    session::{FocusBy, Page, PageEvent, Session, SYNC_BINDING},
    sites, vars, ensure, t,
};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering::{Acquire, Relaxed, Release}},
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
/// O navegador ignora cliques num balão que acabou de aparecer.
const BUBBLE_READY: Duration = Duration::from_millis(700);
/// Quanto o balão de uma extensão pode demorar para abrir depois do clique.
const POPUP_OPENS: Duration = Duration::from_secs(4);
/// Quanto um item de menu pode demorar para copiar ou colar.
const COPIES: Duration = Duration::from_millis(400);

pub struct Sync {
    followers: Vec<Arc<Follower>>,
    task: tokio::task::JoinHandle<()>,
    watch: tokio::task::JoinHandle<()>,
    master: Arc<Session>,
    scripts: Vec<(String, Value)>,
    control: Arc<Control>,
    taps: mpsc::UnboundedSender<Tap>,
    /// Há um clique na principal que ainda não foi entendido.
    busy: Arc<AtomicBool>,
    /// `None` quando a janela principal não tem a barra do Chromium.
    _bar: Option<bar::Watch>,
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
    /// Os balões que se abriram aqui por um clique repetido.
    opened: Arc<Mutex<Vec<isize>>>,
    /// O último clique repetido na barra.
    pressed: Mutex<Option<Instant>>,
}

impl Follower {
    /// As abas que correspondem às da principal, na mesma ordem.
    fn pages(&self) -> Vec<Page> {
        in_step(self.session.pages(), &mut self.orphans.lock().unwrap())
    }

    /// Espera a quantidade de abas ser a que se quer. Devolve se foi.
    async fn comes_to(&self, limit: Duration, wanted: impl Fn(usize) -> bool) -> bool {
        let started = Instant::now();
        loop {
            if wanted(self.pages().len()) {
                return true;
            }
            if started.elapsed() > limit {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// Uma órfã passou do tempo e não se fechou.
    fn has_leftover(&self) -> bool {
        self.pages(); // esquece as que já fecharam
        self.orphans.lock().unwrap().iter().any(|(_, since)| since.elapsed() > ORPHAN_LIMIT)
    }

    /// O balão de extensão que corresponde ao da principal. Aqui ele pode abrir bem depois. `known`: a sessão do que já serviu.
    async fn popup(&self, wanted: &str, known: Option<&str>) -> Option<Page> {
        let id = |url: &str| url.split('/').nth(2).unwrap_or("").to_string();
        let (s, started) = (&self.session, Instant::now());
        let exact = |all: &[Page]| all.iter().find(|p| popup_key(&p.url) == wanted).cloned();
        let here = s.popups();
        if let Some(p) = exact(&here).or_else(|| here.iter().find(|p| Some(p.session_id.as_str()) == known).cloned()) {
            return Some(p);
        }
        while started.elapsed() < POPUP_OPENS && !s.cdp.is_firefox() {
            let all = s.find_popups().await.ok()?;
            // Outra página da mesma extensão pode ser o painel lateral dela: só vale se a certa não vier.
            let near = || all.iter().find(|p| id(&p.url) == id(wanted) && started.elapsed() > Duration::from_secs(1)).cloned();
            if let Some(p) = exact(&all).or_else(near) {
                return Some(p);
            }
            tokio::time::sleep(Duration::from_millis(120)).await;
        }
        None
    }

    /// Repete um clique na barra ou num balão do navegador. `stops`: era o botão de parar de carregar. `same`: `page` é mesmo a aba
    /// que corresponde à da principal. Devolve se deu.
    async fn press(&self, page: &Page, same: bool, mut spot: Spot, stops: bool, before: Vec<Bubble>, theirs: Option<Vec<(String, String)>>) -> bool {
        let (s, walk) = (&self.session, if stops { Some(Walk::Stop) } else { spot.walk() });
        // O botão age na aba que está à frente, e parar e recarregar são o mesmo.
        let apart = same && !spot.inside && s.active_page().await.is_ok_and(|p| p.target_id != page.target_id);
        if let Some(to) = walk.filter(|to| apart || *to == Walk::Stop || *to == Walk::Reload && s.is_busy(page)) {
            return s.walk(&page.session_id, to).await.is_ok();
        }
        if apart {
            let _ = s.cdp.call("Target.activateTarget", json!({"targetId": page.target_id}), None).await;
        }
        let mut twins = false;
        if let Some((theirs, mine)) = theirs.zip(if spot.is_extension() { s.extensions().await } else { None }) {
            twins = theirs.iter().map(|e| &e.0).eq(mine.iter().map(|e| &e.0));
            let id = spot.extension().and_then(|name| theirs.iter().find(|e| e.1 == name)).map(|e| &e.0);
            if let Some((_, name)) = mine.iter().find(|e| Some(&e.0) == id && !e.1.is_empty()) {
                spot = spot.renamed(name);
            }
        }
        let done = self.press_bar(page, spot, twins, before).await.unwrap_or_else(|e| {
            tracing::info!("clique na barra de {}: {e:#}", s.profile_id);
            false
        });
        match walk.filter(|_| !done) {
            Some(to) => s.walk(&page.session_id, to).await.is_ok(),
            None => done,
        }
    }

    async fn press_bar(&self, page: &Page, spot: Spot, twins: bool, before: Vec<Bubble>) -> Result<bool> {
        let s = &self.session;
        if s.cdp.is_firefox() || s.headless {
            return Ok(false);
        }
        let window = window_of(s, &page.target_id, &page.session_id).await?;
        if spot.inside {
            let last = *self.pressed.lock().unwrap();
            tokio::time::sleep(last.map_or(Duration::ZERO, |t| BUBBLE_READY.saturating_sub(t.elapsed()))).await;
        }
        let (mine, walks) = (self.opened.lock().unwrap().clone(), spot.walk().is_some());
        let had = tokio::task::spawn_blocking(move || bar::press(window, &spot, twins, &before, &mine)).await??;
        *self.pressed.lock().unwrap() = Some(Instant::now());
        let (Some(had), opened) = (had, self.opened.clone()) else { return Ok(false) };
        // Voltar e recarregar não abrem balão: o que aparecer é da página, como um pedido de permissão.
        if walks {
            return Ok(true);
        }
        tokio::spawn(async move {
            for _ in 0..10 {
                let now = bar::bubbles(window);
                {
                    let mut opened = opened.lock().unwrap();
                    opened.retain(|b| now.contains(b));
                    let new: Vec<_> = now.into_iter().filter(|b| !had.contains(b) && !opened.contains(b)).collect();
                    opened.extend(new);
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        });
        Ok(true)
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

/// Onde a pessoa agiu.
#[derive(Debug, Clone, PartialEq)]
enum At {
    /// A aba, pela posição.
    Tab(usize),
    /// O balão de uma extensão, pelo endereço.
    Popup(String),
}

/// O resto do endereço pode ser diferente em cada perfil.
fn popup_key(url: &str) -> String {
    url.split(['?', '#']).next().unwrap_or("").into()
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Folded {
    Menu,
    Balloon,
    /// O balão, sozinho, ao terminar.
    Itself,
}

#[derive(Debug, Clone)]
enum Action {
    /// Posição como fração da área da página, para janelas de tamanhos diferentes.
    Mouse { at: At, kind: &'static str, x: f64, y: f64, ev: Value },
    Key { at: At, down: bool, ev: Value },
    Text { at: At, text: String },
    /// A lista aberta de um campo de opções é do navegador, e o clique nela não chega à página.
    Choose { at: At, selector: String, value: String },
    /// Um botão da barra do navegador ou de um balão dela. `before`: os balões que a principal tinha. `extensions`: as
    /// dela, se é o de uma extensão. `stops`: era o botão de parar de carregar.
    Press { page: usize, spot: Spot, stops: bool, before: Vec<Bubble>, extensions: Option<Vec<(String, String)>> },
    /// Um menu, ou o balão aberto pelo clique na barra, se fechou na principal.
    Fold { page: usize, what: Folded },
    /// `again`: o item de menu que acabou de ser repetido já leva até lá.
    Navigate { page: usize, url: String, again: bool },
    Open,
    /// Nasceu uma aba que o clique repetido também pode ter aberto aqui. `count`: quantas ficaram na principal. `theirs`: é a página
    /// de uma extensão.
    Born { count: usize, theirs: bool },
    /// `left`: quantas sobraram na principal, se a extensão pode tê-la fechado aqui também.
    CloseTab { page: usize, left: Option<usize> },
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
        let followers: Vec<_> = followers.into_iter().map(|session| Arc::new(Follower { session, out: Default::default(), orphans: Default::default(), linked: Default::default(), focused: Default::default(), opened: Default::default(), pressed: Default::default() })).collect();
        let control = Arc::new(Control { options: RwLock::new(options), ..Default::default() });
        let (taps, touched) = mpsc::unbounded_channel();
        let (out, tapped) = mpsc::unbounded_channel();
        let busy = Arc::new(AtomicBool::new(false));
        // Acaba quando `taps` some, com o sincronizador.
        tokio::spawn(resolve(master.clone(), touched, out, busy.clone()));
        let bar = (!master.headless && !master.cdp.is_firefox()).then(|| bar::Watch::start(master.pid, taps.clone(), busy.clone()));
        let _bar = bar.and_then(|b| b.inspect_err(|e| tracing::warn!("cliques na barra: {e:#}")).ok());
        let task = tokio::spawn(run(master.clone(), followers.clone(), control.clone(), events, tapped, busy.clone()));
        let watch = tokio::spawn(watch(master.clone(), followers.clone(), control.clone(), app));
        Ok(Self { followers, task, watch, master, scripts, control, taps, busy, _bar })
    }

    /// Para os testes, que não mexem no mouse da pessoa: repete o clique que `act` fizer neste ponto da tela.
    #[doc(hidden)]
    pub async fn follow_click(&self, x: i32, y: i32, act: impl FnOnce() + Send + 'static) -> Result<()> {
        let (pid, taps, busy) = (self.master.pid, self.taps.clone(), self.busy.clone());
        tokio::task::spawn_blocking(move || {
            let (ears, mut finger) = (bar::Ears::new(pid)?, bar::Finger::default());
            ears.press(&mut finger, x, y, &taps, &busy);
            act();
            ears.release(&mut finger, x, y, &taps);
            Ok(())
        })
        .await?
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
        if paused {
            // Acompanhado, o balão de uma extensão não se fecharia ao clicar fora.
            self.followers.iter().for_each(|f| f.session.release_popups());
        }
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
            f.session.release_popups();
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
/// página, a de uma extensão ou uma de `linked`: as que a pessoa abriu nesta janela não são deixadas para trás.
fn left_behind<'a>(pages: &'a [Page], index: usize, left: usize, linked: &[String]) -> Option<&'a Page> {
    // Com a mesma quantidade, a janelinha daqui já se fechou sozinha. Com mais de uma a mais, a janela já estava diferente da
    // principal, e a que sobrou pode ser outra.
    let one_more = left > 0 && pages.len() == left + 1;
    pages.get(index..).filter(|_| one_more)?.iter().find(|p| p.opener.is_some() || p.url.starts_with("chrome-extension://") || linked.contains(&p.target_id))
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
        self.followers.iter().map(|f| &f.session).chain([&self.master]).for_each(|s| s.release_popups());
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

/// Acompanha o balão de extensão que o clique abrir na principal.
async fn seek_popup(master: Arc<Session>) {
    let (started, had) = (Instant::now(), master.popups());
    while started.elapsed() < POPUP_OPENS {
        let Ok(now) = master.find_popups().await else { return };
        let new: Vec<_> = now.into_iter().filter(|p| !had.iter().any(|h| h.target_id == p.target_id)).collect();
        for p in &new {
            // Sem isto, um balão que troca de página logo ao abrir levaria junto o que foi instalado na primeira.
            let _ = master.cdp.call("Page.enable", json!({}), Some(&p.session_id)).await;
            let _ = capture(&master, &p.session_id).await;
        }
        if !new.is_empty() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// O balão que um clique na barra abriu na principal.
struct Balloon {
    spot: Spot,
    window: isize,
    before: Vec<Bubble>,
    since: Instant,
    seen: bool,
    /// É o de uma extensão.
    popup: bool,
    /// A pessoa ou o app saiu dele.
    left: bool,
    /// O último clique dentro dele: um balão pode se fechar para outro abrir, como o menu das extensões.
    used: Option<Instant>,
    /// A aba que estava à frente.
    front: Option<String>,
}

impl Balloon {
    fn is_open(&self) -> bool {
        bar::bubbles(self.window).iter().any(|w| !self.before.iter().any(|b| b.window == *w))
    }

    /// Como ele se fechou. Sozinho, só o de uma extensão, ao terminar: nas outras janelas ela pode ainda não ter terminado.
    /// O mesmo item escolhido de novo num menu não fecha nada: é outro pedido.
    fn is_closed_by(&self, spot: &Spot) -> bool {
        self.seen && !spot.is_menu_item() && self.spot.is_same(spot)
    }

    fn folded(&self) -> Folded {
        if self.popup && !self.left { Folded::Itself } else { Folded::Balloon }
    }
}

/// Se é um item do menu de um botão que não se repete, como o de três pontos ou uma pasta de favoritos: as outras nem o abriram. `menu` e
/// `balloon`: há um aberto que elas também têm.
fn is_foreign(spot: &Spot, menu: bool, balloon: bool) -> bool {
    spot.inside && spot.menus > 0 && !menu && !balloon
}

/// Se é o segundo clique de um duplo em recarregar, que o navegador ignora; aqui ele viraria o de parar. `last` é o último que valeu.
fn reload_again(last: &mut Option<Instant>, now: Instant, double: Duration, stops: bool) -> bool {
    if last.is_some_and(|t| now.saturating_duration_since(t) < double) {
        return true;
    }
    *last = (!stops).then_some(now);
    false
}

/// O menu que o botão direito abre na página da principal: o clique repetido o abre também nas outras.
struct Menu {
    since: Instant,
    seen: bool,
    /// Há quantas conferências não está mais aberto.
    gone: u8,
}

/// Se o item de menu clicado na principal copiou, recortou ou colou, e a sessão da página que avisou que foi recortar. Os avisos lidos enquanto isso ficam em `waiting`.
async fn copies(click: &Click, events: &mut broadcast::Receiver<PageEvent>, waiting: &mut VecDeque<PageEvent>, control: &Control) -> (bool, Option<String>) {
    let started = Instant::now();
    loop {
        loop {
            match events.try_recv() {
                Ok(ev) => waiting.push_back(ev),
                Err(broadcast::error::TryRecvError::Lagged(_)) => control.leaving.store(0, Relaxed),
                Err(_) => break,
            }
        }
        let saw = |what: &str| {
            waiting.iter().find_map(|ev| match ev {
                PageEvent::Input { payload, session } if serde_json::from_str::<Value>(payload).is_ok_and(|v| v["t"] == what) => Some(session.clone()),
                _ => None,
            })
        };
        let cut = saw("cut");
        if click.has_copied() || cut.is_some() || saw("paste").is_some() {
            return (true, cut);
        }
        if started.elapsed() > COPIES {
            return (false, None);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// A aba vazia que a pessoa abre pelo `+` ou por Ctrl+T.
fn is_new_tab(url: &str) -> bool {
    url.is_empty() || url.starts_with("about:") || url.contains("://newtab") || url.contains("://new-tab-page") || url.contains("ntp.msn.com/edge/ntp")
}

/// A aba da principal na hora em que o botão do mouse desceu.
#[derive(Clone)]
struct Under {
    target: String,
    index: usize,
    /// Ainda carregava: o botão de recarregar era o de parar.
    busy: bool,
}

/// Junta a cada clique a aba em que ele começou. Fica à parte porque não pode esperar: ao soltar, uma extensão pode abrir outra aba
/// ou fechar aquela.
async fn resolve(master: Arc<Session>, mut taps: mpsc::UnboundedReceiver<Tap>, out: mpsc::UnboundedSender<(Tap, Option<Under>)>, busy: Arc<AtomicBool>) {
    let mut under = None;
    while let Some(tap) = taps.recv().await {
        match tap {
            Tap::Touch => {
                // Antes de perguntar qual é a da frente: até a resposta, o clique já pode ter posto a página para carregar.
                let pages: Vec<_> = master.pages().into_iter().map(|p| (master.is_busy(&p), p.target_id)).collect();
                let front = master.active_page().await.ok();
                under = front.and_then(|p| pages.iter().position(|x| x.1 == p.target_id)).map(|index| Under { index, busy: pages[index].0, target: pages[index].1.clone() });
            }
            // Só agora: quem vê isto desligado já tem o clique na fila.
            Tap::Done => busy.store(false, Release),
            tap => drop(out.send((tap, under.clone()))),
        }
    }
}

async fn run(master: Arc<Session>, followers: Vec<Arc<Follower>>, control: Arc<Control>, mut events: broadcast::Receiver<PageEvent>, mut taps: mpsc::UnboundedReceiver<(Tap, Option<Under>)>, busy: Arc<AtomicBool>) {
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
    let mut balloon: Option<Balloon> = None;
    let mut menu: Option<Menu> = None;
    let mut tick = tokio::time::interval(Duration::from_millis(250));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // Acabam junto com o sincronizador.
    let mut seeking = JoinSet::new();
    // Os últimos: clique que pode abrir ou fechar uma aba também nas outras, botão de novo apertado com o balão dele aberto, clique
    // em voltar ou avançar.
    let (mut pressed, mut again, mut walked) = (None::<Instant>, None::<Instant>, None::<Instant>);
    let mut reloaded: Option<Instant> = None;
    // O último clique num item do menu da página: pode ser o de voltar.
    let mut picked: Option<Instant> = None;
    // As abas que uma extensão abriu na principal.
    let mut theirs: HashSet<String> = HashSet::new();
    // Avisos já lidos, à espera da vez.
    let mut waiting = VecDeque::new();
    let (mut popup_origin, mut popup_size) = (None, (1.0, 1.0));
    let recent = |at: Option<Instant>, limit: u64| at.is_some_and(|t| t.elapsed() < Duration::from_secs(limit));
    let active = || !control.paused.load(Relaxed) && control.quiet.load(Relaxed) + control.leaving.load(Relaxed) == 0;
    let tell = |action: Action| {
        for (f, queue) in &queues {
            // O mesmo roteiro rodando nas duas janelas já faz tudo em cada uma; repetir faria em dobro.
            let twice = master.is_automated() && f.session.is_automated();
            // Quem saiu ainda recebe o que solta uma tecla ou um botão: pode ter saído com ele apertado.
            let up = matches!(action, Action::Key { down: false, .. } | Action::Mouse { kind: "mouseReleased", .. });
            if (up || !f.out.load(Relaxed)) && !twice {
                let _ = queue.send(action.clone());
            }
        }
    };
    loop {
        let next = async {
            match waiting.pop_front() {
                Some(ev) => Ok(ev),
                None => events.recv().await,
            }
        };
        let ev = tokio::select! {
            biased;
            Some((tap, under)) = taps.recv() => {
                let click = match tap {
                    Tap::Touch | Tap::Done => continue,
                    Tap::Click(c) => c,
                    Tap::Down(spot) => {
                        if let Some(b) = &mut balloon {
                            b.left = true;
                            again = spot.filter(|s| b.seen && b.spot.is_same(s)).map(|_| Instant::now());
                        }
                        continue;
                    }
                };
                again = None;
                let (options, walk) = (control.options.read().unwrap().clone(), click.spot.walk());
                if !active() || !(options.mouse || options.urls && walk.is_some()) {
                    continue;
                }
                if is_foreign(&click.spot, menu.is_some(), balloon.is_some()) {
                    continue;
                }
                if click.spot.is_menu_item() {
                    let of_page = menu.take().is_some();
                    // Copiar é só da principal: a área de transferência é uma para todas as janelas. O texto colado vai por outro caminho.
                    let (used, cut) = copies(&click, &mut events, &mut waiting, &control).await;
                    if used {
                        tell(Action::Fold { page: current, what: Folded::Menu });
                        for (sid, down) in cut.iter().filter(|_| options.keyboard).flat_map(|sid| [(sid, true), (sid, false)]) {
                            let popup = master.popups().into_iter().find(|p| p.session_id == *sid);
                            let at = popup.map_or(At::Tab(current), |p| At::Popup(popup_key(&p.url)));
                            tell(Action::Key { at, down, ev: json!({"k": "x", "c": "KeyX", "v": 88, "m": 2}) });
                        }
                        continue;
                    }
                    picked = of_page.then(Instant::now);
                }
                let Click { spot, window, before, .. } = click;
                // Clicar de novo no botão de um balão aberto só o fecha.
                if balloon.as_ref().is_some_and(|b| b.is_closed_by(&spot)) {
                    tokio::time::sleep(Duration::from_millis(300)).await;
                    if balloon.take_if(|b| !b.is_open()).is_some() {
                        tell(Action::Fold { page: current, what: Folded::Balloon });
                        continue;
                    }
                }
                let stops = walk == Some(Walk::Reload) && under.as_ref().is_some_and(|u| u.busy);
                if walk == Some(Walk::Reload) && reload_again(&mut reloaded, Instant::now(), bar::double_click(), stops) {
                    continue;
                }
                // A página que ainda abria quando a aba veio à frente não avisou: o botão agiria na aba errada.
                if let Some(u) = under.filter(|_| !spot.inside) {
                    // O clique fechou o da principal.
                    if menu.take().is_some() {
                        tell(Action::Fold { page: current, what: Folded::Menu });
                    }
                    current = u.index;
                    if options.tabs && front.as_ref().is_some_and(|f| *f != u.target) {
                        tell(Action::Show { page: current });
                    }
                    front = Some(u.target);
                }
                let extensions = if spot.is_extension() { master.extensions().await } else { None };
                tell(Action::Press { page: current, spot: spot.clone(), stops, before: before.clone(), extensions });
                if let Some(to) = walk {
                    walked = (to != Walk::Reload).then(Instant::now);
                    continue;
                }
                pressed = Some(Instant::now());
                match &mut balloon {
                    Some(b) if spot.inside => b.used = pressed,
                    _ => {
                        let popup = spot.is_extension();
                        balloon = Some(Balloon { spot, window, before, since: Instant::now(), seen: false, popup, left: false, used: None, front: front.clone() });
                    }
                }
                seeking.spawn(seek_popup(master.clone()));
                continue;
            }
            _ = tick.tick(), if balloon.is_some() || menu.is_some() => {
                // Com um clique por entender, o que se fechou pode ter sido por causa dele.
                if busy.load(Acquire) {
                    continue;
                }
                if let Some(m) = &mut menu {
                    if bar::has_menu(master.pid) {
                        (m.seen, m.gone) = (true, 0);
                    } else if m.seen {
                        m.gone += 1;
                    }
                    if m.gone > 1 && active() {
                        tell(Action::Fold { page: current, what: Folded::Menu });
                    }
                    if m.gone > 1 || !m.seen && m.since.elapsed() > Duration::from_secs(3) {
                        menu = None;
                    }
                }
                let Some(b) = &mut balloon else { continue };
                if b.is_open() {
                    b.seen = true;
                    b.popup |= !master.popups().is_empty();
                    // Acompanhado, o balão de uma extensão não se fecha mais sozinho ao trocar de aba.
                    if !master.popups().is_empty() && master.active_page().await.is_ok_and(|p| b.front.as_ref().is_some_and(|f| *f != p.target_id)) {
                        b.left = true;
                        let window = b.window;
                        let _ = tokio::task::spawn_blocking(move || bar::close(&bar::popups(window))).await;
                    }
                } else if b.seen && (recent(b.used, 2) || recent(again, 2)) {
                    continue;
                } else if b.seen {
                    let what = b.folded();
                    balloon = None;
                    if active() {
                        tell(Action::Fold { page: current, what });
                    }
                } else if b.since.elapsed() > POPUP_OPENS {
                    balloon = None;
                }
                continue;
            }
            ev = next => ev,
        };
        // O que um clique na barra faz pode ser avisado antes do próprio clique, que ainda está sendo entendido.
        if let Ok(PageEvent::Created { .. } | PageEvent::Closed { .. } | PageEvent::Url { .. }) = &ev {
            let started = Instant::now();
            while busy.load(Acquire) && started.elapsed() < Duration::from_secs(1) {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            if !taps.is_empty() {
                waiting.extend(ev.ok());
                waiting.rotate_right(1);
                continue;
            }
        }
        let ev = match ev {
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
                let Ok(mut v) = cdp::read(&payload) else { continue };
                if v["t"] == "nolink" {
                    links.pop();
                    continue;
                }
                let popup = master.popups().into_iter().find(|p| p.session_id == session);
                if popup.is_some() && v["t"] == "show" {
                    continue;
                }
                if let Some(page) = popup.clone().or_else(|| master.page_of(&session).map(|(_, p)| p)) {
                    if popup.is_none() {
                        if ["show", "down", "key", "text", "paste", "select", "wheel"].contains(&v["t"].as_str().unwrap_or("")) {
                            used = Some(page.target_id.clone());
                        }
                        current = master.pages().iter().position(|p| p.target_id == page.target_id).unwrap_or(current);
                    }
                    if let Some(path) = v["f"].as_array() {
                        let path: Vec<u64> = path.iter().filter_map(Value::as_u64).collect();
                        v["s"] = match master.name_frame(&page.session_id, &path).await {
                            Ok(name) => json!(format!("{name}{}", v["s"].as_str().unwrap_or(""))),
                            Err(_) if v["t"] == "select" => continue,
                            Err(_) => Value::Null, // o clique ainda vale pela posição
                        };
                    }
                }
                let action = match popup {
                    Some(p) => {
                        if v["t"] != "move" {
                            pressed = Some(Instant::now());
                        }
                        translate(&v, At::Popup(popup_key(&p.url)), &mut popup_origin, &mut popup_size)
                    }
                    None => translate(&v, At::Tab(current), &mut origin, &mut size),
                };
                match action {
                    Some(a) => a,
                    None => continue,
                }
            }
            PageEvent::Url { target } => {
                let pages = master.pages();
                let Some(i) = pages.iter().position(|p| p.target_id == target) else { continue };
                let (url, was_there) = typed.visit(&master, &pages[i]).await;
                // Voltar e avançar pela barra já foram repetidos.
                let done = was_there && recent(walked, 60);
                if was_there || url.is_some() {
                    walked = None;
                }
                match url.filter(|_| !done) {
                    Some(url) => Action::Navigate { page: i, url, again: was_there && picked.take().is_some_and(|t| t.elapsed() < Duration::from_secs(5)) },
                    None => continue,
                }
            }
            PageEvent::Created { target, by_page, born } => {
                let url = master.pages().into_iter().find(|p| p.target_id == target).map(|p| (p.session_id, p.url));
                if let Some((sid, _)) = &url {
                    let _ = capture(&master, sid).await;
                }
                let url = url.map(|(_, u)| u).unwrap_or_default();
                if ours.is_some_and(|(since, until)| (since..=until).contains(&born)) {
                    continue;
                }
                links.retain(|at| born.saturating_duration_since(*at) < LINK_OPENS);
                if links.pop().is_some() || by_page {
                    continue; // o clique repetido já abre a aba nas outras janelas
                }
                // A que uma extensão abre, as das outras janelas também abrem, se estão lá.
                let is_theirs = url.starts_with("chrome-extension://");
                if is_theirs {
                    theirs.insert(target.clone());
                }
                let count = master.pages().iter().position(|p| p.target_id == target).map_or(0, |i| i + 1);
                used = Some(target);
                if is_theirs || recent(pressed, 6) && !is_new_tab(&url) { Action::Born { count, theirs: is_theirs } } else { Action::Open }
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
            // Também a de uma extensão, como a que confirma um pedido.
            PageEvent::Closed { target, index, left, .. } if theirs.remove(&target) => Action::LeaveTab { page: index, left },
            PageEvent::Closed { index, left, .. } => Action::CloseTab { page: index, left: recent(pressed, 6).then_some(left) },
        };
        if matches!(&action, Action::Mouse { kind: "mouseReleased", ev, .. } if ev["b"] == 2) && !master.cdp.is_firefox() {
            menu = Some(Menu { since: Instant::now(), seen: false, gone: 0 });
        }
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
        let show = used.as_ref().filter(|u| front.as_ref().is_some_and(|f| f != *u) && !matches!(action, Action::Show { .. } | Action::Open | Action::Born { .. }));
        let show = show.map(|_| Action::Show { page: current }).filter(|a| allowed(a, &control.options.read().unwrap()));
        front = used.or(front);
        // Uma aba que ficou atrás por um instante só volta à frente sem que a página dela perceba: o Firefox demora a escondê-la.
        let back = match &action {
            Action::CloseTab { .. } | Action::LeaveTab { .. } => master.cdp.firefox_tabs().and_then(|order| master.pages().iter().position(|p| order.first() == Some(&p.target_id))),
            _ => None,
        };
        let back = back.map(|page| Action::Show { page }).filter(|a| allowed(a, &control.options.read().unwrap()));
        [show, Some(action), back].into_iter().flatten().for_each(tell);
    }
}

fn allowed(action: &Action, o: &SyncOptions) -> bool {
    match action {
        Action::Mouse { kind: "mouseWheel", .. } => o.scroll,
        Action::Mouse { .. } => o.mouse,
        Action::Key { .. } | Action::Text { .. } => o.keyboard,
        Action::Choose { .. } => o.mouse || o.keyboard,
        Action::Navigate { .. } => o.urls,
        Action::Open | Action::Born { .. } | Action::CloseTab { .. } | Action::Show { .. } => o.tabs,
        Action::Press { .. } => o.mouse,
        Action::Fold { .. } => true,
        // O clique repetido abriu a aba com ou sem `tabs`, e a posição das outras depende de saber que ela sobrou.
        Action::LeaveTab { .. } => true,
    }
}

/// Endereços que o usuário digitou ou abriu dos favoritos. Redirecionamentos ficam de fora: podem
/// levar o código de login de uma conta para as outras.
#[derive(Default)]
pub(crate) struct Typed(HashMap<String, Past>);

/// O que já se viu do histórico de uma aba.
#[derive(Default)]
struct Past {
    typed: Option<(Value, String)>,
    entry: i64,
    /// A entrada mais nova: as novas recebem sempre um número maior.
    newest: i64,
}

impl Past {
    /// O endereço digitado, se é um pedido novo, e se a página é uma que já estava no histórico.
    fn visit(&mut self, h: &Value) -> Option<(Option<String>, bool)> {
        let (entries, at) = (h["entries"].as_array()?, h["currentIndex"].as_u64()? as usize);
        let entry = entries.get(at)?;
        let id = entry["id"].as_i64().unwrap_or(0);
        let was_there = id != 0 && id != self.entry && (id <= self.newest || at + 1 < entries.len());
        self.entry = id;
        self.newest = entries.iter().filter_map(|e| e["id"].as_i64()).max().unwrap_or(0).max(self.newest);
        let typed = ["typed", "address_bar", "auto_bookmark", "generated", "keyword"].contains(&entry["transitionType"].as_str()?);
        let url = entry["userTypedURL"].as_str().filter(|u| typed && u.contains("://")).and_then(|url| {
            let now = Some((entry["id"].clone(), url.to_string()));
            let before = std::mem::replace(&mut self.typed, now.clone());
            // O Firefox não numera as entradas, mas já esquece o que foi digitado quando a página troca o endereço.
            (id == 0 || before != now).then(|| url.to_string())
        });
        Some((url, was_there))
    }
}

impl Typed {
    /// `None` também quando é o mesmo pedido de antes: mapas e filtros trocam o endereço da página sem
    /// que ela deixe de ter vindo do que foi digitado.
    pub async fn new_url(&mut self, s: &Session, page: &Page) -> Option<String> {
        self.visit(s, page).await.0
    }

    async fn visit(&mut self, s: &Session, page: &Page) -> (Option<String>, bool) {
        let Ok(h) = s.cdp.call("Page.getNavigationHistory", json!({}), Some(&page.session_id)).await else { return (None, false) };
        self.0.entry(page.target_id.clone()).or_default().visit(&h).unwrap_or_default()
    }
}

fn translate(v: &Value, at: At, origin: &mut Option<(f64, f64)>, size: &mut (f64, f64)) -> Option<Action> {
    let f = |k: &str| v[k].as_f64();
    let kind = match v["t"].as_str()? {
        "move" => "mouseMoved",
        "down" => "mousePressed",
        "up" => "mouseReleased",
        "wheel" => "mouseWheel",
        "key" => return Some(Action::Key { at, down: true, ev: v.clone() }),
        "keyup" => return Some(Action::Key { at, down: false, ev: v.clone() }),
        "text" | "paste" => return v["s"].as_str().filter(|s| !s.is_empty()).map(|s| Action::Text { at, text: s.to_string() }),
        "select" => return Some(Action::Choose { at, selector: v["s"].as_str()?.into(), value: v["v"].as_str()?.into() }),
        "show" => return if let At::Tab(page) = at { Some(Action::Show { page }) } else { None },
        _ => return None,
    };
    let (sx, sy) = (f("sx")?, f("sy")?);
    if let (Some(x), Some(y), Some(w), Some(h)) = (f("x"), f("y"), f("w"), f("h")) {
        *origin = Some((sx - x, sy - y));
        *size = (w.max(1.0), h.max(1.0));
    }
    let (ox, oy) = (*origin)?;
    Some(Action::Mouse { at, kind, x: (sx - ox) / size.0, y: (sy - oy) / size.1, ev: v.clone() })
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
    // As teclas apertadas nesta janela.
    let mut keys = HashSet::new();
    // Se o último clique na barra foi repetido aqui.
    let mut done = false;
    // O balão que não abriu aqui: o resto do que for feito nele também não é repetido. Vazio: nenhum abre.
    let mut absent: Option<String> = None;
    // O balão da principal e a sessão do que serviu aqui, que pode ter outra página da mesma extensão.
    let mut near: Option<(String, String)> = None;
    // O último balão que já está do tamanho certo.
    let mut ready: Option<String> = None;
    // Desliga quem ainda espera um balão atrasado para fechá-lo.
    let mut late = Arc::new(AtomicBool::new(false));
    while let Some(action) = rx.recv().await {
        if f.cdp.is_closed() {
            return;
        }
        // Só o começo de cada gesto espera: soltar o botão ou mover o mouse segue o ritmo da principal.
        if matches!(action, Action::Mouse { kind: "mousePressed", .. } | Action::Key { down: true, .. } | Action::Text { .. } | Action::Navigate { .. } | Action::Press { .. }) {
            let (min, max) = { let o = control.options.read().unwrap(); (o.delay_min_ms, o.delay_max_ms) };
            if max > 0 {
                tokio::time::sleep(Duration::from_millis(min + vars::random(max - min + 1))).await;
            }
        }
        // Fora do sincronizador só passa o que solta uma tecla ou um botão ainda apertado aqui.
        let frees = match &action {
            Action::Key { down: false, ev, .. } => keys.remove(&ev["c"].to_string()),
            Action::Mouse { kind: "mouseReleased", .. } => pressed,
            _ => false,
        };
        let out = follower.out.load(Relaxed);
        if out && !frees {
            continue;
        }
        if matches!(action, Action::Mouse { kind: "mouseReleased", .. } | Action::Key { down: true, .. }) {
            acted = Some(Instant::now());
        }
        let at = match &action {
            Action::Mouse { at, .. } | Action::Key { at, .. } | Action::Text { at, .. } | Action::Choose { at, .. } => at.clone(),
            Action::CloseTab { left: Some(left), .. } if done && follower.comes_to(Duration::from_millis(1500), |n| n <= *left).await => continue,
            Action::Press { page, .. } | Action::Fold { page, .. } | Action::Navigate { page, .. } | Action::CloseTab { page, .. } | Action::Show { page } => At::Tab(*page),
            Action::Born { count, theirs } if (done || *theirs) && follower.comes_to(Duration::from_secs(if done { 4 } else { 2 }), |n| n >= *count).await => continue,
            Action::Open | Action::Born { .. } => {
                // Só volta com a aba na lista: senão a próxima ação cairia na aba errada.
                if let Ok(id) = f.open_tab("about:blank", json!({})).await {
                    // No lugar da que uma extensão abriu na principal: sai quando aquela se fechar.
                    if matches!(action, Action::Born { theirs: true, .. }) {
                        follower.linked.lock().unwrap().push(id);
                    }
                }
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
        let page = match &at {
            // Para achar a barra, qualquer aba da janela serve.
            At::Tab(i) => pages.get(*i).or(pages.last().filter(|_| matches!(action, Action::Press { .. } | Action::Fold { .. }))).cloned(),
            At::Popup(key) if absent.as_ref().is_some_and(|a| a.is_empty() || a == key) => None,
            At::Popup(key) => {
                let known = near.as_ref().filter(|(k, _)| k == key).map(|(_, sid)| sid.as_str());
                let found = follower.popup(key, known).await;
                near = found.as_ref().map(|p| (key.clone(), p.session_id.clone()));
                if let Some(p) = found.as_ref().filter(|p| ready.as_ref() != Some(&p.session_id)) {
                    grown(&f, &p.session_id).await;
                    ready = Some(p.session_id.clone());
                }
                absent = found.is_none().then(|| key.clone());
                // Saiu, ou pausou, enquanto ele abria.
                if follower.out.load(Relaxed) || control.paused.load(Relaxed) {
                    f.release_popups();
                }
                found
            }
        };
        let Some(page) = &page else { continue };
        let sid = Some(page.session_id.as_str());
        match &action {
            Action::Press { page: at, spot, stops, before, extensions } => {
                late.store(true, Relaxed);
                let same = pages.get(*at).is_some_and(|p| p.target_id == page.target_id);
                let ok = follower.press(page, same, spot.clone(), *stops, before.clone(), extensions.clone()).await;
                if spot.walk().is_none() {
                    done = ok;
                    absent = (!ok).then(String::new);
                }
                continue;
            }
            Action::Fold { what, .. } => {
                let Ok(window) = window_of(&f, &page.target_id, &page.session_id).await else { continue };
                if f.cdp.is_firefox() {
                    continue;
                }
                let mine = follower.opened.lock().unwrap().clone();
                if *what == Folded::Menu {
                    bar::fold(window, &[]);
                } else if *what == Folded::Itself {
                    // Nesta conta ele pode ainda não ter terminado o que se pediu.
                    closing.spawn(async move {
                        let open = tokio::task::spawn_blocking(move || bar::popups(window)).await.unwrap_or_default();
                        tokio::time::sleep(ORPHAN_LIMIT).await;
                        bar::close(&bar::bubbles(window).into_iter().filter(|b| open.contains(b) || mine.contains(b)).collect::<Vec<_>>());
                    });
                } else {
                    bar::fold(window, &mine);
                    // O de uma extensão pode ainda estar para aparecer aqui.
                    late = Arc::new(AtomicBool::new(false));
                    let stop = late.clone();
                    closing.spawn_blocking(move || {
                        for _ in 0..15 {
                            std::thread::sleep(Duration::from_millis(100));
                            let open = bar::popups(window);
                            if stop.load(Relaxed) {
                                return;
                            }
                            bar::close(&open);
                        }
                    });
                }
                continue;
            }
            _ => {}
        }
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
                    hold = land(&f, page, matches!(at, At::Popup(_)), x, y, &ev).await.map(|(to, at_x, at_y)| (to, at_x - x, at_y - y));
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
                if down {
                    keys.insert(ev["c"].to_string());
                }
                let _ = f.cdp.send("Input.dispatchKeyEvent", key_event(&ev, down), sid);
            }
            Action::Text { text, .. } => type_text(&f, &page.session_id, &text),
            Action::Choose { selector, value, .. } => {
                if let Ok(at) = f.reach(&page.session_id, &selector).await {
                    // Sair do campo fecha a lista que o clique repetido abriu.
                    let _ = f.act(&at, &format!("choose({}, true)", json!(value))).await;
                }
            }
            Action::Navigate { url, again, .. } => {
                // O item de voltar do menu, repetido aqui, já leva até lá.
                if !(again && done && comes_back(&f, &page.session_id, &url).await) {
                    let _ = f.go(&page.session_id, &url);
                }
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
            Action::Open | Action::Born { .. } | Action::LeaveTab { .. } | Action::Press { .. } | Action::Fold { .. } => {}
        }
    }
}

/// Espera a aba voltar sozinha a um endereço digitado. Devolve se voltou.
async fn comes_back(f: &Session, sid: &str, url: &str) -> bool {
    let started = Instant::now();
    while started.elapsed() < Duration::from_secs(2) {
        let Ok(h) = f.cdp.call("Page.getNavigationHistory", json!({}), Some(sid)).await else { return false };
        let now = h["currentIndex"].as_u64().and_then(|i| h["entries"][i as usize]["userTypedURL"].as_str());
        if now == Some(url) {
            return true;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    false
}

/// Um balão de extensão nasce minúsculo e cresce com o que tem dentro: até lá, um clique cairia fora dele.
async fn grown(f: &Session, sid: &str) {
    let (started, mut last) = (Instant::now(), Value::Null);
    while started.elapsed() < Duration::from_secs(3) {
        let now = f.cdp.eval(sid, "document.readyState === 'complete' && [innerWidth, innerHeight].join()").await.unwrap_or_default();
        if now.is_string() && now == last {
            return;
        }
        last = now;
        tokio::time::sleep(Duration::from_millis(80)).await;
    }
}

/// Onde fica, nesta janela, o elemento em que se clicou na principal. `None` deixa valer a posição. Uma página
/// que ainda está abrindo ganha um tempo: cada janela pode ter uma internet diferente. Um balão de extensão se monta aos poucos.
async fn land(f: &Session, page: &Page, popup: bool, x: f64, y: f64, ev: &Value) -> Option<(String, f64, f64)> {
    let selector = ev["s"].as_str()?;
    let started = Instant::now();
    loop {
        let waiting = (popup || f.is_loading(page)) && started.elapsed() < Duration::from_secs(if popup { 3 } else { 8 });
        // Pronta e carregando ao mesmo tempo é a página antiga, que está para sair.
        if waiting && !popup && f.cdp.eval(&page.session_id, "document.readyState").await.is_ok_and(|s| s == "complete") {
            tokio::time::sleep(Duration::from_millis(50)).await;
            continue;
        }
        let found = async {
            let mut at = f.reach(&page.session_id, selector).await?;
            let land = |at: &Place| { let (x, y) = at.within(x, y); format!("land({x}, {y}, {}, {})", ev["rx"], ev["ry"]) };
            let mut v = f.act(&at, &land(&at)).await?;
            let (same_x, same_y) = at.within(x, y);
            let moved = v["x"].as_f64().is_some_and(|to| (to - same_x).abs() > 0.5) || v["y"].as_f64().is_some_and(|to| (to - same_y).abs() > 0.5);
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
            anyhow::Ok(v["x"].as_f64().zip(v["y"].as_f64()).map(|(x, y)| { let (x, y) = at.out(x, y); (at.mouse, x, y) }))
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
    use crate::{cdp::{self, fake::Browser}, session::fake};

    #[test]
    fn o_que_ja_estava_no_historico() {
        let entry = |id: i64, url: &str| json!({"id": id, "transitionType": if url.is_empty() { "link" } else { "typed" }, "userTypedURL": url});
        let at = |index: usize, entries: &[Value]| json!({"currentIndex": index, "entries": entries});
        let (a, b, link, c) = (entry(1, "https://a.com/"), entry(2, "https://b.com/"), entry(3, ""), entry(4, "https://c.com/"));
        let some = |url: &str, was_there: bool| Some((Some(url.to_string()), was_there));
        let mut p = Past::default();
        assert_eq!(p.visit(&at(0, std::slice::from_ref(&a))), some("https://a.com/", false));
        assert_eq!(p.visit(&at(1, &[a.clone(), b.clone()])), some("https://b.com/", false));
        // A página troca o próprio endereço: não é outro pedido.
        assert_eq!(p.visit(&at(1, &[a.clone(), b.clone()])), Some((None, false)));
        assert_eq!(p.visit(&at(2, &[a.clone(), b.clone(), link.clone()])), Some((None, false)));
        // Voltar, voltar de novo e avançar.
        assert!(p.visit(&at(1, &[a.clone(), b.clone(), link.clone()])).unwrap().1);
        assert_eq!(p.visit(&at(0, &[a.clone(), b.clone(), link.clone()])), some("https://a.com/", true));
        assert_eq!(p.visit(&at(2, &[a.clone(), b, link])), Some((None, true)));
        // Um endereço novo, mesmo logo depois de voltar.
        assert_eq!(p.visit(&at(1, &[a.clone(), c.clone()])), some("https://c.com/", false));
        // Sem ter visto o começo, o que vem depois na lista mostra que se voltou.
        assert_eq!(Past::default().visit(&at(0, &[a, c])), some("https://a.com/", true));
        // O Firefox não numera.
        let fox = json!({"currentIndex": 0, "entries": [{"transitionType": "typed", "userTypedURL": "https://a.com/"}]});
        let mut p = Past::default();
        assert_eq!((p.visit(&fox), p.visit(&fox)), (some("https://a.com/", false), some("https://a.com/", false)));
    }

    #[tokio::test]
    async fn copiar_pelo_menu_nao_se_repete() {
        let (tx, mut events) = broadcast::channel(8);
        let (click, control) = (Click::on("MenuItemView"), Control::default());
        let say = |t: &str| { let _ = tx.send(PageEvent::Input { session: "a".into(), payload: json!({"t": t}).to_string() }); };
        for (what, answer) in [("cut", (true, Some("a".into()))), ("paste", (true, None)), ("move", (false, None))] {
            let mut waiting = VecDeque::new();
            say("down");
            say(what);
            assert_eq!(copies(&click, &mut events, &mut waiting, &control).await, answer, "{what}");
            assert_eq!(waiting.len(), 2, "os avisos lidos continuam na fila");
        }
    }

    #[test]
    fn clique_em_iframe_usa_a_posicao_na_tela() {
        let (mut origin, mut size) = (None, (1.0, 1.0));
        let frame = json!({"t":"down","sx":350.0,"sy":400.0});
        assert!(translate(&frame, At::Tab(0), &mut origin, &mut size).is_none(), "sem referência ainda");
        translate(&json!({"t":"move","sx":110.0,"sy":220.0,"x":10.0,"y":20.0,"w":1000.0,"h":500.0}), At::Tab(0), &mut origin, &mut size);
        match translate(&frame, At::Tab(0), &mut origin, &mut size) {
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
        let mouse = |kind| Action::Mouse { at: At::Tab(0), kind, x: 0.0, y: 0.0, ev: json!({}) };
        assert!(!allowed(&Action::Text { at: At::Tab(0), text: "a".into() }, &o) && !allowed(&mouse("mouseWheel"), &o) && allowed(&mouse("mousePressed"), &o));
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

    /// Uma janela com um navegador de mentira, que só conta o tamanho da página.
    async fn window() -> (Browser, Arc<Session>) {
        let size = json!({"cssLayoutViewport": {"clientWidth": 1000, "clientHeight": 500}});
        let (browser, cdp, _) = cdp::fake::open(move |ask| (ask["method"] == "Page.getLayoutMetrics").then(|| size.clone())).await;
        (browser, fake::session(cdp, "".as_ref(), vec![fake::page("a", "https://a.com/", None)]).0)
    }

    fn follower(session: Arc<Session>) -> Arc<Follower> {
        Arc::new(Follower { session, out: Default::default(), orphans: Default::default(), linked: Default::default(), focused: Default::default(), opened: Default::default(), pressed: Default::default() })
    }

    /// Uma tecla apertada na principal. Só volta depois de o sincronizador ter decidido o que fazer com ela.
    async fn press(events: &broadcast::Sender<PageEvent>, key: &str) {
        events.send(PageEvent::Input { session: "a".into(), payload: json!({"t": "key", "k": key, "c": key, "m": 0}).to_string() }).unwrap();
        read(events).await;
    }

    async fn read(events: &broadcast::Sender<PageEvent>) {
        while !events.is_empty() {
            tokio::task::yield_now().await;
        }
    }

    /// As próximas teclas que chegaram à outra janela.
    async fn next_keys<const N: usize>(browser: &mut Browser) -> [String; N] {
        let mut keys = [const { String::new() }; N];
        for key in &mut keys {
            while key.is_empty() {
                let ask = browser.next().await;
                if ask["method"] == "Input.dispatchKeyEvent" {
                    *key = ask["params"]["key"].as_str().unwrap().into();
                }
            }
        }
        keys
    }

    /// O roteiro já clica em cada uma das duas, e o sincronizador clicava de novo na segunda.
    #[tokio::test]
    async fn roteiro_nas_duas_janelas_nao_e_repetido() {
        let ((_one, master), (mut two, other)) = (window().await, window().await);
        let (f, (_taps, tapped)) = (follower(other.clone()), mpsc::unbounded_channel());
        let running = tokio::spawn(run(master.clone(), vec![f.clone()], Default::default(), master.events.subscribe(), tapped, Default::default()));
        press(&master.events, "nenhum roteiro").await;
        let first = master.automate();
        press(&master.events, "só na principal").await;
        let second = other.automate();
        press(&master.events, "nas duas").await;
        drop(first);
        press(&master.events, "só na outra").await;
        drop(second);
        f.out.store(true, Relaxed);
        press(&master.events, "fora do sincronizador").await;
        f.out.store(false, Relaxed);
        press(&master.events, "de volta").await;
        assert_eq!(next_keys(&mut two).await, ["nenhum roteiro", "só na principal", "só na outra", "de volta"]);
        running.abort();
    }

    /// O que soltava a tecla nem chegava à fila de quem tinha saído, e ela ficava apertada lá para sempre.
    #[tokio::test]
    async fn tecla_apertada_ao_sair_e_solta() {
        let ((_one, master), (mut two, other), (_taps, tapped)) = (window().await, window().await, mpsc::unbounded_channel());
        let f = follower(other);
        let running = tokio::spawn(run(master.clone(), vec![f.clone()], Default::default(), master.events.subscribe(), tapped, Default::default()));
        let up = async |key: &str| {
            master.events.send(PageEvent::Input { session: "a".into(), payload: json!({"t": "keyup", "k": key, "c": key, "m": 0}).to_string() }).unwrap();
            read(&master.events).await;
        };
        press(&master.events, "w").await;
        assert_eq!(next_keys(&mut two).await, ["w"]);
        f.out.store(true, Relaxed);
        // As teclas de depois não são para ela, nem ao soltar.
        press(&master.events, "x").await;
        up("x").await;
        up("w").await;
        assert_eq!(next_keys(&mut two).await, ["w"], "soltou a tecla");
        f.out.store(false, Relaxed);
        press(&master.events, "y").await;
        assert_eq!(next_keys(&mut two).await, ["y"]);
        running.abort();
    }

    /// Voltar pelo menu da página duas vezes seguidas só voltava uma nas outras janelas: a segunda parecia fechar um balão.
    #[test]
    fn o_mesmo_item_do_menu_vale_de_novo() {
        let on = |class: &str| Balloon { spot: Click::on(class).spot, window: 0, before: vec![], since: Instant::now(), seen: true, popup: false, left: false, used: None, front: None };
        assert!(on("ToolbarActionView").is_closed_by(&Click::on("ToolbarActionView").spot), "o botão de um balão aberto só o fecha");
        assert!(!on("MenuItemView").is_closed_by(&Click::on("MenuItemView").spot));
    }

    /// Tirada com o botão apertado, ela ficava com ele preso; ou então recebia também os cliques que ainda estavam na fila.
    #[tokio::test]
    async fn quem_saiu_so_recebe_o_que_solta() {
        let (mut browser, session) = window().await;
        let (f, (queue, waiting)) = (follower(session.clone()), mpsc::unbounded_channel());
        let following = tokio::spawn(follow(f.clone(), Default::default(), waiting));
        let mouse = |kind, b: i64| Action::Mouse { at: At::Tab(0), kind, x: 0.5, y: 0.5, ev: json!({"b": b, "bs": 1, "n": 1, "m": 0}) };
        let key = |down, k: &str| Action::Key { at: At::Tab(0), down, ev: json!({"k": k, "c": k, "m": 0}) };
        let input = |all: Vec<Value>| {
            let all = all.into_iter().filter(|a| !["Page.getLayoutMetrics", "Emulation.setFocusEmulationEnabled"].contains(&a["method"].as_str().unwrap()));
            all.map(|a| format!("{} {}", a["params"]["type"].as_str().or(a["method"].as_str()).unwrap(), a["params"]["key"].as_str().or(a["params"]["button"].as_str()).unwrap_or(""))).collect::<Vec<_>>()
        };
        for a in [mouse("mousePressed", 0), key(true, "w")] {
            queue.send(a).unwrap();
        }
        // Só sai depois de as duas terem chegado.
        let mut before = vec![];
        while before.last().is_none_or(|a: &Value| a["method"] != "Input.dispatchKeyEvent") {
            before.push(browser.next().await);
        }
        assert_eq!(input(before), ["mousePressed left", "rawKeyDown w"]);
        f.out.store(true, Relaxed);
        let at = At::Tab(0);
        for a in [
            mouse("mouseMoved", 0), mouse("mouseWheel", 0), key(true, "x"), Action::Text { at: at.clone(), text: "oi".into() }, Action::Choose { at, selector: "#s".into(), value: "1".into() },
            mouse("mouseReleased", 0), mouse("mouseReleased", 0), mouse("mousePressed", 0), mouse("mouseReleased", 0), Action::Navigate { page: 0, url: "https://b.com/".into(), again: false }, Action::Open, Action::Show { page: 0 }, key(false, "w"),
        ] {
            queue.send(a).unwrap();
        }
        drop(queue);
        following.await.unwrap();
        assert_eq!(input(browser.so_far(&session.cdp).await), ["mouseReleased left", "keyUp w"]);
    }

    /// O aviso de que o app terminou de agir podia se perder, e nada mais era repetido até religar o sincronizador.
    #[tokio::test]
    async fn o_sincronizador_nao_fica_calado_para_sempre() {
        let ((_one, master), (mut two, other), (_taps, tapped)) = (window().await, window().await, mpsc::unbounded_channel());
        let (control, (events, heard)) = (Arc::new(Control::default()), broadcast::channel(4));
        let running = tokio::spawn(run(master, vec![follower(other)], control.clone(), heard, tapped, Default::default()));
        let quiet = |to: &broadcast::Sender<PageEvent>| {
            control.quiet.fetch_add(1, Relaxed);
            Quiet(control.clone(), to.clone(), Instant::now())
        };
        let app = quiet(&events);
        press(&events, "do app").await;
        drop(app);
        press(&events, "depois do app").await;
        // O app pode estar agindo por dois pedidos ao mesmo tempo.
        let (first, second) = (quiet(&events), quiet(&events));
        drop(first);
        press(&events, "do segundo").await;
        drop(second);
        press(&events, "depois dos dois").await;
        assert_eq!(next_keys(&mut two).await, ["depois do app", "depois dos dois"]);
        // Ninguém ouviu que ele terminou.
        let (nobody, _) = broadcast::channel(1);
        drop(quiet(&nobody));
        press(&events, "depois de ninguém ouvir").await;
        assert_eq!(next_keys(&mut two).await, ["depois de ninguém ouvir"]);
        // Avisos demais, e o do fim se perdeu.
        let flood = || (0..5).for_each(|_| drop(events.send(PageEvent::Title)));
        drop(quiet(&events));
        flood();
        press(&events, "depois de perder avisos").await;
        assert_eq!(next_keys(&mut two).await, ["depois de perder avisos"]);
        // O mesmo, com os avisos lidos por um clique num item de menu.
        let mut heard = events.subscribe();
        drop(quiet(&events));
        flood();
        running.abort();
        copies(&Click::on("MenuItemView"), &mut heard, &mut VecDeque::new(), &control).await;
        assert_eq!(control.quiet.load(Relaxed) + control.leaving.load(Relaxed), 0);
    }

    /// O balão de um login se fecha sozinho na principal quando termina, e levava o das outras no meio do login delas.
    #[test]
    fn balao_que_se_fecha_sozinho_da_tempo_aos_outros() {
        let folded = |popup, left| Balloon { spot: Click::on("ToolbarActionView").spot, window: 0, before: vec![], since: Instant::now(), seen: true, popup, left, used: None, front: None }.folded();
        assert_eq!(folded(true, false), Folded::Itself);
        assert_eq!(folded(true, true), Folded::Balloon, "a pessoa clicou fora dele");
        assert_eq!([folded(false, false), folded(false, true)], [Folded::Balloon; 2], "os do navegador não têm o que terminar");
    }

    /// O item de um menu que só a principal abriu era procurado na barra das outras, e outro botão era apertado.
    #[test]
    fn item_de_um_menu_que_nao_se_repete_fica_so_na_principal() {
        let item = Click::on("MenuItemView").spot;
        let but = |change: fn(&mut Spot)| { let mut s = item.clone(); change(&mut s); s };
        assert!(is_foreign(&item, false, false));
        assert!(!is_foreign(&item, true, false), "o do botão direito, que elas também abriram");
        assert!(!is_foreign(&item, false, true), "o de um balão que elas também têm");
        // Um botão da barra vale mesmo com um menu desses aberto, e o de um balão que não é menu também.
        assert!(!is_foreign(&but(|s| s.inside = false), false, false));
        assert!(!is_foreign(&but(|s| s.menus = 0), false, false));
    }

    /// Nas outras, o segundo clique caía no botão de parar, e a página ficava em branco.
    #[test]
    fn duplo_clique_em_recarregar_nao_vira_parar() {
        let (mut last, start, double) = (None, Instant::now(), Duration::from_millis(500));
        let mut again = |ms, stops| reload_again(&mut last, start + Duration::from_millis(ms), double, stops);
        assert!(!again(0, false), "o primeiro recarrega");
        assert!(again(200, true) && again(499, false), "o botão já é o de parar, mas a pessoa só quis recarregar");
        assert!(!again(900, true), "um clique à parte é mesmo para parar");
        assert!(!again(1000, false), "e recarregar logo depois de parar vale");
        assert!(again(1100, true));
    }
}
