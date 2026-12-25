//! Perfis com senha: fechados, os dados do navegador ficam num único arquivo cifrado.
//!
//! Os dados são cifrados com uma chave sorteada, e a senha cifra só essa chave: trocar a senha não
//! refaz o arquivo. Enquanto o navegador está aberto, ele precisa dos dados soltos no disco; uma
//! cópia da chave, protegida pelo Windows, permite cifrar tudo de novo se o app cair nessa hora.
//!
//! Essa cópia também diz qual lado vale: com ela no disco, os dados soltos são os mais novos; sem
//! ela, ou se ela for de outro Windows, vale o arquivo cifrado, que está completo, e o que houver solto é sobra.

use crate::{
    backup::{adopt_keys, append, append_dir, append_keys, derive, extract_file, extract_secret, random_bytes, remade, unpack, Opener, Sealer, KEYS},
    model::Lock,
    place, secret, bail, ensure, t,
};
use aes_gcm::{aead::{Aead, KeyInit}, Aes256Gcm, Nonce};
use anyhow::{anyhow, Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use hmac::{Hmac, Mac};
use sha2::Sha256;
use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter},
    path::{Path, PathBuf},
};

const MAGIC: &[u8; 8] = b"COLMEIAP";
const SEALED: &str = "sealed.bin";
const OPEN_KEY: &str = "open.key";
/// Onde os dados são decifrados, antes de irem para o lugar.
const OPENING: &str = "abrindo";
/// Além das pastas `data-*`.
const FILES: [&str; 2] = ["cookies.bin", "tabs.bin"];
pub(crate) const DOWNLOADS: &str = "downloads";
/// Quantos arquivos são gravados no disco ao mesmo tempo.
const LANES: usize = 8;

#[derive(Clone)]
pub struct Key([u8; 32]);

#[derive(Debug)]
pub struct WrongPassword;
impl std::fmt::Display for WrongPassword {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&t!("senha do perfil incorreta"))
    }
}
impl std::error::Error for WrongPassword {}

impl Key {
    pub fn new() -> Result<Self> {
        Ok(Self(random_bytes()?))
    }

    /// Cada arquivo tem a própria chave, porque a cifra não pode repetir contador com a mesma.
    pub(crate) fn for_file(&self, salt: &[u8]) -> Aes256Gcm {
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.0).expect("qualquer tamanho serve");
        mac.update(salt);
        Aes256Gcm::new(&mac.finalize().into_bytes())
    }

    pub fn wrap(&self, password: &str) -> Result<Lock> {
        ensure!(password.chars().count() >= 4, "a senha do perfil precisa de pelo menos 4 caracteres");
        let salt: [u8; 16] = random_bytes()?;
        // O sal é novo a cada senha, então a chave derivada nunca se repete e o nonce pode ser fixo.
        let sealed = derive(password, &salt)?.encrypt(&Nonce::from([0u8; 12]), self.0.as_slice()).map_err(|_| anyhow!(t!("falha ao cifrar")))?;
        Ok(Lock { salt: B64.encode(salt), key: B64.encode(sealed) })
    }

    pub fn unwrap(lock: &Lock, password: &str) -> Result<Self> {
        let plain = derive(password, &B64.decode(&lock.salt)?)?.decrypt(&Nonce::from([0u8; 12]), B64.decode(&lock.key)?.as_slice());
        let plain = plain.map_err(|_| WrongPassword)?;
        Ok(Self(plain.try_into().map_err(|_| anyhow!(t!("chave do perfil danificada")))?))
    }
}

/// Declara que os dados soltos são os que valem, até o próximo `seal`.
pub fn trust_loose(dir: &Path, key: &Key) -> Result<()> {
    secret::write_file(&dir.join(OPEN_KEY), &key.0)
}

/// O contrário: volta a valer o arquivo cifrado. Os dados soltos viram sobra, e `scrub` os apaga.
pub fn distrust_loose(dir: &Path) -> Result<()> {
    delete(&dir.join(OPEN_KEY))
}

