//! Cookies: leitura dos formatos mais usados, exportação e cópia cifrada em disco.

use crate::{secret, bail, ensure, t};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::path::Path;

pub fn read(path: &Path) -> Result<Vec<Value>> {
    Ok(serde_json::from_slice(&secret::read_file(path)?)?)
}

pub fn write(path: &Path, cookies: &[Value]) -> Result<()> {
    secret::write_file(path, &serde_json::to_vec(cookies)?)
}

/// Aceita JSON (lista ou `{"cookies": [...]}`), Netscape (`cookies.txt`) e `nome=valor; outro=valor`.
/// O último formato não diz de que site é, por isso precisa de `site`.
pub fn parse(text: &str, site: &str) -> Result<Vec<Value>> {
    let text = text.trim_start_matches('\u{feff}').trim();
    let found: Vec<Value> = if text.starts_with(['[', '{']) {
        let v: Value = serde_json::from_str(text).context(t!("o JSON dos cookies está incompleto ou com erro"))?;
        let list = if v.is_object() { v["cookies"].clone() } else { v };
        serde_json::from_value(list).context(t!("o JSON não tem uma lista de cookies"))?
    } else if let Some(lines) = netscape(text) {
        lines
    } else {
        header(text, site)?
    };
    let valid: Vec<Value> = found.iter().filter(|c| clean(c).is_some()).cloned().collect();
    ensure!(!valid.is_empty(), "nenhum cookie válido no texto");
    Ok(valid)
}

/// `None` se alguma linha não tiver as colunas do formato: não é um `cookies.txt`.
fn netscape(text: &str) -> Option<Vec<Value>> {
    let mut out = vec![];
    for line in text.lines().map(|l| l.trim_end_matches('\r')) {
        let (line, http_only) = match line.strip_prefix("#HttpOnly_") {
            Some(rest) => (rest, true),
            None => (line, false),
        };
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        // O formato usa tabulações, mas copiar de uma página costuma trocá-las por espaços.
        let cols: Vec<&str> = if line.contains('\t') { line.splitn(7, '\t').collect() } else { line.split_whitespace().collect() };
        let [domain, subdomains, path, secure, expires, name, value] = match cols[..] {
            [a, b, c, d, e, f, g] => [a, b, c, d, e, f, g],
            [a, b, c, d, e, f] => [a, b, c, d, e, f, ""],
            _ => return None,
        };
        let flag = |s: &str| s.eq_ignore_ascii_case("true");
        // Há quem escreva "x.com TRUE", sem o ponto, para o cookie que vale também em "www.x.com".
        let domain = domain.trim();
        let wide = flag(subdomains) && domain.contains('.') && domain.parse::<std::net::IpAddr>().is_err();
        let domain = if wide && !domain.starts_with('.') { format!(".{domain}") } else { domain.to_string() };
        let expires: f64 = expires.trim().parse().ok()?;
        out.push(json!({
            "domain": domain, "hostOnly": !domain.starts_with('.'), "path": path, "secure": flag(secure),
            "expires": expires, "name": name, "value": value, "httpOnly": http_only,
        }));
    }
    (!out.is_empty()).then_some(out)
}

fn header(text: &str, site: &str) -> Result<Vec<Value>> {
    let text = match text.split_once(':') {
        Some((k, rest)) if k.trim().eq_ignore_ascii_case("cookie") => rest,
        _ => text,
    };
    ensure!(text.contains('='), "formato de cookies não reconhecido; use JSON, Netscape ou nome=valor");
    let site = site.trim();
    if site.is_empty() {
        bail!("informe o site: o formato nome=valor não diz de onde são os cookies");
    }
    let url = url::Url::parse(&if site.contains("://") { site.to_string() } else { format!("https://{}", site.trim_start_matches('.')) }).context(t!("site inválido"))?;
    let host = url.host_str().context(t!("site inválido"))?.trim_start_matches("www.").to_string();
    // O formato não traz validade; sem uma, o navegador os esqueceria ao fechar.
    let expires = chrono::Utc::now().timestamp() + 365 * 86_400;
    Ok(text
        .split([';', '\n'])
        .filter_map(|pair| pair.trim().split_once('='))
        .map(|(name, value)| {
            // `__Host-` só é aceito em cookies seguros e presos ao host exato.
            let host_only = name.starts_with("__Host-") || !host.contains('.') || host.parse::<std::net::IpAddr>().is_ok();
            json!({
                "name": name.trim(), "value": value.trim(), "path": "/", "secure": url.scheme() == "https",
                "domain": if host_only { host.clone() } else { format!(".{host}") }, "hostOnly": host_only, "expires": expires,
            })
        })
        .collect())
}

/// Formato `cookies.txt`, lido por curl, yt-dlp, wget e outros gerenciadores de perfis.
pub fn to_netscape(cookies: &[Value]) -> String {
    let mut out = String::from("# Netscape HTTP Cookie File\n");
    for c in cookies {
        let text = |k: &str| c[k].as_str().unwrap_or("");
        let flag = |v: bool| if v { "TRUE" } else { "FALSE" };
        let expires = c["expires"].as_f64().or(c["expirationDate"].as_f64()).unwrap_or(0.0).max(0.0) as i64;
        let prefix = if c["httpOnly"] == true { "#HttpOnly_" } else { "" };
        out += &format!(
            "{prefix}{}\t{}\t{}\t{}\t{expires}\t{}\t{}\n",
            text("domain"), flag(text("domain").starts_with('.')), if text("path").is_empty() { "/" } else { text("path") },
            flag(c["secure"] == true), text("name"), text("value"),
        );
    }
    out
}

