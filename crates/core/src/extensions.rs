//! Biblioteca de extensões: loja do Chrome, loja do Firefox, arquivos ou pastas.

use crate::{lang::{self, Lang}, model::*, place, store::Store, bail, ensure, t};
use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::{Cursor, Read, Seek},
    path::{Path, PathBuf},
};

/// Aceita o ID de 32 letras ou qualquer link da Chrome Web Store.
pub fn parse_store_id(text: &str) -> Option<String> {
    text.split(|c: char| !c.is_ascii_alphanumeric())
        .find(|p| p.len() == 32 && p.bytes().all(|b| (b'a'..=b'p').contains(&b)))
        .map(String::from)
}

/// Nome da extensão num link da loja do Firefox.
fn parse_mozilla(text: &str) -> Option<String> {
    let url = url::Url::parse(text.trim()).ok().filter(|u| u.host_str() == Some("addons.mozilla.org"))?;
    let mut parts = url.path_segments()?.skip_while(|p| *p != "addon");
    parts.nth(1).filter(|p| !p.is_empty()).map(String::from)
}

pub async fn install_from_store(store: &Store, text: &str, browser_version: &str) -> Result<Extension> {
    if let Some(name) = parse_mozilla(text) {
        let r = reqwest::get(format!("https://addons.mozilla.org/firefox/downloads/latest/{name}/latest.xpi")).await?;
        ensure!(r.status() != 404, "a loja do Firefox não tem esta extensão");
        return install_archive(store, &r.error_for_status()?.bytes().await?, Some(format!("https://addons.mozilla.org/firefox/addon/{name}/")), None);
    }
    let id = parse_store_id(text).context(t!("cole o link de uma extensão da loja do Chrome ou do Firefox"))?;
    let version = if browser_version.is_empty() { "140.0.0.0" } else { browser_version };
    let url = format!(
        "https://clients2.google.com/service/update2/crx?response=redirect&prodversion={version}&acceptformat=crx2,crx3&x=id%3D{id}%26uc"
    );
    let bytes = reqwest::get(&url).await?.error_for_status()?.bytes().await?;
    ensure!(!bytes.is_empty(), "a loja não entregou esta extensão; confira se ela ainda está publicada");
    install_archive(store, &bytes, Some(id.clone()), Some(id))
}

pub fn install_from_path(store: &Store, path: &Path) -> Result<Extension> {
    if path.is_dir() {
        ensure!(path.join("manifest.json").is_file(), "a pasta não contém manifest.json");
        let staging = Staging::new(store)?;
        copy_dir(path, &staging.0)?;
        return finish(store, staging, None, None);
    }
    install_archive(store, &fs::read(path)?, None, None)
}

/// `id`: o que a chave do pacote precisa confirmar.
fn install_archive(store: &Store, bytes: &[u8], store_id: Option<String>, id: Option<String>) -> Result<Extension> {
    let (zip, key) = split_crx(bytes)?;
    if let (Some(id), Some(key)) = (&id, &key) {
        ensure!(id_from_key(key) == *id, "o arquivo recebido não corresponde ao ID pedido");
    }
    let staging = Staging::new(store)?;
    unzip(Cursor::new(zip), &staging.0)?;
    finish(store, staging, store_id, key)
}

/// Pasta temporária dentro da biblioteca; some sozinha se a instalação falhar.
struct Staging(PathBuf);
impl Staging {
    fn new(store: &Store) -> Result<Self> {
        let dir = store.dir().join("extensions").join(format!("tmp-{}", new_id()));
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}
impl Drop for Staging {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn finish(store: &Store, staging: Staging, store_id: Option<String>, key: Option<Vec<u8>>) -> Result<Extension> {
    // Alguns .zip trazem tudo dentro de uma única subpasta.
    let mut root = staging.0.clone();
    if !root.join("manifest.json").is_file() {
        root = fs::read_dir(&root)?
            .flatten()
            .map(|e| e.path())
            .find(|p| p.join("manifest.json").is_file())
            .context(t!("o pacote não contém manifest.json"))?;
    }
    // O navegador recusa extensões descompactadas que tragam a assinatura da loja.
    let _ = fs::remove_dir_all(root.join("_metadata"));

    let manifest_path = root.join("manifest.json");
    let text = fs::read_to_string(&manifest_path)?;
    let mut manifest: Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .or_else(|_| serde_json::from_str(&strip_json_comments(&text)))
        .context(t!("manifest.json inválido"))?;
    let name = localized(&root, &manifest, "name", &locales(&root, &manifest, lang::current()));
    ensure!(!name.is_empty(), "manifest.json sem nome");