/// Junta e cifra os dados soltos, e só então os apaga. Se falhar, pode ser chamado de novo.
pub fn seal(dir: &Path, key: &Key) -> Result<()> {
    // Sem a chave, uma tentativa anterior já cifrou tudo e o que sobrou solto está incompleto.
    if !dir.join(OPEN_KEY).try_exists()? {
        return scrub(dir);
    }
    if !loose(dir)?.is_empty() {
        let part = dir.join("sealed.part");
        let left_out = pack(dir, key, &part)?;
        // Os dados soltos são apagados logo depois: nada pode ficar para trás.
        if left_out > 0 {
            let _ = fs::remove_file(&part);
            bail!("{left_out} arquivos do perfil estão em uso por outro programa ou não puderam ser lidos");
        }
        fs::rename(&part, dir.join(SEALED))?;
    }
    delete(&dir.join(OPEN_KEY))?;
    scrub(dir)
}

/// Cifra os dados soltos em `to`, sem mexer neles. Devolve quantos arquivos não puderam ser lidos.
pub fn pack(dir: &Path, key: &Key, to: &Path) -> Result<usize> {
    let salt: [u8; 16] = random_bytes()?;
    let out = Sealer::new(BufWriter::new(File::create(to)?), MAGIC, &salt, key.for_file(&salt))?;
    let mut tar = tar::Builder::new(zstd::Encoder::new(out, 1)?);
    // Ao fechar, o que ficar de fora se perde com os dados soltos: só pode ser o que o navegador refaz sozinho.
    let (mut left_out, skip) = (0, remade());
    for path in &loose(dir)? {
        let name = path.file_name().context(t!("arquivo sem nome"))?.to_string_lossy();
        if path.is_dir() {
            left_out += append_dir(&mut tar, path, &name, if name == DOWNLOADS { &[] } else { skip.as_slice() })?;
        } else if let Ok(plain) = secret::read_file(path) {
            // Sem a proteção do Windows, o arquivo também abre em outro computador.
            append(&mut tar, &path.with_extension("json").file_name().unwrap_or_default().to_string_lossy(), &plain)?;
        } else {
            append(&mut tar, &name, &fs::read(path)?)?;
        }
    }
    append_keys(&mut tar, dir, "")?;
    tar.into_inner()?.finish()?.finish()?.into_inner().map_err(|e| e.into_error())?.sync_all()?;
    Ok(left_out)
}

/// Devolve os dados ao disco para o navegador usar. O arquivo cifrado continua até o próximo `seal`.
/// Diz se havia dados soltos mais novos que foram trocados por ele, por serem de outro Windows.
pub fn open(dir: &Path, key: &Key) -> Result<bool> {
    open_with(dir, key, flush)
}

/// `flush` só muda nos testes, para ver em que momento os arquivos vão ao disco.
fn open_with(dir: &Path, key: &Key, flush: impl FnOnce(&[PathBuf]) -> Result<()>) -> Result<bool> {
    let (sealed, left) = (dir.join(SEALED), left_open(dir)?);
    let full = sealed.try_exists().with_context(|| t!("ler {}", sealed.display()))?;
    let foreign = full && matches!(left, Left::Foreign);
    // Com a chave no disco, da última vez não foi possível cifrar: os dados soltos são mais novos.
    if full && !matches!(left, Left::Open(_)) {
        let staging = dir.join(OPENING);
        let _ = fs::remove_dir_all(&staging);
        let opened = Opener::new(BufReader::new(File::open(&sealed)?), MAGIC, |salt| Ok(key.for_file(salt))).context(t!("abrir os dados do perfil"))?;
        let (mut keys, mut files, mut whole) = (vec![], vec![], false);
        let moved = unpack(opened, |rel, data| {
            let top = rel.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
            match rel.with_extension("bin").to_str() {
                _ if rel == Path::new(KEYS).with_extension("json") => data.read_to_end(&mut keys).map(drop).map_err(Into::into),
                Some(bin) if FILES.contains(&bin) && rel.extension().is_some_and(|e| e == "json") => extract_secret(&staging.join(bin), data),
                _ if top.starts_with("data-") || top == DOWNLOADS || FILES.contains(&top.as_str()) => {
                    files.push(staging.join(rel));
                    extract_file(&staging.join(rel), data)
                }
                _ => bail!("conteúdo inesperado: {}", rel.display()),
            }
        })
        .and_then(|()| {
            if !keys.is_empty() {
                adopt_keys(&staging, &keys)?;
            }
            // A chave gravada no fim diz que são estes que valem. Se a luz acabasse com eles só na memória, o que sobrasse
            // seria cifrado por cima do arquivo bom.
            flush(&files)?;
            whole = true;
            clear(dir)?;
            for entry in fs::read_dir(&staging).into_iter().flatten().flatten() {
                fs::rename(entry.path(), dir.join(entry.file_name()))?;
            }
            Ok(())
        });
        let _ = fs::remove_dir_all(&staging);
        // Com o arquivo cifrado danificado, os dados soltos de outro Windows são tudo o que há.
        if moved.is_err() && (whole || !foreign) {
            let _ = clear(dir);
        }
        moved?;
    }
    trust_loose(dir, key)?;
    Ok(foreign)
}

