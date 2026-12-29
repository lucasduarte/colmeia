//! Fachada usada pela interface e pela API local.

use crate::{
    automation::{self, Report, Run, RunBy, RunProfile},
    avatar,
    backup::{self, BackupInfo, RestoreInfo, RestoreMode},
    blocklist::Blocklist,
    cookies,
    daily::{reminder_time, share_text, type_at_focus},
    desk, direct::{self, Direct}, engines, extensions, fingerprint, lang, layout, links,
    model::*,
    palette::{self, Colors},
    plate::{Plates, Who},
    recorder::Recorder,
    place::{self, Moved},
    proxy::{self, Filter, Forwarder, Route}, schedule,
    session::{self, normalize_url, Alive, Job, Launch, Page, PageEvent, Session},
    sheet::{self, Output, Sheet},
    sites,
    sound::Everyone,
    store::Store,
    sync::{Sync, SyncStatus, TextMode},
    traffic::Meter,
    vars::{self, Vars},
    vault::{self, Key, Left}, bail, ensure, k, t,
};
use anyhow::{Context, Result};
use futures_util::{stream, StreamExt};
use serde::Serialize;
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    future::Future,
    path::{Path, PathBuf},
    sync::{atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed}, mpsc, Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{broadcast, watch, RwLock};

const OPEN_AT_ONCE: usize = 4;
/// Quanto um roteiro ainda tem para terminar depois que o navegador fecha.
const CLOSED_GRACE: Duration = Duration::from_secs(3);
const PHOTOS_AT_ONCE: usize = 4;
/// Depois de agir em todas as janelas: os últimos avisos da principal ainda estão a caminho do sincronizador.
const ECHO: Duration = Duration::from_millis(400);
/// Existe na pasta do perfil enquanto ele está aberto, se algo precisa ser apagado depois.
const OPEN_MARK: &str = "aberto";
/// Quanto se insiste com um arquivo preso. Nos testes, o bastante para ver que não deu.
const PATIENCE: Duration = Duration::from_millis(if cfg!(test) { 800 } else { 8000 });
/// Resumo gravado na pasta de resultados de cada execução.
const SUMMARY: &str = "execucao.json";

pub struct App {
    pub store: Store,
    pub(crate) events: broadcast::Sender<AppEvent>,
    pub(crate) running: Mutex<HashMap<String, Arc<Session>>>,
    opening: Mutex<HashSet<String>>,
    /// Duas criações ao mesmo tempo escolheriam a mesma cor.
    coloring: Mutex<()>,
    quitting: AtomicBool,
    /// Quando a pessoa mandou fechar cada perfil: o que estava na fila para abrir antes disso não abre mais.
    gave_up: Mutex<HashMap<String, Instant>>,
    /// O navegador já fechou, mas os dados ainda estão sendo apagados ou cifrados.
    pub(crate) closing: Mutex<HashSet<String>>,
    /// Chaves dos perfis com senha que estão abertos.
    keys: Mutex<HashMap<String, Key>>,
    pub(crate) meters: Mutex<HashMap<String, Arc<Meter>>>,
    pub(crate) block: Arc<std::sync::RwLock<Option<Arc<Blocklist>>>>,
    /// Por que o modo ativo está suspenso.
    /// Quadros por segundo de quem está fora da frente; 0 com o eco automático desligado.
    pub(crate) auto_eco: AtomicU32,
    pub(crate) alive_paused: Mutex<Option<&'static str>>,
    /// Links de outros programas esperando a escolha do perfil.
    pub(crate) links: Mutex<Vec<String>>,
    pub(crate) hotkeys: Mutex<Option<mpsc::Sender<Hotkeys>>>,
    pub(crate) games: Mutex<crate::games::Games>,
    pub(crate) docking: tokio::sync::Mutex<()>,
    pub(crate) everyone: Arc<Everyone>,
    pub(crate) concealed: Mutex<Vec<crate::hide::Concealed>>,
    /// Só existe depois que o primeiro navegador com janela abre.
    plates: std::sync::OnceLock<Option<Plates>>,
    pub(crate) sync: tokio::sync::Mutex<Option<Sync>>,
    runs: Mutex<Vec<Active>>,
    /// Agendamentos que não puderam ser gravados e já tiveram o aviso.
    stuck: Mutex<HashSet<String>>,
    /// Um roteiro por vez em cada perfil.
    pub(crate) recorder: tokio::sync::Mutex<Option<Recorder>>,
    pub(crate) turns: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    api: tokio::sync::Mutex<Option<tokio::task::JoinHandle<()>>>,
    changing_settings: tokio::sync::Mutex<()>,
    undoing: tokio::sync::Mutex<()>,
    /// Um backup, ou a mudança de senha de um perfil: um leria o que o outro está trocando.
    packing: tokio::sync::Mutex<()>,
    /// O que foi resolvido ao abrir, para contar quando a tela estiver pronta: se deu certo e o texto.
    pub news: Mutex<Vec<(bool, String)>>,
    /// Os endereços que nunca usam proxy, para os navegadores abertos acompanharem.
    direct: tokio::sync::watch::Sender<Arc<Direct>>,
    /// Abrir perfil e fazer backup dividem o acesso; restaurar exige exclusividade.
    pub(crate) data: RwLock<()>,
    job: Job,
}

struct Active {
    run: Run,
    cancel: watch::Sender<bool>,
}

/// Uma linha de dados já com o nome das colunas.
#[derive(Debug, Clone, Default, PartialEq)]
struct DataRow {
    number: usize,
    cells: Vec<(String, String)>,
}

struct RunJob {
    id: String,
    script: Script,
    dir: PathBuf,
    output: Output,
    /// Linhas de cada perfil, na ordem dos perfis. Sem planilha, uma linha vazia.
    rows: Vec<Vec<DataRow>>,
    close_after: bool,
    headless: bool,
    light: bool,
    cancel: watch::Receiver<bool>,
}

/// Reparte a planilha. Com uma coluna de nome de perfil, cada linha vai para o perfil com aquele nome; sem
/// ela, vale a ordem.
fn share_rows(sheet: &Sheet, profiles: &[Profile], mode: DataMode) -> Result<Vec<Vec<DataRow>>> {
    // Os roteiros prontos gravam este título na língua do dia, e a planilha continua valendo depois de trocá-la.
    let titled = |title: &str| sheet.columns.iter().position(|c| vars::key(c) == vars::key(title));
    // A de hoje primeiro: com duas parecidas, "Profile" pode ser outra coisa.
    let owner = titled("Perfil").or_else(|| titled(&t!("Perfil"))).or_else(|| lang::spellings(k!("Perfil")).find_map(titled));
    let mut out = vec![vec![]; profiles.len()];
    for (i, row) in sheet.rows.iter().enumerate() {
        let at = match owner {
            Some(col) => profiles.iter().position(|p| vars::key(&p.name) == vars::key(&row.cells[col])),
            None if mode == DataMode::One => Some(i),
            None => Some(i % profiles.len()),
        };
        // Linha de um perfil não escolhido, ou sobra no modo de uma linha por perfil.
        let Some(mine) = at.and_then(|at| out.get_mut(at)) else { continue };
        if mode == DataMode::One && !mine.is_empty() {
            bail!("a planilha tem mais de uma linha para {}; use “Todas as linhas” ou deixe só uma", profiles[at.unwrap()].name);
        }
        mine.push(DataRow { number: row.number, cells: sheet.columns.iter().cloned().zip(row.cells.iter().cloned()).collect() });
    }
    let without: Vec<&str> = profiles.iter().zip(&out).filter(|(_, r)| r.is_empty()).map(|(p, _)| p.name.as_str()).collect();
    if owner.is_some() || mode == DataMode::One {
        ensure!(without.is_empty(), "a planilha não tem linha para: {}", lang::list(without));
    }
    Ok(out)
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Running {
    pub profile_id: String,
    pub pid: u32,
    pub debug_port: u16,
    pub ws: Option<String>,
    pub started_at: String,
    pub headless: bool,
    /// As janelas deste perfil foram escondidas; não conta o esconder tudo.
    pub hidden: bool,
    pub pages: Vec<Page>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Photo {
    pub profile_id: String,
    pub target_id: String,
    /// A aba está na frente das outras do perfil.
    pub front: bool,
    /// JPEG em base64; vazio quando a aba não respondeu.
    pub image: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    pub profile_id: String,
    pub ok: bool,
    pub error: String,
    /// Só falta o usuário aceitar o novo país para o perfil abrir.
    pub country_changed: bool,
    /// Só falta a senha do perfil.
    pub locked: bool,
    /// A pessoa mandou fechar antes de ele abrir.
    pub gave_up: bool,
}

#[derive(Debug)]
struct GaveUp;
impl std::fmt::Display for GaveUp {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&t!("a abertura foi cancelada"))
    }
}
impl std::error::Error for GaveUp {}

#[derive(Debug, Clone, Default)]
pub struct OpenWith {
    pub bounds: Option<layout::Rect>,
    /// Abre mesmo que o proxy tenha mudado de país.
    pub accept_country: bool,
    pub headless: bool,
    /// No motor leve em vez do motor do perfil. Também não tem janela.
    pub light: bool,
    /// Do perfil, quando ele tem uma.
    pub password: Option<String>,
}

#[derive(Debug)]
pub struct Locked(pub String);
impl std::fmt::Display for Locked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&t!("{} tem senha; abra-o antes pela lista de perfis", self.0))
    }
}
impl std::error::Error for Locked {}

/// O proxy do perfil saiu por um país diferente do da última abertura.
#[derive(Debug)]
pub struct CountryChanged {
    pub profile: String,
    pub from: String,
    pub to: String,
}
impl std::fmt::Display for CountryChanged {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&t!("{}: o proxy mudou de país, de {} para {}. O perfil não foi aberto; confirme a mudança para abrir", self.profile, self.from, self.to))
    }
}
impl std::error::Error for CountryChanged {}

pub(crate) fn moving() -> String {
    t!("aguarde a mudança da pasta ou a restauração terminar")
}

/// Versões anteriores copiavam perfis do navegador da pessoa, e podem ter caído no meio. Só a pasta da cópia é olhada aqui.
fn half_sent(store: &Store) -> Vec<String> {
    let mut told = vec![];
    for p in store.all_profiles().unwrap_or_default() {
        let Some(l) = p.local else { continue };
        let copy = Path::new(&l.place);
        let (data, before) = (copy.join(format!("data-{}", json!(l.browser).as_str().unwrap_or_default())), copy.join("antes-copia"));
        if !data.exists() && before.is_dir() {
            let _ = place::rename(&before, &data);
        }
        let note = copy.join("enviando.json");
        let Some(v) = std::fs::read(&note).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()) else { continue };
        if v["sent"] != true {
            told.push(t!("Numa versão anterior, o envio de {} para o navegador parou no meio. Com o navegador fechado, vá a {}, tire o final .colmeia-antes do nome dos arquivos que o têm e depois apague {}", p.name, l.source, note.display()));
        }
    }
    told
}

fn check(p: &Profile) -> Result<()> {
    ensure!(!p.name.trim().is_empty(), "o perfil precisa de um nome");
    fingerprint::resolve(&p.fingerprint, None)?;
    session::check_args(&p.launch_args)?;
    if let Some(l) = &p.local {
        ensure!(p.engine_id.as_deref() == json!(l.browser).as_str(), "{} é um perfil local e abre sempre no navegador de onde veio", p.name);
        ensure!(p.cleanup == Cleanup::Keep, "{} é um perfil local: a cópia não pode ser apagada ao fechar", p.name);
    }
    if let Some(r) = &p.reminder {
        reminder_time(r)?;
    }
    Ok(())
}

fn check_color(color: &str) -> Result<()> {
    ensure!(palette::parse(color).is_some(), "a cor {color} não vale: use o formato #e0a526");
    Ok(())
}

/// O que a pessoa acabou de escrever. O que já estava guardado não impede mexer no resto do perfil.
fn check_typed(new: &Profile, old: &Profile) -> Result<()> {
    if new.start_urls != old.start_urls {
        new.start_urls.iter().filter(|u| !u.trim().is_empty()).try_for_each(|u| session::check_url(u))?;
    }
    if new.account.totp != old.account.totp && !new.account.totp.trim().is_empty() {
        vars::totp(&new.account.totp, 0)?;
    }
    new.keep_alive_sites.iter().filter(|s| !old.keep_alive_sites.contains(s)).try_for_each(|s| sites::check(s))?;
    if let Some(d) = new.download_dir.as_deref().map(str::trim).filter(|d| !d.is_empty() && new.download_dir != old.download_dir) {
        let dir = Path::new(d);
        ensure!(dir.is_absolute() && dir.ancestors().any(Path::is_dir), "a pasta de downloads {d} não existe; escolha uma pelo botão ao lado do campo");
    }
    Ok(())
}

/// Tira o perfil da lista "abrindo" mesmo se a abertura falhar.
struct Opening<'a>(&'a App, String);
impl Drop for Opening<'_> {
    fn drop(&mut self) {
        self.0.opening.lock().unwrap().remove(&self.1);
        self.0.emit("sessions", json!({}));
    }
}

/// O que dizer de um perfil com senha que caiu aberto e cuja chave é de outro Windows.
fn went_back(name: &str) -> String {
    t!("{name}: o que foi feito depois do último fechamento não pôde ser aproveitado, porque o Windows mudou ou a senha dele foi redefinida. O perfil voltou a como estava naquele fechamento")
}

/// O andamento de um download. Ao acabar, dando certo ou não, manda um nulo: sem ele a tela ficaria parada na última porcentagem.
struct Progress<'a> {
    app: &'a App,
    what: &'a str,
    last: AtomicU64,
}

impl Progress<'_> {
    fn tell(&self, done: u64, total: u64) {
        let pct = done * 100 / total.max(1);
        if self.last.swap(pct, Relaxed) != pct {
            self.app.emit("download", json!({"version": self.what, "percent": pct}));
        }
    }
}

impl Drop for Progress<'_> {
    fn drop(&mut self) {
        // Um pedido recusado, sem andamento nenhum, apagaria da tela o que já está baixando a mesma coisa.
        if *self.last.get_mut() != u64::MAX {
            self.app.emit("download", json!({"version": self.what, "percent": null}));
        }
    }
}

/// O que apagar depois de fechar. Uma abertura que falhou antes de visitar qualquer site não apaga nada.
fn cleanup_for(p: &Profile, was_open: bool, visited: bool) -> Cleanup {
    if was_open || visited { p.cleanup } else { Cleanup::Keep }
}

/// Um perfil aberto ainda mostra o lugar do IP antigo. `zone` é o fuso com que ele abriu.
fn is_outdated(p: &Profile, zone: Option<&str>, new: &ProxyCheck) -> bool {
    let f = &p.fingerprint;
    let other_zone = f.timezone_source == Source::Proxy && zone.is_some_and(|z| z != new.timezone);
    let other_country = p.last_country.as_ref().is_some_and(|c| !new.country_code.is_empty() && *c != new.country_code);
    other_zone || other_country && [f.timezone_source, f.language_source, f.geo_source].contains(&Source::Proxy)
}

/// Um disco cheio ou desligado não se resolve sozinho em dois minutos: depois de uma falha, só uma hora mais tarde.
fn backup_is_due(last: Option<&str>, every_hours: u32, failed_ago: Option<Duration>, now: chrono::DateTime<chrono::Utc>) -> bool {
    let last = last.and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok());
    let due = last.is_none_or(|t| (now - t.to_utc()).num_minutes() >= i64::from(every_hours) * 60);
    due && failed_ago.is_none_or(|t| t > Duration::from_secs(3600))
}

