//! Camoucat: o Firefox preparado para perfis separados. Aqui ficam o download, as preferências e a
//! identidade; `bidi` cuida do controle dele aberto.

use crate::{engines, extensions, fingerprint::Resolved, model::*, secret, store::Store, ensure, t};
use anyhow::{Context, Result};
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    ffi::OsString,
    fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::Path,
};
use windows::{
    core::{HSTRING, PWSTR},
    Win32::{Foundation::WIN32_ERROR, System::Registry::*},
};

pub const EXE: &str = "camoucat.exe";
const VERSION: &str = "159.0-beta.52";
const URL: &str = "https://github.com/daijro/camoucat/releases/download/v159.0-beta.52/camoucat-159.0-beta.52-win.x86_64.zip";
/// Do conteúdo extraído: nome e bytes de cada arquivo, em ordem alfabética.
const CONTENT: &str = "586eb406db3034660989a9119cbd8dedacd47b7d45b8e9002dc00ee05dd65f78";
/// Quanto será baixado, para mostrar antes.
const SIZE: u64 = 178_200_000;

#[derive(Debug, Clone, Serialize)]
pub struct Offer {
    pub version: &'static str,
    pub size: u64,
}

pub const OFFER: Offer = Offer { version: VERSION, size: SIZE };

/// As fontes são 90% do pacote e só servem para fingir outro sistema; os perfis usam as do Windows.
fn wanted(name: &str) -> bool {
    !name.starts_with("fonts/") && !name.starts_with("addons/")
}

// Download -------------------------------------------------------------------

/// Um arquivo remoto do qual só alguns trechos foram baixados.
struct Parts {
    file: fs::File,
    len: u64,
    pos: u64,
    /// Começo no original, tamanho e posição no arquivo local.
    parts: Vec<(u64, u64, u64)>,
}

impl Read for Parts {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos >= self.len {
            return Ok(0);
        }
        let part = self.parts.iter().find(|(start, len, _)| (*start..start + len).contains(&self.pos));
        let (start, len, at) = *part.ok_or_else(|| io::Error::other(t!("trecho não baixado")))?;
        let inside = self.pos - start;
        self.file.seek(SeekFrom::Start(at + inside))?;
        let max = buf.len().min((len - inside) as usize);
        let n = self.file.read(&mut buf[..max])?;
        self.pos += n as u64;
        Ok(n)
    }
}

impl Seek for Parts {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let pos = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.pos.checked_add_signed(n),
        };
        self.pos = pos.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, t!("posição inválida")))?;
        Ok(self.pos)
    }
}

/// Trechos do pacote que contêm os arquivos escolhidos: começo e tamanho. Só com o fim dele, onde fica o
/// índice: a biblioteca de zip precisaria do pacote todo para dizer onde cada arquivo começa.
fn ranges(tail: &[u8], total: u64) -> Option<Vec<(u64, u64)>> {
    let number = |at: usize, size: usize| Some(tail.get(at..at + size)?.iter().rev().fold(0u64, |n, b| n << 8 | u64::from(*b)));
    let end = tail.windows(4).rposition(|w| w == b"PK\x05\x06")?;
    let (count, index) = (number(end + 10, 2)?, number(end + 16, 4)?);
    let mut at = usize::try_from(index.checked_sub(total - tail.len() as u64)?).ok()?;
    let mut all = vec![];
    for _ in 0..count {
        let name = tail.get(at + 46..at + 46 + number(at + 28, 2)? as usize)?;
        all.push((number(at + 42, 4)?, wanted(std::str::from_utf8(name).ok()?)));
        at += 46 + name.len() + (number(at + 30, 2)? + number(at + 32, 2)?) as usize;
    }
    all.sort_unstable();
    let ends = all.iter().skip(1).map(|(start, _)| *start).chain([index]);
    let mut out: Vec<(u64, u64)> = vec![];
    for ((start, wanted), end) in all.iter().zip(ends) {
        if !wanted {
            continue;
        }
        match out.last_mut() {
            Some((from, len)) if *from + *len == *start => *len = end - *from,
            _ => out.push((*start, end - start)),
        }
    }
    Some(out)
}

