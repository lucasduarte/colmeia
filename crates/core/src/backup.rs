//! Backup num único arquivo: tar + zstd + AES-256-GCM, com chave derivada da senha (Argon2id).
//!
//! O arquivo contém sessões de login e senhas de proxy, por isso é sempre cifrado. Senhas e
//! cookies saem da proteção do Windows ao entrar nele, para poderem ser abertos em outro computador.
//!
//! Um app recém-instalado volta a ficar igual ao do backup. Os navegadores baixados entram só pelo nome,
//! porque pesam centenas de MB cada um: o app os baixa de novo.

use crate::{engines, extensions, lang, model::*, place, schedule, secret, store::{translate, Store, TrafficRow}, vault::{self, Left}, bail, ensure, t};
use aes_gcm::{aead::{Aead, KeyInit, Payload}, Aes256Gcm, Nonce};
use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    fs::{self, File},
    io::{self, BufReader, BufWriter, Read, Write},
    path::{Component, Path, PathBuf},
};

const MAGIC: &[u8; 8] = b"COLMEIA1";
const CHUNK: usize = 1 << 20;
const TAG: usize = 16;

/// Arquivos do perfil cifrados pelo Windows: no backup entram abertos, dentro da cifra dele.
const SEALED: &[&str] = &["cookies", "tabs"];
/// As chaves dos navegadores do perfil, como em `browser_keys`.
pub(crate) const KEYS: &str = "keys";
/// Pastas do app que entram inteiras num backup de tudo.
const FOLDERS: [&str; 2] = ["results", "blocklists"];
/// Começo do nome da pasta em que um backup é aberto.
const STAGING: &str = "restaurando-";
/// Extensões de um backup que ainda não terminou e do perfil com senha que ele está lendo.
const HALF: &str = "parcial";
const HALF_PROFILE: &str = "parcial-perfil";

/// Caches e componentes que o navegador baixa de novo sozinho.
const SKIP: &[&str] = &[
    "Cache", "Code Cache", "GPUCache", "DawnCache", "DawnGraphiteCache", "DawnWebGPUCache", "GrShaderCache", "ShaderCache",
    "GraphiteDawnCache", "CacheStorage", "ScriptCache", "Crashpad", "BrowserMetrics", "component_crx_cache",
    "extensions_crx_cache", "optimization_guide_model_store", "OptGuideOnDeviceModel", "Safe Browsing", "WidevineCdm",
    "blob_storage", "Subresource Filter", "OnDeviceHeadSuggestModel", "ProvenanceData", "Snapshots", "lockfile", "LOCK",
    "SingletonLock", "DevToolsActivePort",
    // Do Firefox.
    "cache2", "startupCache", "shader-cache", "safebrowsing", "datareporting", "saved-telemetry-pings", "crashes", "minidumps", "security_state",
    "gmp-widevinecdm", "parent.lock",
];

/// O mesmo, para quem apaga o original depois de copiar: o que os sites guardam para uso sem internet só volta com rede.
pub(crate) fn remade() -> Vec<&'static str> {
    SKIP.iter().copied().filter(|n| !["CacheStorage", "ScriptCache"].contains(n)).collect()
}

#[derive(Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct Data {
    version: u32,
    created_at: String,
    profiles: Vec<Profile>,
    groups: Vec<Group>,
    proxies: Vec<Proxy>,
    extensions: Vec<Extension>,
    scripts: Vec<Script>,
    schedules: Vec<Schedule>,
    kits: Vec<Kit>,
    statuses: Vec<Status>,
    /// Ausentes num backup de só alguns perfis e nos feitos antes da versão 2.
    settings: Option<Settings>,
    engines: Vec<Engine>,
    traffic: Vec<TrafficRow>,
    /// Só os perfis escolhidos, sem o resto do app.
    partial: bool,
    /// As configurações são de antes de o app ter línguas, e não dizem a dele.
    #[serde(skip)]
    no_language: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupInfo {
    pub path: String,
    pub bytes: u64,
    pub profiles: usize,
    /// Perfis abertos ou com arquivos em uso: as sessões entram, mas algum arquivo pode ter ficado de fora.
    pub partial: Vec<String>,
    /// Perfis locais escolhidos: eles não entram.
    pub left_out: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RestoreInfo {
    pub added: usize,
    pub kept: usize,
    /// Dos que já existiam, quantos estão na lixeira daqui e não estavam na do backup.
    pub trashed: usize,
    /// O arquivo tinha só alguns perfis.
    pub partial: bool,
    /// Onde ficaram os dados anteriores.
    pub previous: Option<String>,
    /// Agendamentos trazidos e, deles, quantos já estão ligados. Ao somar, voltam pausados: o mesmo
    /// backup pode estar em uso em outro computador.
    pub schedules: usize,
    pub schedules_on: usize,
    /// As configurações do app também voltaram.
    pub settings: bool,
    /// Motores que o app tinha e que não estão neste computador.
    pub missing_engines: Vec<String>,
    /// Arquivos que o antivírus deste computador não deixou voltar.
    pub refused: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RestoreMode {
    /// Acrescenta o que não existe aqui; nada do que já existe muda.
    Merge,
    /// Volta ao estado do backup, configurações inclusive; o estado atual é guardado em outra pasta.
    Replace,
}

/// `only`: perfis escolhidos; `None` leva tudo. `progress` recebe (perfis prontos, total).
pub fn create(
    store: &Store, dest: &Path, password: &str, only: Option<&[String]>, running: &HashSet<String>, progress: impl Fn(usize, usize),
) -> Result<BackupInfo> {
    ensure!(password.chars().count() >= 8, "defina uma senha de backup com pelo menos 8 caracteres");
    store.usable()?;
    if let Some(dir) = dest.parent() {
        fs::create_dir_all(dir).context(t!("a pasta de backup não está acessível"))?;
    }
    let mut settings = store.settings()?;
    if Path::new(&settings.backup_dir) == store.dir().join("backups") {
        settings.backup_dir.clear(); // a pasta de sempre, que em outro computador fica em outro lugar
    }
    settings.profiles_dir.clear(); // é uma escolha deste computador
    settings.browser_registered = false; // e o registro do Windows também é só dele
    let downloads = settings.backup_downloads;
    let mut data = Data {
        version: 2,
        created_at: now(),
        profiles: store.all_profiles()?,
        groups: store.groups()?,
        proxies: store.proxies()?,
        extensions: store.extensions()?,
        scripts: store.scripts()?,
        schedules: store.schedules()?,
        kits: store.kits()?,
        statuses: store.statuses()?,
        settings: Some(settings),
        engines: store.added_engines()?,
        traffic: store.traffic_rows()?,
        partial: only.is_some(),
        no_language: false,
    };
    // As cópias locais ficam fora do backup, por escolha da pessoa.
    let left_out = data.profiles.iter().filter(|p| p.local.is_some() && only.is_some_and(|ids| ids.contains(&p.id))).map(|p| p.name.clone()).collect();
    data.profiles.retain(|p| p.local.is_none());
    data.traffic.retain(|t| store.profile(&t.profile).map_or(true, |p| p.local.is_none()));
    if let Some(ids) = only {
        data.profiles.retain(|p| ids.contains(&p.id));
        ensure!(!data.profiles.is_empty(), "perfis locais não entram no backup");
        data.proxies.retain(|x| data.profiles.iter().any(|p| p.proxy_id.as_ref() == Some(&x.id)));
        data.groups.retain(|x| data.profiles.iter().any(|p| p.group_id.as_ref() == Some(&x.id)));
        data.statuses.retain(|x| data.profiles.iter().any(|p| p.status_id.as_ref() == Some(&x.id)));
        data.engines.retain(|x| data.profiles.iter().any(|p| p.engine_id.as_ref() == Some(&x.id)));
        data.traffic.retain(|x| ids.contains(&x.profile));
        data.scripts.clear();
        data.schedules.clear();
        data.kits.clear();
        data.settings = None;
    }

    // Escreve ao lado e renomeia no fim: um backup interrompido nunca parece completo.
    let tmp = dest.with_extension(HALF);
    let one = dest.with_extension(HALF_PROFILE);
    let result = (|| -> Result<Vec<String>> {
        let mut partial = vec![];
        let salt: [u8; 16] = random_bytes()?;
        let sealed = Sealer::new(BufWriter::new(File::create(&tmp)?), MAGIC, &salt, derive(password, &salt)?)?;
        let mut z = zstd::Encoder::new(sealed, 3)?;
        z.multithread(std::thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, 8)) as u32)?;
        let mut tar = tar::Builder::new(z);
        append(&mut tar, "data.json", &serde_json::to_vec(&data)?)?;
        for e in &data.extensions {
            append_dir(&mut tar, &store.extension_dir(&e.id), &format!("extensions/{}", e.id), SKIP)?;
        }
        for name in FOLDERS.iter().filter(|_| only.is_none()) {
            append_dir(&mut tar, &store.dir().join(name), name, &[])?;
        }
        for (i, p) in data.profiles.iter().enumerate() {
            progress(i, data.profiles.len());
            let dir = store.profile_dir(&p.id);
            let left = vault::left_open(&dir).with_context(|| t!("ler os dados de {}", p.name))?;
            // Fechado e ainda com os dados soltos: da última vez não foi possível cifrar.
            let mut incomplete = running.contains(&p.id) || !matches!(left, Left::Nothing);
            if p.lock.is_some() {
                // Aberto, os dados que valem estão soltos: são cifrados agora, sem tocar neles.
                let sealed = match left {
                    Left::Open(key) => {
                        let left_out = vault::pack(&dir, &key, &one);
                        if matches!(vault::left_open(&dir), Ok(Left::Nothing)) {
                            // Fechou enquanto era lido: o arquivo cifrado acabou de ficar pronto, com tudo.
                            incomplete = false;
                            vault::sealed_file(&dir)
                        } else {
                            incomplete |= left_out? > 0;
                            one.clone()
                        }
                    }
                    _ => vault::sealed_file(&dir),
                };
                match File::open(sealed) {
                    Ok(file) => incomplete |= !append_file(&mut tar, file, &format!("profiles/{}/sealed.bin", p.id))?,
                    // Um perfil que nunca foi aberto.
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e).with_context(|| t!("ler os dados de {}", p.name)),
                }
                partial.extend(incomplete.then(|| p.name.clone()));
                continue;
            }
            for name in SEALED {
                match secret::read_file(&dir.join(name).with_extension("bin")) {
                    Ok(bytes) => append(&mut tar, &format!("profiles/{}/{name}.json", p.id), &bytes)?,
                    Err(e) if e.downcast_ref::<io::Error>().is_some_and(|e| e.kind() == io::ErrorKind::NotFound) => {}
                    // Preso por outro programa, ou cifrado por outro Windows.
                    Err(_) => incomplete = true,
                }
            }
            let inside = match fs::read_dir(&dir) {
                Ok(all) => all.collect::<io::Result<Vec<_>>>()?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => vec![],
                Err(e) => return Err(e).with_context(|| t!("ler a pasta de {}", p.name)),
            };
            for entry in inside {
                let name = entry.file_name().to_string_lossy().into_owned();
                let skip = match name.as_str() {
                    vault::DOWNLOADS if downloads => &[],
                    n if n.starts_with("data-") => SKIP,
                    _ => continue,
                };
                incomplete |= append_dir(&mut tar, &entry.path(), &format!("profiles/{}/{name}", p.id), skip)? > 0;
            }
            append_keys(&mut tar, &dir, &format!("profiles/{}/", p.id))?;
            partial.extend(incomplete.then(|| p.name.clone()));
        }
        tar.into_inner()?.finish()?.finish()?.into_inner().map_err(|e| e.into_error())?.sync_all()?;
        // Um disco que caiu no meio parece uma pasta vazia: o arquivo sairia sem os dados e com cara de completo.
        store.ready()?;
        fs::rename(&tmp, dest)?;
        progress(data.profiles.len(), data.profiles.len());
        Ok(partial)
    })();
    let _ = fs::remove_file(&one);
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    let partial = result?;
    Ok(BackupInfo { path: dest.to_string_lossy().into_owned(), bytes: fs::metadata(dest)?.len(), profiles: data.profiles.len(), partial, left_out })
}