/// Insiste por alguns segundos: antivírus e processos auxiliares do navegador seguram arquivos por instantes.
async fn insist(f: impl Fn() -> Result<()> + Send + 'static) -> Result<()> {
    tokio::task::spawn_blocking(move || {
        let started = Instant::now();
        loop {
            let done = f();
            if done.is_ok() || started.elapsed() > PATIENCE {
                return done;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
    })
    .await?
}

impl App {
    pub fn new(dir: &Path) -> Result<Arc<Self>> {
        let store = Store::open(dir)?;
        let mut news = vec![];
        match place::resume(&store) {
            Ok(told) => news.extend(told.map(|text| (false, text))),
            Err(e) => news.push((false, t!("A mudança da pasta dos perfis ficou pela metade: {e:#}"))),
        }
        match backup::settle(&store) {
            Ok(Some(undone)) => news.push((false, undone.to_string())),
            Ok(None) => {}
            Err(e) => news.push((false, t!("Uma restauração foi interrompida no meio e ainda não pôde ser desfeita: {e:#}"))),
        }
        backup::tidy(&store);
        let _ = extensions::refresh(&store);
        news.extend(half_sent(&store).into_iter().map(|text| (false, text)));
        Ok(Arc::new(Self {
            auto_eco: store.settings()?.auto_eco_limit().into(),
            games: Default::default(),
            docking: Default::default(),
            everyone: Default::default(),
            packing: Default::default(),
            news: Mutex::new(news),
            direct: tokio::sync::watch::channel(Arc::new(Direct::new(&store.settings()?.direct_sites))).0,
            concealed: Default::default(),
            plates: Default::default(),
            runs: Mutex::new(past_runs(&store.dir().join("results"))),
            store,
            events: broadcast::channel(1024).0,
            running: Default::default(),
            opening: Default::default(),
            coloring: Default::default(),
            quitting: Default::default(),
            gave_up: Default::default(),
            closing: Default::default(),
            keys: Default::default(),
            meters: Default::default(),
            block: Default::default(),
            alive_paused: Default::default(),
            links: Default::default(),
            hotkeys: Default::default(),
            sync: Default::default(),
            recorder: Default::default(),
            turns: Default::default(),
            stuck: Default::default(),
            api: Default::default(),
            changing_settings: Default::default(),
            undoing: Default::default(),
            data: Default::default(),
            job: Job::new(true)?,
        }))
    }

    pub fn subscribe(&self) -> broadcast::Receiver<AppEvent> {
        self.events.subscribe()
    }

    pub fn emit(&self, kind: &str, mut payload: Value) {
        if let ("notice", Some(text)) = (kind, payload["text"].as_str()) {
            payload["text"] = crate::plain::plain(text).into();
        }
        let _ = self.events.send(AppEvent { kind: kind.into(), payload });
        if let ("sessions" | "profiles" | "settings", Some(Some(p))) = (kind, self.plates.get()) {
            p.wake();
        }
    }

    /// Põe o nome do perfil no alto das janelas dos navegadores, e daí em diante acompanha quem abre, fecha ou muda.
    fn show_plates(self: &Arc<Self>) {
        let app = Arc::downgrade(self);
        let plates = self.plates.get_or_init(|| Plates::start(move || app.upgrade().map(|a| a.named_windows())));
        if let Some(p) = plates {
            p.wake();
        }
    }

    fn named_windows(&self) -> Vec<Who> {
        if !self.store.settings().is_ok_and(|s| s.name_plate) {
            return vec![];
        }
        let open = self.open_sessions().into_iter().filter(|s| !s.headless);
        open.filter_map(|s| self.store.face(&s.profile_id).map(|(name, color, avatar)| Who { pid: s.pid, name, color, avatar })).collect()
    }

    // Perfis -----------------------------------------------------------------

    pub fn create_profiles(&self, template: Profile, count: usize) -> Result<Vec<Profile>> {
        self.create_profiles_with(template, count, NewIdentity::Auto)
    }

    pub fn create_profiles_with(&self, template: Profile, count: usize, identity: NewIdentity) -> Result<Vec<Profile>> {
        ensure!((1..=500).contains(&count), "crie entre 1 e 500 perfis por vez");
        check(&Profile { name: "x".into(), ..template.clone() })?;
        if !template.color.trim().is_empty() {
            check_color(&template.color)?;
        }
        let _one = self.coloring.lock().unwrap();
        let (all, blank) = (self.store.all_profiles()?, Profile::default());
        // Ao duplicar, o que já estava guardado no de origem não é conferido de novo.
        check_typed(&template, all.iter().find(|p| p.id == template.id).unwrap_or(&blank))?;
        let next = all.iter().map(|p| p.position).max().unwrap_or(0) + 1;
        let base = if template.name.trim().is_empty() { t!("Perfil") } else { template.name.trim().to_string() };
        let names: HashSet<&str> = all.iter().map(|p| p.name.as_str()).collect();
        let mut number = 1;
        let mut made = vec![];
        let mut colors = template.color.trim().is_empty().then(|| Colors::new(all.iter().map(|p| p.color.as_str())));
        let mut looks: HashSet<u64> = all.iter().map(|p| avatar::look(avatar::seed_of(p.avatar, &p.id))).collect();
        for i in 0..count {
            let name = if count == 1 && template.name.trim() != "" {
                base.clone()
            } else {
                while names.contains(format!("{base} {number}").as_str()) {
                    number += 1;
                }
                number += 1;
                format!("{base} {}", number - 1)
            };
            let mut fp = fingerprint::renewed(&template.fingerprint);
            if identity != NewIdentity::Random {
                let new = std::mem::replace(&mut fp, template.fingerprint.clone());
                // Com a mesma semente, dois perfis mostrariam a mesma assinatura de imagem e áudio.
                if identity == NewIdentity::Auto || count > 1 || fp.seed == 0 {
                    fp.seed = new.seed;
                }
                if identity == NewIdentity::Auto && (count > 1 || fp.cpu_cores.is_none()) {
                    (fp.cpu_cores, fp.memory_gb) = (new.cpu_cores, new.memory_gb);
                }
            }
            let avatar = avatar::fresh(&looks);
            looks.insert(avatar::look(avatar));
            let color = colors.as_mut().map_or_else(|| template.color.clone(), Colors::next);
            made.push(Profile {
                id: new_id(), name, color, avatar, position: next + i as i64, fingerprint: fp, created_at: now(),
                last_opened_at: None, last_country: None, restore_cookies: false, cookies_from: None, cookies_engine: None, deleted_at: None, lock: None, local: None, ..template.clone()
            });
        }
        self.store.save_profiles(&made)?;
        self.emit("profiles", json!({}));
        Ok(made)
    }

    pub fn save_profile(&self, mut p: Profile) -> Result<()> {
        check(&p)?;
        // Estes campos são do app: abrir ou reordenar o perfil os muda enquanto a tela está aberta.
        self.store.edit_profile(&p.id.clone(), |old| {
            check_typed(&p, old)?;
            p.last_country = old.last_country.take().filter(|_| p.proxy_id == old.proxy_id);
            (p.position, p.created_at, p.last_opened_at, p.restore_cookies, p.cookies_from, p.deleted_at, p.lock) =
                (old.position, old.created_at.clone(), old.last_opened_at.take(), old.restore_cookies, old.cookies_from, old.deleted_at.take(), old.lock.take());
            (p.local, p.cookies_engine) = (old.local.take(), old.cookies_engine.take());
            *old = p.clone();
            Ok(())
        })?;
        self.apply_live(&p);
        self.emit("profiles", json!({}));
        Ok(())
    }

    /// Dá a cada um destes uma cor que nenhum outro perfil tem.
    pub fn recolor(&self, ids: &[String]) -> Result<()> {
        let _one = self.coloring.lock().unwrap();
        // A que ele tem agora também conta: quem pede outra quer ver mudar.
        let all = self.store.all_profiles()?;
        let mut colors = Colors::new(all.iter().map(|p| p.color.as_str()));
        self.store.edit_these(ids, |p| {
            p.color = colors.next();
            Ok(true)
        })?;
        self.emit("profiles", json!({}));
        Ok(())
    }

    /// O número de um avatar que ninguém tem.
    pub fn new_avatar(&self) -> Result<u32> {
        Ok(avatar::fresh(&self.store.all_profiles()?.iter().map(|p| avatar::look(avatar::seed_of(p.avatar, &p.id))).collect()))
    }

    /// Identidade nova para cada um. Vale na próxima abertura.
    pub fn renew_identities(&self, ids: &[String]) -> Result<()> {
        self.store.edit_these(ids, |p| {
            p.fingerprint = fingerprint::renewed(&p.fingerprint);
            Ok(true)
        })?;
        self.emit("profiles", json!({}));
        Ok(())
    }

    /// Aplica os mesmos campos a vários perfis.
    pub fn patch_profiles(&self, ids: &[String], patch: &serde_json::Map<String, Value>) -> Result<()> {
        ensure!(!["id", "createdAt", "deletedAt", "lock", "lastOpenedAt", "lastCountry", "restoreCookies", "cookiesFrom", "cookiesEngine", "local"].iter().any(|k| patch.contains_key(*k)), "campo não editável");
        let apply = |old: &Profile| -> Result<Profile> {
            let mut v = serde_json::to_value(old)?;
            for (k, x) in patch {
                let at = v.get_mut(k).with_context(|| t!("campo desconhecido: {k}"))?;
                // Mandar só o usuário da conta não pode apagar a senha. O lembrete é um só: o novo não herda o "já avisado" do antigo.
                if k != "reminder" && x.is_object() && at.is_object() { merge(at, x)? } else { *at = x.clone() }
            }
            let mut new: Profile = serde_json::from_value(v)?;
            if new.proxy_id != old.proxy_id {
                new.last_country = None;
            }
            // Uma identidade que já estava incompleta não impede mudar outra coisa em vários perfis de uma vez.
            let identity = if patch.contains_key("fingerprint") { new.fingerprint.clone() } else { Fingerprint::default() };
            check(&Profile { fingerprint: identity, ..new.clone() })?;
            check_typed(&new, old)?;
            if new.color != old.color {
                check_color(&new.color)?;
            }
            Ok(new)
        };
        let changed = self.store.edit_these(ids, |p| {
            *p = apply(p)?;
            Ok(true)
        })?;
        for p in &changed {
            self.apply_live(p);
            if let Some(s) = self.session(&p.id).filter(|_| patch.contains_key("eco") || patch.contains_key("ecoFps")) {
                s.follow_eco();
            }
        }
        self.emit("profiles", json!({}));
        Ok(())
    }

    /// O que vale na hora para um navegador já aberto, sem esperar a próxima abertura.
    fn apply_live(&self, p: &Profile) {
        if let Some(s) = self.session(&p.id) {
            s.keep_alive(self.alive_for(p));
            s.set_eco(p.eco_limit());
            s.set_mute(p.mute);
            // O que a tela mostra de cada aba também mudou.
            self.emit("sessions", json!({}));
        }
    }

    pub(crate) fn alive_for(&self, p: &Profile) -> Alive {
        if self.alive_paused.lock().unwrap().is_some() { Alive::default() } else { Alive::of(p) }
    }

    /// Distribui proxies pela ordem dos perfis, repetindo se faltarem.
    pub fn assign_proxies(&self, ids: &[String], proxy_ids: &[String]) -> Result<()> {
        ensure!(!proxy_ids.is_empty(), "escolha pelo menos um proxy");
        let mut next = proxy_ids.iter().cycle();
        self.store.edit_these(ids, |p| {
            let given = next.next().cloned();
            if p.proxy_id == given {
                return Ok(false);
            }
            p.proxy_id = given;
            p.last_country = None; // trocar de proxy de propósito não é uma mudança suspeita
            Ok(true)
        })?;
        self.emit("profiles", json!({}));
        Ok(())
    }

    pub fn reorder(&self, ids: &[String]) -> Result<()> {
        let mut next = 0..;
        self.store.edit_these(ids, |p| {
            let old = std::mem::replace(&mut p.position, next.next().unwrap_or_default());
            Ok(p.position != old)
        })?;
        self.emit("profiles", json!({}));
        Ok(())
    }

    pub fn trash(&self, ids: &[String], deleted: bool) -> Result<()> {
        // Confere todos antes: ou vão todos, ou nenhum.
        for id in ids {
            ensure!(!self.is_busy(id), "feche {} antes de mover para a lixeira", self.store.profile(id)?.name);
        }
        self.store.edit_these(ids, |p| {
            p.deleted_at = deleted.then(now);
            Ok(true)
        })?;
        self.emit("profiles", json!({}));
        Ok(())
    }

    /// Apaga de vez. Só aceita perfis que já estão na lixeira.
    pub fn purge(&self, ids: &[String]) -> Result<()> {
        let _guard = self.data.try_read().with_context(moving)?;
        for id in ids {
            let p = self.store.profile(id)?;
            ensure!(p.deleted_at.is_some(), "o perfil não está na lixeira");
            // Sem o disco dela, uma cópia local ainda pode sair da lista.
            if p.local.is_none() {
                self.store.ready_for(id)?;
            }
        }
        let failed: Vec<String> = ids.iter().filter_map(|id| self.purge_one(id).err()).map(|e| lang::chain(&e)).collect();
        self.emit("profiles", json!({}));
        ensure!(failed.is_empty(), "{}", failed.join(lang::stop()));
        Ok(())
    }

    /// A pasta troca de nome antes: com um arquivo em uso, a troca falha, e o perfil continua inteiro na lixeira.
    fn purge_one(&self, id: &str) -> Result<()> {
        let (p, dir) = (self.store.profile(id)?, self.store.profile_dir(id));
        let gone = place::doomed(&dir, id);
        let away = self.store.ready_for(id).is_err() && !gone.exists();
        let wipe = || if gone.exists() { place::retry(|| std::fs::remove_dir_all(&gone)) } else { Ok(()) };
        if dir.exists() {
            // Pode ter sobrado de uma vez em que nem tudo pôde ser apagado.
            wipe().and_then(|()| place::rename(&dir, &gone)).with_context(|| t!("{}: há arquivos em uso, e nada foi apagado. Feche os programas que os usam e tente de novo", p.name))?;
        }
        if let Err(e) = self.store.delete_profile(id) {
            if gone.exists() && self.store.profile(id).is_ok() {
                let _ = place::rename(&gone, &dir);
            }
            return Err(e);
        }
        // Na pasta dos perfis, o que não sair agora é apagado na próxima vez que o app abrir. A dos locais pode ser qualquer uma.
        let left = wipe().is_err() && p.local.is_some();
        ensure!(!left, "{} foi apagado, mas parte dos arquivos dele continua em {}, porque algum programa a está usando; pode apagar", p.name, gone.display());
        ensure!(!away, "{} saiu do app, mas a pasta dele, {}, não foi achada. Se ela estiver num disco desligado, os arquivos, com os logins, continuam lá", p.name, dir.display());
        Ok(())
    }

    pub async fn export_cookies(&self, id: &str) -> Result<Vec<Value>> {
        if let Some(s) = self.session(id) {
            return s.cookies().await;
        }
        self.store.usable()?;
        let p = self.store.profile(id)?;
        ensure!(p.lock.is_none(), Locked(p.name));
        let file = self.store.profile_dir(id).join("cookies.bin");
        ensure!(file.exists(), "abra este perfil ao menos uma vez antes de exportar os cookies");
        cookies::read(&file)
    }

    /// `site` só é necessário para o formato `nome=valor`.
    pub async fn import_cookies(&self, id: &str, text: &str, site: &str) -> Result<usize> {
        let new = cookies::parse(text, site)?;
        if let Some(s) = self.session(id) {
            let done = s.set_cookies(&new).await?;
            ensure!(done > 0, "o navegador recusou os cookies");
            return Ok(done);
        }
        // A abertura já leu o arquivo, e o fechamento ainda vai mexer nele: os cookies se perderiam.
        ensure!(!self.is_busy(id), "espere o perfil terminar de abrir ou de fechar");
        let _guard = self.data.try_read().with_context(moving)?;
        self.store.usable()?;
        let p = self.store.profile(id)?;
        ensure!(p.lock.is_none(), Locked(p.name));
        // Junta com os já salvos; os novos vêm depois e prevalecem.
        let file = self.store.profile_dir(id).join("cookies.bin");
        let mut all = if file.exists() { cookies::read(&file)? } else { vec![] };
        let count = new.len();
        all.extend(new);
        cookies::write(&file, &all)?;
        self.store.edit_profile(id, |p| {
            p.restore_cookies = true;
            Ok(())
        })?;
        Ok(count)
    }

    // Navegadores ------------------------------------------------------------

    pub fn session(&self, id: &str) -> Option<Arc<Session>> {
        self.running.lock().unwrap().get(id).cloned()
    }

    pub(crate) fn is_busy(&self, id: &str) -> bool {
        self.opening.lock().unwrap().contains(id) || self.closing.lock().unwrap().contains(id) || self.running.lock().unwrap().contains_key(id)
    }

    pub fn opening(&self) -> Vec<String> {
        self.opening.lock().unwrap().iter().cloned().collect()
    }

    pub fn closing(&self) -> Vec<String> {
        self.closing.lock().unwrap().iter().cloned().collect()
    }

    pub fn running(&self) -> Vec<Running> {
        let mut all: Vec<Running> = self
            .running
            .lock()
            .unwrap()
            .values()
            .map(|s| Running {
                profile_id: s.profile_id.clone(), pid: s.pid, debug_port: s.port, ws: s.ws_url.clone(),
                started_at: s.started_at.clone(), headless: s.headless, hidden: s.hidden.load(Relaxed), pages: s.shown_pages(),
            })
            .collect();
        all.sort_by(|a, b| a.started_at.cmp(&b.started_at));
        all
    }

    /// Quem pediu pode desistir no meio, como um programa que fecha a conexão com a API. A abertura segue
    /// até o fim mesmo assim: interrompida, sobraria um navegador que ninguém acompanha.
    pub async fn open(self: &Arc<Self>, id: &str, with: OpenWith) -> Result<Arc<Session>> {
        // O último pedido é o que vale, e ele é este.
        self.gave_up.lock().unwrap().remove(id);
        self.open_asked(id, with, Instant::now()).await
    }

    /// Se a pessoa mandou fechar depois de `asked`, não abre, ou fecha assim que abrir.
    async fn open_asked(self: &Arc<Self>, id: &str, with: OpenWith, asked: Instant) -> Result<Arc<Session>> {
        let (app, id) = (self.clone(), id.to_string());
        tokio::spawn(async move {
            let gave_up = || app.gave_up.lock().unwrap().get(&id).is_some_and(|at| *at > asked);
            if gave_up() {
                return Err(GaveUp.into());
            }
            let opened = app.open_now(&id, with).await;
            if !gave_up() {
                return opened;
            }
            if let Ok(s) = opened {
                s.close().await;
            }
            Err(GaveUp.into())
        })
        .await?
    }

    async fn open_now(self: &Arc<Self>, id: &str, with: OpenWith) -> Result<Arc<Session>> {
        let mut waited = false;
        let _opening = loop {
            if let Some(s) = self.session(id) {
                if s.cdp.is_closed() {
                    s.gone().await; // a janela acabou de fechar, mas o navegador ainda está terminando
                    continue;
                }
                if let (Some(w), false) = (s.window(), waited || self.plays(id)) {
                    layout::focus(w);
                }
                return Ok(s);
            }
            ensure!(!waited, "o perfil não abriu");
            ensure!(!self.quitting.load(Relaxed), "a Colmeia está sendo encerrada");
            if self.opening.lock().unwrap().insert(id.to_string()) {
                break Opening(self, id.to_string());
            }
            // Outra pessoa ou programa já pediu: vale o mesmo navegador.
            while self.opening.lock().unwrap().contains(id) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            waited = true;
        };
        self.emit("sessions", json!({}));
        if let Err(e) = self.finish_undo().await {
            // Os locais têm pasta própria, e nenhuma restauração mexe neles.
            if self.store.profile(id)?.local.is_none() {
                return Err(e);
            }
        }
        let _guard = self.data.try_read().context(t!("aguarde a restauração do backup terminar"))?;
        while self.closing.lock().unwrap().contains(id) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }

        self.store.ready_for(id)?;
        let mut profile = self.store.profile(id)?;
        ensure!(profile.deleted_at.is_none(), "o perfil está na lixeira");
        let key = match (&profile.lock, with.password) {
            (None, _) => None,
            (Some(_), None) => bail!(Locked(profile.name)),
            (Some(lock), Some(password)) => {
                let lock = lock.clone();
                Some(tokio::task::spawn_blocking(move || Key::unwrap(&lock, &password)).await??)
            }
        };
        // Um perfil restaurado de um backup não passou pela tela.
        session::check_args(&profile.launch_args)?;
        ensure!(!with.light || profile.local.is_none() || self.store.profile_dir(id).join("cookies.bin").exists(), "abra {} uma vez no navegador dele antes de usar o motor leve: é assim que os logins que chegaram ficam ao alcance dele", profile.name);
        let engine = if with.light { engines::light(&self.store)? } else { engines::resolve(&self.store, profile.engine_id.as_deref())? };
        let proxy = match &profile.proxy_id {
            Some(pid) => Some(self.checked_proxy(pid).await?),
            None => None,
        };
        let check = proxy.as_ref().and_then(|p| p.last_check.as_ref());
        let country = check.map(|c| c.country_code.clone()).filter(|c| !c.is_empty());
        if let (Some(from), Some(to)) = (&profile.last_country, &country) {
            if from != to && !with.accept_country && self.store.settings()?.guard_country {
                bail!(CountryChanged { profile: profile.name, from: from.clone(), to: to.clone() });
            }
        }
        let resolved = fingerprint::resolve(&profile.fingerprint, check)?;
        let filter = Filter { block: profile.block_ads.then(|| self.blocklist()), meter: proxy.is_some().then(|| self.meter(id)), direct: proxy.is_some().then(|| self.direct.subscribe()) };
        let forwarder = match proxy {
            Some(p) => Some(Forwarder::start(Route::through(&p).await?, filter).await?),
            None if profile.block_ads => match proxy::system() {
                Some(route) => Some(Forwarder::start(Route::Windows(Box::new(proxy::Windows::new(route, proxy::system))), filter).await?),
                None => {
                    let text = t!("{}: aberto sem o bloqueio de anúncios, porque o proxy do Windows vem de um script que só o navegador entende. Escolha um proxy para o perfil se quiser o bloqueio", profile.name);
                    self.emit("notice", json!({"ok": false, "text": text}));
                    None
                }
            },
            None => None,
        };

        let (app, exited_id, cleanup) = (Arc::downgrade(self), id.to_string(), profile.cleanup);
        let tidied = Arc::new(AtomicBool::new(false));
        let done = tidied.clone();
        let on_exit = move |visited: bool, restarted: bool| async move {
            let Some(app) = app.upgrade() else { return };
            done.store(true, Relaxed);
            app.closing.lock().unwrap().insert(exited_id.clone());
            let was_open = app.running.lock().unwrap().remove(&exited_id).is_some();
            app.emit("sessions", json!({}));
            app.drop_from_sync(&exited_id).await;
            if let (true, Ok(p)) = (restarted, app.store.profile(&exited_id)) {
                let after = match cleanup_for(&p, was_open, visited).min(cleanup) {
                    Cleanup::Keep => t!("abra-o de novo por aqui"),
                    Cleanup::Data => t!("os dados dele foram apagados, como em todo fechamento"),
                    Cleanup::Profile => t!("por ser descartável, ele foi apagado"),
                };
                app.emit("notice", json!({"ok": false, "text": t!("{}: o navegador ia se reiniciar sozinho e foi fechado, porque voltaria sem a identidade do perfil; {after}", p.name)}));
            }
            app.after_close(&exited_id, was_open, visited, cleanup).await;
            app.closing.lock().unwrap().remove(&exited_id);
            app.emit("sessions", json!({}));
        };
        if let Err(e) = self.before_open(&profile, key).await {
            self.after_close(id, false, false, cleanup).await;
            return Err(e);
        }
        let started = Mutex::default();
        let launch = Launch { store: &self.store, job: &self.job, profile: &profile, engine: &engine, forwarder, resolved, bounds: with.bounds, headless: with.headless || engine.kind == EngineKind::Light, auto_eco: self.auto_eco.load(Relaxed) > 0, everyone: self.everyone.clone(), started: &started };
        let headless = launch.headless;
        let (mut launching, mut tick) = (Box::pin(Session::launch(launch, on_exit)), tokio::time::interval(Duration::from_millis(30)));
        let launched = loop {
            tokio::select! {
                done = &mut launching => break done,
                _ = tick.tick() => if !headless { self.hide_starting(started.lock().unwrap().clone()) },
            }
        };
        drop(launching);
        let session = match launched {
            Ok(s) => s,
            Err(e) => {
                // Se o navegador chegou a abrir, os dados já foram arrumados: de novo, o marcador do que não deu para apagar sumiria.
                if !tidied.load(Relaxed) {
                    self.after_close(id, false, false, cleanup).await;
                }
                return Err(e.context(t!("{} ({})", profile.name, engine.name)));
            }
        };
        for problem in session.problems.lock().unwrap().drain(..) {
            self.emit("notice", json!({"ok": false, "text": format!("{}{}{problem}", profile.name, lang::colon())}));
        }
        self.running.lock().unwrap().insert(id.to_string(), session.clone());
        // O navegador pode ter fechado entre a abertura e o registro acima.
        if session.cdp.is_closed() {
            self.running.lock().unwrap().remove(id);
            bail!("o navegador fechou logo depois de abrir");
        }
        // Mantém a lista de abas da interface em dia enquanto o navegador estiver aberto.
        let (app, mut pages) = (Arc::downgrade(self), session.events.subscribe());
        tokio::spawn(async move {
            use broadcast::error::RecvError;
            loop {
                match pages.recv().await {
                    Ok(PageEvent::Input { .. } | PageEvent::Frame { .. } | PageEvent::Acted { .. }) => continue,
                    Ok(_) | Err(RecvError::Lagged(_)) => match app.upgrade() {
                        Some(app) => app.emit("sessions", json!({})),
                        None => return,
                    },
                    Err(RecvError::Closed) => return,
                }
            }
        });
        // Relê: o perfil pode ter sido editado enquanto o navegador abria.
        profile = self.store.edit_profile(id, |p| {
            p.last_opened_at = Some(now());
            p.last_country = country.or(p.last_country.take());
            p.restore_cookies = false;
            (p.cookies_from, p.cookies_engine) = (Some(engine.kind), Some(engine.id.clone()));
            Ok(p.clone())
        })?;
        self.emit("profiles", json!({}));
        session.keep_alive(self.alive_for(&profile));
        session.set_eco(profile.eco_limit());
        session.set_mute(profile.mute);
        self.hide_windows();
        if !session.headless {
            self.show_plates();
        }
        self.call_hook("open", &profile, Some(&session));
        Ok(session)
    }

    /// Deixa os dados do perfil prontos para o navegador. O marcador só importa se o app cair.
    async fn before_open(&self, p: &Profile, key: Option<Key>) -> Result<()> {
        let dir = self.store.profile_dir(&p.id);
        std::fs::create_dir_all(&dir)?;
        if let Some(key) = key {
            let (dir, copy) = (dir.clone(), key.clone());
            if tokio::task::spawn_blocking(move || vault::open(&dir, &copy)).await?? {
                self.emit("notice", json!({"ok": false, "text": went_back(&p.name)}));
            }
            self.keys.lock().unwrap().insert(p.id.clone(), key);
        }
        if p.cleanup != Cleanup::Keep {
            std::fs::write(dir.join(OPEN_MARK), serde_json::to_vec(&p.cleanup)?)?;
        }
        Ok(())
    }

    /// Apaga ou cifra o que o navegador deixou, conforme o perfil. `was_open` é falso quando a abertura não chegou ao fim, e
    /// `visited`, quando nenhum site foi aberto. Com os dois falsos, nada é apagado.
    /// `agreed` é o que o perfil dizia para apagar quando abriu: uma mudança feita com ele aberto só vale na próxima vez.
    pub(crate) async fn after_close(&self, id: &str, was_open: bool, visited: bool, agreed: Cleanup) {
        self.flush_traffic();
        let key = self.keys.lock().unwrap().remove(id);
        let Ok(p) = self.store.profile(id) else { return };
        let dir = self.store.profile_dir(id);
        let cleanup = cleanup_for(&p, was_open, visited).min(agreed);
        let done = insist(move || {
            match (cleanup, &key) {
                (Cleanup::Keep, Some(key)) => vault::seal(&dir, key)?,
                (Cleanup::Keep, None) => {}
                (Cleanup::Data, _) => vault::wipe(&dir)?,
                (Cleanup::Profile, _) => std::fs::remove_dir_all(&dir)?,
            }
            // Se não deu, o marcador fica, e o app termina o serviço na próxima vez que abrir.
            let _ = std::fs::remove_file(dir.join(OPEN_MARK));
            Ok(())
        })
        .await;
        match done {
            Err(e) => {
                let text = if cleanup == Cleanup::Keep { t!("{}: não foi possível cifrar os dados depois de fechar: {e:#}", p.name) } else { t!("{}: não foi possível apagar os dados depois de fechar: {e:#}", p.name) };
                self.emit("notice", json!({"ok": false, "text": text}));
            }
            Ok(()) if cleanup == Cleanup::Profile => {
                let _ = self.store.delete_profile(id);
                self.emit("profiles", json!({}));
            }
            Ok(()) => {}
        }
        if was_open {
            self.call_hook("close", &p, None);
        }
    }

    /// Termina o que ficou pela metade se o app caiu com perfis abertos.
    /// A espera começa já na chamada: nenhum desses perfis abre antes de ser arrumado.
    pub fn recover(self: &Arc<Self>) -> impl Future<Output = ()> + Send + 'static {
        let mut pending = vec![];
        for p in self.store.all_profiles().unwrap_or_default() {
            let dir = self.store.profile_dir(&p.id);
            let (mut left, marked, sealed) = (vault::left_open(&dir), dir.join(OPEN_MARK).exists(), p.lock.is_some() && vault::sealed_file(&dir).exists());
            if sealed && matches!(left, Ok(Left::Foreign)) {
                // Os logins soltos não abrem mais neste Windows. Cifrados, tomariam o lugar dos que abrem.
                left = vault::distrust_loose(&dir).map(|()| Left::Nothing);
                if left.is_ok() {
                    self.news.lock().unwrap().push((false, went_back(&p.name)));
                }
            }
            let (mut key, mut halfway) = (None, false);
            match left {
                // Pôr ou tirar a senha parou no meio: sem ela, nada pode ficar cifrado.
                Ok(Left::Open(k)) if p.lock.is_none() => drop(vault::remove(&dir, &k)),
                Ok(Left::Open(k)) => key = Some(k),
                // Sem a chave, ele caiu enquanto abria: o arquivo cifrado está inteiro, e os dados soltos, não.
                Ok(Left::Nothing) => halfway = sealed,
                // Sem o arquivo cifrado, os dados soltos são tudo o que há.
                Ok(Left::Foreign) => {}
                // O que é apagado ao fechar vai ser apagado agora, e uma falha nisso tem aviso próprio.
                Err(e) if self.store.ready_for(&p.id).is_ok() && !(marked && p.cleanup != Cleanup::Keep) => {
                    self.news.lock().unwrap().push((false, t!("{}: não foi possível conferir como o perfil ficou da última vez, e nada dele foi apagado: {e:#}", p.name)));
                }
                Err(_) => {}
            }
            if key.is_some() || marked || halfway {
                self.closing.lock().unwrap().insert(p.id.clone());
                // As versões antigas não anotavam o combinado: vale o que o perfil diz.
                let agreed = std::fs::read(dir.join(OPEN_MARK)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Cleanup::Profile);
                pending.push((p.id, dir, key, marked, halfway, agreed));
            }
        }
        let app = self.clone();
        async move {
            for (id, dir, key, marked, halfway, agreed) in pending {
                if halfway {
                    let _ = tokio::task::spawn_blocking(move || vault::scrub(&dir)).await;
                }
                if let Some(k) = key {
                    app.keys.lock().unwrap().insert(id.clone(), k);
                }
                app.after_close(&id, marked, false, agreed).await;
                app.closing.lock().unwrap().remove(&id);
            }
            app.emit("sessions", json!({}));
        }
    }

    /// Põe, troca ou tira a senha de um perfil fechado.
    pub async fn set_password(&self, id: &str, current: Option<String>, new: Option<String>) -> Result<()> {
        ensure!(!self.is_busy(id), "feche o perfil antes de mudar a senha");
        let _guard = self.data.try_read().with_context(moving)?;
        ensure!(self.store.profile(id)?.local.is_none(), "um perfil local não pode ter senha");
        self.store.usable()?;
        // O backup leria o perfil pela metade, com os dados indo de soltos para cifrados.
        let _packing = self.packing.try_lock().context(t!("espere o backup terminar para mudar a senha"))?;
        self.closing.lock().unwrap().insert(id.to_string());
        let (store_dir, old) = (self.store.profile_dir(id), self.store.profile(id));
        let changed = async {
            let before = old?.lock;
            let ask = before.clone();
            let (key, lock) = tokio::task::spawn_blocking(move || -> Result<_> {
                let key = match ask {
                    Some(l) => Key::unwrap(&l, &current.unwrap_or_default())?,
                    None => Key::new()?,
                };
                let lock = new.map(|n| key.wrap(&n)).transpose()?;
                Ok((key, lock))
            })
            .await??;
            let work = |f: fn(&Path, &Key) -> Result<()>| {
                let (dir, key) = (store_dir.clone(), key.clone());
                insist(move || f(&dir, &key))
            };
            if lock.is_none() && before.is_some() {
                work(vault::remove).await?;
            }
            // A chave é guardada antes de cifrar: sem ela, uma queda no meio perderia os dados.
            let store = |lock: Option<Lock>| {
                self.store.edit_profile(id, |p| {
                    p.lock = lock;
                    Ok(())
                })
            };
            store(lock)?;
            if before.is_none() {
                work(vault::trust_loose).await?;
                if let Err(e) = work(vault::seal).await {
                    // Com o arquivo cifrado pronto, só faltou apagar as sobras: a senha já vale.
                    if !matches!(vault::left_open(&store_dir), Ok(Left::Nothing)) {
                        store(None)?;
                        work(vault::remove).await?;
                    }
                    return Err(e);
                }
            }
            anyhow::Ok(())
        }
        .await;
        self.closing.lock().unwrap().remove(id);
        self.emit("profiles", json!({}));
        changed
    }

    /// Testa o proxy antes de abrir. Um proxy que não responde impede a abertura.
    async fn checked_proxy(&self, id: &str) -> Result<Proxy> {
        let mut p = self.store.proxy(id)?;
        let fresh = p.last_check.as_ref().is_some_and(|c| {
            c.ok && chrono::DateTime::parse_from_rfc3339(&c.checked_at)
                .is_ok_and(|t| (chrono::Utc::now() - t.to_utc()).num_minutes() < 10)
        });
        // O teste guardado poupa a consulta do país, mas o proxy pode ter caído depois dele.
        if !fresh || (p.kind != ProxyKind::Wireguard && !proxy::answers(&p).await) {
            p = self.check_proxy(p).await?;
        }
        let c = p.last_check.as_ref().context(t!("proxy sem teste"))?;
        ensure!(c.ok, "o proxy {} falhou: {}", p.name, c.error);
        Ok(p)
    }

    /// A vez de um proxy na fila de testes da tela. Quem saiu da lista enquanto esperava não tem o que testar.
    pub async fn check_queued(&self, id: &str) -> Result<()> {
        let Some(p) = self.store.find_proxy(id)? else { return Ok(()) };
        self.check_proxy(p).await.map(drop)
    }

    pub async fn check_proxy(&self, mut p: Proxy) -> Result<Proxy> {
        p.last_check = Some(proxy::check(&p).await);
        // Ele pode ter sido editado ou apagado durante o teste.
        let _ = self.store.edit_proxy(&p.id, |now| {
            if now.same_exit(&p) {
                now.last_check = p.last_check.clone();
            }
            Ok(())
        });
        self.emit("proxies", json!({}));
        Ok(p)
    }

    /// Pede outro IP ao fornecedor e espera o proxy voltar.
    pub async fn change_ip(&self, id: &str) -> Result<Proxy> {
        let p = self.store.proxy(id)?;
        let check = proxy::change_ip(&p, Duration::from_secs(90), Duration::from_secs(4)).await;
        // Mesmo sem sucesso o teste salvo ficou velho: a próxima abertura precisa conferir de novo.
        let p = self.store.edit_proxy(id, |p| {
            p.last_check = check.as_ref().ok().cloned();
            Ok(p.clone())
        })?;
        self.emit("proxies", json!({}));
        let new = check?;
        // O fuso e o local de um navegador são escolhidos na abertura e não acompanham o IP.
        let open: Vec<_> = self.running.lock().unwrap().values().cloned().collect();
        let uses = |s: &Arc<Session>| self.store.profile(&s.profile_id).ok().filter(|x| x.proxy_id.as_deref() == Some(id) && is_outdated(x, s.timezone.as_deref(), &new));
        let names: Vec<String> = open.iter().filter_map(uses).map(|x| x.name).collect();
        if !names.is_empty() {
            self.emit("notice", json!({"ok": false, "text": t!("O IP de {} agora é de {} ({}), e estes perfis abertos seguem com o fuso e o local de antes; feche e abra de novo: {}", p.name, new.country_code, new.timezone, lang::list(names))}));
        }
        Ok(p)
    }

    /// Abre vários, poucos por vez, e já nas posições finais quando há organização pedida.
    pub async fn open_many(self: &Arc<Self>, ids: &[String], arrange: Option<layout::Arrange>, with: OpenWith) -> Result<Vec<Outcome>> {
        let spots = match &arrange {
            Some(a) => layout::plan(ids.len(), &self.areas(a)?, a)?.into_iter().map(Some).collect(),
            None => vec![None; ids.len()],
        };
        let spots: HashMap<String, Option<layout::Rect>> = ids.iter().cloned().zip(spots).collect();
        let out = self.open_at(ids, |id| *spots.get(id)?, with).await;
        if let Some(a) = arrange {
            self.arrange(ids, &a).await?;
        }
        Ok(out)
    }

    /// Abre alguns de cada vez, cada um no lugar que `spot` disser.
    pub(crate) async fn open_at(self: &Arc<Self>, ids: &[String], spot: impl Fn(&str) -> Option<layout::Rect>, with: OpenWith) -> Vec<Outcome> {
        let spots: Vec<_> = ids.iter().map(|id| spot(id)).collect();
        self.gave_up.lock().unwrap().retain(|id, _| !ids.contains(id));
        let asked = Instant::now();
        stream::iter(ids.iter().cloned().zip(spots))
            .map(|(id, spot)| {
                let (app, with) = (self.clone(), OpenWith { bounds: spot, ..with.clone() });
                async move {
                    if app.session(&id).is_some() {
                        app.undock_unseen(&id).await;
                    }
                    let opened = app.open_asked(&id, with, asked).await;
                    outcome(id, opened)
                }
            })
            .buffered(OPEN_AT_ONCE)
            .collect()
            .await
    }

    /// A pessoa mandou fechar: fecha também quem ainda está na fila para abrir.
    pub async fn give_up(&self, ids: &[String]) {
        self.gave_up.lock().unwrap().extend(ids.iter().map(|id| (id.clone(), Instant::now())));
        self.close_many(ids).await;
    }

    /// O mesmo para todos, até os que ainda esperam a vez.
    pub async fn give_up_all(&self) {
        // Um por um, e não um aviso geral: quem for pedido de novo depois disto continua aberto.
        let ids = self.store.all_profiles().unwrap_or_default().into_iter().map(|p| p.id);
        self.gave_up.lock().unwrap().extend(ids.chain(self.opening()).map(|id| (id, Instant::now())));
        self.close_all().await;
    }

    pub async fn close_many(&self, ids: &[String]) {
        self.release_games(ids).await;
        let sessions: Vec<_> = ids.iter().filter_map(|id| self.session(id)).collect();
        futures_util::future::join_all(sessions.iter().map(|s| s.close())).await;
    }

    pub async fn close_all(&self) {
        let ids: Vec<String> = self.running.lock().unwrap().keys().cloned().collect();
        self.close_many(&ids).await;
    }

    /// Fecha tudo com calma, para os dados e cookies serem gravados, antes de o app sair.
    pub async fn shut_down(&self) {
        self.quitting.store(true, Relaxed);
        let running: Vec<String> = self.runs.lock().unwrap().iter().filter(|r| r.run.finished_at.is_none()).map(|r| r.run.id.clone()).collect();
        running.iter().for_each(|id| self.cancel_run(id));
        self.close_all().await;
        // Espera um backup ou uma restauração em curso, e também quem estava abrindo.
        drop(self.data.write().await);
        self.close_all().await;
        self.wait_closing().await;
        // A planilha e o resumo de quem estava rodando são gravados depois do último passo. Só então a tarefa larga o canal.
        let _ = tokio::time::timeout(Duration::from_secs(10), async {
            while self.runs.lock().unwrap().iter().any(|r| !r.cancel.is_closed()) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await;
        let _ = crate::console::save_link(self.store.dir(), None);
        self.flush_traffic();
    }

    /// A API está mesmo no ar, e não só ligada nos ajustes.
    pub fn is_api_up(&self) -> bool {
        self.api.try_lock().is_ok_and(|t| t.as_ref().is_some_and(|t| !t.is_finished()))
    }

    pub fn is_quitting(&self) -> bool {
        self.quitting.load(Relaxed)
    }

    /// Cifrar ou apagar os dados de perfis grandes pode levar mais que fechar os navegadores.
    pub async fn wait_closing(&self) {
        while !self.closing.lock().unwrap().is_empty() {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    fn areas(&self, a: &layout::Arrange) -> Result<Vec<layout::Rect>> {
        let all = layout::monitors();
        let chosen: Vec<_> = all.iter().filter(|m| if a.monitors.is_empty() { m.primary } else { a.monitors.contains(&m.index) }).map(|m| m.work).collect();
        ensure!(!chosen.is_empty(), "o monitor escolhido não está conectado");
        Ok(chosen)
    }

    /// Organiza as janelas à vista na ordem recebida.
    pub async fn arrange(&self, ids: &[String], a: &layout::Arrange) -> Result<usize> {
        // As que estão no modo jogos têm lugar próprio, dentro do app.
        let sessions: Vec<_> = ids.iter().filter(|id| !self.plays(id)).filter_map(|id| self.session(id)).collect();
        futures_util::future::join_all(sessions.iter().map(|s| s.leave_fullscreen())).await;
        let windows: Vec<isize> = sessions.iter().filter_map(|s| s.window()).collect();
        let spots = layout::plan(windows.len(), &self.areas(a)?, a)?;
        for (w, r) in windows.iter().zip(&spots) {
            layout::place(*w, *r)?;
        }
        // Traz para a frente do último para o primeiro, deixando o primeiro no topo.
        for w in windows.iter().rev() {
            layout::focus(*w);
        }
        Ok(windows.len())
    }

    /// Mostrar traz de volta quem estava escondido; minimizar o deixa como está.
    pub async fn windows(&self, ids: &[String], action: &str) -> Result<()> {
        if action == "focus" {
            self.bring_back(ids).await?;
            for id in ids {
                self.undock_unseen(id).await;
            }
        }
        for w in ids.iter().filter(|id| !self.plays(id)).filter_map(|id| self.session(id)?.window()) {
            match action {
                "focus" => layout::focus(w),
                "minimize" => layout::minimize(w),
                _ => bail!("ação desconhecida: {action}"),
            }
        }
        Ok(())
    }

    /// Miniaturas das abas indicadas ou, sem indicação, da que está na frente em cada navegador aberto.
    pub async fn photos(&self, targets: Option<&[String]>, width: u32) -> Vec<Photo> {
        let wanted = |p: &Page| targets.is_none_or(|t| t.contains(&p.target_id));
        let sessions: Vec<_> = self.running.lock().unwrap().values().filter(|s| s.pages().iter().any(wanted)).cloned().collect();
        let shots = sessions.into_iter().map(|s| async move {
            let Ok(front) = s.active_page().await else { return vec![] };
            let pages = if targets.is_some() { s.pages().into_iter().filter(wanted).collect() } else { vec![front.clone()] };
            futures_util::future::join_all(pages.into_iter().map(|page| async {
                let front = page.target_id == front.target_id;
                let image = if front { s.photo(&page, width).await } else { s.still(&page).await };
                Photo { profile_id: s.profile_id.clone(), target_id: page.target_id, front, image: image.ok() }
            })).await
        });
        stream::iter(shots).buffer_unordered(PHOTOS_AT_ONCE).flat_map(stream::iter).collect().await
    }

    /// Limite de quadros só de uma aba; 0 é sem limite, e `None` segue o perfil.
    pub async fn eco_tab(&self, id: &str, target: &str, limit: Option<u32>) -> Result<()> {
        self.session(id).context(t!("o perfil não está aberto"))?.set_tab_eco(target, limit).await?;
        self.emit("sessions", json!({}));
        Ok(())
    }

    /// Mostra uma aba e traz a janela dela para a frente.
    pub async fn show_page(&self, id: &str, target: &str) -> Result<()> {
        let s = self.session(id).context(t!("o perfil não está aberto"))?;
        self.hide_profiles(&[id.into()], false).await;
        self.undock_unseen(id).await;
        s.cdp.call("Target.activateTarget", json!({"targetId": target}), None).await?;
        // Com mais de uma janela, é a da aba que precisa vir para a frente.
        if let Some(page) = s.pages().iter().find(|p| p.target_id == target) {
            layout::allow_focus(s.pid);
            s.cdp.call("Page.bringToFront", json!({}), Some(&page.session_id)).await?;
        }
        if let Some(w) = s.window() {
            layout::focus(w);
        }
        Ok(())
    }

    /// Abre o mesmo endereço em todas as janelas indicadas.
    pub async fn navigate(&self, ids: &[String], url: &str, new_tab: bool) -> Result<()> {
        let url = normalize_url(url);
        ensure!(!url.is_empty(), "informe o endereço");
        // A principal também navega; repetir dela para as outras abriria tudo em dobro. Só até ela terminar: uma janela lenta não cala as outras.
        let mut quiet = self.sync.lock().await.as_ref().and_then(|s| s.quiet_for(ids));
        let jobs = ids.iter().filter_map(|id| self.session(id)).map(|s| {
            let (url, quiet) = (url.clone(), quiet.take_if(|(master, _)| *master == s.profile_id));
            async move {
                let done = async {
                    if new_tab {
                        s.open_tab(&url, json!({})).await.map(drop)
                    } else {
                        let page = s.active_page().await?;
                        s.go(&page.session_id, &url)?.wait(crate::cdp::LIMIT).await.map(drop)
                    }
                }
                .await;
                if quiet.is_some() {
                    tokio::time::sleep(ECHO).await;
                }
                done
            }
        });
        for r in futures_util::future::join_all(jobs).await {
            r?;
        }
        Ok(())
    }

    // Sincronizador ----------------------------------------------------------

    pub async fn start_sync(&self, master: &str, followers: &[String]) -> Result<()> {
        ensure!(self.recording().await.is_none_or(|r| r.profile_id != master), "termine a gravação antes de sincronizar a partir desta janela");
        let m = self.session(master).context(t!("a janela principal precisa estar aberta"))?;
        self.hide_profiles(&[master.into()], false).await;
        let f: Vec<_> = followers.iter().filter(|id| *id != master).filter_map(|id| self.session(id)).collect();
        let mut slot = self.sync.lock().await;
        *slot = None;
        *slot = Some(Sync::start(m, f, self.store.settings()?.sync, self.events.clone()).await?);
        drop(slot);
        self.emit("sync", json!({}));
        Ok(())
    }

    pub async fn stop_sync(&self) {
        *self.sync.lock().await = None;
        self.emit("sync", json!({}));
    }

    pub async fn sync_status(&self) -> Option<SyncStatus> {
        self.sync.lock().await.as_ref().map(Sync::status)
    }

    /// Só para os testes, que não mexem no mouse da pessoa.
    #[doc(hidden)]
    pub async fn follow_click(&self, x: i32, y: i32, act: impl FnOnce() + Send + 'static) -> Result<()> {
        self.sync.lock().await.as_ref().context(t!("nada está sincronizando"))?.follow_click(x, y, act).await
    }

    /// Pausa ou retoma. Devolve se ficou em pausa; `None` quando nada está sincronizando.
    pub async fn pause_sync(&self, paused: Option<bool>) -> Option<bool> {
        let now = self.sync.lock().await.as_ref().map(|s| s.pause(paused));
        self.emit("sync", json!({}));
        now
    }

    /// Tira uma janela do sincronizador, ou a devolve, sem recomeçar.
    pub async fn sync_member(&self, id: &str, on: bool) -> Result<()> {
        self.sync.lock().await.as_ref().context(t!("nada está sincronizando"))?.member(id, on)?;
        self.emit("sync", json!({}));
        Ok(())
    }

    /// Deixa as abas das outras janelas iguais às da principal.
    pub async fn match_tabs(&self) -> Result<()> {
        self.sync.lock().await.as_ref().context(t!("nada está sincronizando"))?.match_tabs().await
    }

    /// Fecha as outras abas de cada janela e fica só com a que está na frente.
    pub async fn close_other_tabs(&self, ids: &[String]) -> Result<usize> {
        let quiet = self.sync.lock().await.as_ref().and_then(|s| s.quiet_for(ids));
        let done = async {
            let mut closed = 0;
            for s in ids.iter().filter_map(|id| self.session(id)) {
                let front = s.active_page().await?.target_id;
                for p in s.pages().iter().filter(|p| p.target_id != front) {
                    match s.close_tab(p).await {
                        Ok(()) => closed += 1,
                        // Já tinha fechado sozinha.
                        Err(_) if !s.pages().iter().any(|x| x.target_id == p.target_id) => {}
                        Err(e) => return Err(e),
                    }
                }
            }
            Ok(closed)
        }
        .await;
        if quiet.is_some() {
            tokio::time::sleep(ECHO).await;
        }
        done
    }

    /// Digita no campo em uso de cada janela, na ordem recebida.
    pub async fn type_in(&self, ids: &[String], text: &str, mode: TextMode, delay_ms: u64) -> Result<()> {
        let sessions: Vec<_> = ids.iter().filter_map(|id| self.session(id)).collect();
        ensure!(!sessions.is_empty(), "nenhum perfil aberto foi escolhido");
        let texts = share_text(text, mode, sessions.len())?;
        // A principal também recebe o texto; repetir dela para as outras digitaria duas vezes.
        let quiet = self.sync.lock().await.as_ref().map(Sync::quiet);
        let jobs = sessions.iter().zip(&texts).map(|(s, t)| type_at_focus(s, t, delay_ms));
        let done: Vec<Result<()>> = futures_util::future::join_all(jobs).await;
        if quiet.is_some() {
            tokio::time::sleep(ECHO).await;
        }
        drop(quiet);
        done.into_iter().collect()
    }

    async fn drop_from_sync(&self, id: &str) {
        let mut slot = self.sync.lock().await;
        if let Some(s) = slot.as_mut() {
            if s.leave(id) {
                *slot = None;
            }
            drop(slot);
            self.emit("sync", json!({}));
        }
    }

    // Roteiros ---------------------------------------------------------------

    pub fn runs(&self) -> Vec<Run> {
        self.runs.lock().unwrap().iter().rev().map(|r| r.run.clone()).collect()
    }

    pub fn save_script(&self, mut s: Script) -> Result<Script> {
        ensure!(!s.name.trim().is_empty(), "o roteiro precisa de um nome");
        if s.id.is_empty() {
            s.id = new_id();
        }
        s.updated_at = now();
        self.store.save_script(&s)?;
        self.emit("scripts", json!({}));
        Ok(s)
    }

    pub fn delete_script(&self, id: &str) -> Result<()> {
        self.store.delete_script(id)?;
        self.emit("scripts", json!({}));
        Ok(())
    }

    /// Começa a execução e devolve o id dela. Planilha com problema é recusada aqui, antes de abrir
    /// qualquer navegador.
    pub fn run_script(self: &Arc<Self>, script_id: &str, options: RunOptions, by: RunBy) -> Result<String> {
        let mut script = self.store.script(script_id)?;
        ensure!(!script.steps.is_empty(), "o roteiro não tem passos");
        ensure!(!options.profile_ids.is_empty(), "escolha pelo menos um perfil");
        if options.light {
            engines::light(&self.store)?;
        }
        let profiles: Vec<Profile> = options.profile_ids.iter().map(|id| self.store.profile(id)).collect::<Result<_>>()?;
        let rows = match options.data_file.as_deref().filter(|f| !f.trim().is_empty()) {
            Some(f) => share_rows(&sheet::read(Path::new(f))?, &profiles, options.data_mode)?,
            None => vec![vec![Default::default()]; profiles.len()],
        };
        if by == RunBy::Person && script.options != options {
            // A próxima execução já abre com as mesmas escolhas.
            script.options = options.clone();
            self.store.save_script(&script)?;
            self.emit("scripts", json!({}));
        }
        let id = new_id();
        let dir = self.store.dir().join("results").join(format!("{}_{id}", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")));
        let run = Run {
            id: id.clone(), script_name: script.name.clone(), scheduled: by == RunBy::Schedule, assistant: by == RunBy::Assistant, started_at: now(), results_dir: dir.to_string_lossy().into_owned(),
            profiles: profiles.iter().zip(&rows).map(|(p, rows)| RunProfile {
                profile_id: p.id.clone(), name: p.name.clone(), status: "waiting".into(),
                rows: if options.data_file.is_some() { rows.len() } else { 0 }, data: json!({}), ..Default::default()
            }).collect(),
            ..Default::default()
        };
        let cancel = watch::channel(false).0;
        let job = Arc::new(RunJob { id: id.clone(), script, output: Output::new(dir.clone()), dir, rows, close_after: options.close_after, headless: options.headless, light: options.light, cancel: cancel.subscribe() });
        {
            let mut runs = self.runs.lock().unwrap();
            runs.push(Active { run, cancel });
            // Esquece as mais antigas, mas nunca uma que ainda está rodando.
            while runs.len() > 50 {
                let Some(i) = runs.iter().position(|r| r.run.finished_at.is_some()) else { break };
                runs.remove(i);
            }
        }
        self.emit("runs", json!({}));
        let app = self.clone();
        tokio::spawn(async move {
            stream::iter(profiles.iter().enumerate())
                .for_each_concurrent(options.at_once.clamp(1, 20), |(i, p)| app.run_one(&job, i, p))
                .await;
            let problem = crate::plain::plain(&job.output.finish().join(lang::semicolon()));
            app.update_run(&job.id, |r| {
                r.finished_at = Some(now());
                r.problem = problem;
            });
            let run = app.runs().into_iter().find(|r| r.id == job.id);
            if let Some(text) = run.as_ref().filter(|r| r.scheduled).and_then(failures) {
                // Ninguém está olhando a tela numa execução agendada.
                app.emit("notice", json!({"ok": false, "alert": true, "text": t!("Agendamento de {}: {text}", job.script.name)}));
            }
            let saved = std::fs::create_dir_all(&job.dir).and_then(|_| std::fs::write(job.dir.join(SUMMARY), serde_json::to_vec_pretty(&run).unwrap_or_default()));
            if let Err(e) = saved {
                tracing::warn!("resultado do roteiro: {e}");
            }
        });
        Ok(id)
    }

    async fn run_one(self: &Arc<Self>, job: &RunJob, index: usize, p: &Profile) {
        let status = |s: &str| self.update_run(&job.id, |r| r.profiles[index].status = s.into());
        let mut cancel = job.cancel.clone();
        let mut cancelled = Box::pin(async move {
            if cancel.wait_for(|c| *c).await.is_err() {
                std::future::pending::<()>().await;
            }
        });
        if job.rows[index].is_empty() {
            return status("skipped"); // há menos linhas do que perfis
        }
        // Dois roteiros na mesma janela disputariam o teclado: o segundo espera a vez.
        let turn = self.turns.lock().unwrap().entry(p.id.clone()).or_default().clone();
        let _turn = tokio::select! {
            biased;
            _ = &mut cancelled => return status("cancelled"),
            t = turn.lock_owned() => t,
        };
        status("running");
        let live = self.session(&p.id).filter(|s| !s.cdp.is_closed());
        let was_open = live.is_some() || self.opening.lock().unwrap().contains(&p.id);
        // A abertura não é interrompida no meio: sobraria um navegador que ninguém acompanha.
        // Um que já está aberto fica como está: abri-lo de novo traria a janela para a frente de quem está usando o computador.
        let opened = match live {
            Some(s) => Ok(s),
            None => self.open(&p.id, OpenWith { headless: job.headless, light: job.light, ..Default::default() }).await,
        };
        let mine = opened.as_ref().ok().cloned();
        let result = match opened {
            Err(e) if e.is::<GaveUp>() => Ok(false),
            Err(e) => Err(e),
            Ok(s) => {
                let _automating = s.automate();
                let limit = match job.script.limit_minutes {
                    0 => Duration::from_secs(365 * 86_400),
                    m => Duration::from_secs(u64::from(m) * 60),
                };
                tokio::select! {
                    biased;
                    _ = &mut cancelled => Ok(false),
                    r = tokio::time::timeout(limit, self.work(&s, job, index, p)) => match r {
                        Ok(r) => r.map(|()| true),
                        Err(_) => Err(anyhow::anyhow!(t!("passou do limite de {} min", job.script.limit_minutes))),
                    },
                    // O que falta pode não precisar dele, como salvar na planilha depois de fechar a última aba.
                    () = async { s.gone().await; tokio::time::sleep(CLOSED_GRACE).await } => Err(anyhow::anyhow!(t!("o navegador foi fechado no meio do roteiro"))),
                }
            }
        };
        // Só fecha o que o próprio roteiro abriu, e não o que a pessoa abriu de novo depois de fechar aquele.
        let same = || mine.zip(self.session(&p.id)).is_some_and(|(a, b)| Arc::ptr_eq(&a, &b));
        if job.close_after && !was_open && same() {
            self.close_many(std::slice::from_ref(&p.id)).await;
        }
        self.update_run(&job.id, |r| {
            let e = &mut r.profiles[index];
            match result {
                Ok(done) => e.status = if done { "done" } else { "cancelled" }.into(),
                Err(err) => {
                    e.status = "error".into();
                    e.message = crate::plain::reason(&err);
                }
            }
        });
    }

    /// Executa o roteiro uma vez por linha de dados deste perfil.
    async fn work(&self, s: &Arc<Session>, job: &RunJob, index: usize, p: &Profile) -> Result<()> {
        let update = |change: &dyn Fn(&mut RunProfile)| self.update_run(&job.id, |r| change(&mut r.profiles[index]));
        let note = |text: String| update(&|e| if e.log.len() < 200 { e.log.push(text.clone()) });
        let rows = &job.rows[index];
        let many = rows.len() > 1;
        let mut failures: Vec<String> = vec![];
        for (n, row) in rows.iter().enumerate() {
            update(&|e| e.row = n + 1);
            let mut vars = Vars::default();
            for (k, v) in [("perfil", &p.name), ("nome", &p.name), ("notas", &p.notes)] {
                vars.set(k, v.as_str());
            }
            for (k, v) in [("usuario", &p.account.username), ("senha", &p.account.password), ("chave2fa", &p.account.totp)] {
                if !v.is_empty() {
                    vars.set(k, v.as_str());
                }
            }
            vars.set("indice", index as u64 + 1);
            vars.set("linha", row.number as u64);
            for (k, v) in &row.cells {
                vars.set(k, v.as_str()); // uma coluna "nome" vale mais que o nome do perfil
            }
            let report = |r: Report| match r {
                Report::Step(place) => update(&|e| e.step = place.clone()),
                Report::Data(name, value) => update(&|e| e.data[&name] = value.clone()),
                Report::Saved => update(&|e| e.saved += 1),
                Report::Ignored(text) => note(if many { t!("linha {}: {text}", row.number) } else { text }),
                Report::Did(text) => {
                    let text = if many { t!("linha {}: {text}", row.number) } else { text };
                    update(&|e| record(&mut e.did, &text));
                }
            };
            let mut runner = automation::Runner {
                session: s.clone(), store: &self.store, vars, dir: &job.dir, output: &job.output,
                label: automation::file_label(&p.name, index + 1), report: &report, tabs: Default::default(), literal: false,
            };
            let Err(e) = runner.run(&job.script.steps, String::new(), 1, 0).await else { continue };
            // A imagem da tela na hora da falha costuma explicar o motivo.
            if failures.len() < 20 && !s.cdp.is_closed() {
                if let Ok(Ok(file)) = tokio::time::timeout(Duration::from_secs(10), runner.screenshot(&t!("-falha"))).await {
                    update(&|e| e.data[&t!("tela na falha")] = json!(file));
                }
            }
            if !many || s.cdp.is_closed() {
                return Err(e);
            }
            failures.push(t!("linha {}: {}", row.number, crate::plain::reason(&e)));
            note(failures[failures.len() - 1].clone());
        }
        ensure!(failures.is_empty(), "{} de {} linhas falharam. A primeira foi a {}", failures.len(), rows.len(), failures[0]);
        Ok(())
    }

    pub fn cancel_run(&self, id: &str) {
        if let Some(r) = self.runs.lock().unwrap().iter_mut().find(|r| r.run.id == id && r.run.finished_at.is_none()) {
            r.run.cancelled = true;
            let _ = r.cancel.send(true);
        }
        self.emit("runs", json!({}));
    }

    fn update_run(&self, id: &str, change: impl FnOnce(&mut Run)) {
        if let Some(r) = self.runs.lock().unwrap().iter_mut().find(|r| r.run.id == id) {
            change(&mut r.run);
        }
        self.emit("runs", json!({}));
    }

    // Agendamentos -----------------------------------------------------------

    pub fn save_schedule(&self, mut s: Schedule) -> Result<Schedule> {
        self.store.script(&s.script_id)?;
        ensure!(!s.options.profile_ids.is_empty(), "escolha pelo menos um perfil");
        let next = schedule::next(&s.when, &chrono::Local::now())?;
        ensure!(!s.enabled || next.is_some(), "esse horário já passou");
        if s.id.is_empty() {
            s.id = new_id();
        } else if let Some(old) = self.store.schedules()?.into_iter().find(|o| o.id == s.id) {
            (s.last_run_at, s.last_run_id) = (old.last_run_at, old.last_run_id);
        }
        s.last_problem.clear();
        let next = next.filter(|_| s.enabled);
        schedule::mark(&mut s, next);
        self.store.save_schedule(&s)?;
        self.emit("schedules", json!({}));
        Ok(s)
    }

    pub fn delete_schedule(&self, id: &str) -> Result<()> {
        self.store.delete_schedule(id)?;
        self.emit("schedules", json!({}));
        Ok(())
    }

    /// Inicia os agendamentos vencidos e marca a próxima vez de cada um. Um que falha não segura os outros.
    pub fn fire_due(self: &Arc<Self>, now: chrono::DateTime<chrono::Local>) -> Result<()> {
        let mut result = Ok(());
        for s in self.store.schedules()?.into_iter().filter(|s| s.enabled) {
            let Err(e) = self.fire(s.clone(), now) else {
                self.stuck.lock().unwrap().remove(&s.id);
                continue;
            };
            if self.stuck.lock().unwrap().insert(s.id.clone()) {
                self.warn_schedule(&s, &e);
            }
            result = result.and(Err(e));
        }
        result
    }

    fn fire(self: &Arc<Self>, mut s: Schedule, now: chrono::DateTime<chrono::Local>) -> Result<()> {
        if schedule::follow_zone(&mut s, &now.timezone()) {
            self.store.save_schedule(&s).context(t!("não foi possível acertar o horário pelo novo fuso do computador"))?;
            self.emit("schedules", json!({}));
        }
        let due = s.next_run_at.as_deref().and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok());
        if due.is_some_and(|d| d > now) {
            return Ok(());
        }
        // A próxima vez é guardada antes de rodar: sem isso, a mesma hora rodaria de novo a cada volta.
        let next = schedule::next(&s.when, &now)?;
        s.enabled = next.is_some();
        schedule::mark(&mut s, next);
        self.store.save_schedule(&s).context(t!("não rodou porque não foi possível guardar a próxima vez"))?;
        // Alguns minutos de atraso são normais: o computador pode ter acabado de acordar.
        let missed = due.is_none_or(|d| (now.to_utc() - d.to_utc()).num_minutes() >= 5) && !s.catch_up;
        let busy = s.last_run_id.as_ref().is_some_and(|id| self.runs.lock().unwrap().iter().any(|r| r.run.id == *id && r.run.finished_at.is_none()));
        let started = if missed {
            Err(anyhow::anyhow!(t!("não rodou porque o app estava fechado ou o computador, suspenso")))
        } else if busy {
            Err(anyhow::anyhow!(t!("não rodou porque a execução anterior ainda não tinha terminado")))
        } else {
            self.start_schedule(&s)
        };
        match started {
            Ok(id) => {
                (s.last_run_at, s.last_run_id) = (Some(now.to_utc().to_rfc3339()), Some(id));
                s.last_problem.clear();
            }
            Err(e) => {
                s.last_problem = crate::plain::reason(&e);
                self.warn_schedule(&s, &e);
            }
        }
        let saved = self.store.save_schedule(&s).context(t!("não foi possível guardar como foi a última vez"));
        self.emit("schedules", json!({}));
        saved
    }

    fn warn_schedule(&self, s: &Schedule, e: &anyhow::Error) {
        let name = self.store.script(&s.script_id).map(|x| x.name).unwrap_or_default();
        self.emit("notice", json!({"ok": false, "alert": true, "text": t!("Agendamento de {name}: {e:#}")}));
    }

    fn start_schedule(self: &Arc<Self>, s: &Schedule) -> Result<String> {
        // Perfis apagados depois de agendar não impedem os outros de rodar.
        let live: HashSet<String> = self.store.profiles()?.into_iter().map(|p| p.id).collect();
        let mut options = s.options.clone();
        options.profile_ids.retain(|id| live.contains(id));
        ensure!(!options.profile_ids.is_empty(), "os perfis escolhidos foram apagados");
        self.run_script(&s.script_id, options, RunBy::Schedule)
    }

    pub async fn schedule_loop(self: Arc<Self>) {
        loop {
            let now = chrono::Local::now();
            for done in [self.fire_due(now), self.fire_reminders(now.naive_local())] {
                if let Err(e) = done {
                    tracing::warn!("agendamentos: {e:#}");
                }
            }
            self.flush_traffic();
            self.save_energy();
            tokio::time::sleep(Duration::from_secs(10)).await;
        }
    }

    // Backup -----------------------------------------------------------------

    pub async fn backup(self: &Arc<Self>, dest: Option<PathBuf>, password: Option<String>, only: Option<Vec<String>>, auto: bool) -> Result<BackupInfo> {
        let settings = self.store.settings()?;
        let full = only.is_none();
        let dest = dest.unwrap_or_else(|| Path::new(&settings.backup_dir).join(backup::file_name(auto)));
        let password = password.filter(|p| !p.is_empty()).unwrap_or_else(|| settings.backup_password.clone());
        let _one = self.packing.lock().await;
        let _guard = self.data.try_read().context(t!("aguarde a restauração terminar"))?;
        let open: Vec<Arc<Session>> = self.running.lock().unwrap().values().cloned().collect();
        futures_util::future::join_all(open.iter().map(|s| s.snapshot_cookies())).await;
        let running: HashSet<String> = open.iter().map(|s| s.profile_id.clone()).collect();
        let app = self.clone();
        let info = tokio::task::spawn_blocking(move || {
            backup::create(&app.store, &dest, &password, only.as_deref(), &running, |done, total| {
                app.emit("backup", json!({"done": done, "total": total}));
            })
        })
        .await??;
        if full {
            self.store.edit_settings(|s| {
                s.last_backup_at = Some(now());
                Ok(())
            })?;
        }
        if auto {
            let dir = Path::new(&settings.backup_dir);
            // O de agora está pronto: dar isto como falha faria outro inteiro a cada hora.
            if let Err(e) = backup::prune(dir, settings.backup_keep as usize, dir == self.store.dir().join("backups")) {
                self.emit("notice", json!({"ok": false, "text": t!("O backup foi feito, mas um antigo não pôde ser apagado: {e:#}")}));
            }
        }
        self.emit("settings", json!({}));
        Ok(info)
    }

    /// Mexer nos dados de todos os perfis exige que nada os esteja usando.
    /// Desfaz a restauração que parou no meio e não pôde ser desfeita ao abrir o app, e termina a mudança de pasta: o disco
    /// dos perfis pode ter voltado.
    async fn finish_undo(self: &Arc<Self>) -> Result<()> {
        let _one = self.undoing.lock().await;
        if self.store.unfinished() || place::unfinished(&self.store) {
            let _guard = self.data.try_write().context(t!("aguarde a restauração do backup terminar"))?;
            let app = self.clone();
            tokio::task::spawn_blocking(move || -> Result<()> {
                let tell = |text: String| app.emit("notice", json!({"ok": false, "text": text}));
                if place::unfinished(&app.store) {
                    place::resume(&app.store).context(t!("a mudança da pasta dos perfis parou no meio e precisa terminar antes"))?.into_iter().for_each(&tell);
                }
                backup::settle(&app.store).context(t!("uma restauração parou no meio e precisa ser desfeita antes"))?.into_iter().for_each(|undone| tell(undone.to_string()));
                Ok(())
            })
            .await??;
        }
        Ok(())
    }

    fn check_idle(&self, to: &str) -> Result<()> {
        ensure!(self.running.lock().unwrap().is_empty() && self.closing.lock().unwrap().is_empty(), "feche todos os navegadores antes de {to}");
        ensure!(self.runs.lock().unwrap().iter().all(|r| r.run.finished_at.is_some()), "espere os roteiros terminarem antes de {to}");
        Ok(())
    }

    /// Leva os dados dos perfis para outra pasta; `None` volta à do app.
    pub async fn move_profiles(self: &Arc<Self>, dir: Option<PathBuf>, without: bool) -> Result<Moved> {
        let _one = self.changing_settings.lock().await;
        // Se não der, segue: escolher outra pasta é a saída de quem perdeu o disco da atual.
        let _ = self.finish_undo().await;
        let guard = self.data.try_write().context(t!("aguarde os perfis abrirem ou o backup terminar"))?;
        self.check_idle(&t!("mudar a pasta"))?;
        let app = self.clone();
        let moved = tokio::task::spawn_blocking(move || {
            let percent = app.percent("perfis");
            place::change(&app.store, dir.as_deref(), without, percent)
        })
        .await?;
        drop(guard);
        // A pasta escolhida pode ser a de um disco que trocou de letra no meio de uma mudança.
        if moved.is_ok() {
            if let Err(e) = self.finish_undo().await {
                self.emit("notice", json!({"ok": false, "text": lang::chain(&e)}));
            }
        }
        self.emit("all", json!({}));
        moved
    }

    /// Os motores que faltarem depois disso ficam para `fetch_missing_engines`.
    pub async fn restore(self: &Arc<Self>, file: PathBuf, password: Option<String>, mode: RestoreMode) -> Result<RestoreInfo> {
        let _one = self.changing_settings.lock().await;
        let _guard = self.data.try_write().context(t!("aguarde os perfis abrirem ou o backup terminar"))?;
        self.check_idle(&t!("restaurar"))?;
        let before = self.store.settings()?;
        let password = password.filter(|p| !p.is_empty()).unwrap_or_else(|| before.backup_password.clone());
        let app = self.clone();
        let info = tokio::task::spawn_blocking(move || backup::restore(&app.store, &file, &password, mode)).await??;
        *self.runs.lock().unwrap() = past_runs(&self.store.dir().join("results"));
        if info.settings {
            if let Err(e) = self.apply_settings(&before, self.store.settings()?).await {
                self.emit("notice", json!({"ok": false, "text": t!("Tudo foi restaurado, mas a API ficou desligada: {e:#}")}));
            }
        }
        self.emit("all", json!({}));
        Ok(info)
    }

    /// Baixa de novo os motores que o app tinha e que não estão neste computador.
    pub async fn fetch_missing_engines(self: &Arc<Self>) {
        for e in engines::missing(&self.store).unwrap_or_default() {
            let result = if e.origin == "downloaded" { self.fetch_engine(&e.id).await } else { Err(anyhow::anyhow!(t!("aponte o arquivo de novo em Motores"))) };
            let (ok, text) = match result {
                Ok(new) => (true, t!("{} está pronto para usar", new.name)),
                Err(x) => (false, t!("{} {} ainda não está neste computador: {x:#}", e.name, e.version)),
            };
            self.emit("notice", json!({"ok": ok, "text": text}));
        }
    }

    pub async fn fetch_engine(&self, id: &str) -> Result<Engine> {
        let engine = self.store.added_engines()?.into_iter().find(|e| e.id == id).context(t!("motor não encontrado"))?;
        let result = engines::fetch_again(&self.store, &engine, self.percent(id)).await;
        self.emit("all", json!({}));
        result
    }

    /// Avisa a tela só quando a porcentagem muda, e do fim quando a função devolvida é largada.
    pub fn percent<'a>(&'a self, what: &'a str) -> impl Fn(u64, u64) + 'a {
        let progress = Progress { app: self, what, last: AtomicU64::new(u64::MAX) };
        move |done, total| progress.tell(done, total)
    }

    /// Verifica de tempos em tempos se está na hora do backup automático.
    pub async fn backup_loop(self: Arc<Self>) {
        let (mut failed, mut told) = (None, false);
        loop {
            tokio::time::sleep(Duration::from_secs(120)).await;
            self.backup_turn(&mut failed, &mut told).await;
        }
    }

    /// `failed` é quando o último falhou, e `told`, se a falta da senha já teve aviso.
    async fn backup_turn(self: &Arc<Self>, failed: &mut Option<Instant>, told: &mut bool) {
        let Ok(s) = self.store.settings() else { return };
        if s.backup_every_hours == 0 {
            return;
        }
        // O automático não liga sem senha: vazia, ela foi guardada por outro Windows, ou antes de a senha deste ser redefinida.
        if s.backup_password.is_empty() {
            if !std::mem::replace(told, true) {
                self.emit("notice", json!({"ok": false, "text": t!("O backup automático está parado: o Windows não consegue mais abrir a senha guardada. Digite a senha de novo na página Backup")}));
            }
            return;
        }
        *told = false;
        if backup_is_due(s.last_backup_at.as_deref(), s.backup_every_hours, failed.map(|t| t.elapsed()), chrono::Utc::now()) {
            match self.backup(None, None, None, true).await {
                Ok(i) => {
                    *failed = None;
                    let open = if i.partial.is_empty() { String::new() } else { t!(". Abertos ou com arquivos que não puderam ser lidos: {}", lang::list(&i.partial)) };
                    self.emit("notice", json!({"ok": true, "text": t!("Backup automático salvo em {}{open}", i.path)}));
                }
                Err(e) => {
                    *failed = Some(Instant::now());
                    self.emit("notice", json!({"ok": false, "text": t!("O backup automático falhou e será tentado de novo em uma hora: {e:#}")}));
                }
            }
        }
    }

    // Configurações e API ----------------------------------------------------

    /// Muda só os ajustes de `patch`, no formato de um JSON Merge Patch. Os outros podem ter mudado aqui
    /// enquanto a tela estava aberta.
    pub async fn change_settings(self: &Arc<Self>, patch: &Value) -> Result<Settings> {
        let _one = self.changing_settings.lock().await;
        let mut v = serde_json::to_value(self.store.settings()?)?;
        merge(&mut v, patch)?;
        self.save_settings(serde_json::from_value(v)?).await
    }

    pub async fn save_settings(self: &Arc<Self>, mut s: Settings) -> Result<Settings> {
        ensure!(s.backup_password.is_empty() || s.backup_password.chars().count() >= 8, "a senha de backup precisa de pelo menos 8 caracteres");
        let before = self.store.settings()?;
        // Já ligado e sem senha, o Windows é que não abre mais a guardada: isso não impede mudar outro ajuste.
        let same = (s.backup_every_hours, &s.backup_password) == (before.backup_every_hours, &before.backup_password);
        ensure!(same || s.backup_every_hours == 0 || !s.backup_password.is_empty(), "defina a senha de backup para ligar o automático");
        if s.hotkeys != before.hotkeys {
            desk::check_hotkeys(&s.hotkeys, &before.hotkeys)?;
        }
        // Só o que foi escrito agora: uma regra ruim já guardada não impede mudar outro ajuste.
        s.link_rules.iter().filter(|r| !before.link_rules.iter().any(|b| b.site == r.site)).try_for_each(|r| sites::check(&r.site))?;
        s.block_exceptions.iter().filter(|e| !before.block_exceptions.contains(e)).try_for_each(|e| sites::check(e))?;
        s.direct_sites = direct::clean(&s.direct_sites)?;
        // Duas regras para o mesmo site, escritas de jeitos diferentes: vale a última.
        for r in std::mem::take(&mut s.link_rules) {
            let site = sites::clean(&r.site);
            s.link_rules.retain(|x| x.site != site);
            s.link_rules.push(LinkRule { site, ..r });
        }
        ensure!(s.hook_url.is_empty() || url::Url::parse(&s.hook_url).is_ok_and(|u| matches!(u.scheme(), "http" | "https")), "o endereço chamado ao abrir precisa começar com http:// ou https://");
        ensure!(s.sync.delay_min_ms <= s.sync.delay_max_ms && s.sync.delay_max_ms <= 60_000, "o atraso mínimo precisa ser menor que o máximo, e o máximo é 60 segundos");
        for token in [&mut s.api_token, &mut s.mcp_token] {
            if token.is_empty() {
                *token = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
            }
        }
        let old = self.store.edit_settings(|now| {
            // Estes mudam sozinhos.
            s.last_backup_at = now.last_backup_at.clone();
            s.profiles_dir = now.profiles_dir.clone();
            s.browser_registered = now.browser_registered;
            Ok(std::mem::replace(now, s.clone()))
        })?;
        self.apply_settings(&old, s).await
    }

    /// Põe em prática os ajustes já gravados.
    async fn apply_settings(self: &Arc<Self>, old: &Settings, mut s: Settings) -> Result<Settings> {
        if s.language != old.language {
            lang::set(s.language);
            // Os nomes das extensões e dos status de fábrica e a descrição da Colmeia no Windows ficaram guardados na língua de antes.
            let _ = extensions::refresh(&self.store);
            let _ = self.store.translate_statuses();
            if let Err(e) = std::env::current_exe().map_err(Into::into).and_then(|exe| links::translate(&exe.to_string_lossy())) {
                tracing::warn!("registro do navegador: {e:#}");
            }
        }
        if let Some(h) = &*self.hotkeys.lock().unwrap() {
            let _ = h.send(s.hotkeys.clone());
        }
        if let Some(sync) = &*self.sync.lock().await {
            sync.configure(s.sync.clone());
        }
        self.reload_blocklist();
        self.direct.send_replace(Arc::new(Direct::new(&s.direct_sites)));
        self.save_energy();
        self.auto_eco.store(s.auto_eco_limit(), Relaxed);
        let api = |s: &Settings| (s.api_enabled, s.mcp_enabled, s.api_port, s.api_token.clone(), s.mcp_token.clone());
        // Só quando muda algo dela: reiniciar corta as chamadas em andamento.
        let started = if api(old) == api(&s) { Ok(()) } else { self.restart_api().await };
        if started.is_err() {
            // Porta ocupada: não deixa a tela dizer que a API está ligada.
            (s.api_enabled, s.mcp_enabled) = (false, false);
            self.store.edit_settings(|now| {
                (now.api_enabled, now.mcp_enabled) = (false, false);
                Ok(())
            })?;
        }
        self.emit("settings", json!({}));
        started.map(|()| s)
    }

    /// Sobe a API ligada que não conseguiu subir da última vez, por exemplo por a porta estar ocupada.
    pub async fn ensure_api(self: &Arc<Self>) -> Result<()> {
        let up = self.api.lock().await.as_ref().is_some_and(|t| !t.is_finished());
        if up { Ok(()) } else { self.restart_api().await }
    }

    pub async fn restart_api(self: &Arc<Self>) -> Result<()> {
        let mut slot = self.api.lock().await;
        if let Some(old) = slot.take() {
            old.abort();
            let _ = old.await;
        }
        let s = self.store.settings()?;
        crate::console::save_link(self.store.dir(), None)?;
        if s.api_enabled || s.mcp_enabled {
            *slot = Some(crate::api::serve(self.clone(), s.clone()).await?);
            crate::console::save_link(self.store.dir(), Some(&s))?;
        }
        Ok(())
    }
}

fn merge(to: &mut Value, patch: &Value) -> Result<()> {
    for (k, x) in patch.as_object().context(t!("ajustes inválidos"))? {
        let at = to.get_mut(k).with_context(|| t!("campo desconhecido: {k}"))?;
        if x.is_object() && at.is_object() { merge(at, x)? } else { *at = x.clone() }
    }
    Ok(())
}

/// Últimas execuções de outras vezes em que o app esteve aberto.
fn past_runs(dir: &Path) -> Vec<Active> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    dirs.sort(); // o nome começa pela data
    let recent = dirs.split_off(dirs.len().saturating_sub(20));
    let read = |d: &PathBuf| {
        let run: Run = serde_json::from_slice(&std::fs::read(d.join(SUMMARY)).ok()?).ok()?;
        // Num backup de outro computador, a pasta estava em outro lugar.
        Some(Run { results_dir: d.to_string_lossy().into_owned(), ..run })
    };
    recent.iter().filter_map(read).map(|run| Active { run, cancel: watch::channel(false).0 }).collect()
}

pub(crate) fn outcome<T>(id: String, r: Result<T>) -> Outcome {
    let country_changed = r.as_ref().err().is_some_and(|e| e.is::<CountryChanged>());
    let locked = r.as_ref().err().is_some_and(|e| e.is::<Locked>() || e.is::<vault::WrongPassword>());
    let gave_up = r.as_ref().err().is_some_and(|e| e.is::<GaveUp>());
    Outcome { profile_id: id, locked, gave_up, ok: r.is_ok(), error: r.err().map(|e| crate::plain::reason(&e)).unwrap_or_default(), country_changed }
}

/// O que dizer de uma execução que não deu certo em algum perfil.
fn failures(run: &Run) -> Option<String> {
    let bad: Vec<&RunProfile> = run.profiles.iter().filter(|p| p.status == "error").collect();
    let rest = if bad.len() > 1 { t!(" (e mais {} de {} perfis)", bad.len() - 1, run.profiles.len()) } else { String::new() };
    let first = bad.first().map(|p| t!("falhou em {}: {}{rest}", p.name, p.message));
    let sheet = (!run.problem.is_empty()).then(|| t!("falha ao {}", run.problem));
    let all: Vec<String> = first.into_iter().chain(sheet).collect();
    (!all.is_empty()).then(|| all.join(lang::semicolon()))
}

/// Quantas ações da IA ficam guardadas, por perfil em cada execução.
const DID: usize = 500;

/// O que passa do limite não some calado.
fn record(did: &mut Vec<String>, text: &str) {
    match did.len() {
        n if n < DID => did.push(text.into()),
        DID => did.push(t!("o que veio depois não foi guardado")),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proxy::tests::geo_proxy;

    struct Temp(PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    fn app() -> (Temp, Arc<App>) {
        let dir = std::env::temp_dir().join(format!("colmeia-{}", new_id()));
        let app = App::new(&dir).unwrap();
        (Temp(dir), app) // nesta ordem o banco fecha antes de a pasta ser apagada
    }
    /// Perfis num motor que é um arquivo vazio: abrir falha só na hora de iniciar o navegador.
    fn profiles_without_browser(dir: &Temp, app: &App, base: Profile, count: usize) -> Vec<String> {
        let fake = dir.0.join("x.exe");
        std::fs::write(&fake, b"").unwrap();
        app.store.save_engine(&Engine { id: "x".into(), name: "X".into(), kind: EngineKind::Chromium, path: fake.to_string_lossy().into_owned(), version: "1".into(), origin: "custom".into() }).unwrap();
        app.create_profiles(Profile { engine_id: Some("x".into()), ..base }, count).unwrap().into_iter().map(|p| p.id).collect()
    }

    #[test]
    fn a_lista_do_que_a_ia_fez_diz_quando_foi_cortada() {
        let mut did = vec![];
        (0..DID + 5).for_each(|i| record(&mut did, &i.to_string()));
        assert_eq!((did.len(), did[DID - 1].as_str(), did[DID].as_str()), (DID + 1, "499", "o que veio depois não foi guardado"));
    }

    #[tokio::test]
    async fn mudancas_ao_mesmo_tempo_nao_se_perdem() {
        let (_dir, app) = app();
        let p = app.create_profiles(Profile::default(), 1).unwrap().remove(0);
        std::thread::scope(|s| {
            for n in 0..40 {
                let (app, id) = (&app, &p.id);
                s.spawn(move || app.store.edit_profile(id, |p| { p.tags.push(n.to_string()); Ok(()) }).unwrap());
            }
        });
        assert_eq!(app.store.profile(&p.id).unwrap().tags.len(), 40);

        // Só os ajustes enviados mudam, inclusive dentro de um grupo deles.
        let (gap, mouse) = (json!({"windowGap": 9}), json!({"sync": {"mouse": false}}));
        let (a, b) = tokio::join!(app.change_settings(&gap), app.change_settings(&mouse));
        let s = b.and(a).and(app.store.settings()).unwrap();
        assert!(s.window_gap == 9 && !s.sync.mouse && s.sync.scroll);
        for wrong in [json!({"linkRules": [{"site": "não é site", "profileId": "p"}]}), json!({"blockExceptions": ["não é site"]})] {
            assert!(app.change_settings(&wrong).await.unwrap_err().to_string().contains("não é um site"));
        }
        app.store.edit_settings(|s| { (s.block_exceptions, s.backup_every_hours) = (vec!["de antes".into()], 24); Ok(()) }).unwrap();
        assert!(app.change_settings(&json!({"blockExceptions": ["de antes", "ok.com"]})).await.is_ok());
        // O automático ligado com uma senha que o Windows não abre mais.
        assert!(app.change_settings(&json!({"backupEveryHours": 6})).await.is_err() && app.change_settings(&json!({"backupEveryHours": 0})).await.is_ok());
        assert!(app.change_settings(&json!({"inventado": 1})).await.is_err() && app.change_settings(&json!({"windowGap": "x"})).await.is_err());

        // Um proxy editado ou apagado durante o teste não volta ao que era.
        let old = Proxy { id: "px".into(), host: "127.0.0.1".into(), port: 1, ..Default::default() };
        app.save_proxy(old.clone()).unwrap();
        app.save_proxy(Proxy { host: "127.0.0.2".into(), ..old.clone() }).unwrap();
        app.check_proxy(old.clone()).await.unwrap();
        let now = app.store.proxy("px").unwrap();
        assert!(now.host == "127.0.0.2" && now.last_check.is_none());
        app.check_queued("px").await.unwrap();
        assert!(app.store.proxy("px").unwrap().last_check.is_some_and(|c| !c.ok));
        app.delete_proxies(&["px"]).unwrap();
        app.check_proxy(old).await.unwrap();
        // Nem vira erro na tela o que saiu com a fila de testes no meio.
        app.check_queued("px").await.unwrap();
        assert!(app.store.proxies().unwrap().is_empty());
    }

    #[test]
    fn o_perfil_ja_nasce_com_a_identidade_escolhida() {
        let (_dir, app) = app();
        let mine = Fingerprint {
            seed: 77, cpu_cores: None, memory_gb: Some(4), webgl_vendor: Some("Fabricante".into()), webgl_renderer: Some("Placa".into()), canvas_noise: false, user_agent: Some("meu agente".into()),
            timezone_source: Source::Custom, timezone: Some("Asia/Tokyo".into()), webrtc: WebRtc::Disabled, ..Default::default()
        };
        let make = |fingerprint: &Fingerprint, count, identity| -> Vec<Fingerprint> {
            app.create_profiles_with(Profile { fingerprint: fingerprint.clone(), ..Default::default() }, count, identity).unwrap().into_iter().map(|p| p.fingerprint).collect()
        };
        // O que a pessoa viu na janela é o que fica guardado, inclusive o "Real" dos núcleos.
        assert_eq!(make(&mine, 1, NewIdentity::Given), std::slice::from_ref(&mine));
        assert_eq!(app.store.profiles().unwrap()[0].fingerprint, mine);
        // Em vários de uma vez, só a semente muda.
        let many = make(&mine, 3, NewIdentity::Given);
        assert_eq!(many.iter().map(|f| f.seed).chain([mine.seed]).collect::<HashSet<_>>().len(), 4);
        assert!(many.iter().all(|f| Fingerprint { seed: mine.seed, ..f.clone() } == mine));
        assert_ne!(make(&Fingerprint { seed: 0, ..mine.clone() }, 1, NewIdentity::Given)[0].seed, 0);

        // As outras duas sorteiam o computador, e o lugar continua o escolhido.
        for (identity, count) in [(NewIdentity::Auto, 1), (NewIdentity::Auto, 2), (NewIdentity::Random, 1), (NewIdentity::Random, 2)] {
            for f in make(&mine, count, identity) {
                assert!(f.seed != mine.seed && f.cpu_cores.is_some() && f.memory_gb.is_some(), "{identity:?}");
                assert_eq!((f.timezone.as_deref(), f.webrtc, f.user_agent.as_deref()), (Some("Asia/Tokyo"), WebRtc::Disabled, Some("meu agente")), "{identity:?}");
                assert_eq!((f.webgl_renderer.as_deref() == Some("Placa"), f.canvas_noise), (identity == NewIdentity::Auto, identity == NewIdentity::Random), "{identity:?}");
            }
        }
    }

    #[tokio::test]
    async fn senha_do_perfil_descartavel_e_quedas() {
        let dir = std::env::temp_dir().join(format!("colmeia-{}", new_id()));
        let app = App::new(&dir).unwrap();
        let made = app.create_profiles(Profile { name: "P".into(), ..Default::default() }, 3).unwrap();
        let [a, b, c] = [0, 1, 2].map(|i| made[i].id.clone());
        let data = |id: &str| app.store.profile_dir(id).join("data-chrome/Default/Cookies");
        let put = |id: &str| {
            std::fs::create_dir_all(data(id).parent().unwrap()).unwrap();
            std::fs::write(data(id), "x").unwrap();
        };
        let some = |t: &str| Some(t.to_string());
        put(&a);
        app.set_password(&a, None, some("mel1")).await.unwrap();
        assert!(!data(&a).exists() && app.store.profile(&a).unwrap().lock.is_some());
        app.set_password(&a, some("mel1"), some("mel2")).await.unwrap();
        assert!(app.set_password(&a, some("mel1"), None).await.unwrap_err().to_string().contains("incorreta"));
        // Editar o perfil não pode apagar a trava, nem a API pode mexer nela.
        app.save_profile(Profile { lock: None, notes: "n".into(), ..app.store.profile(&a).unwrap() }).unwrap();
        let patch = json!({"lock": null});
        assert!(app.store.profile(&a).unwrap().lock.is_some() && app.patch_profiles(std::slice::from_ref(&a), patch.as_object().unwrap()).is_err());
        assert!(app.open(&a, OpenWith::default()).await.err().unwrap().is::<Locked>() && app.export_cookies(&a).await.is_err());

        // O app caiu com o perfil com senha aberto e com um descartável aberto.
        let lock = app.store.profile(&a).unwrap().lock.unwrap();
        vault::open(&app.store.profile_dir(&a), &Key::unwrap(&lock, "mel2").unwrap()).unwrap();
        for (id, cleanup) in [(&b, Cleanup::Data), (&c, Cleanup::Profile)] {
            put(id);
            std::fs::write(app.store.profile_dir(id).join(OPEN_MARK), "").unwrap();
            app.store.save_profile(&Profile { cleanup, ..app.store.profile(id).unwrap() }).unwrap();
        }
        let tidy = app.recover();
        assert!(app.is_busy(&a) && app.is_busy(&b), "não abre antes de arrumar");
        tidy.await;
        assert!(!data(&a).exists() && !data(&b).exists() && !app.is_busy(&a));
        assert!(app.store.profile(&b).is_ok() && app.store.profile(&c).is_err() && !app.store.profile_dir(&c).exists());
        // Mudado com ele aberto para apagar tudo, vale o que foi combinado ao abrir.
        put(&b);
        app.before_open(&app.store.profile(&b).unwrap(), None).await.unwrap();
        app.save_profile(Profile { cleanup: Cleanup::Profile, ..app.store.profile(&b).unwrap() }).unwrap();
        app.recover().await;
        assert!(!data(&b).exists() && app.store.profile(&b).is_ok(), "o perfil inteiro sumiu");

        // O backup leva o perfil como está, cifrado com a senha dele.
        let file = dir.join("b.colmeia");
        app.backup(Some(file.clone()), some("senha do backup"), Some(vec![a.clone()]), false).await.unwrap();
        let other = App::new(&dir.join("outra")).unwrap();
        other.restore(file, some("senha do backup"), RestoreMode::Merge).await.unwrap();
        let there = other.store.profiles().unwrap().remove(0);
        other.set_password(&there.id, some("mel2"), None).await.unwrap();
        assert_eq!(std::fs::read(other.store.profile_dir(&there.id).join("data-chrome/Default/Cookies")).unwrap(), b"x");
        drop((app, other));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Com um arquivo aberto por outro programa: `share` diz o que ele deixa os outros fazerem (0, nada; 1, só ler).
    fn held(path: &Path, share: u32) -> std::fs::File {
        std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::OpenOptions::new().read(true), share).open(path).unwrap()
    }
    fn put(path: &Path, text: &str) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }

    /// O app caiu com o perfil aberto, e a senha do Windows foi redefinida antes de ele voltar.
    #[tokio::test]
    async fn chave_de_outro_windows_nao_custa_os_logins() {
        let (_dir, app) = app();
        let id = app.create_profiles(Profile::default(), 1).unwrap().remove(0).id;
        let dir = app.store.profile_dir(&id);
        let (file, mark) = (dir.join("data-chrome/Default/Cookies"), dir.join("open.key"));
        let read = || std::fs::read_to_string(&file).unwrap();
        put(&file, "do fechamento");
        app.set_password(&id, None, Some("mel1".into())).await.unwrap();
        let p = app.store.profile(&id).unwrap();
        let key = Key::unwrap(p.lock.as_ref().unwrap(), "mel1").unwrap();
        let crash = || {
            vault::open(&dir, &key).unwrap();
            put(&file, "da sessão que caiu");
            put(&mark, "de outro windows");
        };
        let news = || std::mem::take(&mut *app.news.lock().unwrap()).into_iter().map(|n| n.1).collect::<String>();

        // Presa por outro programa, ela pode ser a deste Windows.
        crash();
        let busy = held(&mark, 0);
        app.recover().await;
        assert!(news().contains("nada dele foi apagado") && read() == "da sessão que caiu");
        drop(busy);
        app.recover().await;
        assert!(news().contains("último fechamento") && !file.exists() && !app.is_busy(&id));
        vault::open(&dir, &key).unwrap();
        assert_eq!(read(), "do fechamento");
        vault::seal(&dir, &key).unwrap();

        // Sem ter sido arrumado antes, a abertura faz o mesmo, e o fechamento não cifra uma pasta em branco por cima.
        crash();
        let mut events = app.subscribe();
        app.before_open(&p, Some(key.clone())).await.unwrap();
        assert_eq!(read(), "do fechamento");
        assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|e| e.kind == "notice" && e.payload["text"].as_str().unwrap().contains("último fechamento")));
        app.after_close(&id, false, false, Cleanup::Keep).await;
        assert!(!file.exists());
        vault::open(&dir, &key).unwrap();
        assert_eq!(read(), "do fechamento");
    }

    #[tokio::test]
    async fn apagar_de_vez_e_tudo_ou_nada() {
        let (_dir, app) = app();
        let id = app.create_profiles(Profile::default(), 1).unwrap().remove(0).id;
        let dir = app.store.profile_dir(&id);
        let (login, pdf) = (dir.join("data-chrome/Default/Cookies"), dir.join("downloads/nota.pdf"));
        put(&login, "x");
        put(&pdf, "x");
        let ids = [id.clone()];
        app.trash(&ids, true).unwrap();
        // Um leitor de PDF aberto. Os logins viriam antes dele.
        let busy = held(&pdf, 1);
        assert!(app.purge(&ids).unwrap_err().to_string().contains("nada foi apagado"));
        assert!(login.exists() && pdf.exists() && app.store.profile(&id).is_ok(), "restaurado da lixeira, abriria sem os logins");
        drop(busy);
        app.purge(&ids).unwrap();
        assert!(app.store.profile(&id).is_err() && std::fs::read_dir(app.store.profiles_dir()).unwrap().next().is_none());
    }

    #[tokio::test]
    async fn backup_antigo_preso_nao_vira_falha() {
        let (dir, app) = app();
        app.store.edit_settings(|s| { (s.backup_password, s.backup_keep) = ("senha do backup".into(), 1); Ok(()) }).unwrap();
        let old = [1, 2].map(|day| dir.0.join(format!("backups/colmeia-auto_2025-01-0{day}_10-00-00.colmeia")));
        old.iter().for_each(|f| put(f, "x"));
        // O programa da nuvem está enviando o mais antigo.
        let busy = held(&old[0], 1);
        let mut events = app.subscribe();
        let made = app.backup(None, None, None, true).await.unwrap();
        assert!(Path::new(&made.path).exists() && old[0].exists() && !old[1].exists());
        assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|e| e.kind == "notice" && e.payload["text"].as_str().unwrap().contains("não pôde ser apagado")));
        drop(busy);
        app.backup(None, None, None, true).await.unwrap();
        assert!(!old[0].exists());
    }

    #[tokio::test]
    async fn sair_espera_o_que_esta_em_curso() {
        let (_dir, app) = app();
        let id = app.create_profiles(Profile::default(), 1).unwrap().remove(0).id;
        let copying = app.data.read().await;
        let mut leaving = std::pin::pin!(app.shut_down());
        let soon = Duration::from_millis(300);
        assert!(tokio::time::timeout(soon, &mut leaving).await.is_err(), "sairia com um backup ou uma restauração pela metade");
        assert!(app.open(&id, OpenWith::default()).await.err().unwrap().to_string().contains("está sendo encerrada"));
        // O backup terminou, mas um perfil que fechou ainda está sendo cifrado.
        app.closing.lock().unwrap().insert(id.clone());
        drop(copying);
        assert!(tokio::time::timeout(soon, &mut leaving).await.is_err(), "deixaria os dados do perfil soltos");
        app.closing.lock().unwrap().remove(&id);
        tokio::time::timeout(Duration::from_secs(5), leaving).await.expect("não saiu");
    }

    #[tokio::test]
    async fn varios_de_uma_vez_e_tudo_ou_nada() {
        let (dir, app) = app();
        let sql = |text: &str| rusqlite::Connection::open(dir.0.join("colmeia.db")).unwrap().execute_batch(text).unwrap();
        let ids: Vec<String> = app.create_profiles(Profile { name: "P".into(), ..Default::default() }, 3).unwrap().into_iter().map(|p| p.id).collect();
        let all = || app.store.all_profiles().unwrap();
        let order = || all().into_iter().map(|p| p.id).collect::<Vec<_>>();
        let [a, b, c] = [0, 1, 2].map(|i| ids[i].clone());

        // Um deles foi apagado enquanto a tela mostrava a lista de antes.
        assert!(app.reorder(&[c.clone(), "sumiu".into(), a.clone()]).is_err());
        assert_eq!(order(), ids);
        let (some, px) = ([a.clone(), "sumiu".to_string()], ["px".to_string()]);
        assert!(app.assign_proxies(&some, &px).is_err() && app.trash(&some, true).is_err() && app.renew_identities(&some).is_err());
        assert!(all().iter().all(|p| p.proxy_id.is_none() && p.deleted_at.is_none()));
        app.reorder(&[c.clone(), a.clone(), b.clone()]).unwrap();
        assert_eq!(order(), [c, a, b.clone()]);

        // Na ordem em que já estão, nada é gravado.
        sql("CREATE TRIGGER falha BEFORE INSERT ON docs BEGIN SELECT RAISE(ABORT, 'gravou'); END;");
        app.reorder(&order()).unwrap();
        sql("DROP TRIGGER falha;");

        // O disco enche no segundo.
        sql("CREATE TRIGGER falha BEFORE INSERT ON docs WHEN NEW.data LIKE '%Loja 2%' OR NEW.data LIKE '%10.0.0.2%' BEGIN SELECT RAISE(ABORT, 'disco cheio'); END;");
        assert!(app.create_profiles(Profile { name: "Loja".into(), ..Default::default() }, 3).is_err());
        assert!(app.import_proxies("10.0.0.1:80\n10.0.0.2:80").is_err());
        assert!(order().len() == 3 && app.store.proxies().unwrap().is_empty());
        sql("DROP TRIGGER falha;");
        app.patch_profiles(&ids, json!({"groupId": "g", "statusId": "s"}).as_object().unwrap()).unwrap();
        sql(&format!("CREATE TRIGGER falha BEFORE INSERT ON docs WHEN NEW.id = '{b}' BEGIN SELECT RAISE(ABORT, 'disco cheio'); END;"));
        assert!(app.delete_group("g").is_err() && app.delete_status("s").is_err());
        assert!(all().iter().all(|p| p.group_id.is_some() && p.status_id.is_some()));
    }

    /// O motor é um arquivo vazio: passar da proteção aparece como erro ao iniciar o navegador.
    #[tokio::test]
    async fn pais_diferente_so_abre_com_confirmacao() {
        let (dir, app) = app();
        let fake = dir.0.join("x.exe");
        std::fs::write(&fake, b"").unwrap();
        let (port, place) = geo_proxy("1.1.1.1", "BR").await;
        let fresh = |id: &str| Proxy { id: id.into(), host: "127.0.0.1".into(), port, ..Default::default() };
        app.store.save_proxy(&fresh("px")).unwrap();
        app.store.save_proxy(&fresh("py")).unwrap();
        app.store.save_engine(&Engine { id: "x".into(), name: "X".into(), kind: EngineKind::Chromium, path: fake.to_string_lossy().into_owned(), version: "1".into(), origin: "custom".into() }).unwrap();
        let p = app.create_profiles(Profile { name: "Loja".into(), proxy_id: Some("px".into()), engine_id: Some("x".into()), ..Default::default() }, 1).unwrap().remove(0);
        let changed = |r: Result<Arc<Session>>| outcome(p.id.clone(), r).country_changed;

        assert!(!changed(app.open(&p.id, OpenWith::default()).await), "primeira abertura não tem com o que comparar");
        app.store.save_profile(&Profile { last_country: Some("BR".into()), ..p.clone() }).unwrap();
        assert!(!changed(app.open(&p.id, OpenWith::default()).await), "mesmo país");

        place.lock().unwrap().1 = "US".into();
        app.store.save_proxy(&fresh("px")).unwrap(); // apaga o teste anterior
        let e = app.open(&p.id, OpenWith::default()).await.err().unwrap();
        assert!(e.to_string().contains("de BR para US"), "{e}");
        assert!(changed(Err(e)));
        assert!(!changed(app.open(&p.id, OpenWith { accept_country: true, ..Default::default() }).await), "confirmado");
        assert_eq!(app.store.profile(&p.id).unwrap().last_country.as_deref(), Some("BR"), "só muda quando abre de verdade");

        // Trocar o proxy de propósito não é mudança suspeita.
        app.patch_profiles(std::slice::from_ref(&p.id), json!({"proxyId": "py"}).as_object().unwrap()).unwrap();
        assert!(!changed(app.open(&p.id, OpenWith::default()).await));
        app.store.save_profile(&Profile { last_country: Some("BR".into()), ..app.store.profile(&p.id).unwrap() }).unwrap();
        app.store.save_settings(&Settings { guard_country: false, ..Default::default() }).unwrap();
        assert!(!changed(app.open(&p.id, OpenWith::default()).await), "proteção desligada");
    }

    /// O teste guardado ainda vale, mas o proxy saiu do ar depois dele.
    #[tokio::test]
    async fn proxy_que_caiu_depois_do_teste_nao_abre() {
        let (dir, app) = app();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let check = ProxyCheck { ok: true, country_code: "BR".into(), checked_at: now(), ..Default::default() };
        app.store.save_proxy(&Proxy { id: "px".into(), name: "Casa".into(), host: "127.0.0.1".into(), port, last_check: Some(check), ..Default::default() }).unwrap();
        let id = profiles_without_browser(&dir, &app, Profile { name: "Loja".into(), proxy_id: Some("px".into()), ..Default::default() }, 1).remove(0);
        let e = app.open(&id, OpenWith::default()).await.err().unwrap();
        assert!(e.to_string().contains("o proxy Casa falhou"), "{e:#}");
        assert!(!app.store.proxy("px").unwrap().last_check.unwrap().ok, "a tela ainda mostraria o teste bom");
    }

    fn sheet(columns: &[&str], rows: &[&[&str]]) -> Sheet {
        let text = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        Sheet { columns: text(columns), rows: rows.iter().enumerate().map(|(i, r)| sheet::Row { number: i + 2, cells: text(r) }).collect() }
    }

    #[test]
    fn reparte_as_linhas_da_planilha() {
        let people: Vec<Profile> = ["Ana", "Bia"].map(|n| Profile { name: n.into(), ..Default::default() }).into();
        let numbers = |s: &Sheet, m| share_rows(s, &people, m).map(|r| r.iter().map(|r| r.iter().map(|x| x.number).collect()).collect::<Vec<Vec<usize>>>());
        let five = sheet(&["email"], &[&["1"], &["2"], &["3"], &["4"], &["5"]]);
        assert_eq!(numbers(&five, DataMode::One).unwrap(), [vec![2], vec![3]]);
        assert_eq!(numbers(&five, DataMode::All).unwrap(), [vec![2, 4, 6], vec![3, 5]]);
        let one = sheet(&["email"], &[&["1"]]);
        assert!(numbers(&one, DataMode::One).unwrap_err().to_string().contains("não tem linha para: Bia"));
        assert_eq!(numbers(&one, DataMode::All).unwrap(), [vec![2], vec![]]);
        // Com a coluna do perfil, a ordem não importa e linhas de outros perfis são ignoradas.
        let named = sheet(&["Perfil", "email"], &[&["bia", "b1"], &["Outra", "x"], &["ANA", "a"], &["Bia", "b2"]]);
        assert_eq!(numbers(&named, DataMode::All).unwrap(), [vec![4], vec![2, 5]]);
        assert!(numbers(&named, DataMode::One).unwrap_err().to_string().contains("mais de uma linha para Bia"));
        // O título gravado numa língua continua valendo depois de trocá-la.
        for title in ["profile", "PROFIL", "Профиль", "配置文件"] {
            let named = sheet(&[title, "email"], &[&["Bia", "b"], &["Ana", "a"]]);
            assert_eq!(numbers(&named, DataMode::One).unwrap(), [vec![3], vec![2]], "{title}");
        }
    }

    /// Os navegadores não abrem (motor vazio); o que importa aqui é quando cada execução começa.
    #[tokio::test]
    async fn agendamentos_vencidos_perdidos_e_repetidos() {
        use chrono::{Duration as D, Local};
        let (dir, app) = app();
        let fake = dir.0.join("x.exe");
        std::fs::write(&fake, b"").unwrap();
        app.store.save_engine(&Engine { id: "x".into(), name: "X".into(), kind: EngineKind::Chromium, path: fake.to_string_lossy().into_owned(), version: "1".into(), origin: "custom".into() }).unwrap();
        let ids: Vec<String> = app.create_profiles(Profile { name: "P".into(), engine_id: Some("x".into()), ..Default::default() }, 2).unwrap().into_iter().map(|p| p.id).collect();
        let script = app.save_script(Script { name: "Diário".into(), steps: vec![Action::Break.into()], ..Default::default() }).unwrap();
        let options = RunOptions { profile_ids: ids.clone(), ..Default::default() };
        let base = Schedule { script_id: script.id.clone(), when: When::Every { minutes: 60 }, options, ..Default::default() };
        let get = |id: &str| app.store.schedules().unwrap().into_iter().find(|s| s.id == id).unwrap();
        let t0 = Local::now();

        assert!(app.save_schedule(Schedule { when: When::Once { at: "2020-01-01T09:00".into() }, ..base.clone() }).unwrap_err().to_string().contains("já passou"));
        let s = app.save_schedule(base.clone()).unwrap();
        app.fire_due(t0 + D::minutes(30)).unwrap();
        assert!(app.runs().is_empty(), "antes da hora");

        // Um perfil apagado não impede o outro.
        app.trash(&ids[..1], true).unwrap();
        app.fire_due(t0 + D::minutes(61)).unwrap();
        let run = app.runs().remove(0);
        assert_eq!((run.scheduled, run.profiles.len(), run.profiles[0].profile_id == ids[1]), (true, 1, true));
        let after = get(&s.id);
        assert!(after.last_run_id == Some(run.id.clone()) && after.last_problem.is_empty());
        app.fire_due(t0 + D::minutes(62)).unwrap();
        assert_eq!(app.runs().len(), 1, "rodou duas vezes na mesma hora");

        // A anterior ainda está rodando.
        app.update_run(&run.id, |r| r.finished_at = None);
        while app.runs()[0].profiles[0].status != "error" { tokio::time::sleep(Duration::from_millis(20)).await; }
        tokio::time::sleep(Duration::from_millis(100)).await;
        app.update_run(&run.id, |r| r.finished_at = None);
        app.fire_due(t0 + D::minutes(122)).unwrap();
        assert!(get(&s.id).last_problem.contains("não tinha terminado") && app.runs().len() == 1);
        app.update_run(&run.id, |r| r.finished_at = Some(now()));

        // App fechado por horas: perde a vez, a não ser que tenha sido pedido para recuperar.
        let mut events = app.subscribe();
        app.fire_due(t0 + D::minutes(400)).unwrap();
        let lost = get(&s.id);
        assert!(lost.last_problem.contains("app estava fechado") && lost.enabled && app.runs().len() == 1);
        assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|e| e.kind == "notice" && e.payload["ok"] == false));
        let late = app.save_schedule(Schedule { catch_up: true, when: When::Once { at: (t0 + D::minutes(2)).format("%Y-%m-%dT%H:%M").to_string() }, ..base }).unwrap();
        app.delete_schedule(&s.id).unwrap();
        app.fire_due(t0 + D::minutes(500)).unwrap();
        assert_eq!(app.runs().len(), 2);
        assert!(!get(&late.id).enabled, "o de uma vez só se desliga");

        app.delete_script(&script.id).unwrap();
        assert!(app.store.schedules().unwrap().is_empty(), "agendamento de roteiro apagado");
        // As execuções seguram o banco, e a pasta só pode ser apagada depois delas.
        while Arc::strong_count(&app) > 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Com o disco cheio, a mesma hora não pode rodar de novo a cada volta.
    #[tokio::test]
    async fn agendamento_que_nao_pode_ser_gravado_nao_roda() {
        use chrono::{Duration as D, Local};
        let (dir, app) = app();
        let profile_ids = profiles_without_browser(&dir, &app, Profile { name: "P".into(), ..Default::default() }, 1);
        let script = app.save_script(Script { name: "Diário".into(), steps: vec![Action::Break.into()], ..Default::default() }).unwrap();
        let base = Schedule { script_id: script.id, when: When::Every { minutes: 60 }, options: RunOptions { profile_ids, ..Default::default() }, ..Default::default() };
        let t0 = Local::now();
        let (full, fine) = (app.save_schedule(base.clone()).unwrap().id, app.save_schedule(base).unwrap().id);
        let ran = |id: &str| app.store.schedules().unwrap().into_iter().find(|s| s.id == id).unwrap().last_run_id.is_some();
        let disk = rusqlite::Connection::open(dir.0.join("colmeia.db")).unwrap();
        disk.execute_batch(&format!("CREATE TRIGGER cheio BEFORE UPDATE ON docs WHEN NEW.kind='schedule' AND NEW.id='{full}' BEGIN SELECT RAISE(ABORT, 'disco cheio'); END;")).unwrap();

        let mut events = app.subscribe();
        for minutes in [61, 62] {
            let e = app.fire_due(t0 + D::minutes(minutes)).unwrap_err();
            assert!(format!("{e:#}").contains("disco cheio"), "{e:#}");
        }
        assert!(app.runs().len() == 1 && ran(&fine) && !ran(&full), "só o que pôde ser gravado roda");
        let warned = std::iter::from_fn(|| events.try_recv().ok()).filter(|e| e.kind == "notice" && e.payload["text"].as_str().is_some_and(|t| t.contains("disco cheio"))).count();
        assert_eq!(warned, 1);

        disk.execute_batch("DROP TRIGGER cheio").unwrap();
        drop(disk);
        for minutes in [63, 64] {
            app.fire_due(t0 + D::minutes(minutes)).unwrap();
        }
        assert!(app.runs().len() == 2 && ran(&full));
        // As execuções seguram o banco, e a pasta só pode ser apagada depois delas.
        while Arc::strong_count(&app) > 1 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    #[tokio::test]
    async fn o_que_nao_serve_e_recusado_ao_salvar() {
        let (dir, app) = app();
        let p = app.create_profiles(Profile { name: "A".into(), ..Default::default() }, 1).unwrap().remove(0);
        let save = |f: &dyn Fn(&mut Profile)| {
            let mut x = app.store.profile(&p.id).unwrap();
            f(&mut x);
            app.save_profile(x).map_err(|e| format!("{e:#}"))
        };
        for bad in ["isso não é um site", "javascript:alert(1)", "javascript:", "http://"] {
            assert!(save(&|x| x.start_urls = vec!["site.com".into(), bad.into()]).unwrap_err().contains("não é um endereço de site"), "{bad}");
        }
        save(&|x| x.start_urls = ["site.com", "http://localhost:8080/a", "192.168.0.1", "about:blank", "", "ação.com.br"].map(String::from).to_vec()).unwrap();
        assert!(save(&|x| x.account.totp = "não é chave 189".into()).unwrap_err().contains("2FA"));
        save(&|x| x.account.totp = "gezd gnbv".into()).unwrap();
        let lost = (b'A'..=b'Z').map(|l| format!("{}:/", l as char)).find(|d| !Path::new(d).exists()).unwrap();
        for bad in ["so um nome".to_string(), format!("{lost}nao/existe")] {
            assert!(save(&|x| x.download_dir = Some(bad.clone())).unwrap_err().contains("downloads"), "{bad}");
        }
        save(&|x| x.download_dir = Some(dir.0.join("ainda/não/criada").display().to_string())).unwrap();
        let at = |lat: f64, lon: f64| save(&move |x| (x.fingerprint.geo_source, x.fingerprint.latitude, x.fingerprint.longitude) = (Source::Custom, Some(lat), Some(lon)));
        assert!(at(-235.0, 0.0).is_err() && at(0.0, 181.0).is_err() && at(-23.5, -46.6).is_ok());

        // Um valor ruim guardado por uma versão antiga não impede mudar o resto.
        app.store.edit_profile(&p.id, |x| { x.start_urls = vec!["não é site".into()]; Ok(()) }).unwrap();
        save(&|x| x.notes = "nota".into()).unwrap();
        app.patch_profiles(std::slice::from_ref(&p.id), json!({"mute": true}).as_object().unwrap()).unwrap();
        assert!(app.create_profiles(Profile { start_urls: vec!["não é site".into()], ..Default::default() }, 1).is_err());
        assert!(app.create_profiles(app.store.profile(&p.id).unwrap(), 1).is_ok(), "não deu para duplicar");
    }

    #[tokio::test]
    async fn nomes_e_proxies_repetidos() {
        let (_dir, app) = app();
        let named = |name: &str| Group { name: name.into(), ..Default::default() };
        let g = app.save_group(named(" Lojas ")).unwrap();
        assert_eq!(g.name, "Lojas");
        assert!(app.save_group(named("lojas")).unwrap_err().to_string().contains("já existe um grupo chamado lojas") && app.save_group(named(" ")).is_err());
        app.save_group(Group { name: "LOJAS".into(), ..g.clone() }).unwrap();
        let s = app.save_status(Status { name: "Ok".into(), ..Default::default() }).unwrap();
        assert!(app.save_status(Status { name: "OK".into(), ..Default::default() }).is_err());
        // Mudar só a cor vale mesmo com um repetido de antes.
        app.store.save_status(&Status { id: "velho".into(), name: "ok".into(), ..Default::default() }).unwrap();
        app.save_status(Status { color: "#ffffff".into(), ..s }).unwrap();

        let first = app.import_proxies("1.2.3.4:80:ana:x\n1.2.3.4:80:ana:x\n1.2.3.4:80:bia:x").unwrap();
        assert_eq!((first.len(), app.store.proxies().unwrap().len()), (2, 2));
        let again = app.import_proxies("1.2.3.4:80:bia:x\n5.6.7.8:80").unwrap();
        assert_eq!((again.len(), &again[0].id, app.store.proxies().unwrap().len()), (2, &first[1].id, 3));
    }

    #[tokio::test]
    async fn mudar_um_campo_nao_apaga_os_vizinhos() {
        let (_dir, app) = app();
        let p = app.create_profiles(Profile {
            name: "A".into(), proxy_id: Some("px".into()),
            account: Account { username: "ana".into(), password: "segredo".into(), totp: "GEZDGNBV".into() },
            fingerprint: Fingerprint { cpu_cores: Some(12), canvas_noise: true, ..Default::default() },
            reminder: Some(Reminder { at: "2027-01-01T09:00".into(), notified: true, ..Default::default() }),
            ..Default::default()
        }, 1).unwrap().remove(0);
        let patch = |v: Value| app.patch_profiles(std::slice::from_ref(&p.id), v.as_object().unwrap());
        patch(json!({"account": {"username": "novo"}})).unwrap();
        patch(json!({"fingerprint": {"timezoneSource": "custom", "timezone": "America/Recife"}, "proxyId": null})).unwrap();
        let got = app.store.profile(&p.id).unwrap();
        assert_eq!(got.account, Account { username: "novo".into(), ..p.account.clone() });
        assert_eq!(got.fingerprint, Fingerprint { timezone_source: Source::Custom, timezone: Some("America/Recife".into()), ..p.fingerprint.clone() });
        assert_eq!(got.proxy_id, None);
        assert!(patch(json!({"account": {"inventado": 1}})).unwrap_err().to_string().contains("inventado"));
        // Um lembrete novo é outro, e não um já avisado.
        patch(json!({"reminder": {"at": "2027-01-05T09:00"}})).unwrap();
        assert!(!app.store.profile(&p.id).unwrap().reminder.unwrap().notified);

        // Um perfil salvo com um valor manual em branco ainda aceita mudanças que não tocam nele.
        app.store.edit_profile(&p.id, |p| { p.fingerprint.timezone = None; Ok(()) }).unwrap();
        patch(json!({"notes": "n"})).unwrap();
        assert!(patch(json!({"fingerprint": {"canvasNoise": false}})).unwrap_err().to_string().contains("fuso"));
    }

    #[tokio::test]
    async fn salvar_perfil_nao_desfaz_o_que_o_app_mudou() {
        let (_dir, app) = app();
        let p = app.create_profiles(Profile { name: "A".into(), ..Default::default() }, 1).unwrap().remove(0);
        app.store.save_profile(&Profile { last_opened_at: Some("2026-01-01T00:00:00Z".into()), position: 7, ..p.clone() }).unwrap();
        app.save_profile(Profile { name: "B".into(), ..p.clone() }).unwrap();
        let now = app.store.profile(&p.id).unwrap();
        assert_eq!((now.name.as_str(), now.position, now.last_opened_at.is_some()), ("B", 7, true));
        assert_eq!(app.import_cookies(&p.id, "sid=1", "loja.com").await.unwrap(), 1);
        assert!(app.store.profile(&p.id).unwrap().restore_cookies);
        // De qual motor são os cookies guardados, só o app sabe.
        app.store.save_profile(&Profile { cookies_engine: Some("cft-1".into()), ..now }).unwrap();
        app.save_profile(p.clone()).unwrap();
        assert_eq!(app.store.profile(&p.id).unwrap().cookies_engine.as_deref(), Some("cft-1"));
        assert!(app.patch_profiles(std::slice::from_ref(&p.id), json!({"cookiesEngine": "x"}).as_object().unwrap()).is_err());
        assert!(app.create_profiles(app.store.profile(&p.id).unwrap(), 1).unwrap()[0].cookies_engine.is_none());
    }

    /// Sem o aviso do fim, um download que falhou em 43% deixaria o botão da tela parado nele.
    #[tokio::test]
    async fn download_avisa_quando_acaba() {
        let (_dir, app) = app();
        let mut events = app.subscribe();
        let mut seen = move || std::iter::from_fn(|| events.try_recv().ok()).filter(|e| e.kind == "download").map(|e| e.payload).collect::<Vec<_>>();
        let told = app.percent("leve");
        told(43, 100);
        told(43, 100);
        drop(told);
        assert_eq!(seen(), [json!({"version": "leve", "percent": 43}), json!({"version": "leve", "percent": null})]);
        // Um segundo pedido, recusado antes de começar, não pode dar o primeiro por terminado.
        drop(app.percent("leve"));
        assert!(seen().is_empty());
    }

    #[tokio::test]
    async fn mandar_fechar_cancela_quem_esta_na_fila() {
        let (_dir, app) = app();
        let ids: Vec<String> = app.create_profiles(Profile { name: "F".into(), ..Default::default() }, 6).unwrap().into_iter().map(|p| p.id).collect();
        // O pedido de fechar chega logo depois do de abrir, antes de algum navegador subir.
        let close = || app.gave_up.lock().unwrap().extend(ids.iter().map(|id| (id.clone(), Instant::now() + Duration::from_secs(60))));
        let (all, ()) = tokio::join!(app.open_many(&ids, None, OpenWith::default()), async { close() });
        let all = all.unwrap();
        assert!(all.len() == 6 && all.iter().all(|o| o.gave_up && !o.ok) && app.opening().is_empty(), "{all:?}");
        // Abrir de novo desfaz a desistência: agora quem recusa é a lixeira, antes de qualquer navegador.
        app.trash(&ids[..1], true).unwrap();
        close();
        let all = app.open_many(&ids[..1], None, OpenWith::default()).await.unwrap();
        assert!(!all[0].gave_up && all[0].error.contains("lixeira"), "{all:?}");
        // Fechar todos alcança também quem nem começou a abrir.
        let (all, ()) = tokio::join!(app.open_many(&ids[1..], None, OpenWith::default()), app.give_up_all());
        assert!(all.unwrap().iter().all(|o| o.gave_up));
        // E o pedido seguinte vale, mesmo que o de antes ainda não tenha acabado.
        app.give_up_all().await;
        let all = app.open_many(&ids[..1], None, OpenWith::default()).await.unwrap();
        assert!(!all[0].gave_up && app.gave_up.lock().unwrap().len() == 5, "{all:?}");
    }

    /// Quem plugou um perfil numa versão anterior continua com ele, e ainda consegue tirá-lo do app.
    #[test]
    fn perfil_local_de_uma_versao_anterior() {
        let (dir, app) = app();
        let place = |n: &str| dir.0.join("copias").join(n);
        for n in ["a", "b"] {
            std::fs::create_dir_all(place(n).join("data-brave/Default")).unwrap();
            let old = json!({"id": n, "name": n, "engineId": "brave", "local": {"browser": "brave", "source": "C:\\x\\Default", "label": "Casa", "place": place(n), "syncedAt": "2026-12-22T10:00:00Z",
                "browserStamp": 1, "copyStamp": 2, "protected": 3, "last": "bring", "before": [1, 2], "undone": false, "cookiesBefore": [true, null, "light"]}});
            app.store.save_profile(&serde_json::from_value(old).unwrap()).unwrap();
        }
        app.save_profile(app.store.profile("a").unwrap()).unwrap();
        assert!(app.store.profile("a").unwrap().local.is_some_and(|l| l.label == "Casa") && app.store.profile_dir("a") == place("a") && app.store.ready_for("a").is_ok());
        // Ela caiu no meio de um envio, e trocando a cópia.
        assert!(half_sent(&app.store).is_empty());
        std::fs::rename(place("a").join("data-brave"), place("a").join("antes-copia")).unwrap();
        std::fs::write(place("a").join("enviando.json"), r#"{"items":["Bookmarks"],"absent":[],"sent":false}"#).unwrap();
        assert!(matches!(&half_sent(&app.store)[..], [x] if x.contains("Default")) && place("a").join("data-brave/Default").exists());
        std::fs::write(place("a").join("enviando.json"), r#"{"items":["Bookmarks"],"absent":[],"sent":true}"#).unwrap();
        assert!(half_sent(&app.store).is_empty());
        // O disco de uma cópia foi embora: ela sai da lista, o app diz onde os dados ficaram, e a outra é apagada do mesmo jeito.
        let ids = ["b".to_string(), "a".to_string()];
        app.trash(&ids, true).unwrap();
        std::fs::rename(place("b"), place("fora")).unwrap();
        assert!(app.purge(&ids).unwrap_err().to_string().contains("saiu do app"));
        assert!(place("fora/data-brave").exists() && !place("a").exists() && app.store.all_profiles().unwrap().is_empty());
    }

    #[tokio::test]
    async fn conjunto_guarda_quem_esta_na_lixeira() {
        let (_dir, app) = app();
        let ids: Vec<String> = app.create_profiles(Profile { name: "K".into(), ..Default::default() }, 3).unwrap().into_iter().map(|p| p.id).collect();
        let kit = app.save_kit(None, "Lojas", &ids).unwrap();
        app.trash(&ids[1..2], true).unwrap();
        let kept = app.save_kit(Some(&kit.id), "Lojas", &[ids[2].clone(), ids[0].clone()]).unwrap();
        assert_eq!(kept.seats.iter().map(|s| &s.profile_id).collect::<Vec<_>>(), [&ids[2], &ids[0], &ids[1]]);
        // Tirado por escolha, e não por estar na lixeira.
        app.trash(&ids[1..2], false).unwrap();
        assert_eq!(app.save_kit(Some(&kit.id), "Lojas", &ids[..1]).unwrap().seats.len(), 1);
    }

    #[test]
    fn o_agendamento_conta_todas_as_falhas() {
        let who = |status: &str| RunProfile { name: "A".into(), status: status.into(), message: "não abriu".into(), ..Default::default() };
        let run = |profiles: Vec<RunProfile>, problem: &str| Run { profiles, problem: problem.into(), ..Default::default() };
        assert_eq!(failures(&run(vec![who("done"), who("skipped")], "")), None);
        assert_eq!(failures(&run(vec![who("done")], "gravar a planilha")).unwrap(), "falha ao gravar a planilha");
        assert_eq!(failures(&run(vec![who("error"), who("done")], "gravar a planilha")).unwrap(), "falhou em A: não abriu; falha ao gravar a planilha");
    }

    #[test]
    fn so_apaga_o_que_chegou_a_visitar_algum_site() {
        let p = Profile { cleanup: Cleanup::Data, ..Default::default() };
        assert_eq!(cleanup_for(&p, false, false), Cleanup::Keep, "a abertura falhou antes, como num fuso errado");
        assert_eq!(cleanup_for(&p, false, true), Cleanup::Data, "a janela fechou com os primeiros sites carregando");
        assert_eq!(cleanup_for(&p, true, false), Cleanup::Data, "o app caiu com ele aberto");
        assert_eq!(cleanup_for(&p, true, true), Cleanup::Data);
        assert_eq!(cleanup_for(&Profile::default(), true, true), Cleanup::Keep);
    }

    #[test]
    fn ip_novo_de_outro_lugar_pede_para_reabrir() {
        let p = Profile { last_country: Some("US".into()), ..Default::default() };
        let new = |country: &str, zone: &str| ProxyCheck { ok: true, country_code: country.into(), timezone: zone.into(), ..Default::default() };
        let zone = Some("America/New_York");
        assert!(!is_outdated(&p, zone, &new("US", "America/New_York")));
        assert!(is_outdated(&p, zone, &new("US", "America/Los_Angeles")));
        assert!(is_outdated(&p, zone, &new("CA", "America/New_York")), "o idioma e o local seguem o país");
        let manual = Fingerprint { timezone_source: Source::Custom, language_source: Source::Custom, geo_source: Source::Custom, ..Default::default() };
        assert!(!is_outdated(&Profile { fingerprint: manual, ..p }, zone, &new("JP", "Asia/Tokyo")), "nada nele segue o proxy");
    }

    /// Escrita no perfil, em vários de uma vez ou vinda de um backup, ela tirava o navegador do proxy.
    #[tokio::test]
    async fn opcao_que_fura_o_proxy_e_recusada_ao_criar_salvar_e_abrir() {
        let (dir, app) = app();
        let id = profiles_without_browser(&dir, &app, Profile { name: "P".into(), ..Default::default() }, 1).remove(0);
        let bad = Profile { launch_args: vec!["--proxy-server=a".into()], ..app.store.profile(&id).unwrap() };
        let ours = |e: anyhow::Error| assert!(format!("{e:#}").contains("controlada pelo app"), "{e:#}");
        ours(app.create_profiles(bad.clone(), 1).unwrap_err());
        ours(app.save_profile(bad.clone()).unwrap_err());
        ours(app.patch_profiles(std::slice::from_ref(&id), json!({"launchArgs": bad.launch_args}).as_object().unwrap()).unwrap_err());
        assert!(app.store.all_profiles().unwrap().iter().all(|p| p.launch_args.is_empty()));
        // Um backup não passa por nenhum desses. Sem a recusa, o erro seria o do navegador, que é um arquivo vazio.
        app.store.save_profile(&bad).unwrap();
        ours(app.open(&id, OpenWith::default()).await.err().unwrap());
    }

    /// A recuperação cifrava os dados com ela, e ninguém mais tinha como abrir os logins.
    #[tokio::test]
    async fn chave_que_sobrou_num_perfil_sem_senha_nao_tranca_os_logins() {
        let (_dir, app) = app();
        let id = app.create_profiles(Profile::default(), 1).unwrap().remove(0).id;
        let dir = app.store.profile_dir(&id);
        let (file, key) = (dir.join("data-chrome/Default/Cookies"), Key::new().unwrap());
        for sealed in [false, true] {
            put(&file, "x");
            vault::trust_loose(&dir, &key).unwrap();
            if sealed {
                vault::seal(&dir, &key).unwrap();
                vault::open(&dir, &key).unwrap();
            }
            app.recover().await;
            assert_eq!(std::fs::read_to_string(&file).unwrap_or_default(), "x", "já cifrado: {sealed}");
            assert!(!vault::sealed_file(&dir).exists() && !dir.join("open.key").exists());
            assert!(app.store.profile(&id).unwrap().lock.is_none() && !app.is_busy(&id));
        }
    }

    /// Só faltava apagar as sobras, mas a senha era desfeita, e os dados ficavam cifrados sem a chave guardada.
    #[tokio::test]
    async fn senha_com_arquivo_preso_continua_valendo() {
        let (_dir, app) = app();
        let id = app.create_profiles(Profile::default(), 1).unwrap().remove(0).id;
        let dir = app.store.profile_dir(&id);
        let (login, pdf) = (dir.join("data-chrome/Default/Cookies"), dir.join("downloads/nota.pdf"));
        put(&login, "do site");
        put(&pdf, "x");
        let busy = held(&pdf, 1);
        assert!(app.set_password(&id, None, Some("mel1".into())).await.is_err());
        let lock = app.store.profile(&id).unwrap().lock.expect("a senha foi desfeita com os dados já cifrados");
        drop(busy);
        let p = app.store.profile(&id).unwrap();
        app.before_open(&p, Some(Key::unwrap(&lock, "mel1").unwrap())).await.unwrap();
        assert!(std::fs::read_to_string(&login).unwrap() == "do site" && pdf.exists() && !app.is_busy(&id));
    }

    /// O arquivo do backup saía com dados soltos e cifrados misturados.
    #[tokio::test]
    async fn senha_espera_o_backup_terminar() {
        let (_dir, app) = app();
        let id = app.create_profiles(Profile::default(), 1).unwrap().remove(0).id;
        let dir = app.store.profile_dir(&id);
        put(&dir.join("data-chrome/Default/Cookies"), "x");
        let packing = app.packing.lock().await;
        let refused = app.set_password(&id, None, Some("mel1".into())).await.expect_err("mudou a senha no meio do backup");
        assert!(refused.to_string().contains("espere o backup terminar"), "{refused:#}");
        assert!(app.store.profile(&id).unwrap().lock.is_none() && !vault::sealed_file(&dir).exists() && !app.is_busy(&id));
        drop(packing);
        app.set_password(&id, None, Some("mel1".into())).await.unwrap();
        assert!(app.store.profile(&id).unwrap().lock.is_some() && vault::sealed_file(&dir).exists());
    }

    /// O que fosse gravado na pasta antiga se perdia.
    #[tokio::test]
    async fn nada_mexe_nos_dados_durante_a_mudanca() {
        let (dir, app) = app();
        let ids: Vec<String> = app.create_profiles(Profile { name: "P".into(), ..Default::default() }, 3).unwrap().into_iter().map(|p| p.id).collect();
        ids.iter().for_each(|id| put(&app.store.profile_dir(id).join("data-chrome/Default/Cookies"), "x"));
        app.trash(&ids[..1], true).unwrap();
        let csv = dir.0.join("p.csv");
        put(&csv, "nome,grupo,proxy\nNovo,Lojas,1.2.3.4:80\n");
        let all = || {
            let mut files: Vec<_> = walkdir::WalkDir::new(app.store.profiles_dir()).into_iter().flatten().map(|e| e.into_path()).collect();
            files.sort();
            (app.store.all_profiles().unwrap(), app.store.groups().unwrap().len(), app.store.proxies().unwrap().len(), files)
        };
        let before = all();
        let tried = || async {
            let purged = app.purge(&ids[..1]).err();
            let cookies = app.import_cookies(&ids[1], "sid=1", "loja.com").await.err();
            let password = app.set_password(&ids[2], None, Some("mel1".into())).await.err();
            let sheet = app.import_profiles(&csv, &Profile::default()).await.err();
            [("apagar", purged), ("cookies", cookies), ("senha", password), ("planilha", sheet)].map(|(what, e)| (what, e.map(|e| e.to_string())))
        };
        let changing = app.data.write().await;
        assert_eq!(tried().await, ["apagar", "cookies", "senha", "planilha"].map(|what| (what, Some(moving()))));
        assert!(all() == before, "mudou alguma coisa");
        drop(changing);
        assert!(tried().await.iter().all(|(_, e)| e.is_none()));
        assert!(app.store.profile(&ids[0]).is_err() && app.store.profile(&ids[1]).unwrap().restore_cookies && app.store.profile(&ids[2]).unwrap().lock.is_some() && app.store.groups().unwrap().len() == 1);
    }

    /// Escritas de formas diferentes, valia a primeira, e não a última escolha.
    #[tokio::test]
    async fn a_ultima_regra_do_mesmo_site_vale() {
        let (_dir, app) = app();
        let rule = |site: &str, id: &str| LinkRule { site: site.into(), profile_id: id.into() };
        let sent = [rule("https://www.Loja.com/", "p1"), rule("loja.com", "p2"), rule("loja.com/painel", "p3")];
        app.change_settings(&json!({"linkRules": sent})).await.unwrap();
        assert_eq!(app.store.settings().unwrap().link_rules, [rule("loja.com", "p2"), rule("loja.com/painel", "p3")]);
    }

    /// A abertura já leu o arquivo, e o fechamento grava por cima dele: os cookies importados sumiam.
    #[tokio::test]
    async fn nao_importa_cookies_com_o_perfil_abrindo_ou_fechando() {
        let (_dir, app) = app();
        let id = app.create_profiles(Profile::default(), 1).unwrap().remove(0).id;
        for list in [&app.opening, &app.closing] {
            list.lock().unwrap().insert(id.clone());
            let refused = app.import_cookies(&id, "sid=1", "loja.com").await.expect_err("importou no meio");
            assert!(refused.to_string().contains("terminar de abrir ou de fechar"), "{refused:#}");
            assert!(!app.store.profile_dir(&id).join("cookies.bin").exists() && !app.store.profile(&id).unwrap().restore_cookies);
            list.lock().unwrap().remove(&id);
        }
        assert_eq!(app.import_cookies(&id, "sid=1", "loja.com").await.unwrap(), 1);
    }

    /// Com um arquivo preso ao fechar, a marca era tirada, e os dados que deviam sumir ficavam para sempre.
    #[tokio::test]
    async fn o_que_nao_deu_para_apagar_e_apagado_na_proxima_vez() {
        let (_dir, app) = app();
        let p = app.create_profiles(Profile { cleanup: Cleanup::Data, ..Default::default() }, 1).unwrap().remove(0);
        let dir = app.store.profile_dir(&p.id);
        let (login, pdf, mark) = (dir.join("data-chrome/Default/Cookies"), dir.join("downloads/nota.pdf"), dir.join(OPEN_MARK));
        app.before_open(&p, None).await.unwrap();
        put(&login, "x");
        put(&pdf, "x");
        let busy = held(&pdf, 1);
        let mut events = app.subscribe();
        app.after_close(&p.id, true, true, Cleanup::Data).await;
        assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|e| e.kind == "notice" && e.payload["text"].as_str().unwrap().contains("não foi possível apagar")));
        assert!(pdf.exists() && mark.exists(), "sem a marca, ninguém mais apaga o que sobrou");
        drop(busy);
        app.recover().await;
        assert!(!pdf.exists() && !login.exists() && !mark.exists() && app.store.profile(&p.id).is_ok());
    }

    /// Um programa que desligava no meio do pedido parava a abertura, e sobrava um navegador que ninguém acompanhava.
    #[tokio::test]
    async fn desistir_do_pedido_nao_corta_a_abertura() {
        let (dir, app) = app();
        // Aceita a conexão e não responde: a abertura fica esperando por ele.
        let mute = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = mute.local_addr().unwrap().port();
        let proxy = tokio::spawn(async move {
            let mut all = vec![];
            while let Ok(c) = mute.accept().await {
                all.push(c);
            }
        });
        app.store.save_proxy(&Proxy { id: "px".into(), host: "127.0.0.1".into(), port, ..Default::default() }).unwrap();
        let id = profiles_without_browser(&dir, &app, Profile { name: "P".into(), proxy_id: Some("px".into()), ..Default::default() }, 1).remove(0);
        assert!(tokio::time::timeout(Duration::from_millis(200), app.open(&id, OpenWith::default())).await.is_err(), "não chegou a esperar pelo proxy");
        assert_eq!(app.opening(), [id.clone()], "a abertura parou junto com o pedido");
        proxy.abort();
        let ends = async {
            while !app.opening().is_empty() || Arc::strong_count(&app) > 1 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), ends).await.expect("ficou preso em “abrindo”");
        assert!(app.session(&id).is_none());
    }

    #[tokio::test]
    async fn campos_do_app_nao_se_editam_por_fora() {
        let (_dir, app) = app();
        let p = app.create_profiles(Profile { name: "A".into(), ..Default::default() }, 1).unwrap().remove(0);
        let ours = json!({
            "id": "outro", "createdAt": "2020-01-01T00:00:00Z", "deletedAt": "2020-01-01T00:00:00Z", "lock": {"salt": "a", "key": "b"}, "lastOpenedAt": "2020-01-01T00:00:00Z",
            "lastCountry": "US", "restoreCookies": true, "cookiesFrom": "brave", "cookiesEngine": "x", "local": {"browser": "brave", "place": "C:/x"},
        });
        for (field, value) in ours.as_object().unwrap() {
            let patch = json!({field: value, "notes": "x"});
            let refused = app.patch_profiles(std::slice::from_ref(&p.id), patch.as_object().unwrap());
            assert!(refused.is_err_and(|e| e.to_string() == "campo não editável"), "{field}");
            assert_eq!(app.store.all_profiles().unwrap(), std::slice::from_ref(&p), "{field}");
        }
        app.patch_profiles(std::slice::from_ref(&p.id), json!({"notes": "x"}).as_object().unwrap()).unwrap();
    }

    /// Com o disco cheio, ele era tentado de novo a cada volta, com um aviso de cada vez.
    #[test]
    fn backup_que_falhou_espera_uma_hora() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-25T12:00:00Z").unwrap().to_utc();
        let due = |last: Option<&str>, failed_minutes: Option<u64>| backup_is_due(last, 24, failed_minutes.map(|m| Duration::from_secs(m * 60)), now);
        assert!(due(None, None) && due(Some("não é uma data"), None), "nunca foi feito");
        assert!(!due(Some("2026-12-24T13:00:00Z"), None) && due(Some("2026-12-24T12:00:00Z"), None), "a cada 24 horas");
        assert!(due(Some("2026-12-24T09:00:00-03:00"), None) && !due(Some("2026-12-24T09:01:00-03:00"), None), "em outro fuso");
        assert!([None, Some("2026-12-20T12:00:00Z")].iter().all(|last| !due(*last, Some(2)) && !due(*last, Some(60)) && due(*last, Some(61))), "depois de uma falha");
        assert!(!due(Some("2026-12-25T11:00:00Z"), Some(61)), "o de uma hora atrás deu certo");
    }

    /// Sem a senha guardada, o automático parava sem dizer nada.
    #[tokio::test]
    async fn backup_parado_avisa_uma_vez() {
        let (dir, app) = app();
        let mut events = app.subscribe();
        let (mut failed, mut told) = (None, false);
        let mut turn = async |every: u32, password: &str, last: Option<String>| {
            app.store.edit_settings(|s| { (s.backup_every_hours, s.backup_password, s.last_backup_at) = (every, password.into(), last); Ok(()) }).unwrap();
            app.backup_turn(&mut failed, &mut told).await;
            std::iter::from_fn(|| events.try_recv().ok()).filter(|e| e.kind == "notice" && e.payload["ok"] == false && e.payload["text"].as_str().unwrap().contains("está parado")).count()
        };
        assert_eq!([turn(1, "", None).await, turn(1, "", None).await, turn(1, "", None).await], [1, 0, 0]);
        // Digitada de novo, e perdida outra vez.
        assert_eq!([turn(1, "senha do backup", Some(now())).await, turn(1, "", None).await, turn(1, "", None).await], [0, 1, 0]);
        // Desligado, não há o que avisar nem o que fazer.
        assert_eq!([turn(0, "", None).await, turn(0, "senha do backup", None).await], [0, 0]);
        assert_eq!(std::fs::read_dir(dir.0.join("backups")).unwrap().count(), 0);
    }

    /// Com menos linhas do que perfis, o roteiro rodava nos que sobravam com as variáveis vazias.
    #[tokio::test]
    async fn perfil_sem_linha_na_planilha_e_pulado() {
        let (dir, app) = app();
        let profile_ids = profiles_without_browser(&dir, &app, Profile { name: "P".into(), ..Default::default() }, 2);
        let csv = dir.0.join("d.csv");
        put(&csv, "email\nana@loja.com\n");
        let script = app.save_script(Script { name: "R".into(), steps: vec![Action::Break.into()], ..Default::default() }).unwrap();
        let options = RunOptions { profile_ids: profile_ids.clone(), data_file: Some(csv.display().to_string()), data_mode: DataMode::All, ..Default::default() };
        app.run_script(&script.id, options, RunBy::Api).unwrap();
        // A execução segura o banco, e a pasta só pode ser apagada depois dela.
        let ends = async {
            while app.runs()[0].finished_at.is_none() || Arc::strong_count(&app) > 1 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(20), ends).await.expect("a execução não terminou");
        let run = app.runs().remove(0);
        assert_eq!(run.profiles.iter().map(|p| (p.status.as_str(), p.rows)).collect::<Vec<_>>(), [("error", 1), ("skipped", 0)]);
        // O primeiro só parou por falta de navegador; o segundo nem foi preparado para abrir.
        assert_eq!([0, 1].map(|i| app.store.profile_dir(&profile_ids[i]).exists()), [true, false]);
    }

    /// O navegador que acabou de fechar ainda segura os arquivos por um momento.
    #[tokio::test]
    async fn apagar_de_vez_espera_um_arquivo_preso_por_um_instante() {
        let (_dir, app) = app();
        let id = app.create_profiles(Profile::default(), 1).unwrap().remove(0).id;
        let (dir, ids) = (app.store.profile_dir(&id), [id]);
        put(&dir.join("data-chrome/Default/Cookies"), "x");
        app.trash(&ids, true).unwrap();
        let busy = held(&dir.join("data-chrome/Default/Cookies"), 1);
        let closing = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(300));
            drop(busy);
        });
        app.purge(&ids).unwrap();
        closing.join().unwrap();
        assert!(!dir.exists() && app.store.profile(&ids[0]).is_err() && std::fs::read_dir(app.store.profiles_dir()).unwrap().next().is_none());
    }

    /// Navegadores de verdade saindo por um servidor WireGuard de verdade, tudo neste computador.
    #[tokio::test(flavor = "multi_thread")]
    #[ignore]
    async fn navegador_pelo_wireguard() {
        let dir = std::env::temp_dir().join(format!("colmeia-wg-{}", new_id()));
        let app = App::new(&dir).unwrap();
        let (server, conf) = crate::wireguard::tests::ready().await;
        let mut proxy = app.import_proxies(&conf).unwrap().remove(0);
        assert_eq!((proxy.kind, proxy.host.as_str()), (ProxyKind::Wireguard, "127.0.0.1"));
        // O teste comum pergunta o país a um site da internet, que este túnel não alcança.
        proxy.last_check = Some(ProxyCheck { ok: true, ip: "10.9.0.2".into(), country_code: "BR".into(), timezone: "America/Sao_Paulo".into(), checked_at: now(), ..Default::default() });
        app.store.save_proxy(&proxy).unwrap();
        let base = Profile { name: "Túnel".into(), engine_id: Some("brave".into()), proxy_id: Some(proxy.id.clone()), start_urls: vec!["http://eco.teste/".into()], ..Default::default() };
        let ids: Vec<String> = app.create_profiles(base, 2).unwrap().into_iter().map(|p| p.id).collect();
        // Os dois ao mesmo tempo: o servidor só tem lugar para um túnel com esta chave.
        for o in app.open_many(&ids, None, OpenWith { headless: true, ..Default::default() }).await.unwrap() {
            assert!(o.ok, "{}", o.error);
        }
        let titles = || app.running().iter().map(|r| r.pages.first().map(|p| p.title.clone()).unwrap_or_default()).collect::<Vec<_>>();
        for _ in 0..100 {
            if titles() == ["Pelo túnel", "Pelo túnel"] {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(titles(), ["Pelo túnel", "Pelo túnel"]);
        // O que o túnel não alcança falha, em vez de sair pela conexão do computador.
        app.navigate(&ids[..1], "http://example.com", false).await.unwrap();
        tokio::time::sleep(Duration::from_secs(2)).await;
        let failed = app.running().into_iter().find(|r| r.profile_id == ids[0]).unwrap();
        assert!(!failed.pages[0].title.contains("Example"), "{:?}", failed.pages);
        assert!(app.usage(1).unwrap().sites.iter().any(|t| t.site == "eco.teste" && t.down > 0));
        // Servidor desligado: o perfil não abre.
        app.close_all().await;
        app.wait_closing().await;
        drop(server);
        proxy.last_check = None;
        app.store.save_proxy(&proxy).unwrap();
        assert!(app.open(&ids[0], OpenWith::default()).await.is_err());
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