    // `key` fixa o ID da extensão. Sem ela o ID muda com a pasta e os dados da extensão se perdem.
    // A loja do Firefox não manda uma, e o nome pode mudar de uma versão para outra: a mesma página é a mesma extensão.
    let known = || {
        let from = store_id.as_deref()?;
        let old = store.extensions().ok()?.into_iter().find(|e| e.store_id.as_deref() == Some(from))?;
        self::manifest(&store.extension_dir(&old.id)).ok()?["key"].as_str().map(String::from)
    };
    let key = match (key, manifest["key"].as_str()) {
        (Some(k), _) => B64.encode(k),
        (None, Some(k)) => k.to_string(),
        // O nome sempre na mesma língua: se seguisse a do app, trocá-la faria da mesma extensão outra, sem os dados.
        (None, None) => known().unwrap_or_else(|| B64.encode(Sha256::digest(format!("colmeia:{}", localized(&root, &manifest, "name", &["pt_BR".into(), default_locale(&manifest)]))))),
    };
    let id = id_from_key(&B64.decode(key.split_whitespace().collect::<String>()).context(t!("chave inválida no manifest.json"))?);
    manifest["key"] = Value::String(key);
    fs::write(&manifest_path, serde_json::to_vec_pretty(&manifest)?)?;

    let old = store.extension(&id).ok();
    let dest = store.extension_dir(&id);
    // A versão instalada só é apagada com a nova no lugar, e volta se a troca não der certo.
    let before = aside(&dest, &id);
    if dest.exists() {
        let _ = fs::remove_dir_all(&before);
        place::rename(&dest, &before).context(t!("outro programa está usando os arquivos desta extensão; tente de novo daqui a pouco"))?;
    }
    if let Err(e) = place::rename(&root, &dest) {
        if before.exists() {
            let _ = place::rename(&before, &dest);
        }
        return Err(e).context(t!("não foi possível guardar a extensão na biblioteca; tente de novo"));
    }
    let _ = fs::remove_dir_all(&before);
    let ext = Extension {
        id: id.clone(),
        version: manifest["version"].as_str().unwrap_or("").into(),
        description: localized(&dest, &manifest, "description", &locales(&dest, &manifest, lang::current())),
        name,
        store_id: store_id.or_else(|| old.as_ref().and_then(|o| o.store_id.clone())),
        firefox_only: firefox_only(&manifest),
        all_profiles: old.as_ref().map_or(!controls_proxy(&manifest), |o| o.all_profiles),
        controls_proxy: controls_proxy(&manifest),
        added_at: old.map_or_else(now, |o| o.added_at),
        stamp: new_id()[..8].into(),
    };
    store.save_extension(&ext)?;
    Ok(ext)
}

fn aside(dest: &Path, id: &str) -> PathBuf {
    dest.with_file_name(format!("tmp-{id}"))
}

/// Numa queda no meio de uma atualização, a versão de antes ficou com outro nome.
pub fn put_back(store: &Store) {
    for e in store.extensions().unwrap_or_default() {
        let dest = store.extension_dir(&e.id);
        let before = aside(&dest, &e.id);
        if before.exists() && !dest.exists() {
            let _ = place::rename(&before, &dest);
        }
    }
}

pub fn remove(store: &Store, id: &str) -> Result<()> {
    let _ = fs::remove_dir_all(store.extension_dir(id));
    store.edit_profiles(|p| {
        let before = p.extension_ids.len() + p.excluded_extension_ids.len();
        p.extension_ids.retain(|e| e != id);
        p.excluded_extension_ids.retain(|e| e != id);
        p.extension_ids.len() + p.excluded_extension_ids.len() != before
    })?;
    store.delete_extension(id)
}

/// Extensões que valem para um perfil.
pub fn for_profile(all: &[Extension], p: &Profile) -> Vec<Extension> {
    all.iter().filter(|e| applies(e, p)).cloned().collect()
}

pub(crate) fn applies(e: &Extension, p: &Profile) -> bool {
    let by_rule = e.all_profiles && !(e.controls_proxy && p.proxy_id.is_some());
    p.extension_ids.contains(&e.id) || (by_rule && !p.excluded_extension_ids.contains(&e.id))
}

/// Deixa a extensão ligada só nestes perfis. `all` a liga também nos que forem criados depois. Os da lixeira ficam como estão.
pub fn choose(store: &Store, id: &str, all: bool, on: &[String]) -> Result<()> {
    let old = store.extension(id)?;
    let new = Extension { all_profiles: all, ..old.clone() };
    store.edit_profiles(|p| {
        let wanted = if p.deleted_at.is_some() { applies(&old, p) } else { on.contains(&p.id) };
        set(p, &new, wanted)
    })?;
    store.save_extension(&new)
}

/// Anota a escolha só onde a regra da extensão não basta. Devolve se mudou.
pub(crate) fn set(p: &mut Profile, e: &Extension, wanted: bool) -> bool {
    let before = (p.extension_ids.clone(), p.excluded_extension_ids.clone());
    p.extension_ids.retain(|x| *x != e.id);
    p.excluded_extension_ids.retain(|x| *x != e.id);
    if applies(e, p) != wanted {
        if wanted { p.extension_ids.push(e.id.clone()) } else { p.excluded_extension_ids.push(e.id.clone()) }
    }
    before != (p.extension_ids.clone(), p.excluded_extension_ids.clone())
}

fn controls_proxy(m: &Value) -> bool {
    ["permissions", "optional_permissions"].iter().any(|k| m[*k].as_array().is_some_and(|l| l.iter().any(|p| p == "proxy")))
}

fn manifest(dir: &Path) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(dir.join("manifest.json"))?)?)
}