/// A chave com que um navegador Chromium cifra as senhas salvas nele. Ela só abre neste usuário do Windows.
fn browser_key(data: &Path) -> Option<Vec<u8>> {
    let state: Value = serde_json::from_slice(&fs::read(data.join("Local State")).ok()?).ok()?;
    let sealed = B64.decode(state["os_crypt"]["encrypted_key"].as_str()?).ok()?;
    secret::unprotect(sealed.strip_prefix(b"DPAPI")?).ok()
}

/// As chaves de cada pasta `data-*` do perfil, sem a proteção do Windows. Só podem sair daqui cifradas.
fn browser_keys(profile: &Path) -> BTreeMap<String, String> {
    let dirs = fs::read_dir(profile).into_iter().flatten().flatten();
    dirs.filter_map(|e| Some((e.file_name().into_string().ok().filter(|n| n.starts_with("data-"))?, B64.encode(browser_key(&e.path())?)))).collect()
}

pub(crate) fn append_keys<W: Write>(tar: &mut tar::Builder<W>, profile: &Path, prefix: &str) -> Result<()> {
    let keys = browser_keys(profile);
    if keys.is_empty() {
        return Ok(());
    }
    append(tar, &format!("{prefix}{KEYS}.json"), &serde_json::to_vec(&keys)?)
}

/// Protege de novo as chaves que vieram de outro Windows; as que já abrem aqui ficam como estão.
pub(crate) fn adopt_keys(profile: &Path, keys: &[u8]) -> Result<()> {
    let keys: BTreeMap<String, String> = serde_json::from_slice(keys)?;
    for (name, key) in keys.iter().filter(|(name, _)| name.starts_with("data-") && !name.contains(['/', '\\', '.'])) {
        let (data, file) = (profile.join(name), profile.join(name).join("Local State"));
        if browser_key(&data).is_some() || !file.exists() {
            continue;
        }
        let mut state: Value = serde_json::from_slice(&fs::read(&file)?)?;
        let sealed = [b"DPAPI".as_slice(), &secret::protect(&B64.decode(key)?)?].concat();
        state["os_crypt"]["encrypted_key"] = json!(B64.encode(sealed));
        secret::replace(&file, &serde_json::to_vec(&state)?)?;
    }
    Ok(())
}

pub(crate) fn append<W: Write>(tar: &mut tar::Builder<W>, name: &str, bytes: &[u8]) -> Result<()> {
    let mut h = tar::Header::new_gnu();
    h.set_size(bytes.len() as u64);
    h.set_mode(0o600);
    tar.append_data(&mut h, name, bytes)?;
    Ok(())
}

/// Devolve quantos arquivos não puderam ser lidos, ou não por inteiro.
pub(crate) fn append_dir<W: Write>(tar: &mut tar::Builder<W>, dir: &Path, prefix: &str, skip: &[&str]) -> Result<usize> {
    let mut left_out = 0;
    if !dir.exists() {
        return Ok(0);
    }
    let walk = walkdir::WalkDir::new(dir)
        .into_iter()
        .filter_entry(|e| e.depth() == 0 || !skip.contains(&e.file_name().to_string_lossy().as_ref()));
    for entry in walk {
        // Um arquivo preso pelo navegador aberto fica de fora; o perfil aparece como parcial.
        let Ok(entry) = entry else {
            left_out += 1;
            continue;
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let Ok(file) = File::open(entry.path()) else {
            left_out += 1;
            continue;
        };
        let rel = entry.path().strip_prefix(dir)?.to_string_lossy().replace('\\', "/");
        left_out += usize::from(!append_file(tar, file, &format!("{prefix}/{rel}"))?);
    }
    Ok(left_out)
}

/// Devolve se o arquivo entrou inteiro.
fn append_file<W: Write>(tar: &mut tar::Builder<W>, file: File, name: &str) -> Result<bool> {
    let size = file.metadata()?.len();
    let mut h = tar::Header::new_gnu();
    h.set_size(size);
    h.set_mode(0o600);
    let mut data = Exact { inner: file, left: size, short: false };
    tar.append_data(&mut h, name, &mut data)?;
    Ok(!data.short)
}

/// Entrega exatamente o tamanho anunciado, mesmo que o navegador mude o arquivo ou a leitura falhe no meio.
struct Exact<R> {
    inner: R,
    left: u64,
    /// O que faltou foi completado com zeros.
    short: bool,
}
impl<R: Read> Read for Exact<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let max = usize::try_from(self.left).unwrap_or(usize::MAX).min(buf.len());
        if max == 0 {
            return Ok(0);
        }
        let n = match self.inner.read(&mut buf[..max]) {
            Ok(n) if n > 0 => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => return Err(e),
            _ => {
                self.short = true;
                buf[..max].fill(0);
                max
            }
        };
        self.left -= n as u64;
        Ok(n)
    }
}

/// Exige que nenhum perfil esteja aberto.
pub fn restore(store: &Store, file: &Path, password: &str, mode: RestoreMode) -> Result<RestoreInfo> {
    restore_with(store, file, password, mode, vault::flush_left)
}

/// `flush` só muda nos testes, para ver em que momento os arquivos vão ao disco.
fn restore_with(store: &Store, file: &Path, password: &str, mode: RestoreMode, flush: impl FnOnce(&[PathBuf]) -> Result<Vec<PathBuf>>) -> Result<RestoreInfo> {
    store.ready()?;
    // A anotação da anterior seria trocada pela desta, e o que ela tirou do lugar não voltaria mais.
    settle(store).context(t!("a restauração anterior parou no meio e ainda não pôde ser desfeita"))?;
    store.usable()?;
    let name = format!("{STAGING}{}", new_id());
    // Os perfis podem ficar em outro disco: o que chega é extraído em cada um, para depois só mudar de nome.
    let staging = [store.dir().join(&name), store.profiles_dir().join(&name)];
    // Tudo é extraído e conferido antes de tocar nos dados atuais.
    let result = extract(file, password, &staging, flush).and_then(|(data, refused)| Ok(RestoreInfo { refused, ..apply(store, data, mode, &staging)? }));
    // Se ela não pôde ser desfeita, parte do que volta ao lugar ainda está aqui.
    if !store.dir().join(UNDO).exists() {
        staging.iter().for_each(|dir| drop(fs::remove_dir_all(dir)));
    }
    result
}

/// O que uma restauração já mudou de lugar: a primeira linha é o id dela, e cada uma das outras, de onde e para onde.
pub(crate) const UNDO: &str = "restauracao.log";
/// Começo do nome da pasta com o que foi feito entre a queda e o desfazer.
const LATER: &str = "depois-da-restauracao_";

/// Uma restauração desfeita.
#[derive(Debug)]
pub struct Undone {
    /// Onde ficou o que estava no lugar de um original e não podia ser jogado fora.
    pub kept: Option<PathBuf>,
    /// Onde deveria estar um original que não foi achado.
    pub lost: Option<PathBuf>,
}
impl std::fmt::Display for Undone {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match &self.lost {
            None => f.write_str(&t!("Uma restauração foi interrompida no meio. Tudo voltou ao que era antes dela."))?,
            Some(dir) => f.write_str(&t!("Uma restauração foi interrompida no meio, e parte dos dados de antes dela não foi achada. Eles deveriam estar em {}.", dir.display()))?,
        }
        self.kept.as_ref().map_or(Ok(()), |dir| f.write_str(&t!(" O que estava no lugar dos perfis ficou em {}", dir.display())))
    }
}

/// Desfaz uma restauração cortada por uma queda, antes de o banco confirmar. `None` se não havia o que desfazer.
pub fn settle(store: &Store) -> Result<Option<Undone>> {
    let file = store.dir().join(UNDO);
    let Ok(text) = fs::read_to_string(&file) else { return Ok(None) };
    let mut lines = text.lines();
    let done = lines.next().is_none_or(|id| store.was_restored(id).unwrap_or(false));
    let mut undone = None;
    if !done {
        // Com o disco dos perfis desligado, nada pode voltar ao lugar; fica para a próxima vez.
        store.ready()?;
        // A última linha pode ter saído cortada, e então a mudança dela nem começou.
        let moved: Vec<(PathBuf, PathBuf)> = lines.map_while(|l| serde_json::from_str(l).ok()).collect();
        let (all, kept) = put_back(&moved);
        ensure!(all, "há arquivos em uso; feche os navegadores e abra o app de novo");
        // Num disco que caiu no meio, as pastas parecem não existir.
        store.ready()?;
        let lost = moved.iter().find(|(from, to)| !arrived(from) && !from.exists() && !to.exists());
        undone = Some(Undone { kept, lost: lost.and_then(|(_, to)| to.parent()).map(Path::to_path_buf) });
    }
    fs::remove_file(file)?;
    Ok(undone)
}

/// O disco dos perfis trocou de letra: a anotação passa a dizer onde as pastas estão agora.
pub(crate) fn follow(store: &Store, from: &Path, to: &Path) -> Result<()> {
    let file = store.dir().join(UNDO);
    let Ok(text) = fs::read_to_string(&file) else { return Ok(()) };
    let now = |p: PathBuf| p.strip_prefix(from).map(|rest| to.join(rest)).unwrap_or(p.clone());
    let mut lines = text.lines();
    let mut out = vec![lines.next().unwrap_or_default().to_string()];
    for (a, b) in lines.map_while(|l| serde_json::from_str::<(PathBuf, PathBuf)>(l).ok()) {
        out.push(serde_json::to_string(&(now(a), now(b)))?);
    }
    secret::replace(&file, out.join("\n").as_bytes())
}

/// Este caminho é da pasta em que um backup é aberto: o que saiu dela veio dele.
fn arrived(from: &Path) -> bool {
    from.components().any(|c| c.as_os_str().to_string_lossy().starts_with(STAGING))
}

