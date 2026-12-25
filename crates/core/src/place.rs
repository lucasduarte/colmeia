//! Onde ficam os dados dos navegadores: na pasta do app ou em outra que a pessoa escolher, até em outro disco.
//!
//! A pasta escolhida tem um marcador. Sem ele, o disco está desconectado ou a letra passou para outro, e
//! abrir um perfil ali começaria tudo do zero.

use crate::{backup::remade, desk, lang, model::new_id, secret, store::Store, bail, ensure, t};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const MARK: &str = "colmeia-perfis.txt";
/// Criada dentro da pasta escolhida quando ela já tem outras coisas.
const SUBFOLDER: &str = "Perfis da Colmeia";
const JOURNAL: &str = "mudando-perfis.json";
const PART: &str = "parte";
/// Fim do nome da pasta de um perfil que está sendo apagado de vez.
const DOOMED: &str = ".apagando";
const PROBE: &str = "teste.tmp";
/// Começo do nome da pasta com o que estava no lugar de um perfil que só chegou depois.
const LATER: &str = "depois-da-mudanca_";

/// A mudança em andamento. A partir daqui, uma queda é terminada, ou desfeita, na próxima vez que o app abre.
#[derive(Serialize, Deserialize)]
struct Journal {
    from: PathBuf,
    to: PathBuf,
    ids: Vec<String>,
    /// Também está no marcador de `to`: é o que a reconhece se o disco trocar de letra.
    #[serde(default)]
    id: String,
    /// Os perfis vão por cópia, para outro disco. As versões anteriores não anotavam.
    #[serde(default)]
    apart: Option<bool>,
    /// As cópias ainda não estão completas, e nada saiu do lugar.
    #[serde(default)]
    copying: bool,
}

impl Journal {
    fn read(store: &Store) -> Result<Option<Self>> {
        let file = store.dir().join(JOURNAL);
        let bytes = match fs::read(&file) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            read => read.with_context(|| t!("ler {}", file.display()))?,
        };
        let read = serde_json::from_slice(&bytes).map(Some);
        read.with_context(|| t!("a anotação dela está danificada. Se faltarem dados de algum perfil, procure-os na pasta de antes, e depois apague {}", file.display()))
    }

    fn write(&self, store: &Store) -> Result<()> {
        secret::replace(&store.dir().join(JOURNAL), &serde_json::to_vec(self)?)
    }

    /// `dir` é a pasta nova desta mudança, ainda que com outra letra.
    fn went_to(&self, dir: &Path) -> bool {
        !self.id.is_empty() && fs::read_to_string(dir.join(MARK)).is_ok_and(|text| text.contains(&self.id))
    }
}