/// A mesma extensão com a marca certa e os textos na língua do app, se os guardados são de antes de ele olhar a permissão de
/// proxy ou de outra língua.
fn marked(old: &Extension, dir: &Path) -> Option<Extension> {
    let m = manifest(dir).ok()?;
    let locales = locales(dir, &m, lang::current());
    let text = |field: &str, old: &String| Some(localized(dir, &m, field, &locales)).filter(|t| !t.is_empty()).unwrap_or_else(|| old.clone());
    let new = Extension { controls_proxy: controls_proxy(&m), name: text("name", &old.name), description: text("description", &old.description), ..old.clone() };
    (new != *old).then_some(new)
}

/// Marca as instaladas antes de o app olhar a permissão de proxy, e relê o nome e a descrição de todas. Os perfis que já as
/// usavam continuam com elas. A lista é lida a cada mudança na tela; isto só roda ao abrir o app e ao trocar de língua.
pub fn refresh(store: &Store) -> Result<()> {
    for old in store.extensions()? {
        if let Some(new) = marked(&old, &store.extension_dir(&old.id)) {
            if new.controls_proxy != old.controls_proxy {
                store.edit_profiles(|p| set(p, &new, applies(&old, p)))?;
            }
            store.save_extension(&new)?;
        }
    }
    Ok(())
}

/// O mesmo com o que chega num backup, onde `dir` tem uma pasta por extensão.
pub(crate) fn refresh_coming(all: &mut [Extension], profiles: &mut [Profile], dir: &Path) {
    for e in all {
        if let Some(new) = marked(e, &dir.join(&e.id)) {
            for p in profiles.iter_mut().filter(|_| new.controls_proxy != e.controls_proxy) {
                set(p, &new, applies(e, p));
            }
            *e = new;
        }
    }
}

/// O ícone que a extensão mostra no navegador, pronto para a tela.
pub fn icon(store: &Store, id: &str) -> Option<String> {
    let m = manifest(&store.extension_dir(id)).ok()?;
    let root = fs::canonicalize(store.extension_dir(id)).ok()?;
    let of = |v: &Value| -> Vec<(u32, String)> {
        match v {
            Value::String(s) => vec![(0, s.clone())],
            Value::Object(o) => o.iter().filter_map(|(k, v)| Some((k.parse().unwrap_or(0), v.as_str()?.to_string()))).collect(),
            _ => vec![],
        }
    };
    let places = [&m["icons"], &m["action"]["default_icon"], &m["browser_action"]["default_icon"], &m["page_action"]["default_icon"]];
    let files: Vec<String> = places.into_iter().flat_map(|v| {
        let mut list = of(v);
        // A menor que ainda fica nítida numa tela ampliada; sem ela, a maior.
        list.sort_by_key(|(size, _)| if *size >= 64 { (0, *size) } else { (1, 64 - size) });
        list.into_iter().map(|(_, file)| file)
    }).collect();
    files.iter().find_map(|file| {
        // Só arquivos de dentro da própria extensão.
        let path = fs::canonicalize(root.join(file.trim_start_matches(['/', '\\']))).ok().filter(|p| p.starts_with(&root))?;
        let kind = match path.extension()?.to_str()?.to_lowercase().as_str() {
            "png" => "png",
            "svg" => "svg+xml",
            "jpg" | "jpeg" => "jpeg",
            "webp" => "webp",
            "gif" => "gif",
            "ico" => "x-icon",
            _ => return None,
        };
        let bytes = fs::read(&path).ok().filter(|b| !b.is_empty() && b.len() <= 512 * 1024)?;
        Some(format!("data:image/{kind};base64,{}", B64.encode(bytes)))
    })
}

/// Copia as extensões para dentro do perfil e devolve as pastas a carregar. A cópia é por perfil
/// porque o navegador grava índices dentro da pasta, e vários abrindo juntos brigariam pelo arquivo.
pub fn materialize(store: &Store, p: &Profile, engine: EngineKind) -> Result<Vec<(String, PathBuf)>> {
    let base = store.profile_dir(&p.id).join("extensions");
    let firefox = engine == EngineKind::Firefox;
    let mut wanted = for_profile(&store.extensions()?, p);
    wanted.retain(|e| firefox || !e.firefox_only);
    let name = |e: &Extension| [&*e.id, &e.version, &e.stamp, if firefox { "firefox" } else { "" }].into_iter().filter(|p| !p.is_empty()).collect::<Vec<&str>>().join("-");
    let names: Vec<String> = wanted.iter().map(name).collect();
    if let Ok(existing) = fs::read_dir(&base) {
        for entry in existing.flatten() {
            if !names.iter().any(|n| entry.file_name().to_string_lossy() == *n) {
                let _ = fs::remove_dir_all(entry.path());
            }
        }
    }
    let mut dirs = vec![];
    for (ext, name) in wanted.into_iter().zip(names) {
        let dest = base.join(name);
        if !dest.exists() {
            // O nome definitivo só aparece com a cópia completa. A que parou no meio sai na próxima abertura.
            let part = dest.with_file_name(format!("{}.parcial", ext.id));
            copy_dir(&store.extension_dir(&ext.id), &part).with_context(|| t!("copiar a extensão {}", ext.name))?;
            if firefox {
                adapt_to_firefox(&part, &ext.id).with_context(|| t!("adaptar a extensão {}", ext.name))?;
            }
            fs::rename(&part, &dest)?;
        }
        dirs.push((ext.name, dest));
    }
    Ok(dirs)
}