/// Espera os arquivos chegarem ao disco. Um perfil tem milhares, e um de cada vez atrasaria a abertura.
fn flush(files: &[PathBuf]) -> Result<()> {
    let gone = flush_left(files)?;
    ensure!(gone.is_empty(), "gravar {}: ele sumiu, ou o antivírus não deixa abri-lo", gone[0].display());
    Ok(())
}

/// O mesmo, mas devolve os que o antivírus tirou do lugar logo depois de gravados, em vez de falhar por eles.
pub(crate) fn flush_left(files: &[PathBuf]) -> Result<Vec<PathBuf>> {
    let one = |f: &PathBuf| match place::retry(|| File::options().write(true).open(f)?.sync_all()) {
        Ok(()) => None,
        // Num disco que caiu, a pasta some junto.
        Err(e) if (e.kind() == io::ErrorKind::NotFound || refused(&e)) && f.parent().is_some_and(Path::is_dir) => Some(Ok(f.clone())),
        Err(e) => Some(Err(e).with_context(|| t!("gravar {}", f.display()))),
    };
    std::thread::scope(|s| {
        let lanes: Vec<_> = files.chunks(files.len().div_ceil(LANES).max(64)).map(|part| s.spawn(move || part.iter().filter_map(one).collect::<Result<Vec<_>>>())).collect();
        let all: Result<Vec<_>> = lanes.into_iter().map(|lane| lane.join().unwrap_or_else(|_| Err(anyhow!(t!("a gravação dos dados do perfil parou no meio"))))).collect();
        Ok(all?.concat())
    })
}

/// O antivírus do Windows, ou outro ligado a ele, viu uma ameaça no arquivo.
pub(crate) fn refused(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(225 | 226))
}

/// O que há no lugar da chave que protege os dados soltos.
pub enum Left {
    /// O perfil foi cifrado ao fechar, ou caiu antes de terminar de abrir: vale o arquivo cifrado.
    Nothing,
    /// O app caiu com o perfil aberto: valem os dados soltos.
    Open(Key),
    /// O mesmo, mas ela é de outro Windows, ou de antes de a senha deste ser redefinida. Os logins soltos dependem dele e
    /// não abrem mais; o arquivo cifrado abre só com a senha do perfil.
    Foreign,
}

/// A chave que ficou de uma vez em que o app caiu com o perfil aberto. Um erro não diz de que lado estão os dados: quem
/// chama não pode apagar nenhum.
pub fn left_open(dir: &Path) -> Result<Left> {
    let file = dir.join(OPEN_KEY);
    let bytes = match fs::read(&file) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Left::Nothing),
        read => read.with_context(|| t!("ler {}", file.display()))?,
    };
    if let Some(key) = secret::unprotect(&bytes).ok().and_then(|k| <[u8; 32]>::try_from(k).ok()) {
        return Ok(Left::Open(Key(key)));
    }
    // Só é de outro se a proteção deste Windows estiver respondendo.
    secret::protect(b"prova").and_then(|x| secret::unprotect(&x)).context(t!("a proteção do Windows não respondeu"))?;
    Ok(Left::Foreign)
}

