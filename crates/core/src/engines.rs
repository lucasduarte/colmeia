//! Motores: navegadores detectados no Windows, versões baixadas e executáveis apontados pelo usuário.

use crate::{firefox, model::*, store::Store, bail, ensure, t};
use anyhow::{Context, Result};
use futures_util::StreamExt;
use serde_json::Value;
use std::{
    collections::BTreeSet,
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    sync::Mutex,
    time::Duration,
};
use windows::{
    core::{w, PCWSTR},
    Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW, VS_FIXEDFILEINFO},
};

const CFT_VERSIONS: &str =
    "https://googlechromelabs.github.io/chrome-for-testing/latest-versions-per-milestone-with-downloads.json";
const CFT_STABLE: &str = "https://googlechromelabs.github.io/chrome-for-testing/last-known-good-versions-with-downloads.json";
const CFT_FILES: &str = "https://storage.googleapis.com/chrome-for-testing-public/";
const LIGHT_EXE: &str = "chrome-headless-shell.exe";
/// Entre uma tentativa e outra de apagar um motor.
const RETRY: Duration = Duration::from_millis(if cfg!(test) { 5 } else { 200 });

pub fn detect_system() -> Vec<Engine> {
    let candidates = [
        ("chrome", "Google Chrome", EngineKind::Chrome, r"Google\Chrome\Application\chrome.exe"),
        ("edge", "Microsoft Edge", EngineKind::Edge, r"Microsoft\Edge\Application\msedge.exe"),
        ("brave", "Brave", EngineKind::Brave, r"BraveSoftware\Brave-Browser\Application\brave.exe"),
        ("chromium", "Chromium", EngineKind::Chromium, r"Chromium\Application\chrome.exe"),
    ];
    let roots: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
        .iter()
        .filter_map(|v| std::env::var_os(v).map(PathBuf::from))
        .collect();
    candidates
        .into_iter()
        .filter_map(|(id, name, kind, rel)| {
            let path = roots.iter().map(|r| r.join(rel)).find(|p| p.is_file())?;
            Some(Engine {
                id: id.into(),
                name: name.into(),
                kind,
                version: file_version(&path).unwrap_or_default(),
                path: path.to_string_lossy().into_owned(),
                origin: "system".into(),
            })
        })
        .collect()
}

/// Os baixados e os próprios. O nome do leve foi gravado na língua do dia em que ele foi baixado, e sai na de agora.
fn added(store: &Store) -> Result<Vec<Engine>> {
    let mut all = store.added_engines()?;
    all.iter_mut().filter(|e| e.kind == EngineKind::Light && e.origin == "downloaded").for_each(|e| e.name = t!("Motor leve"));
    Ok(all)
}

pub fn list(store: &Store) -> Result<Vec<Engine>> {
    let mut all = detect_system();
    all.extend(added(store)?);
    Ok(all)
}

/// Motor do perfil; sem escolha, o padrão das configurações; sem padrão, o melhor disponível.
pub fn resolve(store: &Store, wanted: Option<&str>) -> Result<Engine> {
    let all = list(store)?;
    let default = store.settings()?.default_engine_id;
    if let Some(id) = wanted.or(default.as_deref()) {
        let engine = all.iter().find(|e| e.id == id);
        // O padrão pode ter vindo no backup de outro computador; o do perfil é uma escolha, e não se troca sozinho.
        if wanted.is_some() || engine.is_some_and(|e| Path::new(&e.path).is_file()) {
            let engine = engine.with_context(|| t!("o motor \"{id}\" não está instalado neste computador; escolha outro no perfil"))?;
            let hint = if engine.origin == "downloaded" { t!("baixe de novo em Motores") } else { t!("aponte o arquivo de novo em Motores") };
            ensure!(Path::new(&engine.path).is_file(), "o motor {} não está neste computador: {hint}", engine.name);
            return Ok(engine.clone());
        }
    }
    // Chrome por último: é o único que limita extensões.
    let rank = |e: &Engine| match e.kind {
        EngineKind::Brave => 0,
        EngineKind::Chromium => 1,
        EngineKind::Edge => 2,
        EngineKind::Chrome => 3,
        // Outra família: só para quem o escolhe.
        EngineKind::Firefox => 4,
        EngineKind::Light => 5,
    };
    let usable = |e: &Engine| e.kind != EngineKind::Light && Path::new(&e.path).is_file();
    all.into_iter().filter(usable).min_by_key(rank).context(t!("nenhum navegador compatível encontrado; instale ou baixe um em Motores"))
}