/// Os outros navegadores recusam o formato antigo e, no novo, a página de fundo que só o Firefox aceita.
fn firefox_only(m: &Value) -> bool {
    let made_for_it = m["browser_specific_settings"]["gecko"].is_object() || m["applications"]["gecko"].is_object();
    made_for_it && (m["manifest_version"] == 2 || (m["background"].is_object() && m["background"]["service_worker"].is_null()))
}

fn adapt_to_firefox(dir: &Path, id: &str) -> Result<()> {
    let manifest = dir.join("manifest.json");
    let mut m: Value = serde_json::from_slice(&fs::read(&manifest)?)?;
    // Sem um código fixo, o Firefox sortearia outro a cada abertura e os dados da extensão se perderiam.
    if m["browser_specific_settings"]["gecko"]["id"].is_null() && m["applications"]["gecko"]["id"].is_null() {
        m["browser_specific_settings"] = serde_json::json!({"gecko": {"id": format!("{id}@colmeia")}});
    }
    // Ele roda o mesmo arquivo, mas como página de fundo.
    let worker = m["background"]["service_worker"].clone();
    if worker.is_string() && m["background"]["scripts"].is_null() {
        m["background"]["scripts"] = serde_json::json!([worker]);
    }
    if m["incognito"] == "split" {
        m["incognito"] = "spanning".into();
    }
    Ok(fs::write(manifest, serde_json::to_vec_pretty(&m)?)?)
}

pub fn id_from_key(public_key: &[u8]) -> String {
    Sha256::digest(public_key)[..16].iter().flat_map(|b| [b >> 4, b & 15]).map(|n| (b'a' + n) as char).collect()
}

/// Separa o ZIP do cabeçalho CRX e devolve também a chave pública do autor.
fn split_crx(bytes: &[u8]) -> Result<(&[u8], Option<Vec<u8>>)> {
    if bytes.starts_with(b"PK") {
        return Ok((bytes, None));
    }
    ensure!(bytes.starts_with(b"Cr24") && bytes.len() > 16, "o arquivo não é uma extensão (.crx, .xpi ou .zip)");
    let u32_at = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap()) as usize;
    match u32_at(4) {
        2 => {
            let (key_len, sig_len) = (u32_at(8), u32_at(12));
            let key = bytes.get(16..16 + key_len).context(t!("arquivo .crx corrompido"))?;
            Ok((bytes.get(16 + key_len + sig_len..).context(t!("arquivo .crx corrompido"))?, Some(key.to_vec())))
        }
        3 => {
            let end = 12 + u32_at(8);
            let header = bytes.get(12..end).context(t!("arquivo .crx corrompido"))?;
            Ok((&bytes[end..], crx3_key(header)))
        }
        v => bail!("formato CRX {v} não suportado"),
    }
}

/// O cabeçalho traz várias assinaturas; a do autor é a que gera o `crx_id` declarado.
fn crx3_key(header: &[u8]) -> Option<Vec<u8>> {
    let fields = protobuf(header)?;
    let signed = fields.iter().find(|(n, _)| *n == 10000)?.1;
    let crx_id = protobuf(signed)?.into_iter().find(|(n, _)| *n == 1)?.1;
    fields
        .iter()
        .filter(|(n, _)| *n == 2 || *n == 3)
        .filter_map(|(_, proof)| protobuf(proof)?.into_iter().find(|(n, _)| *n == 1).map(|(_, k)| k))
        .find(|key| Sha256::digest(key)[..16] == *crx_id)
        .map(|k| k.to_vec())
}

/// Leitor mínimo de protobuf: só campos de bytes, que é o que o CRX usa.
fn protobuf(mut b: &[u8]) -> Option<Vec<(u64, &[u8])>> {
    fn varint(b: &mut &[u8]) -> Option<u64> {
        let mut v = 0u64;
        for shift in (0..64).step_by(7) {
            let (&x, rest) = b.split_first()?;
            *b = rest;
            v |= u64::from(x & 0x7f) << shift;
            if x < 0x80 {
                return Some(v);
            }
        }
        None
    }
    let mut out = vec![];
    while !b.is_empty() {
        let tag = varint(&mut b)?;
        if tag & 7 != 2 {
            return None;
        }
        let len = usize::try_from(varint(&mut b)?).ok()?;
        out.push((tag >> 3, b.get(..len)?));
        b = &b[len..];
    }
    Some(out)
}