/// Cookie que o navegador esquece ao fechar.
pub fn is_session(c: &Value) -> bool {
    c["expires"].as_f64().or(c["expirationDate"].as_f64()).is_none_or(|t| t <= 0.0)
}

/// Converte para o formato do navegador. Entende cookies deste app, do AdsPower, do Playwright e de
/// extensões como EditThisCookie.
pub fn clean(c: &Value) -> Option<Value> {
    let mut out = json!({"name": c["name"].as_str()?, "value": c["value"].as_str()?, "path": c["path"].as_str().unwrap_or("/")});
    let domain = c["domain"].as_str().filter(|d| !d.is_empty())?;
    let secure = c["secure"].as_bool().unwrap_or(false);
    if c["hostOnly"] == true || !domain.starts_with('.') {
        // Sem ponto o cookie vale só para o host exato; isso se expressa por URL, não por domínio.
        out["url"] = json!(format!("http{}://{}/", if secure { "s" } else { "" }, domain.trim_start_matches('.')));
    } else {
        out["domain"] = json!(domain);
    }
    out["secure"] = json!(secure);
    out["httpOnly"] = json!(c["httpOnly"].as_bool().unwrap_or(false));
    if !is_session(c) {
        out["expires"] = json!(c["expires"].as_f64().or(c["expirationDate"].as_f64()));
    }
    match c["sameSite"].as_str().map(str::to_lowercase).as_deref() {
        Some("strict") => out["sameSite"] = json!("Strict"),
        Some("lax") => out["sameSite"] = json!("Lax"),
        Some("none" | "no_restriction") => out["sameSite"] = json!("None"),
        _ => {}
    }
    for k in ["priority", "sourceScheme", "sourcePort", "partitionKey"] {
        if !c[k].is_null() {
            out[k] = c[k].clone();
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn json_de_varias_origens() {
        let c = clean(&json!({"name":"a","value":"1","domain":".x.com","expirationDate":2e9,"sameSite":"no_restriction","secure":true,"size":3})).unwrap();
        assert_eq!((c["domain"].as_str(), c["sameSite"].as_str(), c["expires"].as_f64()), (Some(".x.com"), Some("None"), Some(2e9)));
        assert!(c.get("size").is_none());
        let c = clean(&json!({"name":"a","value":"1","domain":"x.com","expires":-1})).unwrap();
        assert_eq!(c["url"], "http://x.com/");
        assert!(c.get("domain").is_none() && c.get("expires").is_none());
        assert!(clean(&json!({"name":"a"})).is_none());
        assert_eq!(parse(r#"{"cookies":[{"name":"a","value":"1","domain":"x.com"}],"origins":[]}"#, "").unwrap().len(), 1);
        assert!(parse(r#"[{"name":"a"}]"#, "").is_err() && parse("[{", "").is_err() && parse("{}", "").is_err());
    }

    #[test]
    fn netscape_ida_e_volta() {
        let text = "# Netscape HTTP Cookie File\r\n\r\n.x.com\tTRUE\t/\tTRUE\t2000000000\tsid\ta=b;c\r\n#HttpOnly_app.x.com\tFALSE\t/a\tFALSE\t0\ttemp\t\r\n";
        let c = parse(text, "").unwrap();
        assert_eq!((c.len(), c[0]["value"].as_str(), c[1]["httpOnly"].as_bool()), (2, Some("a=b;c"), Some(true)));
        assert!(!is_session(&c[0]) && is_session(&c[1]));
        assert_eq!(clean(&c[1]).unwrap()["url"], "http://app.x.com/");
        assert_eq!(parse(&to_netscape(&c), "").unwrap(), c);
        // Colado de uma página, com espaços no lugar das tabulações.
        assert_eq!(parse(".x.com TRUE / TRUE 2000000000 sid abc", "").unwrap()[0]["value"], "abc");
    }

    #[test]
    fn nome_igual_valor_precisa_do_site() {
        assert!(parse("a=1; b=2", "").unwrap_err().to_string().contains("informe o site"));
        let c = parse("Cookie: a=1; b=x==; __Host-c=3", "www.loja.com").unwrap();
        assert_eq!(c.iter().map(|c| c["domain"].as_str().unwrap()).collect::<Vec<_>>(), [".loja.com", ".loja.com", "loja.com"]);
        assert_eq!(c[1]["value"], "x==");
        assert!(c.iter().all(|c| !is_session(c) && c["secure"] == true));
        assert_eq!(parse("a=1", "http://127.0.0.1:80/x").unwrap()[0]["domain"], "127.0.0.1");
        assert!(parse("texto qualquer", "x.com").is_err());
    }

    /// Sem o ponto, ele entrava preso ao endereço exato, e o login não valia em "www".
    #[test]
    fn netscape_sem_o_ponto_vale_nos_subdominios() {
        let read = |site: &str, wide: &str| {
            let c = parse(&format!("{site}\t{wide}\t/\tTRUE\t2000000000\tsid\tabc"), "").unwrap().remove(0);
            (c["domain"].as_str().unwrap().to_string(), clean(&c).unwrap())
        };
        let (domain, c) = read("x.com", "TRUE");
        assert_eq!((domain.as_str(), &c["domain"], c.get("url")), (".x.com", &json!(".x.com"), None));
        for (site, wide) in [("x.com", "FALSE"), ("127.0.0.1", "TRUE"), ("localhost", "TRUE")] {
            let (domain, c) = read(site, wide);
            assert_eq!((domain.as_str(), &c["url"], c.get("domain")), (site, &json!(format!("https://{site}/")), None), "{site} {wide}");
        }
    }
}
