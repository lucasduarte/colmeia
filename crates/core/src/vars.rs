//! Variáveis dos roteiros: `{{nome}}` nos campos de texto e `vars.nome` no JavaScript.

use crate::{lang::{self, Lang}, model::Compare, bail, ensure, t};
use anyhow::{Context, Result};
use hmac::{Hmac, KeyInit, Mac};
use regex::Regex;
use serde_json::{json, Value};
use std::{collections::HashMap, sync::LazyLock};

static SLOT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{\{([^{}]*)\}\}").unwrap());

/// As variáveis prontas em português e em inglês. Os dois nomes valem em qualquer língua: trocar a do app não estraga um roteiro.
const NAMES: [(&str, &str); 22] = [
    ("perfil", "profile"), ("nome", "name"), ("notas", "notes"), ("usuario", "username"), ("senha", "password"), ("chave2fa", "key2fa"),
    ("indice", "index"), ("linha", "row"), ("volta", "iteration"), ("elemento", "element"), ("texto", "text"), ("resultado", "result"), ("codigo", "code"),
    ("titulo", "title"), ("data", "date"), ("hora", "time"), ("aleatorio", "random"), ("sorteio", "pick"),
    // As que o gravador põe no lugar dos dados de um cartão.
    ("cartao", "card"), ("validade", "expiry"), ("mes_validade", "expiry_month"), ("ano_validade", "expiry_year"),
];

pub fn portuguese(name: &str) -> &str {
    NAMES.iter().find(|(_, en)| *en == name).map_or(name, |(pt, _)| *pt)
}

fn english(name: &str) -> &str {
    NAMES.iter().find(|(pt, _)| *pt == name).map_or(name, |(_, en)| *en)
}

/// O nome que a tela mostra de uma variável pronta.
pub fn local(name: &str, lang: Lang) -> &str {
    if lang == Lang::Pt { name } else { english(name) }
}

/// Em inglês e em chinês, o ponto é o separador decimal, e a vírgula, o de milhares.
pub fn point() -> bool {
    matches!(lang::current(), Lang::En | Lang::Zh)
}

#[derive(Debug, Clone, Default)]
pub struct Vars(HashMap<String, Value>);

/// "Preço " e "preco" são a mesma variável: quem escreve não precisa acertar acento nem maiúscula.
pub fn key(name: &str) -> String {
    name.trim()
        .to_lowercase()
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

impl Vars {
    pub fn set(&mut self, name: &str, value: impl Into<Value>) {
        self.0.insert(key(name), value.into());
    }

    /// Uma variável pronta que o roteiro refaz. Fora do português, quem a usa escreve o nome em inglês, e o valor de uma coluna
    /// "Element" passaria na frente.
    pub fn renew(&mut self, name: &str, value: impl Into<Value>, lang: Lang) {
        if lang != Lang::Pt {
            self.remove(english(name));
        }
        self.set(name, value);
    }

    /// Só com este nome mesmo, sem o da outra língua.
    pub fn own(&self, name: &str) -> Option<&Value> {
        self.0.get(&key(name))
    }

    pub fn get(&self, name: &str) -> Option<&Value> {
        let name = key(name);
        self.0.get(&name).or_else(|| self.0.get(portuguese(&name))).or_else(|| self.0.get(english(&name)))
    }

    pub fn remove(&mut self, name: &str) {
        self.0.remove(&key(name));
    }

    /// Para o JavaScript: as prontas vão com os dois nomes.
    pub fn json(&self) -> Value {
        let mut all = self.0.clone();
        for name in NAMES.iter().flat_map(|(pt, en)| [*pt, *en]) {
            if let Some(v) = self.get(name) {
                all.insert(name.into(), v.clone());
            }
        }
        json!(all)
    }

    /// Nomes entre chaves no texto, já normalizados.
    pub fn names(text: &str) -> Vec<String> {
        SLOT.captures_iter(text).map(|c| key(&c[1])).collect()
    }

    /// Cada `{{…}}` do texto como está escrito, uma vez só.
    pub fn slots(text: &str) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for m in SLOT.find_iter(text) {
            if !out.iter().any(|o| o == m.as_str()) {
                out.push(m.as_str().into());
            }
        }
        out
    }

    /// Troca os `{{…}}` que `with` conhece e deixa os outros como estão. O que entrou no lugar de um não é lido de novo.
    pub fn swap(text: &str, with: impl Fn(&str) -> Option<String>) -> String {
        SLOT.replace_all(text, |c: &regex::Captures| with(&c[0]).unwrap_or_else(|| c[0].into())).into_owned()
    }

    /// Troca cada `{{…}}` pelo valor. Um nome desconhecido é erro: digitar `{{emial}}` num site
    /// passaria despercebido.
    pub fn fill(&self, text: &str) -> Result<String> {
        let mut out = String::with_capacity(text.len());
        let mut last = 0;
        for c in SLOT.captures_iter(text) {
            let whole = c.get(0).unwrap();
            out += &text[last..whole.start()];
            out += &self.value(&c[1])?;
            last = whole.end();
        }
        Ok(out + &text[last..])
    }

    fn value(&self, name: &str) -> Result<String> {
        let now = chrono::Local::now();
        match portuguese(&key(name)) {
            // Uma coluna "Date" não toma o lugar da data de hoje de quem escreveu `{{data}}`.
            "data" if self.own(name).is_none() => return Ok(now.format(lang::date_format()).to_string()),
            "hora" if self.own(name).is_none() => return Ok(now.format("%H:%M:%S").to_string()),
            _ => {}
        }
        if let Some(v) = self.get(name) {
            return Ok(to_text(v));
        }
        // O texto do sorteio mantém acentos e maiúsculas, por isso parte do original.
        if let Some((what, args)) = name.split_once(':') {
            match portuguese(&key(what)) {
                "aleatorio" => {
                    let (a, b) = args.split_once('-').with_context(|| t!("use {{{{aleatorio:1-100}}}}, não {{{{{name}}}}}"))?;
                    let (a, b): (u64, u64) = (a.trim().parse()?, b.trim().parse()?);
                    ensure!(a <= b, "em {{{{{name}}}}} o primeiro número precisa ser o menor");
                    return Ok((a + random(b - a + 1)).to_string());
                }
                "sorteio" => {
                    let options: Vec<&str> = args.split('|').collect();
                    return Ok(options[random(options.len() as u64) as usize].trim().to_string());
                }
                _ => {}
            }
        }
        bail!("não existe a variável {{{{{}}}}}. Disponíveis: {}", name.trim(), lang::list(self.known(lang::current())))
    }

    fn known(&self, lang: Lang) -> Vec<&str> {
        let mut all: Vec<&str> = self.0.keys().map(|k| Some(local(k, lang)).filter(|n| !self.0.contains_key(*n)).unwrap_or(k)).collect();
        all.sort_unstable();
        all
    }
}