pub fn unzip<R: Read + Seek>(reader: R, dest: &Path) -> Result<()> {
    unzip_some(reader, dest, |_| true)
}

pub fn unzip_some<R: Read + Seek>(reader: R, dest: &Path, wanted: impl Fn(&str) -> bool) -> Result<()> {
    let mut zip = zip::ZipArchive::new(reader).context(t!("pacote compactado inválido"))?;
    for i in 0..zip.len() {
        if !zip.name_for_index(i).is_some_and(|name| name.is_ok_and(|n| wanted(&n))) {
            continue;
        }
        let mut entry = zip.by_index(i)?;
        // `enclosed_name` recusa caminhos que escapariam da pasta de destino.
        let rel = entry.enclosed_name().context(t!("pacote com caminho suspeito"))?;
        let path = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&path)?;
        } else {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent)?;
            }
            std::io::copy(&mut entry, &mut fs::File::create(&path)?)?;
        }
    }
    Ok(())
}

pub fn copy_dir(from: &Path, to: &Path) -> Result<()> {
    for entry in walkdir::WalkDir::new(from) {
        let entry = entry?;
        let dest = to.join(entry.path().strip_prefix(from)?);
        if entry.file_type().is_dir() {
            fs::create_dir_all(&dest)?;
        } else if entry.file_type().is_file() {
            fs::copy(entry.path(), &dest)?;
        }
    }
    Ok(())
}

fn default_locale(manifest: &Value) -> String {
    manifest["default_locale"].as_str().unwrap_or("en").into()
}

/// Onde procurar os textos: na língua do app, da pasta mais certa (`pt_BR`) à de outro país (`pt_PT`), e depois na que a extensão escolheu.
fn locales(root: &Path, manifest: &Value, lang: Lang) -> Vec<String> {
    let exact = lang::locale(lang).replace('-', "_");
    let own = &exact[..2];
    let folders = fs::read_dir(root.join("_locales")).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok());
    let mut all: Vec<String> = folders.filter(|n| n.split('_').next() == Some(own)).collect();
    all.sort_by_key(|n| (*n != exact, n != own, n.clone()));
    all.extend([default_locale(manifest), "en".into()]);
    all
}

/// Resolve `__MSG_nome__` na primeira destas línguas que o tem.
fn localized(root: &Path, manifest: &Value, field: &str, locales: &[String]) -> String {
    let raw = manifest[field].as_str().unwrap_or("");
    let Some(key) = raw.strip_prefix("__MSG_").and_then(|r| r.strip_suffix("__")) else {
        return raw.to_string();
    };
    locales
        .iter()
        .find_map(|locale| {
            let text = fs::read_to_string(root.join("_locales").join(locale).join("messages.json")).ok()?;
            let json: Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
            let messages = json.as_object()?;
            let entry = messages.iter().find(|(k, _)| k.eq_ignore_ascii_case(key))?.1;
            Some(entry["message"].as_str()?.to_string())
        })
        .unwrap_or_else(|| key.to_string())
}