/// Baixa e instala. `progress` recebe (bytes baixados, total).
pub async fn download(store: &Store, progress: impl Fn(u64, u64)) -> Result<Engine> {
    let id = format!("camoucat-{VERSION}");
    let base = store.dir().join("engines");
    fs::create_dir_all(&base)?;
    let _mine = engines::reserve(&base.join(&id))?;
    let part = base.join(format!("{id}.zip.part"));
    let staging = base.join(format!("{id}.part"));
    let _ = fs::remove_dir_all(&staging);
    let result = async {
        let parts = fetch(&reqwest::Client::new(), URL, &part, &progress).await?;
        let dest = staging.clone();
        tokio::task::spawn_blocking(move || {
            extensions::unzip_some(parts, &dest, wanted)?;
            ensure!(digest(&dest)? == CONTENT, "o download chegou diferente do publicado; tente de novo");
            anyhow::Ok(())
        })
        .await??;
        let dest = base.join(&id);
        engines::discard(&dest).await?;
        fs::rename(&staging, &dest)?;
        anyhow::Ok(dest.join(EXE))
    }
    .await;
    let _ = fs::remove_file(&part);
    let _ = fs::remove_dir_all(&staging);
    engines::save(store, id, NAME.into(), EngineKind::Firefox, &result?, VERSION.into(), "downloaded")
}

pub const NAME: &str = "Firefox";

async fn fetch(http: &reqwest::Client, url: &str, path: &Path, progress: &impl Fn(u64, u64)) -> Result<Parts> {
    // O endereço final é enorme e muda a cada pedido; no erro só atrapalha.
    let bare = reqwest::Error::without_url;
    let get = |start: u64, len: u64| {
        let ask = http.get(url).header("Range", format!("bytes={start}-{}", start + len - 1)).send();
        async move {
            let r = ask.await.and_then(|r| r.error_for_status()).map_err(bare)?;
            ensure!(r.status() == 206, "o servidor não aceitou baixar só uma parte do arquivo");
            anyhow::Ok(r)
        }
    };
    let r = get(0, 1).await?;
    let sizes = r.headers().get("Content-Range").and_then(|v| v.to_str().ok()).and_then(|v| v.split_once('/'));
    let len: u64 = sizes.and_then(|(_, total)| total.parse().ok()).context(t!("o servidor não informou o tamanho do arquivo"))?;
    // O índice do pacote fica no fim.
    let from = len.saturating_sub(1 << 20);
    let tail = get(from, len - from).await?.bytes().await.map_err(bare)?;
    let mut file = fs::File::options().read(true).write(true).create(true).truncate(true).open(path)?;
    file.write_all(&tail)?;
    let mut local = tail.len() as u64;
    ensure!(local == len - from, "download incompleto");
    let mut parts = vec![(from, local, 0)];
    let need = ranges(&tail, len).context(t!("o pacote do Firefox está em um formato inesperado"))?;
    let total: u64 = need.iter().map(|(_, len)| len).sum();
    let mut done = 0;
    for (start, len) in need {
        let mut stream = get(start, len).await?.bytes_stream();
        let mut got = 0;
        while let Some(chunk) = stream.next().await {
            let chunk = chunk?;
            file.write_all(&chunk)?;
            got += chunk.len() as u64;
            progress(done + got, total);
        }
        ensure!(got == len, "download incompleto");
        parts.push((start, len, local));
        local += len;
        done += len;
    }
    Ok(Parts { file, len, pos: 0, parts })
}