pub fn random(below: u64) -> u64 {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).ok();
    u64::from_le_bytes(b) % below.max(1)
}

pub fn to_text(v: &Value) -> String {
    match v {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().map(to_text).collect::<Vec<_>>().join(", "),
        other => other.to_string(),
    }
}

/// Um separador sozinho, seguido de três algarismos, separa milhares: "1.234", mas não "0,350". Com `point`, só a vírgula separa.
pub fn thousands(number: &str, point: bool) -> bool {
    number.split_once(|c: char| c == ',' || c == '.' && !point).is_some_and(|(whole, rest)| rest.len() == 3 && !matches!(whole, "" | "0" | "-" | "-0"))
}

/// Entende "1.234,56", "1,234.56", "1 234,56", "R$ 10" e "87%": o separador que aparece por último é o decimal. Um texto
/// com mais de um número, como "3 de 10", não tem valor: qualquer escolha poderia ser a errada. `point` decide o que "1.234" vale.
pub fn number(text: &str, point: bool) -> Option<f64> {
    static NUMBER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[-\u{2212}]?(?:[0-9]{1,3}(?:[ \u{a0}\u{202f}][0-9]{3})+(?:[.,][0-9]+)?|[.,]?[0-9](?:[0-9.,]*[0-9])?)").unwrap());
    let before = |at: usize| text[..at].chars().next_back().filter(|c| c.is_alphanumeric());
    let all: Vec<_> = NUMBER.find_iter(text).collect();
    // Colado numa letra faz parte de um nome, como em "m2", a não ser que seja o único.
    let alone: Vec<_> = all.iter().filter(|m| before(m.start()).is_none_or(|c| !c.is_alphabetic())).collect();
    let found = match &all[..] {
        [one] => one,
        _ if alone.len() == 1 => alone[0],
        _ => return None,
    };
    // Em "covid-19" e "01-02", o traço não é um sinal.
    let sign = if found.as_str().starts_with(['-', '\u{2212}']) && before(found.start()).is_none() { "-" } else { "" };
    let t: String = sign.chars().chain(found.as_str().chars().filter(|c| c.is_ascii_digit() || ".,".contains(*c))).collect();
    let (comma, dot) = (t.rfind(','), t.rfind('.'));
    let decimal = match (comma, dot) {
        (Some(c), Some(d)) => Some(if c > d { ',' } else { '.' }),
        // Repetido, também separa milhares.
        (Some(i), None) | (None, Some(i)) => {
            let sep = t.as_bytes()[i] as char;
            (t.matches(sep).count() == 1 && !thousands(&t, point)).then_some(sep)
        }
        (None, None) => None,
    };
    let clean: String = t.chars().filter_map(|c| if Some(c) == decimal { Some('.') } else { (c != ',' && c != '.').then_some(c) }).collect();
    clean.parse().ok()
}