/// O Chromium aceita comentários `//` no manifest; o serde não.
fn strip_json_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let (mut in_string, mut escaped) = (false, false);
    let mut chars = text.trim_start_matches('\u{feff}').chars().peekable();
    while let Some(c) = chars.next() {
        if !in_string && c == '/' && chars.peek() == Some(&'/') {
            for c in chars.by_ref() {
                if c == '\n' {
                    out.push('\n');
                    break;
                }
            }
            continue;
        }
        if c == '"' && !escaped {
            in_string = !in_string;
        }
        escaped = in_string && c == '\\' && !escaped;
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{io::Write, os::windows::fs::OpenOptionsExt};

    fn field(n: u64, data: &[u8]) -> Vec<u8> {
        fn varint(mut v: u64) -> Vec<u8> {
            let mut o = vec![];
            while v >= 0x80 {
                o.push((v as u8 & 0x7f) | 0x80);
                v >>= 7;
            }
            o.push(v as u8);
            o
        }
        [varint(n << 3 | 2), varint(data.len() as u64), data.to_vec()].concat()
    }

    fn zip_with(files: &[(&str, &str)]) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
        for (n, c) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(c.as_bytes()).unwrap();
        }
        z.finish().unwrap().into_inner()
    }

    fn temp_store() -> (Store, PathBuf) {
        let dir = std::env::temp_dir().join(format!("colmeia-{}", new_id()));
        (Store::open(&dir).unwrap(), dir)
    }

    #[test]
    fn extensoes_do_firefox() {
        assert_eq!(parse_mozilla("https://addons.mozilla.org/pt-BR/firefox/addon/ublock-origin/?utm=x").as_deref(), Some("ublock-origin"));
        assert!(parse_mozilla("https://addons.mozilla.org/pt-BR/firefox/").is_none() && parse_mozilla("https://outro.org/addon/x").is_none());
        let gecko = serde_json::json!({"gecko": {"id": "a@b"}});
        let m = |v: Value| firefox_only(&v);
        assert!(m(serde_json::json!({"manifest_version": 2, "applications": gecko})));
        assert!(m(serde_json::json!({"manifest_version": 3, "browser_specific_settings": gecko, "background": {"scripts": ["a.js"]}})));
        assert!(!m(serde_json::json!({"manifest_version": 3, "browser_specific_settings": gecko, "background": {"scripts": ["a.js"], "service_worker": "a.js"}})));
        assert!(!m(serde_json::json!({"manifest_version": 3, "browser_specific_settings": gecko})) && !m(serde_json::json!({"manifest_version": 2})));

        let dir = std::env::temp_dir().join(format!("colmeia-{}", new_id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("manifest.json"), r#"{"background":{"service_worker":"bg.js"},"incognito":"split"}"#).unwrap();
        adapt_to_firefox(&dir, "abc").unwrap();
        let got: Value = serde_json::from_slice(&fs::read(dir.join("manifest.json")).unwrap()).unwrap();
        assert_eq!((&got["browser_specific_settings"]["gecko"]["id"], &got["background"]["scripts"][0]), (&"abc@colmeia".into(), &"bg.js".into()));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn extensao_de_backup_antigo_ganha_a_marca() {
        let dir = std::env::temp_dir().join(format!("colmeia-{}", new_id()));
        for (id, asks) in [("vpn", r#"["proxy"]"#), ("notas", r#"["storage"]"#)] {
            fs::create_dir_all(dir.join(id)).unwrap();
            fs::write(dir.join(id).join("manifest.json"), format!(r#"{{"permissions":{asks}}}"#)).unwrap();
        }
        let mut all = ["vpn", "notas", "sem-pasta"].map(|id| Extension { id: id.into(), all_profiles: true, ..Default::default() });
        let mut profiles = [("com", Some("px"), vec![]), ("sem", None, vec![]), ("tirada", Some("px"), vec!["vpn".to_string()])]
            .map(|(id, px, out)| Profile { id: id.into(), proxy_id: px.map(Into::into), excluded_extension_ids: out, ..Default::default() });
        let before = profiles.each_ref().map(|p| for_profile(&all, p).into_iter().map(|e| e.id).collect::<Vec<_>>());
        refresh_coming(&mut all, &mut profiles, &dir);
        assert_eq!(all.each_ref().map(|e| e.controls_proxy), [true, false, false]);
        // Quem a usava continua com ela, mesmo com proxy, e quem não a usava continua sem.
        assert_eq!(profiles.each_ref().map(|p| for_profile(&all, p).into_iter().map(|e| e.id).collect::<Vec<_>>()), before);
        assert!(before[0].contains(&"vpn".to_string()) && !before[2].contains(&"vpn".to_string()));
        fs::remove_dir_all(dir).unwrap();
    }

    /// Na loja do Firefox não há chave, e o nome muda entre versões: sem reconhecer a página, a nova viria como outra extensão.
    #[test]
    fn a_que_mudou_de_nome_na_loja_continua_a_mesma() {
        let dir = std::env::temp_dir().join(format!("colmeia-loja-{}", new_id()));
        let store = Store::open(&dir).unwrap();
        let add = |name: &str, page: &str| install_archive(&store, &zip_with(&[("manifest.json", &format!(r#"{{"name":"{name}","version":"1"}}"#))]), Some(page.into()), None).unwrap().id;
        let first = add("Antigo", "https://addons.mozilla.org/firefox/addon/x/");
        assert_eq!(add("Novo nome", "https://addons.mozilla.org/firefox/addon/x/"), first);
        assert_ne!(add("Novo nome", "https://addons.mozilla.org/firefox/addon/y/"), first);
        assert_eq!(store.extensions().unwrap().len(), 2);
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn le_id_da_loja() {
        let id = "ddkjiahejlhfcafbddmgiahcphecmpfh";
        assert_eq!(parse_store_id(id).as_deref(), Some(id));
        assert_eq!(parse_store_id(&format!("https://chromewebstore.google.com/detail/ublock-origin-lite/{id}?hl=pt")).as_deref(), Some(id));
        assert_eq!(parse_store_id("nada"), None);
    }

    #[test]
    fn crx3_usa_a_chave_do_autor() {
        let author = b"chave-do-autor".to_vec();
        let id = Sha256::digest(&author)[..16].to_vec();
        let header = [
            field(2, &field(1, b"chave-da-loja")),
            field(2, &field(1, &author)),
            field(10000, &field(1, &id)),
        ]
        .concat();
        let zip = zip_with(&[
            ("manifest.json", r#"{"name":"__MSG_nome__","version":"1.2","default_locale":"en"}"#),
            ("_locales/en/messages.json", r#"{"Nome":{"message":"Teste"}}"#),
            ("_metadata/verified_contents.json", "[]"),
        ]);
        let crx = [b"Cr24".to_vec(), 3u32.to_le_bytes().to_vec(), (header.len() as u32).to_le_bytes().to_vec(), header, zip].concat();
        let (store, dir) = temp_store();
        let ext = install_archive(&store, &crx, None, Some(id_from_key(&author))).unwrap();
        assert_eq!((ext.name.as_str(), ext.version.as_str(), ext.id.as_str()), ("Teste", "1.2", id_from_key(&author).as_str()));
        assert!(!store.extension_dir(&ext.id).join("_metadata").exists());
        assert!(install_archive(&store, &crx, None, Some("a".repeat(32))).is_err(), "ID diferente deve ser recusado");
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn nome_na_lingua_do_app_e_id_que_nao_muda_com_ela() {
        let say = |text: &str| format!(r#"{{"nome":{{"message":"{text}"}}}}"#);
        let package = |all: &[&str]| {
            let files: Vec<(String, String)> = all.iter().map(|l| (format!("_locales/{l}/messages.json"), say(l))).collect();
            let mut list: Vec<(&str, &str)> = files.iter().map(|(n, t)| (n.as_str(), t.as_str())).collect();
            list.push(("manifest.json", r#"{"name":"__MSG_nome__","description":"__MSG_nome__","version":"1","default_locale":"it"}"#));
            zip_with(&list)
        };
        let (store, dir) = temp_store();
        let ext = install_archive(&store, &package(&["it", "en", "en_GB", "pt_PT", "pt_BR", "es_419", "zh_TW", "zh_CN", "ru"]), None, None).unwrap();
        assert_eq!((ext.name.as_str(), ext.description.as_str()), ("pt_BR", "pt_BR"));
        assert_eq!(ext.id, id_from_key(&Sha256::digest("colmeia:pt_BR")));
        let root = store.extension_dir(&ext.id);
        let m = manifest(&root).unwrap();
        let name = |lang| localized(&root, &m, "name", &locales(&root, &m, lang));
        assert_eq!(lang::ALL.map(name), ["pt_BR", "en", "es_419", "it", "it", "ru", "zh_CN"]);
        // O nome guardado noutra língua volta à do app, sem mexer no resto.
        store.save_extension(&Extension { name: "en".into(), ..ext.clone() }).unwrap();
        refresh(&store).unwrap();
        assert_eq!(store.extension(&ext.id).unwrap(), ext);
        // O que decide o ID continua a ser o texto que a extensão escolheu, mesmo com um nome melhor para mostrar.
        let ext = install_archive(&store, &package(&["it", "pt_PT"]), None, None).unwrap();
        assert_eq!((ext.name, ext.id), ("pt_PT".into(), id_from_key(&Sha256::digest("colmeia:it"))));
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn recusa_zip_que_escapa_da_pasta() {
        let (store, dir) = temp_store();
        let zip = zip_with(&[("manifest.json", r#"{"name":"x","version":"1"}"#), ("../../fora.txt", "x")]);
        assert!(install_archive(&store, &zip, None, None).is_err());
        assert!(!dir.join("fora.txt").exists() && store.extensions().unwrap().is_empty());
        assert_eq!(fs::read_dir(dir.join("extensions")).unwrap().count(), 0, "sobrou pasta temporária");
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn atualizacao_que_falha_deixa_a_anterior() {
        let (store, dir) = temp_store();
        let install = |v: &str| install_archive(&store, &zip_with(&[("manifest.json", format!(r#"{{"name":"x","version":"{v}"}}"#).as_str()), ("a.js", v), ("b/c.js", v)]), None, None);
        let id = install("1").unwrap().id;
        let there = store.extension_dir(&id);
        let is_whole = |v: &str| ["a.js", "b/c.js"].iter().all(|f| fs::read_to_string(there.join(f)).is_ok_and(|t| t == v)) && store.extension(&id).unwrap().version == v;
        // Quem lê sem deixar apagar, como a maioria dos programas.
        let held = fs::OpenOptions::new().read(true).share_mode(1).open(there.join("b/c.js")).unwrap();
        assert!(install("2").is_err());
        assert!(is_whole("1"), "a versão instalada foi mexida");
        // Preso só por um instante, como faz o antivírus.
        let freed = std::thread::spawn(move || { std::thread::sleep(std::time::Duration::from_millis(300)); drop(held); });
        install("2").unwrap();
        freed.join().unwrap();
        assert!(is_whole("2"));
        assert_eq!(fs::read_dir(dir.join("extensions")).unwrap().count(), 1, "sobrou pasta temporária");
        // Uma queda com a de antes já guardada e a nova ainda fora do lugar.
        fs::rename(&there, aside(&there, &id)).unwrap();
        put_back(&store);
        assert!(is_whole("2") && !aside(&there, &id).exists());
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn regra_global_com_excecao() {
        let e = |id: &str, all| Extension { id: id.into(), all_profiles: all, ..Default::default() };
        let all = [e("global", true), e("excluida", true), e("propria", false), e("outra", false)];
        let p = Profile { extension_ids: vec!["propria".into()], excluded_extension_ids: vec!["excluida".into()], ..Default::default() };
        let ids: Vec<_> = for_profile(&all, &p).into_iter().map(|e| e.id).collect();
        assert_eq!(ids, ["global", "propria"]);
    }

    #[test]
    fn escolhe_os_perfis_de_cada_extensao() {
        let (store, dir) = temp_store();
        let add = |name: &str, extra: &str| install_archive(&store, &zip_with(&[("manifest.json", &format!(r#"{{"name":"{name}","version":"1"{extra}}}"#))]), None, None).unwrap();
        let (common, vpn) = (add("comum", ""), add("vpn", r#","permissions":["storage","proxy"]"#));
        for (id, proxy) in [("a", None), ("b", Some("px")), ("lixo", None)] {
            store.save_profile(&Profile { id: id.into(), proxy_id: proxy.map(String::from), ..Default::default() }).unwrap();
        }
        store.edit_profile("lixo", |p| { p.deleted_at = Some(now()); Ok(()) }).unwrap();
        let on = |id: &str| {
            let all = store.extensions().unwrap();
            let mut v: Vec<_> = store.all_profiles().unwrap().into_iter().filter(|p| for_profile(&all, p).iter().any(|e| e.id == id)).map(|p| p.id).collect();
            v.sort();
            v
        };
        let pick = |id: &str, all: bool, list: &[&str]| choose(&store, id, all, &list.iter().map(|s| s.to_string()).collect::<Vec<_>>()).unwrap();
        assert_eq!((on(&common.id), common.controls_proxy), (vec!["a".into(), "b".into(), "lixo".into()], false));
        assert!(vpn.controls_proxy && !vpn.all_profiles && on(&vpn.id).is_empty(), "uma que muda o proxy não entra sozinha");

        pick(&common.id, false, &["b"]);
        assert_eq!(on(&common.id), ["b", "lixo"], "quem está na lixeira fica como estava");
        store.save_profile(&Profile { id: "c".into(), ..Default::default() }).unwrap();
        assert_eq!(on(&common.id), ["b", "lixo"]);
        pick(&common.id, true, &["a"]);
        store.save_profile(&Profile { id: "d".into(), ..Default::default() }).unwrap();
        assert_eq!(on(&common.id), ["a", "d", "lixo"], "os novos entram");

        // Com proxy, só com a escolha da pessoa, mesmo valendo para todos.
        pick(&vpn.id, true, &["a", "b"]);
        assert_eq!(on(&vpn.id), ["a", "b"]);
        store.save_profile(&Profile { id: "e".into(), proxy_id: Some("px".into()), ..Default::default() }).unwrap();
        store.save_profile(&Profile { id: "f".into(), ..Default::default() }).unwrap();
        assert_eq!(on(&vpn.id), ["a", "b", "f"]);
        // Instalada antes de o app olhar isso: ninguém perde o que já tinha.
        store.save_extension(&Extension { controls_proxy: false, ..store.extension(&vpn.id).unwrap() }).unwrap();
        let before = on(&vpn.id);
        refresh(&store).unwrap();
        assert!(on(&vpn.id) == before && before.contains(&"e".to_string()) && store.extension(&vpn.id).unwrap().controls_proxy);
        // Atualizar não muda as escolhas.
        add("vpn", r#","permissions":["proxy"]"#);
        assert_eq!(on(&vpn.id), before);
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn icone_da_extensao() {
        let (store, dir) = temp_store();
        let add = |name: &str, extra: &str, files: &[&str]| {
            let m = format!(r#"{{"name":"{name}","version":"1",{extra}}}"#);
            let all: Vec<(&str, &str)> = files.iter().map(|f| (*f, *f)).chain([("manifest.json", m.as_str())]).collect();
            icon(&store, &install_archive(&store, &zip_with(&all), None, None).unwrap().id)
        };
        let data = |kind: &str, text: &str| Some(format!("data:image/{kind};base64,{}", B64.encode(text)));
        assert_eq!(add("a", r#""icons":{"16":"i/16.png","128":"/i/128.png","64":"i/64.png"}"#, &["i/16.png", "i/64.png", "i/128.png"]), data("png", "i/64.png"));
        assert_eq!(add("b", r#""icons":{"16":"16.png","48":"48.PNG"}"#, &["16.png", "48.PNG"]), data("png", "48.PNG"));
        assert_eq!(add("c", r#""icons":{"64":"falta.png","32":"32.svg"}"#, &["32.svg"]), data("svg+xml", "32.svg"), "o que falta é pulado");
        assert_eq!(add("d", r#""action":{"default_icon":"acao.png"}"#, &["acao.png"]), data("png", "acao.png"));
        fs::write(dir.join("fora.png"), "segredo").unwrap();
        assert_eq!(add("e", r#""icons":{"64":"../../fora.png","32":"pagina.html"}"#, &["pagina.html"]), None, "nada de fora da extensão");
        assert_eq!(add("f", r#""description":"sem ícone""#, &[]), None);
        drop(store);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn manifest_com_comentarios() {
        let s = strip_json_comments("{// a\n\"u\":\"http://x\\\"//y\"}");
        assert_eq!(serde_json::from_str::<Value>(&s).unwrap()["u"], "http://x\"//y");
    }
}