fn forget(store: &Store) -> Result<()> {
    fs::remove_file(store.dir().join(JOURNAL)).context(t!("apagar a anotação da mudança"))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Moved {
    pub dir: String,
    /// Perfis cujos dados foram levados.
    pub profiles: usize,
    /// Onde ficou alguma cópia antiga que não pôde ser apagada.
    pub leftover: Option<String>,
}

pub fn has_mark(dir: &Path) -> bool {
    dir.join(MARK).is_file()
}

/// Gravado até o fim: numa queda, a pasta sem ele pareceria a de um disco desconectado.
fn mark(dir: &Path, id: &str) -> Result<()> {
    let text = t!("Dados dos perfis da Colmeia. Para mudar esta pasta de lugar, use API e ajustes, no app.");
    let text = if id.is_empty() { format!("{text}\r\n") } else { format!("{text}\r\n{id}\r\n") };
    secret::replace(&dir.join(MARK), text.as_bytes())
}

/// Uma mudança parou depois de a pasta nova passar a valer: aberto agora, um perfil que não chegou começaria do zero.
pub(crate) fn unfinished(store: &Store) -> bool {
    Journal::read(store).ok().flatten().is_some_and(|j| !j.copying && j.to == store.profiles_dir())
}

/// Muda a pasta e leva os dados junto; `None` volta à pasta do app. Exige que nenhum perfil esteja aberto.
/// `without` aceita deixar para trás os dados de uma pasta que não está mais acessível.
/// `progress` recebe (bytes copiados, total), só quando muda de disco.
pub fn change(store: &Store, chosen: Option<&Path>, without: bool, progress: impl Fn(u64, u64)) -> Result<Moved> {
    change_as(store, chosen, without, progress, None)
}

/// `apart` só muda nos testes, para copiar como entre dois discos sem ter dois.
fn change_as(store: &Store, chosen: Option<&Path>, without: bool, progress: impl Fn(u64, u64), apart: Option<bool>) -> Result<Moved> {
    let from = store.profiles_dir();
    let to = match chosen {
        Some(dir) => destination(store, dir)?,
        None => store.own_profiles_dir(),
    };
    let done = |profiles, leftover| Moved { dir: to.to_string_lossy().into_owned(), profiles, leftover };
    if to == from {
        return Ok(done(0, None));
    }
    fs::create_dir_all(&to).context(t!("não foi possível usar essa pasta"))?;
    let own = to == store.own_profiles_dir();
    let all: Vec<String> = store.all_profiles()?.into_iter().map(|p| p.id).collect();
    if store.ready().is_err() {
        // O disco pode só ter trocado de letra: aí os dados já estão na pasta escolhida.
        let (back, held) = (has_mark(&to), all.iter().any(|id| to.join(id).is_dir()));
        // Se ele sumiu no meio de uma mudança, os dados ainda podem estar sem o nome certo, ou na pasta de antes.
        let pending = Journal::read(store).ok().flatten().filter(|j| back && (j.went_to(&to) || held && j.to != from));
        ensure!(held || back && store.unfinished() || pending.is_some() || without, "os dados dos perfis estão em {}, que não está acessível", from.display());
        if !own && !back {
            mark(&to, "")?;
        }
        // De volta à pasta de antes: os que já tinham saído dela só existem na outra.
        if let Some(j) = Journal::read(store).ok().flatten().filter(|j| !j.copying && j.from == to) {
            let only: Vec<String> = j.ids.iter().filter(|id| !to.join(id).is_dir()).filter_map(|id| Some(store.profile(id).ok()?.name)).collect();
            ensure!(only.is_empty() || without, "os dados de {} só estão em {}, que não está acessível. Conecte o disco; sem ele, esses perfis abrem do zero", lang::list(only), j.to.display());
        }
        if back {
            crate::backup::follow(store, &from, &to)?;
        }
        if let Some(mut j) = pending {
            let now = |p: &Path| if j.ids.iter().any(|id| p.join(id).is_dir()) { p.to_path_buf() } else { moved_with(p, &from, &to) };
            let there = if j.went_to(&to) { to.clone() } else { now(&j.to) };
            (j.from, j.to) = (now(&j.from), there);
            j.write(store)?;
        }
        store.set_profiles_dir(&to)?;
        return Ok(done(0, None));
    }
    store.usable()?;
    // O disco desta pasta sumiu no meio de uma mudança para ela, e a pessoa seguiu com outra: os que faltavam chegam agora.
    if let Some(j) = Journal::read(store).ok().flatten().filter(|j| !j.copying && j.to == to && j.from != from) {
        arrive(&j)?;
        forget(store)?;
        leave(&j.from);
    }
    // De perfis apagados de vez cujos arquivos não saíram na hora. Depois da mudança, ninguém mais os procuraria aqui.
    let mut stuck = false;
    for e in fs::read_dir(&from).into_iter().flatten().flatten() {
        if doomed_id(&e.file_name().to_string_lossy()).is_some_and(|id| all.iter().all(|x| x != id)) {
            stuck |= retry(|| fs::remove_dir_all(e.path())).is_err();
        }
    }
    let ids: Vec<String> = all.into_iter().filter(|id| from.join(id).is_dir()).collect();
    ensure!(!ids.iter().any(|id| to.join(id).exists()), "essa pasta já tem dados destes perfis; escolha outra");
    let token = new_id();
    if !own {
        mark(&to, &token).context(t!("não foi possível gravar nessa pasta"))?;
    }
    let apart = match apart {
        Some(a) => a,
        None => !same_disk(&from, &to)?,
    };
    let note = |copying| Journal { from: from.clone(), to: to.clone(), ids: ids.clone(), id: token.clone(), apart: Some(apart), copying }.write(store);
    let source = |id: &str| if apart { part(&to, id) } else { from.join(id) };
    let result = (|| {
        if apart {
            // Antes da primeira cópia: numa queda, é isto que diz onde ela ficou.
            note(true)?;
            copy_all(&from, &to, &ids, &progress)?;
        }
        note(false)?;
        store.set_profiles_dir(&to)?;
        let mut moved: Vec<&String> = vec![];
        for id in &ids {
            if let Err(e) = rename(&source(id), &to.join(id)) {
                // Nada foi apagado ainda: volta tudo.
                let mut all = true;
                for id in &moved {
                    all &= rename(&to.join(id), &source(id)).is_ok();
                }
                // Senão, com os dados repartidos, ninguém abre até a mudança terminar.
                ensure!(all, "a mudança parou no meio; feche os programas que usam os arquivos dos perfis e abra a Colmeia de novo para terminá-la");
                store.set_profiles_dir(&from)?;
                return Err(e).context(t!("há arquivos em uso; feche os programas que usam essa pasta e tente de novo"));
            }
            moved.push(id);
        }
        let mut leftover = false;
        if apart {
            let safe = keep_names(&to).is_ok();
            for id in &ids {
                leftover |= !safe || retry(|| fs::remove_dir_all(from.join(id))).is_err();
            }
        }
        forget(store)?;
        anyhow::Ok(leftover)
    })();
    match result {
        Ok(leftover) => {
            if !leftover {
                leave(&from);
            }
            Ok(done(ids.len(), (leftover || stuck).then(|| from.to_string_lossy().into_owned())))
        }
        Err(e) => {
            // Apaga as cópias. Com o disco delas desligado, a anotação fica para a próxima vez que o app abrir.
            if !unfinished(store) && (own || has_mark(&to)) {
                let _ = resume(store);
                leave(&to);
            }
            Err(e)
        }
    }
}

/// Termina uma mudança que parou no meio, ou a desfaz se a pasta nova ainda não valia. Devolve o que a pessoa precisa saber.
/// Exige que nenhum perfil esteja aberto.
pub fn resume(store: &Store) -> Result<Option<String>> {
    let Some(j) = Journal::read(store)? else { return Ok(None) };
    // Num disco desconectado, as pastas parecem não existir.
    store.ready()?;
    let here = store.profiles_dir();
    let (told, old) = if !j.copying && here == j.to {
        (finish(store, &j)?, &j.from)
    } else if here == j.from {
        (undo(store, &j)?, &j.to)
    } else {
        // O disco sumiu no meio, e a pessoa seguiu com outra pasta. Se escolher aquela de novo, `change` termina.
        return Ok(None);
    };
    forget(store)?;
    leave(old);
    Ok(told)
}

/// A pasta nova já vale: põe nela quem falta e apaga os originais do que foi copiado.
fn finish(store: &Store, j: &Journal) -> Result<Option<String>> {
    let (apart, kept) = arrive(j)?;
    let mut told = vec![];
    if let Some(dir) = kept {
        told.push(t!("O que estava no lugar de alguns perfis ficou em {}", dir.display()));
    }
    let (here, lost): (Vec<&String>, Vec<&String>) = j.ids.iter().partition(|id| j.to.join(id).exists());
    let lost: Vec<String> = lost.into_iter().filter_map(|id| Some(store.profile(id).ok()?.name)).collect();
    if !lost.is_empty() {
        told.push(t!("Não foram achados os dados de {}, que deveriam estar em {}", lang::list(lost), j.from.display()));
    }
    let mut left = apart && !j.from.is_dir();
    for old in here.into_iter().map(|id| j.from.join(id)).filter(|old| apart && old.exists()) {
        left |= retry(|| fs::remove_dir_all(&old)).is_err();
    }
    if left {
        told.push(t!("Uma cópia antiga pode ter ficado em {}", j.from.display()));
    }
    Ok((!told.is_empty()).then(|| t!("A mudança da pasta dos perfis tinha parado no meio e foi terminada. {}", told.join(crate::lang::stop()))))
}

/// Dá a cada perfil o nome dele na pasta nova. Diz se eles foram por cópia e onde ficou o que estava no lugar de algum.
fn arrive(j: &Journal) -> Result<(bool, Option<PathBuf>)> {
    let apart = match j.apart {
        Some(a) => a,
        None => j.ids.iter().any(|id| part(&j.to, id).exists()) || !j.from.is_dir() || !same_disk(&j.from, &j.to)?,
    };
    let aside = j.to.join(format!("{LATER}{}", chrono::Local::now().format("%Y-%m-%d_%H-%M-%S")));
    let busy = || t!("há arquivos em uso; feche os programas que usam os arquivos dos perfis e abra a Colmeia de novo");
    let mut kept = None;
    for id in &j.ids {
        let (source, new) = (if apart { part(&j.to, id) } else { j.from.join(id) }, j.to.join(id));
        if !source.exists() {
            continue;
        }
        // Aberto em branco antes de o dele chegar, e a pessoa pode ter usado.
        if new.exists() {
            fs::create_dir_all(&aside)?;
            rename(&new, &aside.join(id)).with_context(busy)?;
            kept = Some(aside.clone());
        }
        rename(&source, &new).with_context(busy)?;
    }
    keep_names(&j.to)?;
    Ok((apart, kept))
}

/// A pasta de antes é a que vale: apaga as cópias e traz de volta o que só existe na nova.
fn undo(store: &Store, j: &Journal) -> Result<Option<String>> {
    let (from, to) = (j.from.display(), j.to.display());
    let gone: Vec<&String> = j.ids.iter().filter(|id| !j.from.join(id).exists() && store.profile(id).is_ok()).collect();
    let undone = t!("A mudança da pasta dos perfis parou no meio e foi desfeita. Eles continuam em {from}");
    if j.to != store.own_profiles_dir() && !has_mark(&j.to) {
        let names: Vec<String> = gone.iter().filter_map(|id| Some(store.profile(id).ok()?.name)).collect();
        ensure!(names.is_empty(), "os dados de {} só estão em {}, que não está acessível. Conecte o disco e abra a Colmeia de novo", lang::list(names), to);
        return Ok(Some(t!("{undone}. Se algum abrir sem os logins, os dados dele estão em {to}, que não está acessível")));
    }
    // Só a cópia de quem ainda tem o original.
    for copy in j.ids.iter().filter(|id| j.from.join(id).exists()).map(|id| part(&j.to, id)).filter(|copy| copy.exists()) {
        retry(|| fs::remove_dir_all(&copy)).with_context(|| t!("apagar {}", copy.display()))?;
    }
    let back: Vec<String> = gone.into_iter().filter(|id| j.to.join(id).is_dir()).cloned().collect();
    if !back.is_empty() {
        copy_all(&j.to, &j.from, &back, &|_, _| {})?;
        for id in &back {
            rename(&part(&j.from, id), &j.from.join(id))?;
        }
        keep_names(&j.from)?;
    }
    let copies = j.ids.iter().any(|id| j.to.join(id).exists());
    Ok(Some(if copies { t!("{undone}. Uma cópia de alguns ficou em {to}; confira se não falta nada antes de apagá-la") } else { undone }))
}

/// Espera o disco gravar os nomes que as pastas acabaram de ganhar: um arquivo novo gravado leva junto o que veio antes dele.
fn keep_names(dir: &Path) -> Result<()> {
    let probe = dir.join(PROBE);
    let kept = File::create(&probe).and_then(|f| f.sync_all());
    let _ = retry(|| fs::remove_file(&probe));
    kept.with_context(|| t!("gravar em {}", dir.display()))
}

/// Onde `path` está agora, se o disco que mostrava `was` passou a mostrar `is`.
fn moved_with(path: &Path, was: &Path, is: &Path) -> PathBuf {
    let same = was.components().rev().zip(is.components().rev()).take_while(|(a, b)| a == b).count();
    let root = |p: &Path| p.components().take(p.components().count() - same).collect::<PathBuf>();
    path.strip_prefix(root(was)).map(|rest| root(is).join(rest)).unwrap_or_else(|_| path.to_path_buf())
}

/// Como a pasta de um perfil se chama enquanto é apagada. A troca de nome só dá certo se nada dentro dela estiver em uso.
pub(crate) fn doomed(dir: &Path, id: &str) -> PathBuf {
    dir.with_file_name(format!("{id}{DOOMED}"))
}

pub(crate) fn doomed_id(name: &str) -> Option<&str> {
    name.strip_suffix(DOOMED)
}

fn real(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// O que vale para qualquer pasta que a pessoa escolha para guardar dados de navegador.
fn check_disk(store: &Store, chosen: &Path) -> Result<()> {
    ensure!(chosen.is_dir(), "a pasta não existe: {}", chosen.display());
    let full = real(chosen);
    // `\\?\E:\` é um disco daqui; `\\?\UNC\` é um computador da rede.
    ensure!(full.to_string_lossy().trim_start_matches(r"\\?\").as_bytes().get(1) == Some(&b':'), "escolha uma pasta de um disco deste computador, não da rede");
    ensure!(!full.starts_with(real(store.dir())) || full == real(&store.own_profiles_dir()), "escolha uma pasta fora da pasta do app");
    // Desinstalar o app apagaria os perfis.
    if let Some(program) = std::env::current_exe().ok().as_deref().and_then(Path::parent) {
        ensure!(!full.starts_with(real(program)), "essa é a pasta do programa; escolha outra");
    }
    Ok(())
}

fn destination(store: &Store, chosen: &Path) -> Result<PathBuf> {
    check_disk(store, chosen)?;
    let full = real(chosen);
    if full == real(&store.own_profiles_dir()) {
        return Ok(store.own_profiles_dir());
    }
    let ours = has_mark(chosen) || fs::read_dir(chosen)?.next().is_none();
    let to = if ours { chosen.to_path_buf() } else { chosen.join(SUBFOLDER) };
    ensure!(!to.exists() || has_mark(&to) || fs::read_dir(&to)?.next().is_none(), "a pasta {} já tem outras coisas", to.display());
    let target = if ours { full } else { full.join(SUBFOLDER) };
    ensure!(target == real(&store.profiles_dir()) || !target.starts_with(real(&store.profiles_dir())), "escolha uma pasta fora da pasta atual dos perfis");
    Ok(to)
}

fn part(to: &Path, id: &str) -> PathBuf {
    to.join(format!("{id}.{PART}"))
}

/// Tira o marcador de uma pasta que deixou de ser usada, e a própria pasta se fomos nós que a criamos.
fn leave(dir: &Path) {
    let others = fs::read_dir(dir).into_iter().flatten().flatten().any(|e| e.file_name() != MARK);
    // Um antivírus lendo a pasta nesse instante a prenderia, e ela ficaria vazia no disco da pessoa. A que já não existe não precisa de outra tentativa.
    let gone = |done: std::io::Result<()>| done.or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) });
    if !others && retry(|| gone(fs::remove_file(dir.join(MARK)))).is_ok() && dir.file_name().is_some_and(|n| n == SUBFOLDER) {
        let _ = retry(|| gone(fs::remove_dir(dir)));
    }
}

fn same_disk(from: &Path, to: &Path) -> Result<bool> {
    let (probe, there) = (from.join(PROBE), to.join(PROBE));
    fs::write(&probe, b"")?;
    let moved = fs::rename(&probe, &there);
    let _ = fs::remove_file(&probe);
    let _ = fs::remove_file(&there);
    match moved {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => Ok(false),
        Err(e) => Err(e).context(t!("não foi possível gravar nessa pasta")),
    }
}

/// O antivírus e o indexador do Windows seguram um arquivo por instantes.
pub(crate) fn retry<T>(f: impl Fn() -> std::io::Result<T>) -> std::io::Result<T> {
    for _ in 0..20 {
        if let Ok(x) = f() {
            return Ok(x);
        }
        std::thread::sleep(Duration::from_millis(150));
    }
    f()
}

pub(crate) fn rename(from: &Path, to: &Path) -> std::io::Result<()> {
    retry(|| fs::rename(from, to))
}

/// Arquivos de um perfil, sem o cache dos navegadores, que eles refazem.
fn files(dir: &Path) -> impl Iterator<Item = Result<walkdir::DirEntry, walkdir::Error>> {
    let skip = remade();
    walkdir::WalkDir::new(dir).into_iter().filter_entry(move |e| {
        let browser = e.path().components().rev().nth(e.depth().saturating_sub(1)).is_some_and(|c| c.as_os_str().to_string_lossy().starts_with("data-"));
        !(browser && skip.contains(&e.file_name().to_string_lossy().as_ref()))
    })
}

fn copy_all(from: &Path, to: &Path, ids: &[String], progress: &impl Fn(u64, u64)) -> Result<()> {
    let mut total = 0;
    for id in ids {
        for e in files(&from.join(id)) {
            let e = e?;
            total += if e.file_type().is_file() { e.metadata()?.len() } else { 0 };
        }
    }
    let free = desk::free_disk(to);
    ensure!(free > total + total / 20, "não há espaço nesse disco: os perfis ocupam {} MB e há {} MB livres", total >> 20, free >> 20);
    let mut copied = 0;
    let mut buffer = vec![0; 1 << 20];
    for id in ids {
        let (source, dest) = (from.join(id), part(to, id));
        if dest.exists() {
            fs::remove_dir_all(&dest)?; // de uma tentativa anterior
        }
        for e in files(&source) {
            let e = e?;
            let target = dest.join(e.path().strip_prefix(&source)?);
            if e.file_type().is_dir() {
                fs::create_dir_all(&target)?;
                continue;
            }
            if !e.file_type().is_file() {
                bail!("um atalho de pasta dentro do perfil não pode ser levado: {}", e.path().display());
            }
            let mut copy = || -> Result<u64> {
                let (mut input, mut out, mut size) = (File::open(e.path())?, File::create(&target)?, 0);
                loop {
                    let n = input.read(&mut buffer)?;
                    if n == 0 {
                        break;
                    }
                    out.write_all(&buffer[..n])?;
                    size += n as u64;
                    progress(copied + size, total);
                }
                // O original vai ser apagado: a cópia precisa estar mesmo no disco, não só na memória dele.
                out.sync_all()?;
                Ok(size)
            };
            copied += copy().with_context(|| t!("copiar {}", e.path().display()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{backup, model::{new_id, now, Profile}};
    use std::collections::HashSet;

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            let dir = std::env::temp_dir().join(format!("colmeia-{}", new_id()));
            fs::create_dir_all(dir.join("outro")).unwrap();
            Self(dir)
        }
        fn store(&self) -> Store {
            Store::open(&self.0.join("app")).unwrap()
        }
        fn disk(&self) -> PathBuf {
            self.0.join("outro")
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn write(path: PathBuf, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
    /// Dois perfis com dados, um deles na lixeira, e um que nunca abriu.
    fn seeded(t: &Temp) -> Store {
        let s = t.store();
        for (id, deleted) in [("p1", None), ("p2", Some(now())), ("p3", None)] {
            s.save_profile(&Profile { id: id.into(), name: id.into(), deleted_at: deleted, ..Default::default() }).unwrap();
        }
        for id in ["p1", "p2"] {
            write(s.profile_dir(id).join("data-brave/Default/Cookies"), id);
            write(s.profile_dir(id).join("downloads/Cache/foto.txt"), "da pessoa");
        }
        write(s.profile_dir("p1").join("data-brave/Default/Cache/f_1"), "cache");
        // O que o site guardou para uso sem internet, que o navegador não refaz sozinho.
        write(s.profile_dir("p1").join("data-brave/Default/Service Worker/CacheStorage/x"), "página");
        write(s.profile_dir("p1").join("data-brave/Default/Service Worker/ScriptCache/y"), "script");
        s
    }
    fn journal(from: &Path, to: &Path, apart: bool) -> Journal {
        Journal { from: from.into(), to: to.into(), ids: vec!["p1".into(), "p2".into()], id: "m1".into(), apart: Some(apart), copying: false }
    }
    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<_> = fs::read_dir(dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        v.sort();
        v
    }
    fn whole(s: &Store) {
        for id in ["p1", "p2"] {
            assert_eq!(fs::read_to_string(s.profile_dir(id).join("data-brave/Default/Cookies")).unwrap(), id);
            assert!(s.profile_dir(id).join("downloads/Cache/foto.txt").exists());
        }
    }

    #[test]
    fn leva_os_perfis_e_traz_de_volta() {
        for apart in [false, true] {
            let t = Temp::new();
            let s = seeded(&t);
            let own = s.own_profiles_dir();
            let seen = std::cell::Cell::new((0, 0));
            let m = change_as(&s, Some(&t.disk()), false, |a, b| seen.set((a, b)), Some(apart)).unwrap();
            assert_eq!((m.profiles, m.leftover, s.profiles_dir()), (2, None, t.disk()));
            assert_eq!(names(&t.disk()), [MARK, "p1", "p2"]);
            assert!(names(&own).is_empty() && !t.0.join("app").join(JOURNAL).exists());
            assert!(!apart || seen.get() == (35, 35), "{seen:?}");
            assert_eq!(s.profile_dir("p1").join("data-brave/Default/Cache").exists(), !apart, "entre discos, o cache não vai");
            let offline = s.profile_dir("p1").join("data-brave/Default/Service Worker");
            assert!(offline.join("CacheStorage/x").exists() && offline.join("ScriptCache/y").exists(), "o original foi apagado, e isto não volta sozinho");
            whole(&s);
            // Fica gravado, e escolher a mesma de novo não faz nada.
            drop(s);
            let s = t.store();
            assert_eq!(s.profiles_dir(), t.disk());
            assert_eq!(change(&s, Some(&t.disk()), false, |_, _| {}).unwrap().profiles, 0);

            let m = change_as(&s, None, false, |_, _| {}, Some(apart)).unwrap();
            assert_eq!((m.profiles, s.profiles_dir(), s.settings().unwrap().profiles_dir), (2, own, String::new()));
            assert!(names(&t.disk()).is_empty(), "sobrou algo na pasta da pessoa");
            whole(&s);
        }
    }

    #[test]
    fn pastas_que_nao_servem() {
        let t = Temp::new();
        let s = seeded(&t);
        let no = |dir: &Path| format!("{:#}", change(&s, Some(dir), false, |_, _| {}).unwrap_err());
        assert!(no(&t.0.join("nada")).contains("não existe"));
        assert!(no(Path::new(r"\\localhost\c$")).contains("rede"));
        assert!(no(&t.0.join("app")).contains("fora da pasta do app") && no(&s.profile_dir("p1")).contains("fora da pasta"));
        assert!(no(std::env::current_exe().unwrap().parent().unwrap()).contains("pasta do programa"));
        assert_eq!(names(&s.own_profiles_dir()), ["p1", "p2"]);
        // Com outras coisas dentro, ganha uma pasta só dela.
        write(t.disk().join("fotos/x.jpg"), "minha");
        change(&s, Some(&t.disk()), false, |_, _| {}).unwrap();
        assert_eq!(s.profiles_dir(), t.disk().join(SUBFOLDER));
        assert_eq!(change(&s, Some(&t.disk()), false, |_, _| {}).unwrap().profiles, 0, "a mesma pasta de novo");
        whole(&s);
        change(&s, None, false, |_, _| {}).unwrap();
        assert_eq!(names(&t.disk()), ["fotos"]);
        // Dados dos mesmos perfis, deixados por outra cópia do app.
        fs::create_dir_all(t.disk().join(SUBFOLDER)).unwrap();
        write(t.disk().join(SUBFOLDER).join(MARK), "");
        write(t.disk().join(SUBFOLDER).join("p1/data-brave/x"), "outro");
        assert!(no(&t.disk().join(SUBFOLDER)).contains("já tem dados destes perfis"));
        whole(&s);
    }

    #[test]
    fn a_pasta_presa_por_um_instante_tambem_sai() {
        use std::os::windows::fs::OpenOptionsExt;
        let t = Temp::new();
        let dir = t.disk().join(SUBFOLDER);
        write(dir.join(MARK), "");
        // Aberta sem deixar que outros a apaguem, como faz um antivírus.
        const FOLDER: u32 = 0x0200_0000;
        let held = fs::OpenOptions::new().read(true).share_mode(3).custom_flags(FOLDER).open(&dir).unwrap();
        assert!(fs::remove_dir(&dir).is_err());
        let free = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(400));
            drop(held);
        });
        leave(&dir);
        free.join().unwrap();
        assert!(names(&t.disk()).is_empty(), "sobrou uma pasta vazia");
        // Sem pasta nenhuma, não há o que esperar.
        let start = std::time::Instant::now();
        leave(&dir);
        assert!(start.elapsed() < Duration::from_millis(100));
    }

    #[test]
    fn um_arquivo_preso_nao_deixa_nada_pela_metade() {
        for apart in [false, true] {
            let t = Temp::new();
            let s = seeded(&t);
            // Sem permitir que outros leiam nem apaguem, como faria um programa com o arquivo aberto.
            use std::os::windows::fs::OpenOptionsExt;
            let held = fs::OpenOptions::new().read(true).share_mode(0).open(s.profile_dir("p2").join("data-brave/Default/Cookies")).unwrap();
            assert!(change_as(&s, Some(&t.disk()), false, |_, _| {}, Some(apart)).is_err());
            drop(held);
            assert_eq!((s.profiles_dir(), names(&t.disk()).len()), (s.own_profiles_dir(), 0));
            assert!(!t.0.join("app").join(JOURNAL).exists());
            whole(&s);
        }
    }

    #[test]
    fn termina_a_mudanca_depois_de_uma_queda() {
        for apart in [false, true] {
            let t = Temp::new();
            let s = seeded(&t);
            let (from, to) = (s.own_profiles_dir(), t.disk());
            write(to.join(MARK), "");
            // Caiu com um perfil já no lugar e o outro por mover.
            if apart {
                for (id, done) in [("p1", true), ("p2", false)] {
                    crate::extensions::copy_dir(&from.join(id), &if done { to.join(id) } else { part(&to, id) }).unwrap();
                }
            } else {
                fs::rename(from.join("p1"), to.join("p1")).unwrap();
            }
            // Como a versão anterior anotava, sem dizer se era por cópia.
            fs::write(t.0.join("app").join(JOURNAL), serde_json::json!({"from": from, "to": to, "ids": ["p1", "p2"]}).to_string()).unwrap();
            s.set_profiles_dir(&to).unwrap();
            // Com o disco desconectado, espera.
            fs::rename(to.join(MARK), to.join("x")).unwrap();
            assert!(resume(&s).is_err() && t.0.join("app").join(JOURNAL).exists());
            fs::rename(to.join("x"), to.join(MARK)).unwrap();
            assert!(s.ready_for("p2").unwrap_err().to_string().contains("a mudança da pasta dos perfis"), "abriria em branco");
            assert!(resume(&s).unwrap().is_none() && s.ready_for("p2").is_ok());
            assert_eq!(names(&to), [MARK, "p1", "p2"]);
            assert!(names(&from).is_empty() && !t.0.join("app").join(JOURNAL).exists());
            whole(&s);
        }
    }

    /// A versão anterior deixava abrir com a mudança por terminar, e o perfil começava do zero na pasta nova.
    #[test]
    fn perfil_aberto_em_branco_no_meio_nao_custa_os_dados() {
        for apart in [false, true] {
            let t = Temp::new();
            let s = seeded(&t);
            let (from, to) = (s.own_profiles_dir(), t.disk());
            mark(&to, "m1").unwrap();
            for id in ["p1", "p2"].iter().filter(|_| apart) {
                crate::extensions::copy_dir(&from.join(id), &part(&to, id)).unwrap();
            }
            write(to.join("p2/data-brave/Default/Cookies"), "em branco");
            journal(&from, &to, apart).write(&s).unwrap();
            s.set_profiles_dir(&to).unwrap();
            let told = resume(&s).unwrap().expect("não disse onde ficou o que estava no lugar");
            whole(&s);
            let aside = names(&to).into_iter().find(|n| n.starts_with(LATER)).unwrap();
            assert!(told.contains(&aside));
            assert_eq!(fs::read_to_string(to.join(aside).join("p2/data-brave/Default/Cookies")).unwrap(), "em branco");
        }
    }

    /// Caiu ainda copiando: a pasta de antes continua valendo, e a cópia não fica esquecida no outro disco.
    #[test]
    fn queda_durante_a_copia_e_desfeita() {
        for connected in [true, false] {
            let t = Temp::new();
            let s = seeded(&t);
            let (from, to) = (s.own_profiles_dir(), t.disk());
            mark(&to, "m1").unwrap();
            write(part(&to, "p1").join("data-brave/Default/Cookies"), "p");
            Journal { copying: true, ..journal(&from, &to, true) }.write(&s).unwrap();
            if !connected {
                fs::rename(to.join(MARK), to.join("x")).unwrap();
            }
            assert!(s.ready_for("p1").is_ok(), "nada saiu do lugar");
            let told = resume(&s).unwrap().unwrap();
            assert!(told.contains("foi desfeita") && told.contains("não está acessível") != connected, "{told}");
            assert_eq!(names(&to).is_empty(), connected);
            assert!(resume(&s).unwrap().is_none(), "avisaria toda vez");
            whole(&s);
        }
    }

    #[test]
    fn sobra_de_perfil_apagado_nao_fica_na_pasta_antiga() {
        let t = Temp::new();
        let s = seeded(&t);
        let gone = doomed(&s.own_profiles_dir().join("x"), "x");
        write(gone.join("data-brave/Default/Cookies"), "de quem foi apagado de vez");
        let moved = change(&s, Some(&t.disk()), false, |_, _| {}).unwrap();
        assert!(moved.leftover.is_none() && !gone.exists());
        whole(&s);
    }

    /// Alguns originais já tinham sido apagados quando o disco novo sumiu, e a pessoa voltou à pasta do app.
    #[test]
    fn volta_a_pasta_de_antes_com_o_que_so_estava_na_nova() {
        let t = Temp::new();
        let s = seeded(&t);
        let (from, to) = (s.own_profiles_dir(), t.disk());
        mark(&to, "m1").unwrap();
        for id in ["p1", "p2"] {
            crate::extensions::copy_dir(&from.join(id), &to.join(id)).unwrap();
        }
        fs::remove_dir_all(from.join("p1")).unwrap();
        journal(&from, &to, true).write(&s).unwrap();
        s.set_profiles_dir(&to).unwrap();
        let away = t.0.join("desligado");
        fs::rename(&to, &away).unwrap();
        assert!(change(&s, None, false, |_, _| {}).unwrap_err().to_string().contains("só estão em"), "abriria em branco sem avisar");
        change(&s, None, true, |_, _| {}).unwrap();
        assert!(s.usable().is_ok() && resume(&s).unwrap_err().to_string().contains("só estão em"));
        fs::rename(&away, &to).unwrap();
        assert!(resume(&s).unwrap().unwrap().contains("Uma cópia de alguns ficou em"));
        assert_eq!((s.profiles_dir(), names(&from)), (from.clone(), vec!["p1".to_string(), "p2".into()]));
        whole(&s);
    }

    #[test]
    fn disco_que_troca_de_letra_no_meio_da_mudanca() {
        for apart in [false, true] {
            let t = Temp::new();
            let s = seeded(&t);
            let (from, to) = (t.disk().join("antes"), t.disk().join("depois"));
            fs::create_dir_all(&from).unwrap();
            fs::create_dir_all(&to).unwrap();
            change(&s, Some(&from), false, |_, _| {}).unwrap();
            mark(&to, "m1").unwrap();
            // Nenhum chegou ainda: só o marcador diz que é esta a pasta.
            for id in ["p1", "p2"].iter().filter(|_| apart) {
                crate::extensions::copy_dir(&from.join(id), &part(&to, id)).unwrap();
            }
            journal(&from, &to, apart).write(&s).unwrap();
            s.set_profiles_dir(&to).unwrap();
            let other = t.0.join("nova-letra");
            fs::rename(t.disk(), &other).unwrap();
            assert!(resume(&s).is_err() && s.ready_for("p1").is_err());
            change(&s, Some(&other.join("depois")), false, |_, _| {}).unwrap();
            assert!(s.ready_for("p1").is_err(), "abriria em branco");
            assert!(resume(&s).unwrap().is_none());
            assert_eq!(names(&other.join("depois")), [MARK, "p1", "p2"]);
            assert!(names(&other.join("antes")).is_empty());
            whole(&s);
        }
    }

    #[test]
    fn seguir_sem_os_dados_nao_prende_ninguem() {
        let t = Temp::new();
        let s = seeded(&t);
        let (from, to) = (t.disk().join("antes"), t.disk().join("depois"));
        fs::create_dir_all(&from).unwrap();
        fs::create_dir_all(&to).unwrap();
        change(&s, Some(&from), false, |_, _| {}).unwrap();
        mark(&to, "m1").unwrap();
        fs::rename(from.join("p1"), to.join("p1")).unwrap();
        journal(&from, &to, false).write(&s).unwrap();
        s.set_profiles_dir(&to).unwrap();
        let away = t.0.join("desligado");
        fs::rename(t.disk(), &away).unwrap();
        change(&s, None, true, |_, _| {}).unwrap();
        assert!(s.ready_for("p1").is_ok() && resume(&s).unwrap().is_none());
        // O disco voltou, e ela também: chegam os dois, inclusive o que ainda estava na pasta de antes.
        fs::rename(&away, t.disk()).unwrap();
        change(&s, Some(&to), false, |_, _| {}).unwrap();
        whole(&s);
        assert!(names(&from).is_empty() && !t.0.join("app").join(JOURNAL).exists());
    }

    #[test]
    fn disco_desconectado_ou_com_outra_letra() {
        let t = Temp::new();
        let s = seeded(&t);
        change(&s, Some(&t.disk()), false, |_, _| {}).unwrap();
        let other = t.0.join("nova-letra");
        fs::rename(t.disk(), &other).unwrap();
        assert!(s.ready().unwrap_err().to_string().contains("não está acessível"));
        let file = t.0.join("b.colmeia");
        assert!(backup::create(&s, &file, "senha-forte-1", None, &HashSet::new(), |_, _| {}).is_err(), "faria um backup sem os logins");
        assert!(!t.disk().exists(), "recriou a pasta vazia");
        let empty = t.0.join("vazia");
        fs::create_dir_all(&empty).unwrap();
        assert!(change(&s, Some(&empty), false, |_, _| {}).unwrap_err().to_string().contains("não está acessível"));
        change(&s, Some(&other), false, |_, _| {}).unwrap();
        whole(&s);
        fs::rename(&other, t.disk()).unwrap();
        change(&s, Some(&empty), true, |_, _| {}).unwrap();
        assert!(s.ready().is_ok() && !s.profile_dir("p1").exists());
    }

    /// O backup sai e volta na pasta escolhida, e a pasta não vem do backup de outro computador.
    #[test]
    fn backup_respeita_a_pasta() {
        let (a, b) = (Temp::new(), Temp::new());
        let s = seeded(&a);
        change(&s, Some(&a.disk()), false, |_, _| {}).unwrap();
        let file = a.0.join("b.colmeia");
        backup::create(&s, &file, "senha-forte-1", None, &HashSet::new(), |_, _| {}).unwrap();
        let there = seeded(&b);
        write(there.profile_dir("p1").join("data-brave/Default/Cookies"), "de antes");
        change(&there, Some(&b.disk()), false, |_, _| {}).unwrap();
        let r = backup::restore(&there, &file, "senha-forte-1", backup::RestoreMode::Replace).unwrap();
        assert_eq!(there.profiles_dir(), b.disk());
        whole(&there);
        let kept: Vec<_> = names(&b.disk()).into_iter().filter(|n| n.starts_with("antes-")).collect();
        assert_eq!((names(&b.disk()).len(), kept.len()), (4, 1));
        assert_eq!(fs::read_to_string(b.disk().join(&kept[0]).join("p1/data-brave/Default/Cookies")).unwrap(), "de antes");
        assert!(r.previous.unwrap().contains(&format!("em {}", b.disk().join(&kept[0]).display())));
        let clean = Temp::new();
        let s = clean.store();
        backup::restore(&s, &file, "senha-forte-1", backup::RestoreMode::Replace).unwrap();
        assert_eq!(s.profiles_dir(), s.own_profiles_dir());
        whole(&s);
    }
}