/// O motor sem janela, para tarefas. O mais novo, se houver mais de um.
pub fn light(store: &Store) -> Result<Engine> {
    let number = |e: &Engine| e.version.split('.').map(|n| n.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
    let all = added(store)?.into_iter().filter(|e| e.kind == EngineKind::Light && Path::new(&e.path).is_file());
    all.max_by_key(number).context(t!("o motor leve não está neste computador; baixe em Motores"))
}

/// Os que o app já teve e cujos arquivos não estão aqui, como logo depois de restaurar um backup.
pub fn missing(store: &Store) -> Result<Vec<Engine>> {
    Ok(added(store)?.into_iter().filter(|e| !Path::new(&e.path).is_file()).collect())
}

/// Registra os motores de um backup. Os arquivos deles não vêm: os baixados pelo app são baixados de novo.
/// `used` são os escolhidos nos perfis, porque os backups antigos não têm a lista.
pub fn adopt<'a>(store: &Store, engines: &[Engine], used: impl Iterator<Item = &'a str>) -> Result<()> {
    let base = store.dir().join("engines");
    let here = |id: &str| -> Result<bool> { Ok(list(store)?.iter().any(|e| e.id == id)) };
    for e in engines {
        let path = match e.origin.as_str() {
            "downloaded" => {
                let mark = format!(r"\engines\{}\", e.id);
                let Some((_, inside)) = e.path.split_once(&mark).filter(|(_, rest)| safe(&e.id) && !rest.contains("..")) else { continue };
                base.join(&e.id).join(inside).to_string_lossy().into_owned()
            }
            // Só de um disco deste computador.
            "custom" if e.path.as_bytes().get(1..3) == Some(br":\".as_slice()) => e.path.clone(),
            _ => continue,
        };
        if !here(&e.id)? {
            store.save_engine(&Engine { path, ..e.clone() })?;
        }
    }
    for id in used {
        let Some((family, version)) = id.split_once('-').filter(|_| safe(id)) else { continue };
        if here(id)? {
            continue;
        }
        match family {
            "cft" => drop(save(store, id.into(), cft_name(version), EngineKind::Chromium, &base.join(id).join(r"chrome-win64\chrome.exe"), version.into(), "downloaded")?),
            "camoucat" => drop(save(store, id.into(), firefox::NAME.into(), EngineKind::Firefox, &base.join(id).join(firefox::EXE), version.into(), "downloaded")?),
            _ => {}
        }
    }
    Ok(())
}

fn safe(id: &str) -> bool {
    id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') && !id.contains("..")
}

/// Baixa de novo um motor que não está neste computador. O Firefox pode vir em outra versão, a que este
/// app conhece, e aí os perfis passam para ela.
pub async fn fetch_again(store: &Store, engine: &Engine, progress: impl Fn(u64, u64)) -> Result<Engine> {
    let version = &engine.version;
    let new = match engine.kind {
        EngineKind::Firefox => firefox::download(store, progress).await?,
        EngineKind::Light => download_light(store, version, &file_url(version, "chrome-headless-shell")?, progress).await?,
        _ => download(store, version, &file_url(version, "chrome")?, progress).await?,
    };
    if new.id != engine.id {
        store.edit_profiles(|p| p.engine_id.as_ref() == Some(&engine.id) && p.engine_id.replace(new.id.clone()).is_some())?;
        store.edit_settings(|s| {
            if s.default_engine_id.as_ref() == Some(&engine.id) {
                s.default_engine_id = Some(new.id.clone());
            }
            Ok(())
        })?;
        store.delete_engine(&engine.id)?;
    }
    Ok(new)
}

fn file_url(version: &str, package: &str) -> Result<String> {
    ensure!(!version.is_empty() && version.chars().all(|c| c.is_ascii_digit() || c == '.'), "versão inválida: {version}");
    Ok(format!("{CFT_FILES}{version}/win64/{package}-win64.zip"))
}

pub fn add_custom(store: &Store, name: &str, path: &str) -> Result<Engine> {
    let exe = Path::new(path);
    let (kind, version) = identify(exe)?;
    let name = match name.trim() {
        "" if kind == EngineKind::Firefox => firefox::NAME.into(),
        "" => format!("{} {version}", exe.file_stem().unwrap_or_default().to_string_lossy()),
        name => name.to_string(),
    };
    save(store, new_id(), name, kind, exe, version, "custom")
}

/// Diz onde está agora o executável de um motor próprio. Os perfis que o usam seguem com ele.
pub fn point(store: &Store, id: &str, path: &str) -> Result<Engine> {
    let old = store.added_engines()?.into_iter().find(|e| e.id == id && e.origin == "custom").context(t!("motor não encontrado"))?;
    let (kind, version) = identify(Path::new(path))?;
    // Os dados de cada perfil ficam numa pasta por tipo de motor.
    ensure!(kind == old.kind, "esse arquivo é de outro tipo de navegador; para usá-lo, adicione como um motor novo");
    save(store, old.id, old.name, kind, Path::new(path), version, "custom")
}

fn identify(exe: &Path) -> Result<(EngineKind, String)> {
    let path = exe.to_string_lossy();
    ensure!(exe.is_file() && exe.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")), "escolha um arquivo .exe");
    let file = exe.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
    ensure!(!file.contains("firefox"), "o Firefox comum se declara automatizado para os sites; use o Camoucat, que é o mesmo motor sem isso");
    let kind = match file.as_str() {
        LIGHT_EXE => EngineKind::Light,
        "msedge.exe" => EngineKind::Edge,
        "brave.exe" => EngineKind::Brave,
        firefox::EXE => EngineKind::Firefox,
        // O Chrome oficial e o Chromium usam o mesmo nome de arquivo; a pasta de instalação diferencia.
        "chrome.exe" if path.to_lowercase().contains(r"google\chrome") => EngineKind::Chrome,
        _ => EngineKind::Chromium,
    };
    Ok((kind, file_version(exe).unwrap_or_default()))
}

pub(crate) fn save(store: &Store, id: String, name: String, kind: EngineKind, path: &Path, version: String, origin: &str) -> Result<Engine> {
    let engine = Engine { id, name, kind, path: path.to_string_lossy().into_owned(), version, origin: origin.into() };
    store.save_engine(&engine)?;
    Ok(engine)
}

pub async fn remove(store: &Store, id: &str) -> Result<()> {
    let engine = store.added_engines()?.into_iter().find(|e| e.id == id).context(t!("motor não encontrado"))?;
    if engine.origin == "downloaded" {
        discard(&store.dir().join("engines").join(id)).await?;
        if engine.kind == EngineKind::Firefox {
            crate::firefox::forget(&engine.path);
        }
    }
    store.delete_engine(id)
}

/// Apaga a pasta de um motor. Em uso, ela fica inteira: apagar metade deixaria um navegador quebrado.
pub(crate) async fn discard(dir: &Path) -> Result<()> {
    let old = dir.with_extension("old");
    let _ = std::fs::remove_dir_all(&old);
    for _ in 0..20 {
        if !dir.exists() {
            return Ok(());
        }
        // O Windows só deixa mudar o nome se nada lá dentro estiver aberto. Recém-fechado, o navegador
        // ainda segura os arquivos por um instante.
        if std::fs::rename(dir, &old).is_ok() {
            return tokio::task::spawn_blocking(move || std::fs::remove_dir_all(old)).await?.context(t!("apagar o motor antigo"));
        }
        tokio::time::sleep(RETRY).await;
    }
    bail!("feche os perfis que usam este motor e tente de novo")
}

/// Pastas dos motores que estão sendo baixados agora.
static BUSY: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// A vez de baixar um motor. Dois downloads iguais escreveriam por cima um do outro.
pub(crate) struct Reserved(PathBuf);

impl Drop for Reserved {
    fn drop(&mut self) {
        BUSY.lock().unwrap().remove(&self.0);
    }
}

pub(crate) fn reserve(dir: &Path) -> Result<Reserved> {
    ensure!(BUSY.lock().unwrap().insert(dir.to_path_buf()), "este motor já está sendo baixado");
    Ok(Reserved(dir.to_path_buf()))
}

/// Versões do Chrome for Testing disponíveis para baixar: (versão, url), da mais nova para a mais antiga.
pub async fn downloadable() -> Result<Vec<(String, String)>> {
    let json: Value = reqwest::get(CFT_VERSIONS).await?.error_for_status()?.json().await?;
    Ok(parse_downloadable(&json))
}

fn parse_downloadable(json: &Value) -> Vec<(String, String)> {
    let mut found: Vec<(u32, String, String)> = json["milestones"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(major, m)| {
            let url = m["downloads"]["chrome"].as_array()?.iter().find(|d| d["platform"] == "win64")?["url"].as_str()?;
            Some((major.parse().ok()?, m["version"].as_str()?.to_string(), url.to_string()))
        })
        .collect();
    found.sort_by_key(|v| std::cmp::Reverse(v.0));
    found.into_iter().map(|(_, v, u)| (v, u)).collect()
}

/// A versão estável do motor leve: (versão, url).
pub async fn light_version() -> Result<(String, String)> {
    let json: Value = reqwest::get(CFT_STABLE).await?.error_for_status()?.json().await?;
    parse_light(&json).context(t!("o Google não publicou o motor leve para Windows"))
}

fn parse_light(json: &Value) -> Option<(String, String)> {
    let stable = &json["channels"]["Stable"];
    let url = stable["downloads"]["chrome-headless-shell"].as_array()?.iter().find(|d| d["platform"] == "win64")?["url"].as_str()?;
    Some((stable["version"].as_str()?.into(), url.into()))
}

fn cft_name(version: &str) -> String {
    format!("Chrome for Testing {}", version.split('.').next().unwrap_or(version))
}

/// Baixa e extrai uma versão. `progress` recebe (bytes baixados, total).
pub async fn download(store: &Store, version: &str, url: &str, progress: impl Fn(u64, u64)) -> Result<Engine> {
    install_from(store, format!("cft-{version}"), cft_name(version), EngineKind::Chromium, "chrome.exe", version, url, progress).await
}

/// Baixa o motor leve e tira os anteriores: nenhum perfil aponta para uma versão dele.
pub async fn download_light(store: &Store, version: &str, url: &str, progress: impl Fn(u64, u64)) -> Result<Engine> {
    let new = install_from(store, format!("leve-{version}"), t!("Motor leve"), EngineKind::Light, LIGHT_EXE, version, url, progress).await?;
    for old in store.added_engines()?.into_iter().filter(|e| e.kind == EngineKind::Light && e.origin == "downloaded" && e.id != new.id) {
        // Em uso, ele fica para a próxima vez; quem abre escolhe o mais novo.
        if let Err(e) = remove(store, &old.id).await {
            tracing::debug!("motor leve antigo: {e:#}");
        }
    }
    Ok(new)
}

#[allow(clippy::too_many_arguments)]
async fn install_from(
    store: &Store, id: String, name: String, kind: EngineKind, exe: &str, version: &str, url: &str, progress: impl Fn(u64, u64),
) -> Result<Engine> {
    ensure!(url.starts_with(CFT_FILES) && safe(&id), "origem de download não reconhecida");
    let base = store.dir().join("engines");
    let _mine = reserve(&base.join(&id))?;
    let zip_path = base.join(format!("{id}.zip.part"));
    let staging = base.join(format!("{id}.part"));
    let result = async {
        let resp = reqwest::get(url).await?.error_for_status()?;
        let total = resp.content_length().unwrap_or(0);
        let mut file = tokio::fs::File::create(&zip_path).await?;
        let mut stream = resp.bytes_stream();
        let mut done = 0u64;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            tokio::io::AsyncWriteExt::write_all(&mut file, &chunk).await?;
            done += chunk.len() as u64;
            progress(done, total);
        }
        tokio::io::AsyncWriteExt::flush(&mut file).await?;
        drop(file);
        if total > 0 && done != total {
            bail!("download incompleto");
        }
        let (zip2, staging2) = (zip_path.clone(), staging.clone());
        tokio::task::spawn_blocking(move || crate::extensions::unzip(std::fs::File::open(zip2)?, &staging2)).await??;
        let final_dir = base.join(&id);
        discard(&final_dir).await?;
        std::fs::rename(&staging, &final_dir)?;
        walkdir::WalkDir::new(&final_dir)
            .max_depth(2)
            .into_iter()
            .flatten()
            .find(|e| e.file_name() == exe)
            .map(|e| e.into_path())
            .with_context(|| t!("o pacote baixado não contém {exe}"))
    }
    .await;
    let _ = std::fs::remove_file(&zip_path);
    let _ = std::fs::remove_dir_all(&staging);
    save(store, id, name, kind, &result?, version.into(), "downloaded")
}

pub(crate) fn file_version(path: &Path) -> Option<String> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let name = PCWSTR(wide.as_ptr());
    // SAFETY: `buf` tem o tamanho pedido pela API e `info` aponta para dentro dele enquanto é lido.
    unsafe {
        let size = GetFileVersionInfoSizeW(name, None);
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u8; size as usize];
        GetFileVersionInfoW(name, None, size, buf.as_mut_ptr() as _).ok()?;
        let mut info = std::ptr::null_mut();
        let mut len = 0u32;
        if !VerQueryValueW(buf.as_ptr() as _, w!("\\"), &mut info, &mut len).as_bool() || info.is_null() {
            return None;
        }
        let v = std::ptr::read_unaligned(info as *const VS_FIXEDFILEINFO);
        Some(format!(
            "{}.{}.{}.{}",
            v.dwFileVersionMS >> 16,
            v.dwFileVersionMS & 0xffff,
            v.dwFileVersionLS >> 16,
            v.dwFileVersionLS & 0xffff
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::Temp;

    #[test]
    fn le_lista_de_versoes() {
        let json = serde_json::json!({"milestones": {
            "120": {"version": "120.0.1", "downloads": {"chrome": [{"platform": "win64", "url": "u120"}]}},
            "159": {"version": "159.0.2", "downloads": {"chrome": [{"platform": "linux64", "url": "x"}, {"platform": "win64", "url": "u159"}]}},
            "90": {"version": "90.0.0", "downloads": {}}
        }});
        assert_eq!(parse_downloadable(&json), vec![("159.0.2".into(), "u159".into()), ("120.0.1".into(), "u120".into())]);
    }

    #[test]
    fn le_a_versao_do_motor_leve() {
        let json = serde_json::json!({"channels": {"Stable": {"version": "159.0.2", "downloads": {"chrome-headless-shell": [{"platform": "linux64", "url": "x"}, {"platform": "win64", "url": "u"}]}}}});
        assert_eq!(parse_light(&json), Some(("159.0.2".into(), "u".into())));
        assert!(parse_light(&serde_json::json!({})).is_none());
        assert_eq!(file_url("159.0.2", "chrome").unwrap(), "https://storage.googleapis.com/chrome-for-testing-public/159.0.2/win64/chrome-win64.zip");
        assert!(file_url("../x", "chrome").is_err() && file_url("", "chrome").is_err());
    }

    /// Motores vindos de um backup: o caminho passa para a pasta deste computador, e nada escapa dela.
    #[test]
    fn adota_os_motores_de_outro_computador() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let store = Store::open(&dir).unwrap();
        let e = |id: &str, kind, path: &str, origin: &str| Engine { id: id.into(), name: id.into(), kind, path: path.into(), version: "1".into(), origin: origin.into() };
        let from = [
            e("leve-1", EngineKind::Light, r"D:\Ana\Colmeia\engines\leve-1\chrome-headless-shell-win64\chrome-headless-shell.exe", "downloaded"),
            e("mau-1", EngineKind::Chromium, r"D:\Ana\Colmeia\engines\mau-1\..\..\x.exe", "downloaded"),
            e("rede", EngineKind::Chromium, r"\\servidor\pasta\chrome.exe", "custom"),
            e("meu", EngineKind::Chromium, r"D:\Thorium\thorium.exe", "custom"),
        ];
        adopt(&store, &from, ["cft-150.0.1", "camoucat-9", "brave", "cft-..", "outro-1"].into_iter()).unwrap();
        let mut got: Vec<_> = store.added_engines().unwrap().into_iter().map(|e| (e.id, e.path.replace(dir.to_str().unwrap(), "@"))).collect();
        got.sort();
        let want = [
            ("camoucat-9", format!(r"@\engines\camoucat-9\{}", firefox::EXE)), ("cft-150.0.1", r"@\engines\cft-150.0.1\chrome-win64\chrome.exe".into()),
            ("leve-1", r"@\engines\leve-1\chrome-headless-shell-win64\chrome-headless-shell.exe".into()), ("meu", r"D:\Thorium\thorium.exe".into()),
        ];
        assert_eq!(got, want.map(|(a, b)| (a.to_string(), b)));
        let gone = missing(&store).unwrap();
        assert_eq!(gone.len(), 4);
        assert_eq!(gone.iter().find(|e| e.id == "leve-1").unwrap().name, "Motor leve", "o nome veio da língua do outro computador");
        assert!(resolve(&store, Some("cft-150.0.1")).unwrap_err().to_string().contains("baixe de novo em Motores"));
        assert!(light(&store).is_err());
    }

    /// O segundo pedido é recusado antes de tocar nos arquivos do primeiro, e a vez volta quando ele acaba.
    #[test]
    fn um_download_por_motor_de_cada_vez() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let store = Store::open(&dir).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let base = store.dir().join("engines");
        std::fs::create_dir_all(&base).unwrap();
        let (url, camoucat) = (file_url("1", "chrome").unwrap(), format!("camoucat-{}", firefox::OFFER.version));
        let parts = ["cft-1", &camoucat].map(|id| base.join(format!("{id}.zip.part")));
        parts.iter().for_each(|p| std::fs::write(p, "metade").unwrap());
        let first = (reserve(&base.join("cft-1")).unwrap(), reserve(&base.join(&camoucat)).unwrap());
        for second in [rt.block_on(download(&store, "1", &url, |_, _| {})), rt.block_on(firefox::download(&store, |_, _| {}))] {
            assert_eq!(second.unwrap_err().to_string(), "este motor já está sendo baixado");
        }
        assert!(parts.iter().all(|p| std::fs::read_to_string(p).unwrap() == "metade"), "o segundo pedido mexeu no arquivo do primeiro");
        drop(first);
        assert!(reserve(&base.join("cft-1")).is_ok() && reserve(&base.join(&camoucat)).is_ok());
    }

    #[test]
    fn recusa_download_de_outra_origem() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let store = Store::open(&dir).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        assert!(rt.block_on(download(&store, "1", "https://exemplo.com/a.zip", |_, _| {})).is_err());
    }

    /// Apagar direto levava os arquivos livres e parava no que estava em uso: o navegador não abria mais.
    #[test]
    fn motor_em_uso_fica_inteiro() {
        let temp = Temp::new();
        let base = temp.0.clone();
        let dir = base.join("cft-1");
        std::fs::create_dir_all(&dir).unwrap();
        for n in ["a.txt", "b.dll"] {
            std::fs::write(dir.join(n), n).unwrap();
        }
        // 1 deixa os outros lerem, mas não apagarem, como o Windows faz com um programa aberto.
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(std::fs::File::options().read(true), 1).open(dir.join("b.dll")).unwrap();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let told = rt.block_on(discard(&dir)).err().map(|e| e.to_string()).unwrap_or_default();
        assert!(told.contains("feche os perfis que usam este motor"), "{told}");
        assert!(["a.txt", "b.dll"].iter().all(|n| std::fs::read_to_string(dir.join(n)).is_ok_and(|t| t == *n)), "sobrou um motor pela metade");
        drop(held);
        rt.block_on(discard(&dir)).unwrap();
        assert_eq!(std::fs::read_dir(&base).unwrap().count(), 0);
    }

    /// Nascia outro motor, e os perfis continuavam no que não existia mais.
    #[test]
    fn apontar_o_arquivo_conserta_o_mesmo_motor() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let store = Store::open(&dir).unwrap();
        let exe = |name: &str| {
            let file = dir.join(name);
            std::fs::write(&file, b"").unwrap();
            file.to_string_lossy().into_owned()
        };
        let (old, new, other) = (exe("thorium.exe"), exe("novo.exe"), exe("brave.exe"));
        let made = add_custom(&store, "Meu", &old).unwrap();
        std::fs::remove_file(&old).unwrap();
        assert_eq!(missing(&store).unwrap(), [made.clone()]);
        assert!(resolve(&store, Some(&made.id)).unwrap_err().to_string().contains("aponte o arquivo de novo"));
        assert!(point(&store, &made.id, &other).unwrap_err().to_string().contains("outro tipo de navegador"));
        let fixed = point(&store, &made.id, &new).unwrap();
        assert_eq!(fixed, Engine { path: new.clone(), ..made.clone() });
        assert!(store.added_engines().unwrap() == [fixed.clone()] && missing(&store).unwrap().is_empty());
        assert_eq!(resolve(&store, Some(&made.id)).unwrap(), fixed);
        save(&store, "cft-1".into(), "C".into(), EngineKind::Chromium, Path::new(&old), "1".into(), "downloaded").unwrap();
        for id in ["cft-1", "nada"] {
            assert_eq!(point(&store, id, &new).unwrap_err().to_string(), "motor não encontrado", "{id}");
        }
    }
}