/// Tira a proteção: os dados voltam a ficar soltos.
pub fn remove(dir: &Path, key: &Key) -> Result<()> {
    open(dir, key)?;
    // Nesta ordem, uma queda no meio ainda encontra os dados soltos como os que valem.
    [SEALED, OPEN_KEY].iter().try_for_each(|name| delete(&dir.join(name)))
}

fn delete(file: &Path) -> Result<()> {
    match fs::remove_file(file) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e).with_context(|| t!("apagar {}", file.display())),
        _ => Ok(()),
    }
}

/// Arquivo cifrado do perfil, para o backup.
pub fn sealed_file(dir: &Path) -> PathBuf {
    dir.join(SEALED)
}

/// Apaga tudo do perfil, cifrado ou não.
pub fn wipe(dir: &Path) -> Result<()> {
    [SEALED, OPEN_KEY].iter().try_for_each(|name| delete(&dir.join(name)))?;
    scrub(dir)
}

fn loose(dir: &Path) -> Result<Vec<PathBuf>> {
    if !dir.exists() {
        return Ok(vec![]);
    }
    let mine = |name: &str| name.starts_with("data-") || name == DOWNLOADS || FILES.contains(&name);
    Ok(fs::read_dir(dir)?.flatten().filter(|e| mine(&e.file_name().to_string_lossy())).map(|e| e.path()).collect())
}

/// Apaga os dados soltos e o que uma abertura cortada no meio já tinha decifrado.
pub fn scrub(dir: &Path) -> Result<()> {
    let half = dir.join(OPENING);
    if half.exists() {
        fs::remove_dir_all(&half).with_context(|| t!("apagar {}", half.display()))?;
    }
    clear(dir)
}

