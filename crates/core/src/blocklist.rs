//! Listas de domínios de anúncios e rastreadores, aplicadas no encaminhador local.
//!
//! As listas são do projeto HaGeZi (GPL-3.0). Não acompanham o app: são baixadas quando a pessoa pede.

use crate::{bail, ensure, model::{BlockLevel, Settings}, t};
use anyhow::{Context, Result};
use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

const SOURCE: &str = "https://cdn.jsdelivr.net/gh/hagezi/dns-blocklists@latest/wildcard";

pub struct Blocklist {
    domains: HashSet<Box<str>>,
    exceptions: HashSet<String>,
}

impl Blocklist {
    pub fn new(text: &str, exceptions: &[String]) -> Self {
        Self { domains: text.lines().filter_map(domain).collect(), exceptions: exceptions.iter().map(|e| crate::sites::host(e)).collect() }
    }

    pub fn len(&self) -> usize {
        self.domains.len()
    }

    pub fn is_empty(&self) -> bool {
        self.domains.is_empty()
    }

    /// Um domínio na lista vale para os subdomínios; uma exceção também, e vence a lista.
    pub fn blocks(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_lowercase();
        let parents = || std::iter::successors(Some(host.as_str()), |h| h.split_once('.').map(|(_, rest)| rest));
        !parents().any(|h| self.exceptions.contains(h)) && parents().any(|h| self.domains.contains(h))
    }
}

/// Entende uma lista de domínios, um arquivo `hosts` e o formato `||site^` dos bloqueadores.
fn domain(line: &str) -> Option<Box<str>> {
    let line = line.trim();
    let end = line.match_indices('#').find(|(i, _)| *i == 0 || line[..*i].ends_with(char::is_whitespace)).map_or(line.len(), |(i, _)| i);
    let line = line[..end].trim();
    // Nas listas dos bloqueadores, `!` e `[` abrem comentários, e um `#` colado no nome só esconde um pedaço da página daquele site.
    if line.starts_with(['!', '[']) || line.contains('#') {
        return None;
    }
    let name = match line.strip_prefix("||") {
        Some(rule) => rule.strip_suffix('^')?,
        None => line.split_whitespace().last()?.trim_start_matches("*."),
    };
    let ok = name.contains('.') && name.parse::<std::net::IpAddr>().is_err() && name.chars().all(|c| c.is_alphanumeric() || ".-_".contains(c));
    ok.then(|| name.to_lowercase().into())
}

pub fn file(dir: &Path, level: BlockLevel) -> PathBuf {
    let name = match level {
        BlockLevel::Light => "leve",
        BlockLevel::Normal => "normal",
        BlockLevel::Pro => "forte",
        BlockLevel::Custom => "propria",
    };
    dir.join("blocklists").join(name).with_extension("txt")
}

/// `None` quando a lista escolhida ainda não foi baixada.
pub fn load(dir: &Path, s: &Settings) -> Option<Blocklist> {
    let text = fs::read(file(dir, s.block_level)).ok()?;
    Some(Blocklist::new(&String::from_utf8_lossy(&text), &s.block_exceptions))
}

pub fn age(dir: &Path, level: BlockLevel) -> Option<Duration> {
    let changed = fs::metadata(file(dir, level)).ok()?.modified().ok()?;
    Some(SystemTime::now().duration_since(changed).unwrap_or_default())
}

/// Devolve quantos domínios a lista tem.
pub async fn download(dir: &Path, level: BlockLevel) -> Result<usize> {
    let name = match level {
        BlockLevel::Light => "light",
        BlockLevel::Normal => "multi",
        BlockLevel::Pro => "pro",
        BlockLevel::Custom => bail!("escolha o arquivo da sua lista"),
    };
    let http = reqwest::Client::builder().timeout(Duration::from_secs(120)).build()?;
    let text = http.get(format!("{SOURCE}/{name}-onlydomains.txt")).send().await?.error_for_status()?.text().await?;
    save(dir, level, &text)
}

pub fn import(dir: &Path, from: &Path) -> Result<usize> {
    save(dir, BlockLevel::Custom, &String::from_utf8_lossy(&fs::read(from).context(t!("não foi possível ler a lista"))?))
}

fn save(dir: &Path, level: BlockLevel, text: &str) -> Result<usize> {
    let count = Blocklist::new(text, &[]).len();
    ensure!(count > 0, "nenhum domínio reconhecido na lista");
    let path = file(dir, level);
    fs::create_dir_all(path.parent().context(t!("pasta das listas"))?)?;
    let part = path.with_extension("part");
    fs::write(&part, text)?;
    fs::rename(&part, &path)?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::Temp;

    #[test]
    fn dominios_subdominios_e_excecoes() {
        let list = "# título\nanuncios.com\n*.rastro.net\n0.0.0.0 hosts.com # nota\n||bloq.io^\n||meio.io/x^$script\nlocalhost\n127.0.0.1\n\
            [Adblock Plus 2.0]\n! globo.com\nuol.com.br##.pub\nuol.com.br###id\nuol.com.br#@#.x\nuol.com.br##div a.b\nuol.com.br##div #c\nuol.com.br#?#div:has(.x)\n";
        let b = Blocklist::new(list, &["https://ok.anuncios.com/".into()]);
        assert_eq!(b.len(), 4);
        assert!(["anuncios.com", "a.b.Anuncios.com", "rastro.net", "x.rastro.net.", "hosts.com", "bloq.io"].iter().all(|h| b.blocks(h)));
        assert!(!["ok.anuncios.com", "x.ok.anuncios.com", "meusanuncios.com", "com", "meio.io", "127.0.0.1", "globo.com", "uol.com.br", "a.b"].iter().any(|h| b.blocks(h)));
    }

    #[test]
    fn lista_ruim_nao_substitui_a_boa() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        fs::create_dir_all(&dir).unwrap();
        let from = dir.join("lista.txt");
        let bring = |text: &str| { fs::write(&from, text).unwrap(); import(&dir, &from) };
        assert_eq!(bring("anuncios.com\nrastro.net\n").unwrap(), 2);
        assert!(bring("isto não é uma lista\n").unwrap_err().to_string().contains("nenhum domínio reconhecido"));
        let kept = load(&dir, &Settings { block_level: BlockLevel::Custom, ..Default::default() }).unwrap();
        assert!(kept.len() == 2 && kept.blocks("www.anuncios.com"), "a lista boa se perdeu");
        assert_eq!(fs::read_dir(dir.join("blocklists")).unwrap().map(|f| f.unwrap().file_name()).collect::<Vec<_>>(), ["propria.txt"]);
    }
}