/// Volta cada pasta ao lugar de antes, da última para a primeira. Devolve se todas voltaram e onde ficou o que estava no
/// lugar delas sem ser só do backup. Pode rodar de novo depois de parar em qualquer ponto.
fn put_back(moved: &[(PathBuf, PathBuf)]) -> (bool, Option<PathBuf>) {
    let (name, mut kept) = (format!("{LATER}{}", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")), None);
    let mut spare = |place: &Path| {
        let dir = place.with_file_name(&name);
        let done = fs::create_dir_all(&dir).is_ok() && place::rename(place, &dir.join(place.file_name().unwrap_or_default())).is_ok();
        kept = done.then_some(dir).or(kept.take());
        done
    };
    let all = moved.iter().rev().fold(true, |all, (from, to)| {
        if !to.exists() {
            return all;
        }
        // A pasta criada no lugar da antiga já está vazia: o que entrou nela saiu antes.
        let _ = fs::remove_dir(from);
        let done = if arrived(from) {
            // Se o original já voltou numa tentativa anterior, é ele que está no lugar. Se esta ainda está na passagem, nem saiu dela.
            let back = moved.iter().any(|(place, old)| place == to && !old.exists());
            if back || from.exists() {
                true
            } else if from.parent().is_some_and(Path::is_dir) {
                place::rename(to, from).is_ok()
            } else {
                spare(to)
            }
        } else {
            (!from.exists() || spare(from)) && place::rename(to, from).is_ok()
        };
        done && all
    });
    (all, kept)
}

/// Apaga o que sobrou de uma restauração interrompida e de perfis apagados de vez. Só pode rodar antes de qualquer outra
/// começar e de qualquer perfil abrir.
pub fn tidy(store: &Store) {
    // Ainda por desfazer: o que está lá é parte do que volta ao lugar.
    if store.dir().join(UNDO).exists() {
        return;
    }
    extensions::put_back(store);
    let Ok(all) = store.all_profiles() else { return };
    // Parou antes de o perfil sair do banco: ele continua na lixeira e precisa estar inteiro se a pessoa o restaurar.
    for p in &all {
        let dir = store.profile_dir(&p.id);
        let gone = place::doomed(&dir, &p.id);
        if gone.exists() && !dir.exists() {
            let _ = place::rename(&gone, &dir);
        }
    }
    let dirs = [store.dir().to_path_buf(), store.own_profiles_dir(), store.profiles_dir(), store.dir().join("perfis-locais")];
    for entry in dirs.iter().flat_map(fs::read_dir).flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(STAGING) || place::doomed_id(&name).is_some_and(|id| all.iter().all(|p| p.id != id)) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

/// Muda tudo ou nada: numa falha, as pastas e o banco voltam ao que eram.
fn apply(store: &Store, data: Data, mode: RestoreMode, staging: &[PathBuf; 2]) -> Result<RestoreInfo> {
    let mut old = None;
    let blank = store.is_blank()?;
    // Os exportados antes de o arquivo dizer isso são os da versão 2 sem configurações.
    let partial = data.partial || data.version == 2 && data.settings.is_none();
    ensure!(!partial || blank || mode == RestoreMode::Merge, "este arquivo tem só alguns perfis, e substituir tudo apagaria o resto do app; use Adicionar o que falta");
    let name = format!("antes-da-restauracao_{}", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S"));
    let aside = store.profiles_dir().join(&name);
    if mode == RestoreMode::Replace {
        let dir = store.dir().join(&name);
        let own = store.profiles_dir() == store.own_profiles_dir();
        let profiles = if own { dir.join("profiles") } else { aside.clone() };
        fs::create_dir_all(&profiles)?;
        fs::create_dir_all(&dir)?;
        store.copy_db_to(&dir.join("colmeia.db"))?;
        old = Some([dir, profiles]);
    }
    let id = new_id();
    let mut log = File::create(store.dir().join(UNDO))?;
    writeln!(log, "{id}")?;
    log.sync_all()?;
    let mut moved = Moves { log, done: vec![], aside: old.as_ref().map_or(aside, |[_, profiles]| profiles.clone()), found: false };
    let result = store.all_or_nothing(|| {
        let info = merge(store, data, staging, old.as_ref(), &mut moved)?;
        // Num disco que caiu no meio, as pastas parecem não existir, e nada teria sido trocado.
        store.ready()?;
        // Vai junto com o resto: diz, depois de uma queda, se o banco chegou a confirmar.
        store.mark_restored(&id)?;
        Ok(info)
    });
    let Moves { log, done, aside, found } = moved;
    drop(log);
    let e = match result {
        Ok(mut info) => {
            let _ = fs::remove_file(store.dir().join(UNDO));
            info.partial = partial;
            // Num app recém-instalado não há o que guardar, a não ser que o disco já tivesse dados de antes.
            let empty = |dirs: &[PathBuf; 2]| [&dirs[0].join("results"), &dirs[1]].iter().all(|d| walkdir::WalkDir::new(d).into_iter().flatten().all(|e| !e.file_type().is_file()));
            if let Some(dirs) = old.filter(|dirs| blank && empty(dirs)) {
                dirs.iter().rev().for_each(|d| drop(fs::remove_dir_all(d)));
                info.previous = None;
            } else if found && info.previous.is_none() {
                info.previous = Some(aside.display().to_string());
            }
            return Ok(info);
        }
        Err(e) => e,
    };
    let stuck = store.ready().is_err() || !put_back(&done).0;
    let _ = fs::remove_dir(&aside);
    if stuck {
        // Lido de fora para dentro: o que fazer, onde estão os dados até lá, e a causa.
        let e = match &old {
            Some(dirs) => e.context(t!("até lá, os dados anteriores estão em {}", both(dirs))),
            None => e,
        };
        return Err(e.context(t!("a restauração parou no meio; feche os navegadores, confira o disco dos perfis e abra o app de novo para desfazê-la")));
    }
    let _ = fs::remove_file(store.dir().join(UNDO));
    if let Some([dir, profiles]) = old {
        let _ = fs::remove_file(dir.join("colmeia.db"));
        let _ = fs::remove_dir(&profiles);
        let _ = fs::remove_dir(&dir);
    }
    Err(e)
}

fn both([dir, profiles]: &[PathBuf; 2]) -> String {
    if profiles.starts_with(dir) { dir.display().to_string() } else { t!("{} e, os dos perfis, em {}", dir.display(), profiles.display()) }
}

/// As pastas mudadas de lugar, anotadas no disco antes de cada mudança.
struct Moves {
    log: File,
    done: Vec<(PathBuf, PathBuf)>,
    /// Para onde vão os dados de perfis que estavam no disco e o app não conhecia.
    aside: PathBuf,
    found: bool,
}

impl Moves {
    fn take(&mut self, from: PathBuf, to: PathBuf) -> Result<()> {
        if from.exists() {
            if to.exists() {
                fs::remove_dir_all(&to)?;
            }
            writeln!(self.log, "{}", serde_json::to_string(&(&from, &to))?)?;
            self.log.sync_data()?;
            fs::rename(&from, &to).context(t!("há arquivos em uso; feche os navegadores e tente de novo"))?;
            self.done.push((from, to));
        }
        Ok(())
    }

    fn spare(&mut self, dir: &Path, id: &str) -> Result<()> {
        if dir.exists() {
            fs::create_dir_all(&self.aside)?;
            self.take(dir.to_path_buf(), self.aside.join(id))?;
            self.found = true;
        }
        Ok(())
    }
}

/// Acrescenta ao que chega o que é daqui, está em uso e não veio.
fn keep<T>(coming: &mut Vec<T>, here: Vec<T>, id: fn(&T) -> &String, used: impl Fn(&str) -> bool) {
    let new: Vec<T> = here.into_iter().filter(|x| used(id(x)) && coming.iter().all(|c| id(c) != id(x))).collect();
    coming.extend(new);
}

fn merge(store: &Store, mut data: Data, [staging, incoming]: &[PathBuf; 2], old: Option<&[PathBuf; 2]>, moved: &mut Moves) -> Result<RestoreInfo> {
    // Na mesma língua, um nome de fábrica em outra foi a pessoa que escolheu.
    if data.no_language || data.settings.as_ref().is_some_and(|s| s.language != lang::current()) {
        translate(&mut data.statuses);
    }
    extensions::refresh_coming(&mut data.extensions, &mut data.profiles, &staging.join("extensions"));
    if let Some([old, old_profiles]) = old {
        // Os perfis locais não vêm no backup nem são dele: continuam como estão, com tudo o que usam.
        let (mut local, mine): (Vec<_>, Vec<_>) = store.all_profiles()?.into_iter().partition(|p| p.local.is_some());
        let used = |id: &str| local.iter().any(|p| [&p.proxy_id, &p.group_id, &p.status_id].into_iter().flatten().chain(&p.extension_ids).any(|x| x == id));
        keep(&mut data.groups, store.groups()?, |x| &x.id, used);
        keep(&mut data.proxies, store.proxies()?, |x| &x.id, used);
        let statuses: Vec<Status> = store.statuses()?.into_iter().filter(|s| used(&s.id) && data.statuses.iter().all(|x| x.id != s.id)).collect();
        for e in store.extensions()? {
            if !local.iter().any(|p| extensions::applies(&e, p)) {
                continue;
            }
            let new = match data.extensions.iter().find(|x| x.id == e.id) {
                Some(x) => x.clone(),
                None => {
                    // A pasta delas vai ser guardada com o resto: a cópia entra como se tivesse vindo no backup.
                    let dir = store.extension_dir(&e.id);
                    if dir.exists() {
                        extensions::copy_dir(&dir, &staging.join("extensions").join(&e.id))?;
                    }
                    // Só para os locais: não passa a valer nos perfis que vieram do backup.
                    data.extensions.push(Extension { all_profiles: false, ..e.clone() });
                    data.extensions[data.extensions.len() - 1].clone()
                }
            };
            for p in &mut local {
                let on = extensions::applies(&e, p);
                extensions::set(p, &new, on);
            }
        }
        for p in mine {
            moved.take(store.profile_dir(&p.id), old_profiles.join(&p.id))?;
        }
        moved.take(store.dir().join("extensions"), old.join("extensions"))?;
        fs::create_dir_all(store.dir().join("extensions"))?;
        for sub in FOLDERS.iter().filter(|sub| staging.join(sub).exists()) {
            moved.take(store.dir().join(sub), old.join(sub))?;
            moved.take(staging.join(sub), store.dir().join(sub))?;
        }
        let (settings, engines) = (store.settings()?, store.added_engines()?);
        // Um backup antigo não tem consumo nem configurações: os daqui ficam.
        let traffic: Vec<_> = store.traffic_rows()?.into_iter().filter(|t| data.version < 2 || local.iter().any(|p| p.id == t.profile)).collect();
        store.clear()?;
        // Antes dos que chegam: os de mesmo nome e cor vão ser juntados a estes.
        statuses.iter().try_for_each(|s| store.save_status(s))?;
        store.save_settings(&match &data.settings {
            Some(s) => Settings {
                // A pasta escolhida pode ser de um disco que não existe neste computador.
                backup_dir: Some(&s.backup_dir).filter(|d| Path::new(d).is_dir()).cloned().unwrap_or_default(),
                last_backup_at: Some(data.created_at.clone()),
                profiles_dir: settings.profiles_dir,
                browser_registered: settings.browser_registered,
                language: if data.no_language { settings.language } else { s.language },
                ..s.clone()
            },
            None => settings,
        })?;
        engines.iter().try_for_each(|e| store.save_engine(e))?;
        store.put_traffic(&traffic)?;
        for p in local {
            store.save_profile(&p)?;
        }
    } else {
        // Resultados e listas que não existem aqui.
        for sub in FOLDERS {
            for e in fs::read_dir(staging.join(sub)).into_iter().flatten().flatten() {
                let to = store.dir().join(sub).join(e.file_name());
                if !to.exists() {
                    fs::create_dir_all(store.dir().join(sub))?;
                    moved.take(e.path(), to)?;
                }
            }
        }
    }
    engines::adopt(store, &data.engines, data.profiles.iter().filter_map(|p| p.engine_id.as_deref()))?;

    fn ids<T>(items: Vec<T>, id: impl Fn(&T) -> String) -> HashSet<String> {
        items.iter().map(id).collect()
    }
    let have = ids(store.extensions()?, |x| x.id.clone());
    for e in data.extensions.iter().filter(|e| !have.contains(&e.id)) {
        moved.take(staging.join("extensions").join(&e.id), store.extension_dir(&e.id))?;
        store.save_extension(e)?;
    }
    let have = ids(store.groups()?, |x| x.id.clone());
    for g in data.groups.iter().filter(|g| !have.contains(&g.id)) {
        store.save_group(g)?;
    }
    // Os status que já vêm no app têm outro id em cada computador: os de mesmo nome e cor são o mesmo.
    let mine = store.statuses()?;
    let mut same: HashMap<String, String> = HashMap::new();
    for s in data.statuses.iter().filter(|s| mine.iter().all(|m| m.id != s.id)) {
        match mine.iter().find(|m| m.name.to_lowercase() == s.name.to_lowercase() && m.color == s.color) {
            Some(m) => drop(same.insert(s.id.clone(), m.id.clone())),
            None => store.save_status(s)?,
        }
    }
    let have = ids(store.proxies()?, |x| x.id.clone());
    for p in data.proxies.iter().filter(|p| !have.contains(&p.id)) {
        store.save_proxy(p)?;
    }
    let have = ids(store.scripts()?, |x| x.id.clone());
    for s in data.scripts.iter().filter(|s| !have.contains(&s.id)) {
        store.save_script(s)?;
    }
    let have = ids(store.kits()?, |x| x.id.clone());
    for k in data.kits.iter().filter(|k| !have.contains(&k.id)) {
        store.save_kit(k)?;
    }
    let have = ids(store.schedules()?, |x| x.id.clone());
    let (mut schedules, mut schedules_on) = (0, 0);
    for s in data.schedules.into_iter().filter(|s| !have.contains(&s.id)) {
        // O que venceu enquanto o app não existia não roda tudo de uma vez: vale a próxima hora marcada.
        let next = schedule::next(&s.when, &chrono::Local::now()).ok().flatten().filter(|_| s.enabled && old.is_some());
        let mut s = Schedule { enabled: next.is_some(), last_run_id: None, ..s };
        schedule::mark(&mut s, next);
        store.save_schedule(&s)?;
        schedules += 1;
        schedules_on += usize::from(next.is_some());
    }
    let missing = engines::missing(store)?.into_iter().map(|e| format!("{} {}", e.name, e.version.split('.').next().unwrap_or_default())).collect();
    let here = store.all_profiles()?;
    let binned: HashSet<String> = here.iter().filter(|p| p.deleted_at.is_some()).map(|p| p.id.clone()).collect();
    let have = ids(here, |x| x.id.clone());
    let (mut added, mut kept, mut trashed) = (0, 0, 0);
    store.put_traffic(&data.traffic.into_iter().filter(|t| !have.contains(&t.profile)).collect::<Vec<_>>())?;
    for mut p in data.profiles {
        if have.contains(&p.id) {
            kept += 1;
            trashed += usize::from(p.deleted_at.is_none() && binned.contains(&p.id));
            continue;
        }
        let dir = store.profile_dir(&p.id);
        moved.spare(&dir, &p.id)?;
        moved.take(incoming.join(&p.id), dir.clone())?;
        // Num perfil com senha, os cookies estão dentro do arquivo dele.
        p.restore_cookies |= p.lock.is_some() || dir.join("cookies.bin").exists();
        p.status_id = p.status_id.map(|id| same.get(&id).cloned().unwrap_or(id));
        let keys = dir.join(KEYS).with_extension("bin");
        if keys.exists() {
            adopt_keys(&dir, &secret::read_file(&keys)?)?;
            fs::remove_file(&keys)?;
        }
        store.save_profile(&p)?;
        added += 1;
    }
    Ok(RestoreInfo { added, kept, trashed, partial: false, previous: old.map(both), schedules, schedules_on, settings: old.is_some() && data.settings.is_some(), missing_engines: missing, refused: vec![] })
}

fn extract(file: &Path, password: &str, [staging, incoming]: &[PathBuf; 2], flush: impl FnOnce(&[PathBuf]) -> Result<Vec<PathBuf>>) -> Result<(Data, Vec<String>)> {
    let opened = Opener::new(BufReader::new(File::open(file)?), MAGIC, |salt| derive(password, salt))?;
    let (mut list, mut files, mut refused) = (vec![], vec![], vec![]);
    // O que é secreto nunca chega ao disco em texto puro, nem de passagem.
    unpack(opened, |rel, data| {
        let in_profile = rel.components().count() == 3 && rel.starts_with("profiles");
        let secret = in_profile && SEALED.iter().chain([&KEYS]).any(|n| rel.ends_with(format!("{n}.json")));
        let to = match rel.strip_prefix("profiles") {
            Ok(inside) => incoming.join(inside),
            Err(_) => staging.join(rel),
        };
        match rel {
            _ if rel == Path::new("data.json") => data.read_to_end(&mut list).map(drop).map_err(Into::into),
            _ if secret => extract_secret(&to.with_extension("bin"), data),
            _ if ["profiles", "extensions"].iter().chain(&FOLDERS).any(|f| rel.starts_with(f)) => {
                match extract_file(&to, data) {
                    Err(e) if e.downcast_ref().is_some_and(vault::refused) => refused.push(to),
                    done => {
                        done?;
                        files.push(to);
                    }
                }
                Ok(())
            }
            _ => bail!("conteúdo inesperado: {}", rel.display()),
        }
    })?;
    // Antes de o banco dizer que voltaram: se a luz acabasse com eles só na memória, os perfis abririam sem os dados.
    // Um arquivo que o antivírus tirou não pode impedir o resto de voltar.
    refused.extend(flush(&files)?);
    ensure!(!list.is_empty(), "backup incompleto");
    let list: Value = serde_json::from_slice(&list)?;
    let no_language = list["settings"]["language"].is_null();
    let data = Data { no_language, ..serde_json::from_value(list)? };
    ensure!((1..=2).contains(&data.version), "backup criado por uma versão mais nova do app");
    let valid = |id: &str| !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric());
    ensure!(data.profiles.iter().all(|p| valid(&p.id)) && data.extensions.iter().all(|e| valid(&e.id)), "backup com identificadores inválidos");
    let name = |f: PathBuf| f.file_name().unwrap_or_default().to_string_lossy().into_owned();
    Ok((data, refused.into_iter().map(name).collect()))
}

pub(crate) fn extract_file(path: &Path, data: &mut dyn Read) -> Result<()> {
    fs::create_dir_all(path.parent().context(t!("caminho inválido"))?)?;
    io::copy(data, &mut File::create(path)?)?;
    Ok(())
}

/// Grava protegido pelo Windows.
pub(crate) fn extract_secret(path: &Path, data: &mut dyn Read) -> Result<()> {
    let mut plain = vec![];
    data.read_to_end(&mut plain)?;
    secret::write_file(path, &plain)
}

/// Entrega cada arquivo a `put`, com um caminho relativo que não sai da pasta de destino.
pub(crate) fn unpack<R: Read>(opened: Opener<R>, mut put: impl FnMut(&Path, &mut dyn Read) -> Result<()>) -> Result<()> {
    let read_error = |e: io::Error| anyhow::anyhow!(t!("não foi possível ler o arquivo: {e}"));
    let mut tar = tar::Archive::new(zstd::Decoder::new(opened)?);
    for entry in tar.entries()? {
        let mut entry = entry.map_err(read_error)?;
        let rel: PathBuf = entry.path()?.into_owned();
        let safe = rel.components().all(|c| matches!(c, Component::Normal(_)));
        ensure!(safe && entry.header().entry_type().is_file(), "conteúdo inesperado: {}", rel.display());
        put(&rel, &mut entry).with_context(|| t!("extrair {}", rel.display()))?;
    }
    // Lê até o fim para conferir o último bloco: um arquivo cortado não pode passar por inteiro.
    io::copy(&mut tar.into_inner(), &mut io::sink()).map_err(read_error)?;
    Ok(())
}

/// Apaga os backups automáticos mais antigos deste computador, mantendo os `keep` mais novos. A pasta pode ser uma da
/// nuvem, com os de outros computadores. `own`: é a pasta do app, onde os sem nome de computador também são daqui.
/// Apaga também os que pararam no meio: só pode rodar sem nenhum outro em andamento.
pub fn prune(dir: &Path, keep: usize, own: bool) -> Result<()> {
    let mine = format!("_{}", computer());
    let (mut files, mut broken) = (vec![], vec![]);
    for p in fs::read_dir(dir)?.flatten().map(|e| e.path()) {
        let (name, kind) = (p.file_stem().unwrap_or_default().to_string_lossy(), p.extension().unwrap_or_default().to_string_lossy());
        // Os de antes de o nome dizer o computador: `colmeia-auto_<data>_<hora>.colmeia`.
        let auto = name.starts_with("colmeia-auto_") && (name.ends_with(&mine) || own && name.matches('_').count() <= 2);
        match &*kind {
            "colmeia" if auto => files.push(p.clone()),
            HALF | HALF_PROFILE if auto || own && name.starts_with("colmeia_") => broken.push(p.clone()),
            _ => {}
        }
    }
    files.sort(); // o nome começa pela data
    files.truncate(files.len().saturating_sub(keep.max(1)));
    // Um arquivo preso, talvez pelo programa da nuvem, não impede apagar os outros.
    let done: Vec<Result<()>> = files.iter().chain(&broken).map(|f| fs::remove_file(f).with_context(|| t!("apagar {}", f.display()))).collect();
    done.into_iter().collect()
}

pub fn file_name(auto: bool) -> String {
    let now = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S");
    if auto { format!("colmeia-auto_{now}_{}.colmeia", computer()) } else { format!("colmeia_{now}.colmeia") }
}

fn computer() -> String {
    let name = std::env::var("COMPUTERNAME").unwrap_or_default();
    let name: String = name.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
    if name.is_empty() { "pc".into() } else { name }
}

// Cifra em blocos ------------------------------------------------------------

pub(crate) fn random_bytes<const N: usize>() -> Result<[u8; N]> {
    let mut b = [0u8; N];
    getrandom::fill(&mut b).map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(b)
}

pub(crate) fn derive(password: &str, salt: &[u8]) -> Result<Aes256Gcm> {
    let params = argon2::Params::new(64 * 1024, 3, 1, Some(32)).map_err(|e| anyhow::anyhow!("{e}"))?;
    let mut key = [0u8; 32];
    argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params)
        .hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    Ok(Aes256Gcm::new(&key.into()))
}

/// A chave é única por arquivo (sal aleatório), então um contador basta como nonce. O marcador de
/// último bloco entra na autenticação para que um arquivo cortado seja recusado.
fn seal_params(counter: u64, last: bool) -> ([u8; 12], [u8; 1]) {
    let mut nonce = [0u8; 12];
    nonce[4..].copy_from_slice(&counter.to_be_bytes());
    (nonce, [u8::from(last)])
}

pub(crate) struct Sealer<W: Write> {
    out: W,
    cipher: Aes256Gcm,
    buf: Vec<u8>,
    counter: u64,
}

impl<W: Write> Sealer<W> {
    /// `cipher` precisa ser só deste arquivo: o contador recomeça do zero em cada um.
    pub(crate) fn new(mut out: W, magic: &[u8; 8], salt: &[u8; 16], cipher: Aes256Gcm) -> Result<Self> {
        out.write_all(magic)?;
        out.write_all(salt)?;
        Ok(Self { out, cipher, buf: Vec::with_capacity(CHUNK), counter: 0 })
    }

    fn flush_chunk(&mut self, last: bool) -> io::Result<()> {
        let (nonce, aad) = seal_params(self.counter, last);
        let sealed = self
            .cipher
            .encrypt(&Nonce::from(nonce), Payload { msg: &self.buf, aad: &aad })
            .map_err(|_| io::Error::other(t!("falha ao cifrar")))?;
        self.out.write_all(&(sealed.len() as u32).to_le_bytes())?;
        self.out.write_all(&sealed)?;
        self.counter += 1;
        self.buf.clear();
        Ok(())
    }

    pub(crate) fn finish(mut self) -> io::Result<W> {
        self.flush_chunk(true)?;
        self.out.flush()?;
        Ok(self.out)
    }
}

impl<W: Write> Write for Sealer<W> {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        if self.buf.len() == CHUNK {
            self.flush_chunk(false)?;
        }
        let n = data.len().min(CHUNK - self.buf.len());
        self.buf.extend_from_slice(&data[..n]);
        Ok(n)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub(crate) struct Opener<R: Read> {
    input: R,
    cipher: Aes256Gcm,
    buf: Vec<u8>,
    pos: usize,
    counter: u64,
    done: bool,
}

impl<R: Read> Opener<R> {
    pub(crate) fn new(mut input: R, magic: &[u8; 8], cipher: impl FnOnce(&[u8]) -> Result<Aes256Gcm>) -> Result<Self> {
        let mut head = [0u8; 24];
        input.read_exact(&mut head).map_err(|e| match e.kind() {
            std::io::ErrorKind::UnexpectedEof => anyhow!(t!("este arquivo está vazio, ou não foi feito pela Colmeia")),
            _ => anyhow!(e).context(t!("não foi possível ler o arquivo")),
        })?;
        if &head[..8] != magic {
            bail!("este arquivo não foi feito pela Colmeia");
        }
        let mut o = Self { input, cipher: cipher(&head[8..])?, buf: vec![], pos: 0, counter: 0, done: false };
        // Abre o primeiro bloco já aqui para dar um erro claro de senha.
        o.next_chunk().map_err(|_| anyhow::anyhow!(t!("senha incorreta ou arquivo danificado")))?;
        Ok(o)
    }

    fn next_chunk(&mut self) -> io::Result<()> {
        let mut len = [0u8; 4];
        self.input.read_exact(&mut len)?;
        let len = u32::from_le_bytes(len) as usize;
        if !(TAG..=CHUNK + TAG).contains(&len) {
            return Err(io::Error::other(t!("bloco inválido")));
        }
        let mut sealed = vec![0u8; len];
        self.input.read_exact(&mut sealed)?;
        for last in [false, true] {
            let (nonce, aad) = seal_params(self.counter, last);
            if let Ok(plain) = self.cipher.decrypt(&Nonce::from(nonce), Payload { msg: &sealed, aad: &aad }) {
                self.buf = plain;
                self.pos = 0;
                self.counter += 1;
                self.done = last;
                return Ok(());
            }
        }
        Err(io::Error::other(t!("bloco danificado")))
    }
}

impl<R: Read> Read for Opener<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        while self.pos == self.buf.len() {
            if self.done {
                return Ok(0);
            }
            self.next_chunk()?;
        }
        let n = out.len().min(self.buf.len() - self.pos);
        out[..n].copy_from_slice(&self.buf[self.pos..self.pos + n]);
        self.pos += n;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const PW: &str = "senha-forte-1";

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            Self(std::env::temp_dir().join(format!("colmeia-{}", new_id())))
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: PathBuf, bytes: &[u8]) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    /// Um arquivo como o que outra versão do app faria.
    fn by_hand(file: &Path, data: &Value, more: &[(&str, &[u8])]) {
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        let salt = [7; 16];
        let mut tar = tar::Builder::new(zstd::Encoder::new(Sealer::new(File::create(file).unwrap(), MAGIC, &salt, derive(PW, &salt).unwrap()).unwrap(), 1).unwrap());
        append(&mut tar, "data.json", data.to_string().as_bytes()).unwrap();
        more.iter().for_each(|(name, bytes)| append(&mut tar, name, bytes).unwrap());
        tar.into_inner().unwrap().finish().unwrap().finish().unwrap();
    }

    /// Banco com um perfil, um proxy com senha, cookies, dados e cache.
    fn seeded(t: &Temp) -> Store {
        let s = Store::open(&t.0).unwrap();
        s.save_proxy(&Proxy { id: "px1".into(), host: "h".into(), port: 1, password: "segredo-proxy".into(), ..Default::default() }).unwrap();
        s.save_profile(&Profile { id: "p1".into(), name: "Um".into(), proxy_id: Some("px1".into()), ..Default::default() }).unwrap();
        s.save_script(&Script { id: "s1".into(), name: "R".into(), ..Default::default() }).unwrap();
        s.save_schedule(&Schedule { id: "a1".into(), script_id: "s1".into(), next_run_at: Some(now()), ..Default::default() }).unwrap();
        let d = s.profile_dir("p1");
        secret::write_file(&d.join("cookies.bin"), br#"[{"name":"sessao","value":"cookie-secreto","domain":"x.com"}]"#).unwrap();
        secret::write_file(&d.join("tabs.bin"), br#"["https://x.com/aba-aberta"]"#).unwrap();
        let big: Vec<u8> = (0..3_000_000u32).flat_map(|i| i.wrapping_mul(2654435761).to_le_bytes()).collect();
        write(d.join("data-brave/Default/Local Storage/leveldb/1.ldb"), &big);
        write(d.join("data-brave/Default/Cache/x"), b"cache");
        s
    }

    #[test]
    fn restaura_em_outro_lugar() {
        let (a, b) = (Temp::new(), Temp::new());
        let src = seeded(&a);
        let file = a.0.join("backups/t.colmeia");
        let info = create(&src, &file, PW, None, &HashSet::new(), |_, _| {}).unwrap();
        assert_eq!((info.profiles, info.partial.len()), (1, 0));
        let raw = fs::read(&file).unwrap();
        for secret in ["cookie-secreto", "segredo-proxy", "aba-aberta", "Local Storage"] {
            assert!(!raw.windows(secret.len()).any(|w| w == secret.as_bytes()), "{secret} visível no arquivo");
        }

        let dst = Store::open(&b.0).unwrap();
        let r = restore(&dst, &file, PW, RestoreMode::Merge).unwrap();
        assert_eq!((r.added, r.kept, r.schedules), (1, 0, 1));
        let back = dst.schedules().unwrap().remove(0);
        assert!(!back.enabled && back.next_run_at.is_none() && back.script_id == "s1", "agendamento restaurado deveria vir pausado");
        assert_eq!(dst.proxy("px1").unwrap().password, "segredo-proxy");
        assert!(dst.profile("p1").unwrap().restore_cookies);
        let d = dst.profile_dir("p1");
        assert_eq!(crate::cookies::read(&d.join("cookies.bin")).unwrap()[0]["value"], "cookie-secreto");
        assert_eq!(secret::read_file(&d.join("tabs.bin")).unwrap(), br#"["https://x.com/aba-aberta"]"#);
        assert!(!d.join("cookies.json").exists() && !d.join("tabs.json").exists(), "dados em texto puro no disco");
        assert_eq!(
            fs::read(d.join("data-brave/Default/Local Storage/leveldb/1.ldb")).unwrap(),
            fs::read(src.profile_dir("p1").join("data-brave/Default/Local Storage/leveldb/1.ldb")).unwrap()
        );
        assert!(!d.join("data-brave/Default/Cache").exists());
        assert_eq!(restore(&dst, &file, PW, RestoreMode::Merge).unwrap().kept, 1);
    }

    /// Tudo o que existe num app volta num recém-instalado, e nada sobra de lado.
    #[test]
    fn app_zerado_volta_igual() {
        let (a, b) = (Temp::new(), Temp::new());
        let src = seeded(&a);
        src.edit_settings(|s| {
            s.default_engine_id = Some("leve-1".into());
            s.guard_country = false;
            s.block_level = BlockLevel::Custom;
            s.block_exceptions = vec!["ok.com".into()];
            s.hook_url = "http://127.0.0.1:9/x".into();
            s.api_token = "chave-da-api".into();
            s.backup_password = PW.into();
            s.backup_every_hours = 24;
            s.link_rules = vec![LinkRule { site: "x.com".into(), profile_id: "p1".into() }];
            s.look.wall_size = "l".into();
            Ok(())
        }).unwrap();
        src.save_group(&Group { id: "g1".into(), name: "G".into(), ..Default::default() }).unwrap();
        src.save_status(&Status { id: "st1".into(), name: "Meu status".into(), ..Default::default() }).unwrap();
        src.edit_profiles(|p| { (p.group_id, p.status_id, p.engine_id) = (Some("g1".into()), Some("st1".into()), Some("firefox".into())); true }).unwrap();
        src.save_profile(&Profile { id: "lixo".into(), name: "Na lixeira".into(), deleted_at: Some(now()), ..Default::default() }).unwrap();
        src.save_schedule(&Schedule { id: "a1".into(), script_id: "s1".into(), enabled: true, when: When::Every { minutes: 60 }, next_run_at: Some("2020-01-01T00:00:00Z".into()), ..Default::default() }).unwrap();
        src.save_schedule(&Schedule { id: "a2".into(), script_id: "s1".into(), enabled: false, when: When::Every { minutes: 60 }, ..Default::default() }).unwrap();
        src.save_extension(&Extension { id: "e1".into(), name: "E".into(), all_profiles: true, ..Default::default() }).unwrap();
        let engine = |id: &str, kind, path: PathBuf, origin: &str| Engine { id: id.into(), name: id.into(), kind, path: path.to_string_lossy().into(), version: "1".into(), origin: origin.into() };
        src.save_engine(&engine("leve-1", EngineKind::Light, a.0.join(r"engines\leve-1\x\chrome-headless-shell.exe"), "downloaded")).unwrap();
        src.save_engine(&engine("firefox", EngineKind::Firefox, r"D:\Meu\camoucat.exe".into(), "custom")).unwrap();
        src.add_traffic("2026-12-20", "p1", &[("x.com".into(), 10, 90)]).unwrap();
        for (file, text) in [
            ("extensions/e1/manifest.json", "{}"), ("results/2026-12-20_x/dados.csv", "a;b"), ("blocklists/propria.txt", "ruim.com"),
            ("profiles/p1/downloads/nota.pdf", "pdf"), ("profiles/p1/downloads/Cache/dentro.txt", "pasta do usuário"),
        ] {
            write(a.0.join(file), text.as_bytes());
        }
        let file = a.0.join("backups/t.colmeia");
        create(&src, &file, PW, None, &HashSet::new(), |_, _| {}).unwrap();

        let dst = Store::open(&b.0).unwrap();
        let r = restore(&dst, &file, PW, RestoreMode::Replace).unwrap();
        assert_eq!((r.added, r.schedules, r.schedules_on, r.settings, r.previous), (2, 2, 1, true, None));
        let all = |s: &Store| {
            let mut v = json!({
                "profiles": s.all_profiles().unwrap(), "groups": s.groups().unwrap(), "statuses": s.statuses().unwrap(), "proxies": s.proxies().unwrap(), "extensions": s.extensions().unwrap(),
                "scripts": s.scripts().unwrap(), "schedules": s.schedules().unwrap(), "settings": s.settings().unwrap(), "engines": s.added_engines().unwrap(), "traffic": s.traffic_rows().unwrap(),
            });
            // O que é para mudar: a hora seguinte do agendamento, a pasta do app e a volta dos cookies.
            v["schedules"].as_array_mut().unwrap().iter_mut().for_each(|x| x["nextRunAt"] = json!(x["nextRunAt"].is_string()));
            v["settings"]["lastBackupAt"] = Value::Null;
            v["profiles"].as_array_mut().unwrap().iter_mut().for_each(|x| x["restoreCookies"] = Value::Null);
            v.to_string().replace(&json!(s.dir()).to_string().replace('"', ""), "@")
        };
        assert_eq!(all(&dst), all(&src));
        assert!(dst.schedules().unwrap()[0].next_run_at.as_ref().unwrap() > &now(), "o que venceu antes rodaria de uma vez");
        for file in ["extensions/e1/manifest.json", "results/2026-12-20_x/dados.csv", "blocklists/propria.txt", "profiles/p1/downloads/nota.pdf", "profiles/p1/downloads/Cache/dentro.txt"] {
            assert_eq!(fs::read(a.0.join(file)).unwrap(), fs::read(b.0.join(file)).unwrap(), "{file}");
        }
        assert!(!fs::read_dir(&b.0).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("antes-")), "não havia o que guardar");
    }

    /// Os backups de antes da versão 2 não têm configurações, motores nem consumo.
    #[test]
    fn backup_antigo_ainda_volta() {
        let t = Temp::new();
        let s = seeded(&t);
        let theirs = json!({
            "version": 1, "createdAt": now(),
            "profiles": [{"id": "v1", "name": "Antigo", "engineId": "cft-150.0.1", "statusId": "outro"}],
            "statuses": [{"id": "outro", "name": "Active", "color": s.statuses().unwrap()[0].color}],
        });
        let file = t.0.join("backups/v1.colmeia");
        by_hand(&file, &theirs, &[("profiles/v1/cookies.json", b"[]")]);

        s.edit_settings(|x| { x.window_gap = 33; Ok(()) }).unwrap();
        s.add_traffic("2026-12-20", "v1", &[("x.com".into(), 1, 2)]).unwrap();
        let r = restore(&s, &file, PW, RestoreMode::Merge).unwrap();
        assert_eq!((r.added, r.settings), (1, false));
        assert_eq!(s.profile("v1").unwrap().status_id.as_ref(), Some(&s.statuses().unwrap()[0].id), "o status de mesmo nome foi duplicado");
        let r = restore(&s, &file, PW, RestoreMode::Replace).unwrap();
        assert!(!r.settings && r.previous.is_some());
        assert_eq!((s.settings().unwrap().window_gap, s.traffic_rows().unwrap().len(), s.all_profiles().unwrap().len()), (33, 1, 1));
        let engine = s.added_engines().unwrap().remove(0);
        assert!(engine.id == "cft-150.0.1" && engine.version == "150.0.1" && s.profile_dir("v1").join("cookies.bin").exists());
    }

    /// Não vai no arquivo nem muda ao restaurar.
    #[test]
    fn registro_como_navegador_e_de_cada_computador() {
        let (a, b) = (Temp::new(), Temp::new());
        let (src, dst) = (Store::open(&a.0).unwrap(), Store::open(&b.0).unwrap());
        src.save_profile(&Profile { id: "p1".into(), ..Default::default() }).unwrap();
        let (before, after) = (a.0.join("backups/antes.colmeia"), a.0.join("backups/depois.colmeia"));
        create(&src, &before, PW, None, &HashSet::new(), |_, _| {}).unwrap();
        src.edit_settings(|s| { s.browser_registered = true; Ok(()) }).unwrap();
        create(&src, &after, PW, None, &HashSet::new(), |_, _| {}).unwrap();
        restore(&dst, &after, PW, RestoreMode::Replace).unwrap();
        assert!(!dst.settings().unwrap().browser_registered);
        restore(&src, &before, PW, RestoreMode::Replace).unwrap();
        assert!(src.settings().unwrap().browser_registered);
    }

    #[test]
    fn a_lingua_so_muda_se_o_backup_diz_qual() {
        use crate::lang::Lang;
        let t = Temp::new();
        let s = Store::open(&t.0).unwrap();
        s.edit_settings(|x| { x.language = Lang::Fr; Ok(()) }).unwrap();
        for (settings, wanted) in [(json!({"windowGap": 33}), Lang::Fr), (json!({"windowGap": 34, "language": "de"}), Lang::De)] {
            let file = t.0.join("backups/t.colmeia");
            by_hand(&file, &json!({"version": 2, "createdAt": now(), "settings": settings}), &[]);
            restore(&s, &file, PW, RestoreMode::Replace).unwrap();
            let got = s.settings().unwrap();
            assert_eq!((got.language, json!(got.window_gap)), (wanted, settings["windowGap"].clone()));
        }
    }

    /// Num backup desta mesma língua, um status de fábrica com o nome de outra foi a pessoa que escreveu.
    #[test]
    fn o_nome_que_a_pessoa_deu_ao_status_volta_igual() {
        for (language, wanted) in [("pt", "Active"), ("en", "Ativo")] {
            let t = Temp::new();
            let s = Store::open(&t.0).unwrap();
            let mut all = s.statuses().unwrap();
            all[0].name = "Active".into();
            let file = t.0.join("backups/t.colmeia");
            by_hand(&file, &json!({"version": 2, "createdAt": now(), "statuses": all, "settings": {"language": language}}), &[]);
            restore(&s, &file, PW, RestoreMode::Replace).unwrap();
            assert_eq!(s.statuses().unwrap()[0].name, wanted, "{language}");
        }
    }

    /// As senhas salvas no navegador dependem de uma chave que só abre no Windows onde nasceu.
    #[test]
    fn chaves_do_navegador_abrem_em_outro_windows() {
        for locked in [false, true] {
            let (a, b) = (Temp::new(), Temp::new());
            let s = seeded(&a);
            let dir = s.profile_dir("p1");
            let state = |sealed: &[u8]| json!({"os_crypt": {"encrypted_key": B64.encode([b"DPAPI", sealed].concat())}, "outra": 1}).to_string();
            write(dir.join("data-brave/Local State"), state(&secret::protect(b"chave-do-brave-de-32-bytes------").unwrap()).as_bytes());
            let keys = browser_keys(&dir);
            // A deste não abre aqui: é a de outro computador, e fica como veio.
            write(dir.join("data-edge/Local State"), state(b"de outro usuario").as_bytes());
            assert_eq!(browser_keys(&dir), keys);
            let mut p = s.profile("p1").unwrap();
            let key = vault::Key::new().unwrap();
            if locked {
                p.lock = Some(key.wrap("mel1").unwrap());
                s.save_profile(&p).unwrap();
                vault::trust_loose(&dir, &key).unwrap();
                vault::seal(&dir, &key).unwrap();
            }
            let file = a.0.join("backups/t.colmeia");
            create(&s, &file, PW, None, &HashSet::new(), |_, _| {}).unwrap();
            let raw = fs::read(&file).unwrap();
            assert!(!raw.windows(14).any(|w| w == b"chave-do-brave"));

            let dst = Store::open(&b.0).unwrap();
            restore(&dst, &file, PW, RestoreMode::Merge).unwrap();
            let dir = dst.profile_dir("p1");
            if locked {
                vault::open(&dir, &key).unwrap();
            }
            assert!(!dir.join("keys.bin").exists() && !dir.join("keys.json").exists(), "a chave ficou solta no disco");
            assert_eq!(browser_key(&dir.join("data-brave")).unwrap(), b"chave-do-brave-de-32-bytes------");
            // Como chegaria de outro computador.
            write(dir.join("data-brave/Local State"), state(b"cifrada em outro windows").as_bytes());
            assert!(browser_key(&dir.join("data-brave")).is_none());
            adopt_keys(&dir, &serde_json::to_vec(&keys).unwrap()).unwrap();
            assert_eq!(browser_key(&dir.join("data-brave")).unwrap(), b"chave-do-brave-de-32-bytes------");
            assert_eq!(serde_json::from_slice::<Value>(&fs::read(dir.join("data-brave/Local State")).unwrap()).unwrap()["outra"], 1);
        }
    }

    #[test]
    fn substituir_guarda_o_estado_anterior() {
        let t = Temp::new();
        let s = seeded(&t);
        let file = t.0.join("backups/t.colmeia");
        create(&s, &file, PW, None, &HashSet::new(), |_, _| {}).unwrap();
        s.save_profile(&Profile { id: "p2".into(), name: "Novo".into(), ..Default::default() }).unwrap();
        write(s.profile_dir("p2").join("data-brave/x"), b"dados novos");
        let r = restore(&s, &file, PW, RestoreMode::Replace).unwrap();
        assert_eq!(s.all_profiles().unwrap().iter().map(|p| p.id.as_str()).collect::<Vec<_>>(), ["p1"]);
        let old = PathBuf::from(r.previous.unwrap());
        assert_eq!(fs::read(old.join("profiles/p2/data-brave/x")).unwrap(), b"dados novos");
        assert_eq!(rusqlite::Connection::open(old.join("colmeia.db")).unwrap()
            .query_row("SELECT count(*) FROM docs WHERE kind='profile'", [], |r| r.get::<_, i64>(0)).unwrap(), 2);

        // Com um arquivo preso, nada muda. O segundo motivo de falha só aparece depois de mudar as pastas.
        write(s.extension_dir("e1").join("x.js"), b"");
        fs::remove_dir_all(&old).unwrap();
        let names = || { let mut v: Vec<_> = fs::read_dir(&t.0).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).filter(|n| !n.starts_with("colmeia.db")).collect(); v.sort(); v };
        let before = (names(), s.all_profiles().unwrap().len());
        let held = File::open(s.extension_dir("e1").join("x.js")).unwrap();
        assert!(restore(&s, &file, PW, RestoreMode::Replace).is_err());
        drop(held);
        assert_eq!((names(), s.all_profiles().unwrap().len()), before);
        assert!(s.profile_dir("p1").join("cookies.bin").exists() && s.extension_dir("e1").join("x.js").exists());
        let sql = |text: &str| rusqlite::Connection::open(t.0.join("colmeia.db")).unwrap().execute_batch(text).unwrap();
        sql("CREATE TRIGGER falha BEFORE INSERT ON docs WHEN NEW.kind='profile' BEGIN SELECT RAISE(ABORT, 'disco cheio'); END;");
        s.delete_profile("p1").unwrap();
        for mode in [RestoreMode::Merge, RestoreMode::Replace] {
            assert!(format!("{:#}", restore(&s, &file, PW, mode).unwrap_err()).contains("disco cheio"));
            assert_eq!(names(), before.0);
            assert!(s.extension_dir("e1").join("x.js").exists() && s.scripts().unwrap().len() == 1 && s.all_profiles().unwrap().is_empty());
        }
        sql("DROP TRIGGER falha;");
        restore(&s, &file, PW, RestoreMode::Merge).unwrap();
        assert!(s.profile("p1").unwrap().restore_cookies && s.profile_dir("p1").join("cookies.bin").exists());
    }

    /// Os logins de um perfil com senha também viajam: nada dentro dele depende deste Windows.
    #[test]
    fn perfil_com_senha_leva_os_logins() {
        let (a, b) = (Temp::new(), Temp::new());
        let s = seeded(&a);
        let key = vault::Key::new().unwrap();
        let mut p = s.profile("p1").unwrap();
        p.lock = Some(key.wrap("mel1").unwrap());
        s.save_profile(&p).unwrap();
        vault::trust_loose(&s.profile_dir("p1"), &key).unwrap();
        vault::seal(&s.profile_dir("p1"), &key).unwrap();
        let file = a.0.join("backups/t.colmeia");
        assert!(create(&s, &file, PW, None, &HashSet::new(), |_, _| {}).unwrap().partial.is_empty());

        let dst = Store::open(&b.0).unwrap();
        restore(&dst, &file, PW, RestoreMode::Merge).unwrap();
        let (dir, p) = (dst.profile_dir("p1"), dst.profile("p1").unwrap());
        let key = vault::Key::unwrap(&p.lock.unwrap(), "mel1").unwrap();
        let mut inside = vec![];
        let opened = Opener::new(File::open(vault::sealed_file(&dir)).unwrap(), b"COLMEIAP", |salt| Ok(key.for_file(salt))).unwrap();
        unpack(opened, |rel, data| { if rel == Path::new("cookies.json") { data.read_to_end(&mut inside)?; } else { io::copy(data, &mut io::sink())?; } Ok(()) }).unwrap();
        assert!(String::from_utf8(inside).unwrap().contains("cookie-secreto"), "os cookies não podem depender da cifra do Windows");
        vault::open(&dir, &key).unwrap();
        assert!(p.restore_cookies && crate::cookies::read(&dir.join("cookies.bin")).unwrap()[0]["value"] == "cookie-secreto");
    }

    #[test]
    fn senha_errada_corte_ou_alteracao_nao_mudam_nada() {
        let t = Temp::new();
        let s = seeded(&t);
        let file = t.0.join("backups/t.colmeia");
        create(&s, &file, PW, None, &HashSet::new(), |_, _| {}).unwrap();
        let raw = fs::read(&file).unwrap();
        let try_bytes = |bytes: &[u8], pw: &str| {
            let f = t.0.join("backups/ruim.colmeia");
            fs::write(&f, bytes).unwrap();
            restore(&s, &f, pw, RestoreMode::Replace).unwrap_err().to_string()
        };
        assert!(try_bytes(&raw, "outra-senha").contains("senha incorreta"));
        // Corta exatamente no fim de um bloco: o caso que só o marcador de último bloco percebe.
        let first = 24 + 4 + u32::from_le_bytes(raw[24..28].try_into().unwrap()) as usize;
        try_bytes(&raw[..first], PW);
        try_bytes(&raw[..raw.len() - 1], PW);
        let mut flipped = raw.clone();
        *flipped.last_mut().unwrap() ^= 1;
        try_bytes(&flipped, PW);
        try_bytes(b"qualquer outro arquivo de tamanho razoavel", PW);
        assert_eq!(s.profile("p1").unwrap().name, "Um");
        assert!(s.profile_dir("p1").join("data-brave").exists());
        assert!(!fs::read_dir(&t.0).unwrap().flatten().any(|e| e.file_name().to_string_lossy().starts_with("restaurando-")));
        assert!(create(&s, &file, "curta", None, &HashSet::new(), |_, _| {}).is_err());
    }

    #[test]
    fn limpeza_so_apaga_automaticos_antigos() {
        let t = Temp::new();
        let mine = |day: u8| format!("colmeia-auto_2026-01-0{day}_10-00-00_{}.colmeia", computer());
        let old = |day: u8| format!("colmeia-auto_2025-01-0{day}_10-00-00.colmeia");
        let others = ["colmeia-auto_2024-01-01_10-00-00_OUTRO-PC.colmeia", "colmeia-auto_2024-01-01_10-00-00_OUTRO-PC.parcial", "colmeia_2025-01-01_10-00-00.colmeia", "foto.png"].map(String::from);
        let left = || { let mut v: Vec<_> = fs::read_dir(&t.0).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect(); v.sort(); v };
        let sorted = |mut v: Vec<String>| { v.sort(); v };
        // Pararam no meio, talvez por falta de luz. O último nem diz de qual computador é.
        let half = |name: String, ext: &str| name.replace(".colmeia", ext);
        let broken = [half(mine(3), ".parcial"), half(mine(3), ".parcial-perfil"), half(old(2), ".parcial"), "colmeia_2025-01-01_11-00-00.parcial".into()];
        for n in [mine(1), mine(2), mine(3), old(1), old(2)].iter().chain(&others).chain(&broken) {
            write(t.0.join(n), b"x");
        }
        // Numa pasta escolhida, talvez da nuvem, os que não dizem de quem são ficam.
        prune(&t.0, 2, false).unwrap();
        assert_eq!(left(), sorted([vec![mine(2), mine(3), old(1), old(2)], others.to_vec(), broken[2..].to_vec()].concat()));
        prune(&t.0, 3, true).unwrap();
        assert_eq!(left(), sorted([vec![mine(2), mine(3), old(2)], others.to_vec()].concat()));
        assert!(file_name(true).ends_with(&format!("_{}.colmeia", computer())) && !file_name(false).contains(&computer()));
    }

    #[test]
    fn perfil_com_senha_aberto_entra_com_o_que_tem_de_novo() {
        let (a, b) = (Temp::new(), Temp::new());
        let s = seeded(&a);
        let (dir, key) = (s.profile_dir("p1"), vault::Key::new().unwrap());
        s.edit_profile("p1", |p| { p.lock = Some(key.wrap("mel1")?); Ok(()) }).unwrap();
        // Aberto, e nunca fechado desde que ganhou a senha: ainda não há arquivo cifrado.
        vault::trust_loose(&dir, &key).unwrap();
        let file = a.0.join("backups/t.colmeia");
        let info = create(&s, &file, PW, None, &["p1".to_string()].into(), |_, _| {}).unwrap();
        assert_eq!(info.partial, ["Um"]);
        assert!(!vault::sealed_file(&dir).exists() && dir.join("cookies.bin").exists(), "mexeu nos dados do perfil aberto");
        assert_eq!(fs::read_dir(a.0.join("backups")).unwrap().count(), 1, "sobrou um arquivo de passagem");
        let other = Store::open(&b.0).unwrap();
        restore(&other, &file, PW, RestoreMode::Replace).unwrap();
        let (dir, lock) = (other.profile_dir("p1"), other.profile("p1").unwrap().lock.unwrap());
        assert!(!dir.join("cookies.bin").exists(), "os dados de um perfil com senha ficaram soltos");
        vault::open(&dir, &vault::Key::unwrap(&lock, "mel1").unwrap()).unwrap();
        assert_eq!(crate::cookies::read(&dir.join("cookies.bin")).unwrap()[0]["value"], "cookie-secreto");
        assert!(dir.join("data-brave/Default/Local Storage/leveldb/1.ldb").exists());
    }

    #[test]
    fn dados_que_o_app_nao_conhecia_ficam_guardados() {
        let (a, b) = (Temp::new(), Temp::new());
        let s = seeded(&a);
        let file = a.0.join("backups/t.colmeia");
        create(&s, &file, PW, None, &HashSet::new(), |_, _| {}).unwrap();
        // O banco se perdeu, mas as pastas ainda estavam lá.
        for mode in [RestoreMode::Replace, RestoreMode::Merge] {
            let _ = fs::remove_dir_all(&b.0);
            write(b.0.join("profiles/p1/data-brave/login"), b"de hoje");
            write(b.0.join("results/ontem/dados.csv"), b"extraidos");
            let other = Store::open(&b.0).unwrap();
            let r = restore(&other, &file, PW, mode).unwrap();
            let old = PathBuf::from(r.previous.expect("não disse onde ficaram"));
            let login = walkdir::WalkDir::new(&old).into_iter().flatten().find(|e| e.file_name() == "login").expect("apagou os dados de hoje");
            assert_eq!(fs::read(login.path()).unwrap(), b"de hoje");
            assert!(other.profile_dir("p1").join("cookies.bin").exists() && !other.profile_dir("p1").join("data-brave/login").exists());
            assert!(!b.0.join(UNDO).exists());
        }
    }

    #[test]
    fn queda_no_meio_da_restauracao_volta_ao_que_era() {
        let t = Temp::new();
        let s = seeded(&t);
        let (dir, away) = (s.profile_dir("p1"), t.0.join("antes/p1"));
        let crash = || {
            fs::create_dir_all(t.0.join("antes")).unwrap();
            fs::rename(&dir, &away).unwrap();
            write(dir.join("data-brave/novo"), b"do backup");
            let line = |from: &Path, to: &Path| serde_json::to_string(&(from, to)).unwrap();
            let log = [&"r1".to_string(), &line(&dir, &away), &line(&t.0.join("restaurando-x/p1"), &dir)].map(String::as_str).join("\n");
            // A mudança seguinte nem começou, e a linha dela saiu pela metade.
            fs::write(t.0.join(UNDO), log + "\n[\"C:/nada").unwrap();
        };
        crash();
        fs::create_dir_all(t.0.join("restaurando-x")).unwrap();
        assert!(settle(&s).unwrap().unwrap().kept.is_none());
        assert!(dir.join("cookies.bin").exists() && !dir.join("data-brave/novo").exists() && !away.exists() && !t.0.join(UNDO).exists());
        assert!(settle(&s).unwrap().is_none());
        // O banco confirmou antes da queda: vale o que foi restaurado.
        crash();
        s.mark_restored("r1").unwrap();
        assert!(settle(&s).unwrap().is_none() && dir.join("data-brave/novo").exists() && away.exists() && !t.0.join(UNDO).exists());
    }

    #[test]
    fn restauracao_que_nao_volta_agora_volta_depois() {
        let t = Temp::new();
        let s = seeded(&t);
        let (dir, away, staging) = (s.profile_dir("p1"), t.0.join("antes/p1"), t.0.join("restaurando-x"));
        fs::create_dir_all(t.0.join("antes")).unwrap();
        fs::create_dir_all(&staging).unwrap();
        fs::rename(&dir, &away).unwrap();
        write(dir.join("data-brave/novo"), b"do backup");
        let line = |from: &Path, to: &Path| serde_json::to_string(&(from, to)).unwrap();
        fs::write(t.0.join(UNDO), ["r1".to_string(), line(&dir, &away), line(&staging.join("p1"), &dir)].join("\n")).unwrap();
        // Um navegador ainda aberto segura o que precisa sair do lugar.
        use std::os::windows::fs::OpenOptionsExt;
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(dir.join("data-brave/novo")).unwrap();
        assert!(settle(&s).is_err());
        tidy(&s);
        assert!(staging.exists(), "sem ela, o que está no lugar não teria para onde voltar");
        // Outra restauração trocaria a anotação desta.
        assert!(format!("{:#}", restore(&s, Path::new("nao-existe"), PW, RestoreMode::Merge).unwrap_err()).contains("a restauração anterior"));
        drop(held);
        assert!(settle(&s).unwrap().is_some() && dir.join("cookies.bin").exists() && !dir.join("data-brave/novo").exists() && !away.exists());
        tidy(&s);
        assert!(!staging.exists() && !t.0.join(UNDO).exists());
    }

    #[test]
    fn desfazer_depois_nao_perde_nada() {
        let line = |from: &Path, to: &Path| serde_json::to_string(&(from, to)).unwrap();
        let find = |root: &Path, name: &str| walkdir::WalkDir::new(root).into_iter().flatten().find(|e| e.file_name() == name).map(|e| e.into_path());
        // Com a pasta de passagem e sem ela: a versão anterior a apagava.
        for staged in [true, false] {
            let t = Temp::new();
            let s = seeded(&t);
            let (one, two, away, staging) = (s.profile_dir("p1"), s.profile_dir("p2"), t.0.join("antes-da-restauracao_x"), t.0.join("restaurando-x"));
            write(two.join("data-brave/antigo2"), b"de antes");
            fs::create_dir_all(&away).unwrap();
            fs::rename(&one, away.join("p1")).unwrap();
            fs::rename(&two, away.join("p2")).unwrap();
            write(one.join("data-brave/novo"), b"do backup");
            // O segundo não chegou, e um app que não conferia a anotação o abriu em branco e o usou.
            write(two.join("data-brave/usado"), b"de depois");
            if staged {
                fs::create_dir_all(&staging).unwrap();
            }
            fs::write(t.0.join(UNDO), ["r1".to_string(), line(&one, &away.join("p1")), line(&two, &away.join("p2")), line(&staging.join("p1"), &one)].join("\n")).unwrap();
            // Até desfazer, ninguém usa esses dados nem os leva num backup.
            assert!(s.ready_for("p1").unwrap_err().to_string().contains("restauração"));
            assert!(create(&s, &t.0.join("b.colmeia"), PW, None, &HashSet::new(), |_, _| {}).is_err());
            let text = fs::read_to_string(t.0.join(UNDO)).unwrap();
            let kept = settle(&s).unwrap().unwrap().kept.expect("não disse onde ficou");
            assert!(one.join("cookies.bin").exists() && !one.join("data-brave/novo").exists() && two.join("data-brave/antigo2").exists());
            assert_eq!(fs::read(find(&kept, "usado").expect("perdeu o uso de depois")).unwrap(), b"de depois");
            assert_eq!(find(&kept, "novo").is_some(), !staged);
            assert!(s.ready_for("p1").is_ok() && !s.unfinished());
            // Parou antes de apagar a anotação: a segunda vez não tira do lugar o que já voltou.
            fs::write(t.0.join(UNDO), text).unwrap();
            assert!(settle(&s).unwrap().unwrap().kept.is_none());
            tidy(&s);
            assert!(one.join("cookies.bin").exists() && two.join("data-brave/antigo2").exists() && find(&kept, "usado").is_some(), "passagem: {staged}");
        }
    }

    #[test]
    fn desfazer_acha_os_originais_no_disco_que_trocou_de_letra() {
        let line = |from: &Path, to: &Path| serde_json::to_string(&(from, to)).unwrap();
        for lost in [false, true] {
            let (t, out) = (Temp::new(), Temp::new());
            let s = seeded(&t);
            let (disk, other) = (out.0.join("letra-e"), out.0.join("letra-f"));
            fs::create_dir_all(&disk).unwrap();
            place::change(&s, Some(&disk), false, |_, _| {}).unwrap();
            let (dir, away) = (s.profile_dir("p1"), disk.join("antes-da-restauracao_x"));
            fs::create_dir_all(&away).unwrap();
            fs::rename(&dir, away.join("p1")).unwrap();
            fs::write(t.0.join(UNDO), ["r1".to_string(), line(&dir, &away.join("p1")), line(&t.0.join("restaurando-x/results"), &t.0.join("nada"))].join("\n")).unwrap();
            fs::rename(&disk, &other).unwrap();
            assert!(settle(&s).is_err() && s.unfinished());
            // Nenhum perfil está no lugar: só a anotação diz que os dados estão mesmo ali.
            place::change(&s, Some(&other), false, |_, _| {}).unwrap();
            if lost {
                fs::remove_dir_all(other.join("antes-da-restauracao_x")).unwrap();
            }
            let undone = settle(&s).unwrap().unwrap();
            assert_eq!(undone.lost, lost.then(|| other.join("antes-da-restauracao_x")));
            assert_eq!(undone.to_string().contains("Tudo voltou"), !lost);
            assert_eq!(s.profile_dir("p1").join("cookies.bin").exists(), !lost);
            assert!(!s.unfinished());
        }
    }

    #[test]
    fn perfil_que_fecha_no_meio_do_backup_entra_inteiro() {
        let a = Temp::new();
        let s = seeded(&a);
        let (dir, key) = (s.profile_dir("p1"), vault::Key::new().unwrap());
        s.edit_profile("p1", |p| { p.lock = Some(key.wrap("mel1")?); Ok(()) }).unwrap();
        for wait in [0, 5, 15, 30, 50, 80, 120, 200] {
            vault::open(&dir, &key).unwrap();
            let file = a.0.join(format!("backups/{wait}.colmeia"));
            let begun = std::sync::Barrier::new(2);
            let info = std::thread::scope(|t| {
                t.spawn(|| {
                    begun.wait();
                    std::thread::sleep(std::time::Duration::from_millis(wait));
                    vault::seal(&dir, &key).unwrap();
                });
                create(&s, &file, PW, None, &["p1".to_string()].into(), |n, _| if n == 0 { begun.wait(); })
            }).unwrap();
            let b = Temp::new();
            let other = Store::open(&b.0).unwrap();
            restore(&other, &file, PW, RestoreMode::Replace).unwrap();
            let dir = other.profile_dir("p1");
            vault::open(&dir, &key).unwrap();
            println!("{wait} ms: parcial {:?}", info.partial);
            assert!(dir.join("cookies.bin").exists() && dir.join("tabs.bin").exists() && dir.join("data-brave/Default/Local Storage/leveldb/1.ldb").metadata().unwrap().len() == 12_000_000, "{wait} ms");
        }
    }

    #[test]
    fn arquivo_de_alguns_perfis_nao_substitui_o_app() {
        let (a, b, c) = (Temp::new(), Temp::new(), Temp::new());
        let s = seeded(&a);
        let file = a.0.join("backups/t.colmeia");
        create(&s, &file, PW, Some(&["p1".into()]), &HashSet::new(), |_, _| {}).unwrap();
        let other = Store::open(&b.0).unwrap();
        other.save_profile(&Profile { id: "x".into(), ..Default::default() }).unwrap();
        assert!(restore(&other, &file, PW, RestoreMode::Replace).unwrap_err().to_string().contains("só alguns perfis"));
        assert_eq!(other.all_profiles().unwrap().len(), 1);
        assert!(restore(&other, &file, PW, RestoreMode::Merge).unwrap().partial);
        // Num app vazio não há o que perder.
        assert_eq!(restore(&Store::open(&c.0).unwrap(), &file, PW, RestoreMode::Replace).unwrap().added, 1);
        // E o que está na lixeira daqui é contado à parte.
        other.edit_profile("p1", |p| { p.deleted_at = Some(now()); Ok(()) }).unwrap();
        let r = restore(&other, &file, PW, RestoreMode::Merge).unwrap();
        assert_eq!((r.added, r.kept, r.trashed), (0, 1, 1));
    }

    #[test]
    fn disco_que_cai_no_meio_nao_vira_backup() {
        let (t, apart) = (Temp::new(), Temp::new());
        let s = seeded(&t);
        fs::create_dir_all(&apart.0).unwrap();
        crate::place::change(&s, Some(&apart.0), false, |_, _| {}).unwrap();
        let file = t.0.join("backups/t.colmeia");
        let away = apart.0.with_extension("fora");
        let result = create(&s, &file, PW, None, &HashSet::new(), |done, _| if done == 0 { fs::rename(&apart.0, &away).unwrap() });
        assert!(result.is_err() && !file.exists() && fs::read_dir(t.0.join("backups")).unwrap().count() == 0);
        fs::rename(&away, &apart.0).unwrap();
        create(&s, &file, PW, None, &HashSet::new(), |_, _| {}).unwrap();
    }

    /// Um perfil local não vai no backup, então o que ele usa também pode não estar lá.
    #[test]
    fn substituir_deixa_o_que_os_perfis_locais_usam() {
        let t = Temp::new();
        let s = seeded(&t);
        let file = t.0.join("backups/t.colmeia");
        create(&s, &file, PW, None, &HashSet::new(), |_, _| {}).unwrap();
        for id in ["px2", "sobra"] {
            s.save_proxy(&Proxy { id: id.into(), host: "h".into(), port: 1, password: "segredo".into(), ..Default::default() }).unwrap();
        }
        s.save_group(&Group { id: "g1".into(), name: "G".into(), ..Default::default() }).unwrap();
        s.save_status(&Status { id: "st1".into(), name: "Meu status".into(), ..Default::default() }).unwrap();
        s.save_extension(&Extension { id: "e1".into(), name: "E".into(), ..Default::default() }).unwrap();
        write(s.extension_dir("e1").join("js/x.js"), b"dela");
        // Instalada depois do backup, para todos: o perfil a usa sem que o id esteja nele.
        s.save_extension(&Extension { id: "e2".into(), name: "De todos".into(), all_profiles: true, ..Default::default() }).unwrap();
        let place = t.0.join("locais/l1");
        write(place.join("data-chrome/Default/Cookies"), b"do navegador");
        s.save_profile(&Profile {
            id: "l1".into(), name: "Local".into(), proxy_id: Some("px2".into()), group_id: Some("g1".into()), status_id: Some("st1".into()), extension_ids: vec!["e1".into()],
            local: Some(Local { place: place.to_string_lossy().into(), ..Default::default() }), ..Default::default()
        }).unwrap();
        for id in ["l1", "p1"] {
            s.add_traffic("2026-12-20", id, &[("x.com".into(), 10, 90)]).unwrap();
        }
        // Escolhidos à mão, os locais ficam de fora, e isso é dito.
        let picked = |ids: &[&str]| create(&s, &t.0.join("backups/parte.colmeia"), PW, Some(&ids.iter().map(|x| x.to_string()).collect::<Vec<_>>()), &HashSet::new(), |_, _| {});
        assert_eq!(picked(&["l1", "p1"]).map(|i| (i.profiles, i.left_out)).unwrap(), (1, vec!["Local".to_string()]));
        assert!(picked(&["l1"]).unwrap_err().to_string().contains("locais"));
        let before = s.profile("l1").unwrap();
        restore(&s, &file, PW, RestoreMode::Replace).unwrap();
        let uses = |id: &str| extensions::for_profile(&s.extensions().unwrap(), &s.profile(id).unwrap()).into_iter().map(|e| e.id).filter(|e| ["e1", "e2"].contains(&&e[..])).collect::<Vec<_>>();
        assert_eq!((uses("l1").len(), uses("p1").len()), (2, 0));
        assert_eq!(Profile { extension_ids: before.extension_ids.clone(), ..s.profile("l1").unwrap() }, before);
        assert_eq!(s.proxy("px2").expect("sem ele, o perfil sairia com o IP real ou não abriria").password, "segredo");
        assert!(s.proxy("sobra").is_err() && s.proxy("px1").is_ok(), "o que ninguém daqui usa vale como no backup");
        assert!(s.groups().unwrap().iter().any(|g| g.id == "g1") && s.statuses().unwrap().iter().any(|x| x.id == "st1") && s.extension("e1").is_ok());
        assert_eq!(fs::read(s.extension_dir("e1").join("js/x.js")).unwrap(), b"dela");
        assert_eq!(s.traffic_rows().unwrap().iter().map(|r| r.profile.as_str()).collect::<Vec<_>>(), ["l1"]);
        assert!(place.join("data-chrome/Default/Cookies").exists() && s.profile("p1").is_ok());
    }

    #[test]
    fn apagado_de_vez_no_meio_de_uma_queda() {
        let t = Temp::new();
        let s = seeded(&t);
        let dir = s.profile_dir("p1");
        // Caiu antes de o perfil sair do banco, e outro já tinha saído.
        fs::rename(&dir, place::doomed(&dir, "p1")).unwrap();
        write(place::doomed(&s.profile_dir("p2"), "p2").join("data-brave/x"), b"de quem saiu");
        tidy(&s);
        assert!(dir.join("cookies.bin").exists() && dir.join("data-brave/Default/Local Storage/leveldb/1.ldb").exists());
        assert_eq!(fs::read_dir(s.profiles_dir()).unwrap().count(), 1, "os dados de um perfil apagado continuam no disco");
    }

    #[test]
    fn leitura_que_falha_no_meio_e_contada() {
        struct Bad(usize);
        impl Read for Bad {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                if self.0 == 0 { return Err(io::Error::other("setor ruim")); }
                let n = self.0.min(buf.len());
                buf[..n].fill(7);
                self.0 -= n;
                Ok(n)
            }
        }
        for (has, short) in [(10, false), (4, true)] {
            let (mut data, mut out) = (Exact { inner: Bad(has), left: 10, short: false }, vec![]);
            data.read_to_end(&mut out).unwrap();
            assert_eq!((out.len(), data.short), (10, short));
        }
    }

    /// Presos por outro programa ou de outro Windows, eles ficavam de fora de um backup que se dizia completo.
    #[test]
    fn cookies_presos_deixam_o_backup_incompleto() {
        let t = Temp::new();
        let s = Store::open(&t.0).unwrap();
        s.save_profile(&Profile { id: "p1".into(), name: "Um".into(), ..Default::default() }).unwrap();
        let cookies = s.profile_dir("p1").join("cookies.bin");
        secret::write_file(&cookies, b"[]").unwrap();
        let partial = || create(&s, &t.0.join("backups/t.colmeia"), PW, None, &HashSet::new(), |_, _| {}).unwrap().partial;
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(fs::OpenOptions::new().read(true), 0).open(&cookies).unwrap();
        assert_eq!(partial(), ["Um"], "presos");
        drop(held);
        assert!(partial().is_empty(), "soltos");
        fs::write(&cookies, b"cifrados por outro windows").unwrap();
        assert_eq!(partial(), ["Um"], "de outro Windows");
        fs::remove_file(&cookies).unwrap();
        assert!(partial().is_empty(), "um perfil sem cookies não está incompleto");
    }

    /// Com os arquivos ainda só na memória, uma queda de luz deixava perfis sem os dados.
    #[test]
    fn o_banco_so_muda_com_os_arquivos_no_disco() {
        let (a, b) = (Temp::new(), Temp::new());
        let (src, dst) = (Store::open(&a.0).unwrap(), Store::open(&b.0).unwrap());
        src.save_profile(&Profile { id: "p1".into(), name: "Um".into(), ..Default::default() }).unwrap();
        src.save_extension(&Extension { id: "e1".into(), name: "E".into(), ..Default::default() }).unwrap();
        write(src.profile_dir("p1").join("data-brave/Default/Cookies"), b"x");
        write(src.profile_dir("p1").join("data-brave/Default/History"), b"x");
        write(src.extension_dir("e1").join("manifest.json"), b"{}");
        let file = a.0.join("backups/t.colmeia");
        create(&src, &file, PW, None, &HashSet::new(), |_, _| {}).unwrap();

        let blank = || dst.all_profiles().unwrap().is_empty() && dst.extensions().unwrap().is_empty();
        let half = || [&b.0, &b.0.join("profiles")].iter().flat_map(|d| fs::read_dir(d).unwrap().flatten()).any(|e| e.file_name().to_string_lossy().starts_with(STAGING));
        for mode in [RestoreMode::Merge, RestoreMode::Replace] {
            let refused = restore_with(&dst, &file, PW, mode, |_| bail!("disco cheio")).expect_err("não esperou os arquivos chegarem ao disco");
            assert!(refused.to_string().contains("disco cheio") && blank() && !dst.profile_dir("p1").exists() && !half(), "{refused:#}");
        }
        let mut seen = vec![];
        let info = restore_with(&dst, &file, PW, RestoreMode::Merge, |files| {
            assert!(blank() && files.iter().all(|f| f.is_file()), "o banco mudou antes");
            seen = files.iter().map(|f| f.file_name().unwrap().to_string_lossy().into_owned()).collect();
            vault::flush_left(files)
        }).unwrap();
        seen.sort();
        assert_eq!(seen, ["Cookies", "History", "manifest.json"]);
        assert!(info.added == 1 && dst.profile_dir("p1").join("data-brave/Default/Cookies").exists() && dst.extension_dir("e1").join("manifest.json").exists() && !half());
    }

    /// Voltava com uma pasta vazia, que depois passava por dados de verdade.
    #[test]
    fn perfil_que_nunca_abriu_volta_sem_pasta() {
        let (a, b) = (Temp::new(), Temp::new());
        let (src, dst) = (Store::open(&a.0).unwrap(), Store::open(&b.0).unwrap());
        src.save_profile(&Profile { id: "p1".into(), name: "Um".into(), ..Default::default() }).unwrap();
        let file = a.0.join("backups/t.colmeia");
        assert!(create(&src, &file, PW, None, &HashSet::new(), |_, _| {}).unwrap().partial.is_empty());
        restore(&dst, &file, PW, RestoreMode::Merge).unwrap();
        let p = dst.profile("p1").unwrap();
        assert!(p.name == "Um" && !p.restore_cookies && !dst.profile_dir("p1").exists());
    }

    /// Aparecia um erro em inglês, ou “senha incorreta”.
    #[test]
    fn arquivo_que_nao_e_backup_diz_isso() {
        let t = Temp::new();
        let s = Store::open(&t.0).unwrap();
        let f = t.0.join("backups/outro.colmeia");
        for (bytes, wanted) in [(&b""[..], "este arquivo está vazio, ou não foi feito pela Colmeia"), (b"abc", "este arquivo está vazio, ou não foi feito pela Colmeia"), (b"qualquer outro arquivo de tamanho razoavel", "este arquivo não foi feito pela Colmeia")] {
            fs::write(&f, bytes).unwrap();
            for mode in [RestoreMode::Merge, RestoreMode::Replace] {
                assert_eq!(format!("{:#}", restore(&s, &f, PW, mode).unwrap_err()), wanted);
            }
        }
    }
}