/// Uma caixa VERDADEIRO/FALSO da planilha vira "sim" ou "não" na língua do app, e a comparação pode ter sido escrita em outra.
fn truth(text: &str) -> Option<bool> {
    let text = text.to_lowercase();
    let is = |word: &'static str, usual: &str| text == usual || lang::spellings(word).any(|w| w.to_lowercase() == text);
    if is("sim", "true") { Some(true) } else { is("não", "false").then_some(false) }
}

pub fn compare(left: &str, op: Compare, right: &str) -> Result<bool> {
    let (l, r) = (left.trim(), right.trim());
    let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase() || truth(a).is_some_and(|t| truth(b) == Some(t));
    let numbers = || -> Result<(f64, f64)> {
        let n = |t: &str| number(t, point()).with_context(|| t!("“{t}” não é um número, ou traz mais de um"));
        Ok((n(l)?, n(r)?))
    };
    Ok(match op {
        Compare::Equals => same(l, r),
        Compare::Differs => !same(l, r),
        Compare::Contains => l.to_lowercase().contains(&r.to_lowercase()),
        Compare::Lacks => !l.to_lowercase().contains(&r.to_lowercase()),
        Compare::Greater => numbers().map(|(a, b)| a > b)?,
        Compare::Less => numbers().map(|(a, b)| a < b)?,
        Compare::Empty => l.is_empty(),
        Compare::Filled => !l.is_empty(),
        Compare::Matches => Regex::new(r).context(t!("expressão regular inválida"))?.is_match(l),
    })
}

/// Como gerar o código. A chave sozinha usa o que quase todo site usa; o link `otpauth://` pode pedir outra coisa.
struct Otp {
    secret: String,
    hash: String,
    digits: u32,
    period: u64,
}

fn otp(secret: &str) -> Result<Otp> {
    let link = url::Url::parse(secret.trim()).ok().filter(|u| u.scheme() == "otpauth");
    let part = |name: &str| link.as_ref().and_then(|u| u.query_pairs().find(|(k, v)| k == name && !v.is_empty()).map(|(_, v)| v.into_owned()));
    let number = |name: &str, usual: u64, valid: std::ops::RangeInclusive<u64>| match part(name) {
        None => Ok(usual),
        Some(v) => v.parse::<u64>().ok().filter(|n| valid.contains(n)).with_context(|| t!("o link de 2FA pede {name}={v}, que o app não sabe gerar")),
    };
    Ok(Otp {
        secret: if link.is_some() { part("secret").context(t!("o link não traz a chave"))? } else { secret.into() },
        hash: part("algorithm").unwrap_or_else(|| "SHA1".into()),
        digits: number("digits", 6, 6..=8)? as u32,
        period: number("period", 30, 1..=3600)?,
    })
}

/// A chave sozinha, sem o link nem os espaços com que os sites a mostram.
pub fn otp_key(secret: &str) -> Option<String> {
    otp(secret).ok().map(|o| o.secret.chars().filter(|c| !c.is_whitespace() && !"-=".contains(*c)).collect())
}

/// De quantos em quantos segundos o código muda.
pub fn totp_period(secret: &str) -> Result<u64> {
    Ok(otp(secret)?.period)
}

fn sign<M: KeyInit + Mac>(key: &[u8], step: u64) -> Result<Vec<u8>> {
    let mut mac = <M as KeyInit>::new_from_slice(key)?;
    mac.update(&step.to_be_bytes());
    Ok(mac.finalize().into_bytes().iter().copied().collect())
}