fn digest(dir: &Path) -> Result<String> {
    let mut files = vec![];
    for e in walkdir::WalkDir::new(dir) {
        let e = e?;
        if e.file_type().is_file() {
            files.push((e.path().strip_prefix(dir)?.to_string_lossy().replace('\\', "/"), e.into_path()));
        }
    }
    files.sort_unstable();
    let mut hash = Sha256::new();
    for (name, path) in files {
        hash.update(name.as_bytes());
        hash.update([0]);
        hash.update(fs::read(path)?);
    }
    Ok(hash.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

// Abertura -------------------------------------------------------------------

/// Preferências que só valem em alguns casos. As da abertura anterior saem antes, senão ficariam para sempre.
const OPTIONAL: [&str; 10] = [
    "intl.accept_languages", "intl.locale.requested", "network.proxy.http", "network.proxy.http_port", "network.proxy.ssl", "network.proxy.ssl_port",
    "network.trr.mode", "network.dns.disabled", "network.proxy.failover_direct", "network.proxy.allow_bypass",
];

fn prefs(p: &Profile, r: &Resolved, downloads: &Path, proxy_port: Option<u16>) -> Vec<(&'static str, Value)> {
    let only_proxied = r.webrtc != WebRtc::Real && p.proxy_id.is_some();
    let mut all = vec![
        // O controle remoto traria um conjunto de testes, que libera pop-ups e afrouxa a segurança.
        ("remote.prefs.recommended", json!(false)),
        ("remote.events.async.enabled", json!(false)),
        // Teclas e cliques valem assim que a página existe, e em janelas fora de foco.
        ("dom.input_events.security.minNumTicks", json!(0)),
        ("dom.input_events.security.minTimeElapsedInMS", json!(0)),
        ("focusmanager.testmode", json!(true)),
        // Uma janela atrás de outra continua ativa.
        ("widget.windows.window_occlusion_tracking.enabled", json!(false)),
        ("dom.ipc.processPriorityManager.enabled", json!(false)),
        ("threads.lower_mainthread_priority_in_background.enabled", json!(false)),
        ("browser.tabs.unloadOnLowMemory", json!(false)),
        // Quem reabre as abas é este app.
        ("browser.startup.page", json!(0)),
        ("browser.sessionstore.resume_session_once", json!(false)),
        ("browser.sessionstore.resume_from_crash", json!(false)),
        ("toolkit.startup.max_resumed_crashes", json!(-1)),
        ("browser.tabs.warnOnClose", json!(false)),
        // Um botão por perfil na barra de tarefas.
        ("taskbar.grouping.useprofile", json!(true)),
        // As extensões são instaladas a cada abertura; os dados delas ficam.
        ("extensions.webextensions.keepStorageOnUninstall", json!(true)),
        ("extensions.webextensions.keepUuidOnUninstall", json!(true)),
        // Quem instalou aqui já aceitou; sem isto ela entraria sem acesso a site nenhum.
        ("extensions.originControls.grantByDefault", json!(true)),
        ("browser.download.folderList", json!(2)),
        ("browser.download.dir", json!(downloads)),
        ("media.volume_scale", json!("1.0")),
        ("permissions.default.image", json!(if p.block_images { 2 } else { 1 })),
        ("media.peerconnection.enabled", json!(r.webrtc != WebRtc::Disabled)),
        ("media.peerconnection.ice.proxy_only", json!(only_proxied)),
        ("media.peerconnection.ice.proxy_only_if_behind_proxy", json!(only_proxied)),
        // As duas acima só valem com proxy SOCKS; com o nosso, os pacotes UDP sairiam direto e mostrariam o IP real.
        ("media.peerconnection.nat_simulator.block_udp", json!(only_proxied)),
        // 1 usa o endereço abaixo; 5 segue o Windows.
        ("network.proxy.type", json!(if proxy_port.is_some() { 1 } else { 5 })),
        ("network.automatic-ntlm-auth.allow-proxies", json!(false)),
    ];
    if let Some(first) = r.languages.first() {
        all.extend([("intl.accept_languages", json!(r.languages.join(","))), ("intl.locale.requested", json!(first))]);
    } else {
        all.push(("intl.locale.requested", json!("")));
    }
    if let Some(port) = proxy_port {
        for (host, number) in [("network.proxy.http", "network.proxy.http_port"), ("network.proxy.ssl", "network.proxy.ssl_port")] {
            all.extend([(host, json!("127.0.0.1")), (number, json!(port))]);
        }
        // Quem resolve os nomes é o proxy. Sem desligar tudo, o Firefox às vezes procura um site antes de saber que ele vai pelo
        // proxy, e uma extensão pode procurar quando quiser.
        all.extend([("network.trr.mode", json!(5)), ("network.dns.disabled", json!(true))]);
        // Com o proxy fora do ar, os pedidos do próprio navegador sairiam direto.
        all.extend([("network.proxy.failover_direct", json!(false)), ("network.proxy.allow_bypass", json!(false))]);
    }
    all
}

pub fn prepare(data: &Path, p: &Profile, r: &Resolved, downloads: &Path, proxy_port: Option<u16>) -> Result<()> {
    fs::create_dir_all(data)?;
    let old = data.join("prefs.js");
    if let Ok(text) = fs::read_to_string(&old) {
        let stale = |line: &str| OPTIONAL.iter().any(|name| line.starts_with(&format!("user_pref(\"{name}\",")));
        let kept: String = text.split_inclusive('\n').filter(|l| !stale(l)).collect();
        // Aqui ficam os ajustes da pessoa e os códigos internos das extensões; um arquivo pela metade os perderia.
        if kept != text {
            secret::replace(&old, kept.as_bytes()).context(t!("preparar o perfil do Firefox"))?;
        }
    }
    let lines: String = prefs(p, r, downloads, proxy_port).iter().map(|(k, v)| format!("user_pref(\"{k}\", {v});\n")).collect();
    secret::replace(&data.join("user.js"), lines.as_bytes()).context(t!("preparar o perfil do Firefox"))
}

pub fn arguments(p: &Profile, data: &Path, port: u16, headless: bool) -> Vec<String> {
    let mut a: Vec<String> = ["-no-remote", "-profile", &data.to_string_lossy(), "--remote-debugging-port", &port.to_string()].map(String::from).into();
    if headless {
        a.push("--headless".into());
    }
    a.extend(p.launch_args.iter().cloned());
    a
}

/// A identidade vale para o navegador inteiro, inclusive nos processos auxiliares, desde o primeiro instante.
pub fn environment(r: &Resolved) -> Vec<(String, String)> {
    let mut c = serde_json::Map::new();
    // Sem isto, uma extensão não consegue abrir uma aba, nem a das opções dela.
    c.insert("allowAddonNewtab".into(), json!(true));
    if let Some(tz) = &r.timezone {
        c.insert("timezone".into(), json!(tz));
    }
    if let Some(first) = r.languages.first() {
        let mut parts = first.split('-');
        c.insert("locale:language".into(), json!(parts.next()));
        for part in parts {
            c.insert(if part.len() == 4 { "locale:script" } else { "locale:region" }.into(), json!(part));
        }
    }
    if let Some((lat, lon)) = r.geo {
        c.extend([("geolocation:latitude".into(), json!(lat)), ("geolocation:longitude".into(), json!(lon)), ("geolocation:accuracy".into(), json!(50))]);
    }
    if let Some(n) = r.cpu_cores {
        c.insert("navigator.hardwareConcurrency".into(), json!(n));
    }
    // O de outro navegador não combinaria com o resto do que o Firefox mostra.
    if let Some(ua) = r.user_agent.as_ref().filter(|u| u.contains("Firefox/")) {
        c.extend([("navigator.userAgent".into(), json!(ua)), ("headers.User-Agent".into(), json!(ua))]);
    }
    let text: Vec<char> = Value::Object(c).to_string().chars().collect();
    // O navegador lê a configuração em pedaços, pelo limite das variáveis do Windows.
    let mut env: Vec<_> = text.chunks(2047).enumerate().map(|(i, part)| (format!("CAMOU_CONFIG_{}", i + 1), part.iter().collect())).collect();
    env.push(("MOZ_REMOTE_ALLOW_SYSTEM_ACCESS".into(), "1".into()));
    env
}

/// Variáveis deste computador que mudariam o comportamento do navegador.
pub fn foreign_environment() -> Vec<OsString> {
    let ours = ["MOZ_", "XRE_", "CAMOU_"];
    std::env::vars_os().map(|(k, _)| k).filter(|k| ours.iter().any(|p| k.to_string_lossy().to_uppercase().starts_with(p))).collect()
}

/// O Firefox cria duas pastas vazias no usuário do Windows mesmo com o perfil em outro lugar. Só saem se
/// estiverem vazias: podem ser de um Camoucat instalado pela pessoa.
pub fn tidy() {
    for (var, rel) in [("APPDATA", r"camoucat\Profiles"), ("APPDATA", "camoucat"), ("LOCALAPPDATA", "camoucat")] {
        if let Some(base) = std::env::var_os(var) {
            let _ = fs::remove_dir(Path::new(&base).join(rel));
        }
    }
}

/// Ele anota no registro do Windows, em várias chaves, o caminho de cada cópia que já abriu.
pub fn forget(exe: &str) {
    // `COLMEIA_DADOS` pode ter sido escrita com "/"; o registro sempre usa "\\".
    forget_in(r"Software\Camoucat", &exe.replace('/', r"\"));
}

/// Tira os valores desta cópia e as chaves que ficaram vazias. Os de outra instalação continuam.
/// Devolve se a própria chave sumiu.
fn forget_in(key: &str, exe: &str) -> bool {
    let Some((values, keys)) = list_key(key) else { return true };
    let name = HSTRING::from(key);
    let (exe_low, mut left) = (exe.to_lowercase(), 0);
    for v in values {
        let ours = v.to_lowercase().strip_prefix(&exe_low).is_some_and(|rest| rest.is_empty() || rest.starts_with('|'));
        // SAFETY: textos terminados em zero que vivem até o fim da chamada.
        left += usize::from(!ours || unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, &name, &HSTRING::from(v)) }.is_err());
    }
    left += keys.iter().filter(|k| !forget_in(&format!(r"{key}\{k}"), exe)).count();
    // SAFETY: idem; a chave não tem mais nada dentro.
    left == 0 && unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, &name) }.is_ok()
}

