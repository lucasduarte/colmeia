//! A língua dos textos que chegam à pessoa. O código está em português, e as frases dele são as chaves das outras línguas: sem
//! tradução, aparece o português. As da interface ficam em `ui/src/lang`.

use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{atomic::{AtomicU8, Ordering::Relaxed}, LazyLock},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    Pt,
    Es,
    Fr,
    De,
    Ru,
    Zh,
    /// Também a de quem traz um backup de uma versão com línguas que esta ainda não tem.
    #[default]
    #[serde(other)]
    En,
}

type Words = LazyLock<HashMap<String, String>>;
fn read(text: &str) -> HashMap<String, String> {
    serde_json::from_str(text).expect("tradução")
}
static EN: Words = LazyLock::new(|| read(include_str!("../lang/en.json")));
static ES: Words = LazyLock::new(|| read(include_str!("../lang/es.json")));
static FR: Words = LazyLock::new(|| read(include_str!("../lang/fr.json")));
static DE: Words = LazyLock::new(|| read(include_str!("../lang/de.json")));
static RU: Words = LazyLock::new(|| read(include_str!("../lang/ru.json")));
static ZH: Words = LazyLock::new(|| read(include_str!("../lang/zh.json")));

fn words(lang: Lang) -> Option<&'static HashMap<String, String>> {
    Some(match lang {
        Lang::Pt => return None,
        Lang::En => &EN,
        Lang::Es => &ES,
        Lang::Fr => &FR,
        Lang::De => &DE,
        Lang::Ru => &RU,
        Lang::Zh => &ZH,
    })
}

pub(crate) const ALL: [Lang; 7] = [Lang::Pt, Lang::En, Lang::Es, Lang::Fr, Lang::De, Lang::Ru, Lang::Zh];
static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn set(lang: Lang) {
    CURRENT.store(ALL.iter().position(|l| *l == lang).unwrap_or(0) as u8, Relaxed);
}

pub fn current() -> Lang {
    ALL[CURRENT.load(Relaxed) as usize]
}

fn find(text: &'static str) -> &'static str {
    words(current()).and_then(|w| w.get(text)).map_or(text, String::as_str)
}

/// Como o Windows e os navegadores chamam a língua.
pub fn locale(lang: Lang) -> &'static str {
    match lang {
        Lang::En => "en-US",
        Lang::Pt => "pt-BR",
        Lang::Es => "es",
        Lang::Fr => "fr",
        Lang::De => "de",
        Lang::Ru => "ru",
        Lang::Zh => "zh-CN",
    }
}

/// O texto em todas as línguas: um título de planilha gravado numa continua valendo depois da troca.
pub fn spellings(text: &'static str) -> impl Iterator<Item = &'static str> {
    std::iter::once(text).chain(ALL[1..].iter().filter_map(move |l| words(*l)?.get(text).map(String::as_str)))
}

/// Nomes separados como a língua separa.
pub fn list<T: AsRef<str>>(items: impl IntoIterator<Item = T>) -> String {
    let all: Vec<T> = items.into_iter().collect();
    all.iter().map(AsRef::as_ref).collect::<Vec<_>>().join(if current() == Lang::Zh { "、" } else { ", " })
}

/// O que separa uma parte da outra fora das frases dos dicionários: o chinês usa sinais de largura inteira, sem espaço depois, e o
/// francês põe um espaço antes.
pub fn colon() -> &'static str {
    match current() { Lang::Zh => "：", Lang::Fr => "\u{a0}: ", _ => ": " }
}
pub fn semicolon() -> &'static str {
    match current() { Lang::Zh => "；", Lang::Fr => "\u{a0}; ", _ => "; " }
}
pub fn stop() -> &'static str {
    if current() == Lang::Zh { "。" } else { ". " }
}

/// O erro e o que o causou.
pub fn chain(e: &anyhow::Error) -> String {
    e.chain().map(|c| c.to_string()).collect::<Vec<_>>().join(colon())
}

/// Como a data é escrita, e lida de volta.
pub fn date_format() -> &'static str {
    match current() {
        Lang::En => "%m/%d/%Y",
        Lang::De | Lang::Ru => "%d.%m.%Y",
        Lang::Zh => "%Y-%m-%d",
        Lang::Pt | Lang::Es | Lang::Fr => "%d/%m/%Y",
    }
}

/// Uma frase sem valores. Quem chama é a `t!`, ou quem guardou o texto numa constante com a `k!`.
pub fn say(text: &'static str) -> String {
    place(find(text), &[])
}

/// Uma frase com valores. Quem chama é a `t!`.
pub fn fill(text: &'static str, values: &[(&str, String)]) -> String {
    place(find(text), values)
}