/// Apaga os dados soltos do navegador.
fn clear(dir: &Path) -> Result<()> {
    for path in loose(dir)? {
        if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) }.with_context(|| t!("apagar {}", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::Temp;

    fn key_left(dir: &Path) -> Option<Key> {
        match left_open(dir).unwrap() {
            Left::Open(key) => Some(key),
            _ => None,
        }
    }

    #[test]
    fn abertura_cortada_no_meio_nao_deixa_nada_decifrado() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let half = dir.join(OPENING).join("data-brave/Default");
        let key = Key::new().unwrap();
        for finish in [scrub as fn(&Path) -> Result<()>, wipe] {
            fs::create_dir_all(&half).unwrap();
            fs::write(half.join("Cookies"), "segredo").unwrap();
            finish(&dir).unwrap();
            assert!(!dir.join(OPENING).exists());
        }
        fs::create_dir_all(&half).unwrap();
        seal(&dir, &key).unwrap();
        assert!(!dir.join(OPENING).exists());
    }

    #[test]
    fn cifra_abre_e_se_recupera_de_uma_queda() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let put = |rel: &str, text: &str| {
            let p = dir.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        };
        put("data-brave/Default/Cookies", "segredo-do-site");
        put("data-brave/Default/Cache/x", "lixo");
        put("data-brave/Default/Service Worker/CacheStorage/x", "página");
        put("data-brave/Default/Service Worker/ScriptCache/y", "script");
        put("downloads/Cache/nota.pdf", "nota");
        secret::write_file(&dir.join("tabs.bin"), b"abas").unwrap();
        let key = Key::new().unwrap();
        let lock = key.wrap("mel1").unwrap();
        assert!(key.wrap("abc").is_err());

        trust_loose(&dir, &key).unwrap();
        // Um arquivo preso por outro programa impede de apagar, mas não de ler.
        let hold = |p: &str| std::os::windows::fs::OpenOptionsExt::share_mode(fs::OpenOptions::new().read(true), 1).open(dir.join(p)).unwrap();
        let held = hold("downloads/Cache/nota.pdf");
        for _ in 0..3 {
            assert!(seal(&dir, &key).is_err(), "o que sobrou não pode substituir o arquivo completo");
        }
        assert!(dir.join("downloads").exists() && key_left(&dir).is_none());
        drop(held);
        seal(&dir, &key).unwrap();
        // Um antivírus pode deixar por um instante a cópia do que foi apagado, como "OPEN.KEY.tmp".
        let foreign = |n: &String| n.ends_with(".tmp") && n.matches('.').count() > 1;
        let names = || { let mut v: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().into_string().unwrap()).filter(|n| !foreign(n)).collect(); v.sort(); v };
        assert_eq!(names(), [SEALED]);
        let raw = fs::read(dir.join(SEALED)).unwrap();
        assert!(!raw.windows(7).any(|w| w == b"segredo"));
        seal(&dir, &key).unwrap(); // sem dados soltos, o arquivo cifrado fica
        assert_eq!(fs::read(dir.join(SEALED)).unwrap(), raw);

        assert!(Key::unwrap(&lock, "mel2").is_err());
        let again = Key::unwrap(&lock, "mel1").unwrap();
        open(&dir, &again).unwrap();
        assert_eq!(fs::read_to_string(dir.join("data-brave/Default/Cookies")).unwrap(), "segredo-do-site");
        assert!(dir.join("downloads/Cache/nota.pdf").exists() && !dir.join("data-brave/Default/Cache").exists());
        let offline = |rel: &str| fs::read_to_string(dir.join("data-brave/Default/Service Worker").join(rel)).unwrap_or_default();
        assert_eq!([offline("CacheStorage/x"), offline("ScriptCache/y")], ["página", "script"], "sumiu o que o site guardou para uso sem internet");

        // O app caiu com o perfil aberto: o que mudou depois de abrir também precisa ser cifrado.
        put("data-brave/Default/Cookies", "mudou");
        open(&dir, &again).unwrap();
        assert_eq!(fs::read_to_string(dir.join("data-brave/Default/Cookies")).unwrap(), "mudou", "abrir de novo não volta ao arquivo antigo");
        seal(&dir, &key_left(&dir).unwrap()).unwrap();
        assert!(key_left(&dir).is_none() && names() == [SEALED]);
        remove(&dir, &again).unwrap();
        assert_eq!(fs::read_to_string(dir.join("data-brave/Default/Cookies")).unwrap(), "mudou");
        assert_eq!(names(), ["data-brave", "downloads", "tabs.bin"]);
        assert_eq!(secret::read_file(&dir.join("tabs.bin")).unwrap(), b"abas");
        fs::remove_dir_all(&dir).unwrap();
        fs::create_dir_all(&dir).unwrap();
        remove(&dir, &again).unwrap(); // um perfil que nunca abriu não tem o que decifrar
        assert!(names().is_empty());
        assert!(open(&dir, &Key::new().unwrap()).is_ok(), "sem arquivo cifrado não há o que conferir");
    }

    #[test]
    fn so_vale_o_que_ja_chegou_ao_disco() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let key = Key::new().unwrap();
        fs::create_dir_all(dir.join("data-brave/Default")).unwrap();
        // O bastante para mais de uma fila.
        for i in 0..130 {
            fs::write(dir.join(format!("data-brave/Default/{i}")), "bom").unwrap();
        }
        trust_loose(&dir, &key).unwrap();
        seal(&dir, &key).unwrap();
        let mut seen = 0;
        open_with(&dir, &key, |files| {
            seen = files.len();
            assert!(!dir.join(OPEN_KEY).exists() && files.iter().all(|f| f.starts_with(dir.join(OPENING)) && f.is_file()), "já valiam antes de gravados");
            flush(files)
        })
        .unwrap();
        assert!(seen == 130 && key_left(&dir).is_some() && dir.join("data-brave/Default/129").exists());
        seal(&dir, &key).unwrap();
        // O disco recusou: continua valendo o arquivo cifrado, e nada fica à vista.
        assert!(open_with(&dir, &key, |_| bail!("disco cheio")).is_err());
        assert!(key_left(&dir).is_none() && loose(&dir).unwrap().is_empty() && !dir.join(OPENING).exists() && sealed_file(&dir).exists());
    }

    #[test]
    fn chave_de_outro_windows_devolve_a_vez_ao_arquivo_cifrado() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let (key, file) = (Key::new().unwrap(), dir.join("data-brave/Default/Cookies"));
        let read = || fs::read_to_string(&file).unwrap();
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "do fechamento").unwrap();
        // Sem arquivo cifrado, os dados soltos são tudo o que há.
        fs::write(dir.join(OPEN_KEY), "de outro windows").unwrap();
        assert!(!open(&dir, &key).unwrap() && read() == "do fechamento");
        seal(&dir, &key).unwrap();
        open(&dir, &key).unwrap();
        fs::write(&file, "da sessão que caiu").unwrap();
        fs::write(dir.join(OPEN_KEY), "de outro windows").unwrap();
        // Com ele danificado, também.
        let good = fs::read(sealed_file(&dir)).unwrap();
        fs::write(sealed_file(&dir), &good[..good.len() - 1]).unwrap();
        assert!(open(&dir, &key).is_err() && read() == "da sessão que caiu");
        fs::write(sealed_file(&dir), &good).unwrap();
        // Uma chave que não pôde ser lida agora pode ser a deste Windows.
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(fs::OpenOptions::new().read(true), 0).open(dir.join(OPEN_KEY)).unwrap();
        assert!(left_open(&dir).is_err() && open(&dir, &key).is_err() && read() == "da sessão que caiu");
        drop(held);
        assert!(open(&dir, &key).unwrap() && read() == "do fechamento");
        // E o fechamento seguinte cifra o que voltou, não uma pasta em branco.
        seal(&dir, &key).unwrap();
        open(&dir, &key).unwrap();
        assert_eq!(read(), "do fechamento");
    }

    /// O antivírus tirou um arquivo logo depois de gravado: os outros voltam. Se a pasta toda sumiu, foi o disco.
    #[test]
    fn arquivo_tirado_pelo_antivirus() {
        let dir = std::env::temp_dir().join(format!("colmeia-tirado-{}", crate::model::new_id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("fica"), "x").unwrap();
        let (stays, gone) = (dir.join("fica"), dir.join("some"));
        assert_eq!(flush_left(&[stays.clone(), gone.clone()]).unwrap(), std::slice::from_ref(&gone));
        assert!(flush(std::slice::from_ref(&stays)).is_ok() && flush(&[stays, gone.clone()]).unwrap_err().to_string().contains("some"));
        fs::remove_dir_all(&dir).unwrap();
        assert!(flush_left(&[gone]).is_err());
    }

    /// Fora do pacote, ele era apagado junto com os outros, e o login se perdia.
    #[test]
    fn arquivo_que_nao_deu_para_ler_nao_e_apagado_ao_cifrar() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let (key, file, other) = (Key::new().unwrap(), dir.join("data-brave/Default/Cookies"), dir.join("data-brave/Default/History"));
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "segredo").unwrap();
        fs::write(&other, "visitas").unwrap();
        trust_loose(&dir, &key).unwrap();
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(fs::OpenOptions::new().read(true), 0).open(&file).unwrap();
        let refused = seal(&dir, &key).unwrap_err();
        assert!(!sealed_file(&dir).exists() && !dir.join("sealed.part").exists() && key_left(&dir).is_some() && other.exists(), "valeria o pacote sem o login");
        assert!(refused.to_string().contains("não puderam ser lidos"), "{refused:#}");
        drop(held);
        seal(&dir, &key).unwrap();
        assert!(!file.exists());
        open(&dir, &key).unwrap();
        assert_eq!([&file, &other].map(|f| fs::read_to_string(f).unwrap()), ["segredo", "visitas"]);
    }
}