/// Nomes dos valores e das subchaves. `None` se a chave não existe.
fn list_key(path: &str) -> Option<(Vec<String>, Vec<String>)> {
    let mut key = HKEY::default();
    // SAFETY: `key` recebe um identificador que é fechado no fim; cada nome cabe no maior tamanho que o Windows aceita.
    unsafe {
        RegOpenKeyExW(HKEY_CURRENT_USER, &HSTRING::from(path), None, KEY_READ, &mut key).ok().ok()?;
        let all = |next: &dyn Fn(u32, PWSTR, &mut u32) -> WIN32_ERROR| {
            let mut buf = vec![0u16; 16_384];
            (0..).map_while(|i| {
                let mut len = buf.len() as u32;
                next(i, PWSTR(buf.as_mut_ptr()), &mut len).is_ok().then(|| String::from_utf16_lossy(&buf[..len as usize]))
            }).collect::<Vec<_>>()
        };
        let values = all(&|i, name, len| RegEnumValueW(key, i, Some(name), len, None, None, None, None));
        let keys = all(&|i, name, len| RegEnumKeyExW(key, i, Some(name), len, None, None, None, None));
        let _ = RegCloseKey(key);
        Some((values, keys))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn registro_so_perde_o_que_e_desta_copia() {
        let root = format!(r"Software\ColmeiaTeste-{}", new_id());
        let set = |key: &str, name: &str| {
            // SAFETY: grava um valor vazio numa chave criada para este teste.
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, &HSTRING::from(format!(r"{root}\{key}")), &HSTRING::from(name), REG_SZ.0, None, 0).ok().unwrap() }
        };
        let (ours, other) = (r"C:\dados\camoucat.exe", r"C:\dados\camoucat.exe.antigo\camoucat.exe");
        for (key, name) in [("A\\Launcher", format!("{ours}|Image")), ("A\\Launcher", format!("{other}|Image")), ("A\\Prefetch", ours.to_uppercase()), ("A\\Installer\\8EAB", ours.into())] {
            set(key, &name);
        }
        assert!(!forget_in(&root, ours));
        assert_eq!(list_key(&root).unwrap().1, ["A"]);
        assert_eq!(list_key(&format!(r"{root}\A")).unwrap().1, ["Launcher"]);
        assert_eq!(list_key(&format!(r"{root}\A\Launcher")).unwrap().0, [format!("{other}|Image")]);
        assert!(forget_in(&root, other) && list_key(&root).is_none(), "sobrou uma chave vazia");
    }

    #[test]
    fn preferencias_antigas_nao_ficam() {
        let dir = std::env::temp_dir().join(format!("colmeia-{}", new_id()));
        let r = Resolved { languages: vec!["pt-BR".into(), "en".into()], ..Default::default() };
        let p = Profile::default();
        prepare(&dir, &p, &r, Path::new(r"C:\a b"), Some(81)).unwrap();
        let user = fs::read_to_string(dir.join("user.js")).unwrap();
        assert!(user.contains("user_pref(\"intl.accept_languages\", \"pt-BR,en\");") && user.contains("\"network.proxy.http_port\", 81") && user.contains(r#""C:\\a b""#), "{user}");
        // O Firefox copia tudo para o prefs.js; sem o proxy, a próxima abertura não pode herdar o endereço dele.
        fs::write(dir.join("prefs.js"), format!("// topo\n{user}user_pref(\"da.pessoa\", 1);\n")).unwrap();
        prepare(&dir, &p, &Resolved::default(), Path::new("x"), None).unwrap();
        let old = fs::read_to_string(dir.join("prefs.js")).unwrap();
        assert!(old.contains("da.pessoa") && old.starts_with("// topo") && !old.contains("accept_languages") && !old.contains("network.proxy.http"), "{old}");
        // Sem nada a tirar, o arquivo da pessoa não é tocado, seja qual for o fim de linha.
        let path = dir.join("prefs.js");
        fs::write(&path, "// topo\r\nuser_pref(\"da.pessoa\", 1);\r\n").unwrap();
        let long_ago = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000_000);
        fs::File::options().write(true).open(&path).unwrap().set_modified(long_ago).unwrap();
        prepare(&dir, &p, &Resolved::default(), Path::new("x"), None).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().modified().unwrap(), long_ago);
        // A troca é inteira ou não acontece: com o arquivo preso, o conteúdo antigo continua lá.
        let stale = "user_pref(\"network.trr.mode\", 5);\nuser_pref(\"da.pessoa\", 1);\n";
        fs::write(&path, stale).unwrap();
        // 3 deixa os outros lerem e escreverem, mas não trocarem o arquivo.
        let held = std::os::windows::fs::OpenOptionsExt::share_mode(fs::File::options().read(true), 3).open(&path).unwrap();
        assert!(prepare(&dir, &p, &Resolved::default(), Path::new("x"), None).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), stale);
        drop(held);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn identidade_em_pedacos() {
        let r = Resolved { languages: vec!["zh-Hant-TW".into()], user_agent: Some("Chrome/150".into()), cpu_cores: Some(6), geo: Some((1.5, 2.0)), ..Default::default() };
        let env = environment(&r);
        let v: Value = serde_json::from_str(&env[0].1).unwrap();
        assert_eq!((&v["locale:script"], &v["locale:region"], &v["navigator.hardwareConcurrency"]), (&json!("Hant"), &json!("TW"), &json!(6)));
        assert!(v.get("navigator.userAgent").is_none(), "um agente de Chrome entregaria a troca");
        let long = Resolved { user_agent: Some(format!("Firefox/{}", "9".repeat(3000))), ..Default::default() };
        let env = environment(&long);
        let parts: Vec<_> = env.iter().filter(|(k, _)| k.starts_with("CAMOU_CONFIG_")).collect();
        assert!(parts.len() == 3 && parts.iter().all(|(_, v)| v.len() <= 2047));
        assert!(serde_json::from_str::<Value>(&parts.iter().map(|(_, v)| v.as_str()).collect::<String>()).is_ok());
    }

    #[test]
    fn baixa_so_os_trechos_uteis() {
        let mut zip = zip::ZipWriter::new(io::Cursor::new(vec![]));
        let opts = zip::write::SimpleFileOptions::default();
        for name in ["a.dll", "b/c.txt", "fonts/x.ttf", "z.js", "fonts/y.ttf"] {
            // As fontes são grandes: o índice, lido do fim, não pode depender do começo.
            let method = if wanted(name) { zip::CompressionMethod::Deflated } else { zip::CompressionMethod::Stored };
            zip.start_file(name, opts.compression_method(method)).unwrap();
            zip.write_all(name.repeat(if wanted(name) { 50 } else { 9000 }).as_bytes()).unwrap();
        }
        let whole = zip.finish().unwrap().into_inner();
        let start = whole.len() as u64 - 80_000;
        let need = ranges(&whole[start as usize..], whole.len() as u64).unwrap();
        assert!(need.len() == 2 && need[0].0 == 0 && need.iter().all(|(_, len)| *len < 1000), "{need:?}");
        // Monta o arquivo local só com os trechos e o índice, fora de ordem, e extrai dele.
        let dir = std::env::temp_dir().join(format!("colmeia-{}", new_id()));
        fs::create_dir_all(&dir).unwrap();
        let (mut local, mut parts) = (vec![], vec![]);
        for (from, len) in [(start, whole.len() as u64 - start), need[1], need[0]] {
            parts.push((from, len, local.len() as u64));
            local.extend_from_slice(&whole[from as usize..(from + len) as usize]);
        }
        fs::write(dir.join("p"), &local).unwrap();
        let remote = Parts { file: fs::File::open(dir.join("p")).unwrap(), len: whole.len() as u64, pos: 0, parts };
        extensions::unzip_some(remote, &dir.join("out"), wanted).unwrap();
        assert_eq!(fs::read_to_string(dir.join("out/z.js")).unwrap(), "z.js".repeat(50));
        assert!(dir.join("out/b/c.txt").is_file() && !dir.join("out/fonts").exists());
        fs::remove_dir_all(dir).unwrap();
    }

    /// Com o proxy fora do ar ele ia direto, e o WebRTC e o DNS mostravam o IP do computador.
    #[test]
    fn o_firefox_com_proxy_nao_sai_por_fora_dele() {
        let of = |p: &Profile, r: &Resolved, port| prefs(p, r, Path::new("x"), port).into_iter().collect::<BTreeMap<_, _>>();
        let check = |got: &BTreeMap<&str, Value>, want: &[(&str, Value)]| {
            let wrong: Vec<_> = want.iter().filter(|(k, v)| got.get(k) != Some(v)).map(|(k, v)| format!("{k} é {:?}, e não {v}", got.get(k))).collect();
            assert!(wrong.is_empty(), "{wrong:#?}");
        };
        let p = Profile { proxy_id: Some("px".into()), ..Default::default() };
        let r = Resolved { languages: vec!["pt-BR".into()], ..Default::default() };
        let through = of(&p, &r, Some(81));
        check(&through, &[
            ("network.proxy.type", json!(1)), ("network.proxy.http", json!("127.0.0.1")), ("network.proxy.http_port", json!(81)),
            ("network.proxy.ssl", json!("127.0.0.1")), ("network.proxy.ssl_port", json!(81)),
            ("media.peerconnection.nat_simulator.block_udp", json!(true)), ("media.peerconnection.ice.proxy_only", json!(true)),
            ("network.trr.mode", json!(5)), ("network.dns.disabled", json!(true)),
            ("network.proxy.failover_direct", json!(false)), ("network.proxy.allow_bypass", json!(false)),
            ("extensions.originControls.grantByDefault", json!(true)),
        ]);
        // Só quem pediu o WebRTC de verdade fica sem a trava, e o resto continua no proxy.
        let real = of(&Profile { fingerprint: Fingerprint { webrtc: WebRtc::Real, ..Default::default() }, ..p.clone() }, &Resolved { webrtc: WebRtc::Real, ..r }, Some(81));
        check(&real, &[("media.peerconnection.nat_simulator.block_udp", json!(false)), ("media.peerconnection.ice.proxy_only", json!(false)), ("network.dns.disabled", json!(true))]);
        assert_eq!(of(&p, &Resolved { webrtc: WebRtc::Disabled, ..Default::default() }, Some(81))["media.peerconnection.enabled"], json!(false));

        let alone = of(&Profile::default(), &Resolved::default(), None);
        check(&alone, &[("network.proxy.type", json!(5)), ("media.peerconnection.nat_simulator.block_udp", json!(false)), ("intl.locale.requested", json!(""))]);
        // O que só existe em alguns casos tem de sair do perfil quando deixar de valer, senão ficaria para sempre.
        // Uma das opcionais, a `intl.locale.requested`, existe sempre, às vezes vazia.
        let some: Vec<_> = through.keys().filter(|k| !alone.contains_key(*k)).collect();
        assert!(some.len() == OPTIONAL.len() - 1 && some.iter().all(|k| OPTIONAL.contains(k)), "fora de OPTIONAL: {some:?}");
    }

    /// O endereço final leva uma assinatura temporária, e aparecia inteiro na mensagem, até quando a conexão caía no meio.
    #[test]
    fn erro_ao_baixar_nao_mostra_o_endereco() {
        let moved = "302 Found\r\nLocation: /arquivo?sig=segredo\r\nContent-Length: 0\r\n\r\n";
        let failed = |replies: Vec<&'static str>| {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/pacote.zip", l.local_addr().unwrap());
            std::thread::spawn(move || for reply in replies {
                let (mut s, _) = l.accept().unwrap();
                let (mut head, mut byte) = (vec![], [0]);
                while !head.ends_with(b"\r\n\r\n") {
                    s.read_exact(&mut byte).unwrap();
                    head.push(byte[0]);
                }
                s.write_all(format!("HTTP/1.1 {}", reply.replacen("\r\n", "\r\nConnection: close\r\n", 1)).as_bytes()).unwrap();
            });
            let file = std::env::temp_dir().join(format!("colmeia-{}", new_id()));
            let e = tokio::runtime::Runtime::new().unwrap().block_on(fetch(&reqwest::Client::builder().no_proxy().build().unwrap(), &url, &file, &|_, _| {})).err().unwrap();
            assert!(!file.exists());
            format!("{e:#}")
        };
        let refused = failed(vec![moved, "403 Forbidden\r\nContent-Length: 0\r\n\r\n"]);
        assert!(refused.contains("403"), "{refused}");
        let cut = failed(vec![moved, "206 Partial Content\r\nContent-Range: bytes 0-0/9\r\nContent-Length: 1\r\n\r\nP", moved, "206 Partial Content\r\nContent-Length: 9\r\n\r\nPK"]);
        for text in [refused, cut] {
            assert!(!text.contains("segredo") && !text.contains("http://"), "{text}");
        }
    }
}