/// Código dos aplicativos autenticadores (RFC 6238). Aceita a chave ou o link `otpauth://`.
pub fn totp(secret: &str, unix: u64) -> Result<String> {
    let otp = otp(secret)?;
    let (mut bits, mut count, mut bytes) = (0u32, 0, vec![]);
    for c in otp.secret.chars().filter(|c| !c.is_whitespace() && !"-=".contains(*c)) {
        let v = "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567".find(c.to_ascii_uppercase()).context(t!("a chave de 2FA só pode ter letras de A a Z e números de 2 a 7"))?;
        bits = bits << 5 | v as u32;
        count += 5;
        if count >= 8 {
            count -= 8;
            bytes.push((bits >> count) as u8);
            bits &= (1 << count) - 1;
        }
    }
    ensure!(!bytes.is_empty(), "a chave de 2FA está vazia");
    let step = unix / otp.period;
    let h = match otp.hash.to_uppercase().replace('-', "").as_str() {
        "SHA1" => sign::<Hmac<sha1::Sha1>>(&bytes, step)?,
        "SHA256" => sign::<Hmac<sha2::Sha256>>(&bytes, step)?,
        "SHA512" => sign::<Hmac<sha2::Sha512>>(&bytes, step)?,
        _ => bail!("o link de 2FA pede algorithm={}, que o app não sabe gerar", otp.hash),
    };
    let at = (h[h.len() - 1] & 15) as usize;
    let code = u32::from_be_bytes([h[at], h[at + 1], h[at + 2], h[at + 3]]) & 0x7fff_ffff;
    Ok(format!("{:0width$}", code % 10u32.pow(otp.digits), width = otp.digits as usize))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preenche_e_acusa_nome_errado() {
        let mut v = Vars::default();
        v.set("Preço", "10");
        v.set("Lista", json!(["a", "b"]));
        v.set("volta", 3);
        assert_eq!(v.fill("{{preco}}/{{ PREÇO }}/{{lista}}/{{volta}}").unwrap(), "10/10/a, b/3");
        assert_eq!(v.fill("sem {chaves} {{}").unwrap(), "sem {chaves} {{}");
        let e = v.fill("{{preso}}").unwrap_err().to_string();
        assert!(e.contains("{{preso}}") && e.contains("lista, preco, volta"), "{e}");
        // O valor não é interpretado de novo.
        v.set("x", "{{preco}}");
        assert_eq!(v.fill("{{x}}").unwrap(), "{{preco}}");
    }

    #[test]
    fn cada_variavel_pronta_tem_dois_nomes() {
        let mut v = Vars::default();
        for (name, value) in [("nome", "Loja 1"), ("usuario", "ana"), ("volta", "2"), ("Password", "da planilha")] {
            v.set(name, value);
        }
        assert_eq!(v.fill("{{name}} {{nome}} {{Username}} {{iteration}} {{senha}}").unwrap(), "Loja 1 Loja 1 ana 2 da planilha");
        assert_eq!((&v.json()["username"], &v.json()["usuario"], &v.json()["profile"]), (&json!("ana"), &json!("ana"), &Value::Null));
        assert_eq!(v.known(Lang::Pt), ["nome", "password", "usuario", "volta"]);
        assert_eq!(v.known(Lang::En), ["iteration", "name", "password", "username"]);
        // Uma coluna "Name" vale mais para quem pede `{{name}}`, e só para ele.
        v.set("Name", "Ana");
        assert_eq!(v.fill("{{name}}, {{nome}}").unwrap(), "Ana, Loja 1");
        assert_eq!(v.known(Lang::En), ["iteration", "name", "nome", "password", "username"]);
        v.renew("nome", "Bia", Lang::Pt);
        assert_eq!(v.fill("{{name}}, {{nome}}").unwrap(), "Ana, Bia");
        v.renew("nome", "Bia", Lang::Fr);
        assert_eq!(v.fill("{{name}}, {{nome}}").unwrap(), "Bia, Bia");
        for (pt, en) in NAMES {
            assert_eq!((portuguese(en), english(pt), portuguese(pt), english(en)), (pt, en, pt, en));
        }
        assert_eq!((local("senha", Lang::Pt), local("senha", Lang::De), local("email", Lang::En)), ("senha", "password", "email"));
    }

    #[test]
    fn data_e_hora_so_perdem_para_o_mesmo_nome() {
        let mut v = Vars::default();
        assert_eq!((v.fill("{{date}}").unwrap(), v.fill("{{time}}").unwrap().len()), (v.fill("{{data}}").unwrap(), 8));
        v.set("Date", "da planilha");
        assert_eq!((v.fill("{{date}}").unwrap().as_str(), v.fill("{{data}}").unwrap().len()), ("da planilha", 10));
    }

    #[test]
    fn sim_e_igual_em_todas_as_linguas() {
        for (a, b, want) in [("yes", "sim", true), ("TRUE", "Sí", true), ("да", "是", true), ("false", "não", true), ("nein", "No", true), ("sim", "não", false), ("sim", "simples", false), ("", "false", false)] {
            assert_eq!((compare(a, Compare::Equals, b).unwrap(), compare(a, Compare::Differs, b).unwrap()), (want, !want), "{a} {b}");
        }
    }

    #[test]
    fn sorteios() {
        let v = Vars::default();
        for _ in 0..200 {
            for (number, text) in [("{{aleatório:5-7}}", "{{sorteio:Olá|e aí}}"), ("{{Random:5-7}}", "{{pick:Olá|e aí}}")] {
                assert!((5..=7).contains(&v.fill(number).unwrap().parse::<u64>().unwrap()));
                assert!(["Olá", "e aí"].contains(&v.fill(text).unwrap().as_str()));
            }
        }
        assert!(v.fill("{{aleatorio:9-1}}").is_err() && v.fill("{{aleatorio:9}}").is_err());
        assert_eq!(v.fill("{{data}}").unwrap().len(), 10);
    }

    #[test]
    fn numeros_dos_dois_jeitos() {
        for (text, want) in [("R$ 1.234,56", 1234.56), ("$1,234.56", 1234.56), ("1.234", 1234.0), ("12,5%", 12.5), ("3.75", 3.75), ("-2", -2.0), ("1.234.567", 1234567.0), ("0,350 kg", 0.35), ("-0.125", -0.125),
            ("1 234,56 €", 1234.56), ("12\u{a0}345\u{202f}678", 12345678.0), ("Total: 42.", 42.0), ("50 m2", 50.0), ("USD10", 10.0), ("R$ -5", -5.0), ("\u{2212}7", -7.0), ("pedido n-19", 19.0), (".5", 0.5), ("(3)", 3.0)] {
            assert_eq!(number(text, false), Some(want), "{text}");
        }
        // Só muda o ponto seguido de três algarismos.
        for (text, want) in [("$3.459", 3.459), ("1,234", 1234.0), ("$1,234.56", 1234.56), ("1.234.567", 1234567.0), ("-1.500", -1.5), ("1.234,56", 1234.56), ("0.350", 0.35), ("12,5%", 12.5)] {
            assert_eq!(number(text, true), Some(want), "{text}");
        }
        for none in ["grátis", "", "-", "3 de 10", "2026-01-15", "10 a 20", "R$ 10 ou R$ 12", "1,5-2,0", "12 34"] {
            assert_eq!(number(none, false), None, "{none}");
        }
        assert!(compare("R$ 99,90", Compare::Less, "100").unwrap());
        assert!(compare("grátis", Compare::Less, "100").is_err());
        assert!(compare("Olá Mundo", Compare::Contains, "mundo").unwrap() && compare(" ", Compare::Empty, "").unwrap());
        assert!(compare("pedido 42", Compare::Matches, r"\d+$").unwrap() && compare("x", Compare::Matches, "(").is_err());
    }

    /// Valores da RFC 6238, apêndice B, com os 6 dígitos finais.
    #[test]
    fn codigo_2fa() {
        let key = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        for (t, want) in [(59, "287082"), (1111111109, "081804"), (1234567890, "005924"), (20000000000, "353130")] {
            assert_eq!(totp(key, t).unwrap(), want);
        }
        assert_eq!(totp("gezd gnbv-gy3t qojq gezd gnbv gy3t qojq", 59).unwrap(), "287082");
        assert_eq!(totp(&format!("otpauth://totp/Site:ana?secret={key}&issuer=Site"), 59).unwrap(), "287082");
        assert!(totp("chave 1 ruim!", 59).is_err() && totp("", 59).is_err());
    }

    /// Os mesmos valores, com os 8 dígitos e as chaves de 20, 32 e 64 bytes da RFC.
    #[test]
    fn link_2fa_diz_como_gerar() {
        let ten = "GEZDGNBVGY3TQOJQ";
        let link = |secret: String, rest: &str| format!("otpauth://totp/Site:ana?secret={secret}&{rest}");
        for (secret, hash, want) in [(ten.repeat(2), "SHA1", "94287082"), (ten.repeat(3) + "GEZA", "SHA256", "46119246"), (ten.repeat(6) + "GEZDGNA", "SHA512", "90693936")] {
            assert_eq!(totp(&link(secret, &format!("digits=8&algorithm={hash}")), 59).unwrap(), want, "{hash}");
        }
        let slow = link(ten.repeat(2), "period=60");
        assert_eq!([0, 59, 60].map(|t| totp(&slow, t).unwrap()), ["755224", "755224", "287082"]);
        assert_eq!((totp_period(&slow).unwrap(), totp_period(ten).unwrap()), (60, 30));
        for bad in ["algorithm=MD5", "digits=10", "period=0"] {
            let e = totp(&link(ten.repeat(2), bad), 59).unwrap_err().to_string();
            assert!(e.contains(bad), "{e}");
        }
    }
}