/// Como o `format!`: `{}` é o próximo valor, `{nome}` é aquele, e `{{` é uma chave de verdade. O formato já foi aplicado.
fn place(text: &str, values: &[(&str, String)]) -> String {
    let (mut out, mut rest, mut next) = (String::with_capacity(text.len() + 32), text, 0);
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        if rest.starts_with("{{") || rest.starts_with("}}") {
            out.push_str(&rest[..1]);
            rest = &rest[2..];
            continue;
        }
        let Some(end) = rest.find('}') else { break };
        let name = rest[1..end].split(':').next().unwrap_or_default().trim();
        let key = if name.is_empty() { next += 1; (next - 1).to_string() } else { name.to_string() };
        out.push_str(values.iter().find(|(k, _)| *k == key).map_or(&rest[..=end], |(_, v)| v));
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Um texto que fica numa constante e só é traduzido na hora de mostrar, por `lang::say`.
#[macro_export]
macro_rules! k {
    ($text:literal) => { $text };
}

/// Como os da `anyhow`, com o texto na língua escolhida.
#[macro_export]
macro_rules! bail {
    ($text:literal $($rest:tt)*) => { return ::core::result::Result::Err(::anyhow::Error::msg($crate::t!($text $($rest)*))) };
    ($($other:tt)*) => { ::anyhow::bail!($($other)*) };
}

#[macro_export]
macro_rules! ensure {
    ($ok:expr, $text:literal $($rest:tt)*) => { if !$ok { $crate::bail!($text $($rest)*) } };
    ($($other:tt)*) => { ::anyhow::ensure!($($other)*) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use regex::Regex;
    use std::{collections::BTreeSet, path::Path};

    /// As frases que o código dá a `t!`, `k!`, `bail!` e `ensure!`. As feitas só de valores não têm o que traduzir.
    fn texts(code: &str) -> Vec<String> {
        let re = |r: &str| Regex::new(r).unwrap();
        let code = re(r"#\[cfg\(test\)\]\s+(?:#\[.*\]\s+)*(?:pub(?:\(crate\))? )?mod ").split(code).next().unwrap();
        let code = re(r"(?m)^\s*//.*$").replace_all(code, "");
        let (call, token) = (re(r"(?:^|[^:\w])(t|k|bail|ensure)!\("), re(r#"(?s)\br"[^"]*"|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])'|[(\[{)\]},]"#));
        let (literal, broken) = (re(r#"(?s)^\s*("(?:\\.|[^"\\])*")"#), re(r"\\\r?\n\s*"));
        let mut found = vec![];
        for c in call.captures_iter(&code) {
            let mut rest = &code[c.get(0).unwrap().end()..];
            if &c[1] == "ensure" {
                let mut depth = 0;
                let comma = token.find_iter(rest).find(|t| {
                    depth += match t.as_str() { "(" | "[" | "{" => 1, ")" | "]" | "}" => -1, _ => 0 };
                    depth < 0 || depth == 0 && t.as_str() == ","
                });
                rest = &rest[comma.unwrap().end()..];
            }
            if let Some(text) = literal.captures(rest) {
                let text = broken.replace_all(&text[1], "").replace("\r\n", "\n").replace('\n', "\\n");
                found.push(serde_json::from_str(&text).unwrap());
            }
        }
        found.retain(|t: &String| re(r"\{[^{}]*\}").replace_all(t, "").chars().any(char::is_alphabetic));
        found
    }

    fn slots(text: &str) -> BTreeSet<String> {
        let mut next = 0;
        let text = text.replace("{{", "").replace("}}", "");
        let slot = Regex::new(r"\{([^{}:]*)[^{}]*\}").unwrap();
        slot.captures_iter(&text).map(|c| if c[1].is_empty() { next += 1; (next - 1).to_string() } else { c[1].trim().to_string() }).collect()
    }

    #[test]
    fn cada_lingua_tem_todas_as_mensagens() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut wanted = BTreeSet::new();
        for dir in [root.join("src"), root.join("../../src-tauri/src"), root.join("../../src-tauri/src/bin")] {
            for file in std::fs::read_dir(dir).unwrap().map(|f| f.unwrap().path()).filter(|f| f.extension().is_some_and(|e| e == "rs") && !f.ends_with("lang.rs")) {
                wanted.extend(texts(&std::fs::read_to_string(file).unwrap()));
            }
        }
        assert!(wanted.len() > 500, "{}", wanted.len());
        for lang in &ALL[1..] {
            let words = words(*lang).unwrap();
            let missing: Vec<_> = wanted.iter().filter(|t| words.get(*t).is_none_or(|w| w.trim().is_empty())).collect();
            let unused: Vec<_> = words.keys().filter(|t| !wanted.contains(*t)).collect();
            let wrong: Vec<_> = words.iter().filter(|(t, w)| slots(t) != slots(w)).collect();
            assert!(missing.is_empty() && unused.is_empty() && wrong.is_empty(), "{lang:?}\nfaltam: {missing:#?}\nsobram: {unused:#?}\ncom outros valores: {wrong:#?}");
        }
    }

    #[test]
    fn os_valores_entram_onde_a_traducao_pede() {
        let v = |list: &[(&'static str, &str)]| list.iter().map(|(k, v)| (*k, v.to_string())).collect::<Vec<_>>();
        assert_eq!(place("{1} antes de {0}", &v(&[("0", "a"), ("1", "b")])), "b antes de a");
        assert_eq!(place("{} e {}, {name:#}", &v(&[("0", "{1}"), ("1", "b"), ("name", "c")])), "{1} e b, c", "um valor com chaves não é lido de novo");
        assert_eq!(place("use {{{{senha}}}} em {{{x}}} {outro}", &v(&[("x", "1")])), "use {{senha}} em {1} {outro}");
        let name = "Loja";
        assert_eq!(crate::t!("{name} tem {} de {:>3}", 1, 2), "Loja tem 1 de   2");
    }

    #[test]
    fn sem_escolha_o_app_fala_ingles() {
        let of = |v: &str| serde_json::from_str::<crate::model::Settings>(v).unwrap().language;
        assert_eq!([of("{}"), of(r#"{"language":"pt"}"#), of(r#"{"language":"tlh"}"#)], [Lang::En, Lang::Pt, Lang::En]);
    }
}
