//! Regras escritas por site: `loja.com`, `*.loja.com` ou `loja.com/painel`.

use crate::ensure;
use anyhow::Result;

/// Um site vale também para os subdomínios dele, e um caminho vale para tudo que começa por ele.
pub fn matches(rule: &str, url: &str) -> bool {
    let (host, path) = split(rule);
    let (at, rest) = split(url);
    !host.is_empty() && covers(&host, &at) && rest.starts_with(&path)
}

/// Como `matches`, mas um caminho vale só para ele e o que está dentro: `loja.com/ana` não vale para `loja.com/ana-paula`.
pub fn within(rule: &str, url: &str) -> bool {
    let path = split(rule).1;
    matches(rule, url) && (path.is_empty() || !climbs(url) && split(url).1[path.len()..].chars().next().is_none_or(|c| "/\\?#".contains(c) || c == '&' && path.contains('?')))
}

/// O navegador resolve `/painel/../conta`, mas entrega `/painel/..%2fconta` como está, e muitos servidores abrem `/conta`.
fn climbs(url: &str) -> bool {
    let path = bare(url).split(['?', '#']).next().unwrap_or_default().to_lowercase();
    let path = path.replace("%2e", ".").replace("%2f", "/").replace("%5c", "/").replace("%3b", ";");
    path.split(['/', '\\']).any(|part| part.split(';').next() == Some(".."))
}

/// O endereço sem o `https://`. Um que venha dentro dele, como em `loja.com/entrar?volta=https://outra.com`, não conta.
fn bare(address: &str) -> &str {
    let address = address.trim();
    address.split_once("://").filter(|(scheme, _)| !scheme.contains(['/', '\\', '?', '#'])).map_or(address, |(_, rest)| rest)
}

/// `gov.br` são todos os sites do governo; `www.gov.br` e `gov.br/servicos`, um só.
pub fn single(rule: &str) -> bool {
    let (host, path) = split(rule);
    let written = bare(rule).to_lowercase();
    host.contains('.') && (!path.is_empty() || written.rsplit('@').next().is_some_and(|h| h.starts_with("www.")))
}

/// A porta escrita no endereço.
pub fn port(address: &str) -> Option<u16> {
    let rest = bare(address);
    let host = rest[..rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len())].rsplit('@').next()?;
    let (before, port) = host.rsplit_once(':')?;
    // `::1` sem os colchetes não tem porta: os dois-pontos são do endereço.
    (!before.contains(':') || before.ends_with(']')).then(|| port.parse().ok()).flatten()
}

pub fn covers(site: &str, host: &str) -> bool {
    host == site || host.strip_suffix(site).is_some_and(|h| h.ends_with('.'))
}

/// Host sem porta nem `*.`, em minúsculas, e o caminho sem a barra final.
fn split(address: &str) -> (String, String) {
    let rest = bare(address);
    let cut = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len()); // o navegador lê `\` como `/`
    let (host, path) = rest.split_at(cut);
    let host = host.rsplit('@').next().unwrap_or(host);
    // `[::1]:3000`: os dois-pontos de dentro são do endereço.
    let host = match host.strip_prefix('[').and_then(|h| h.split_once(']')) {
        Some((ip, _)) => ip,
        // Sem os colchetes, como esta função o devolve.
        None if host.parse::<std::net::Ipv6Addr>().is_ok() => host,
        None => host.split(':').next().unwrap_or(""),
    };
    let mut host = host.trim_start_matches("*.").trim_start_matches("www.").to_lowercase();
    if !host.is_ascii() {
        // `ação.com` é escrito com acento e pedido pelo navegador como `xn--ao-siap.com`.
        host = url::Url::parse(&format!("http://{host}")).ok().and_then(|u| u.host_str().map(String::from)).unwrap_or(host);
    }
    // O navegador pede `/promoção` como `/promo%C3%A7%C3%A3o`.
    let odd = path.chars().any(|c| !c.is_ascii() || c == ' ');
    let path = odd.then(|| url::Url::parse(&format!("http://x{path}")).ok()).flatten().map_or(path.to_string(), |u| u[url::Position::BeforePath..].to_string());
    (host, path.trim_end_matches('/').to_string())
}

/// A regra como ela é lida, para comparar duas escritas de jeitos diferentes.
pub fn clean(rule: &str) -> String {
    let (host, path) = split(rule);
    host + &path
}

/// Uma regra que nenhum endereço alcança ficaria guardada sem nunca valer.
pub fn check(rule: &str) -> Result<()> {
    let host = host(rule);
    let good = |p: &str| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    ensure!(host.split('.').all(good) || host.parse::<std::net::Ipv6Addr>().is_ok(), "“{}” não é um site. Use algo como loja.com ou loja.com/painel", rule.trim());
    Ok(())
}

pub fn host(url: &str) -> String {
    split(url).0
}

/// `com` ou `com.br`: a regra valeria para quase toda a internet.
pub fn too_wide(rule: &str) -> bool {
    let host = host(rule);
    match host.split('.').collect::<Vec<_>>()[..] {
        [one] => one != "localhost" && host.parse::<std::net::Ipv6Addr>().is_err(),
        [second, country] => country.len() == 2 && SECOND.contains(&second),
        _ => false,
    }
}

/// O que vem antes do país num endereço: `com.br`, `co.uk`.
const SECOND: [&str; 14] = ["com", "net", "org", "gov", "edu", "co", "ac", "or", "ne", "go", "gob", "nom", "adv", "blog"];

/// `img.cdn.loja.com.br` vira `loja.com.br`. Uma aproximação serve: o resultado só agrupa o consumo.
pub fn site_of(host: &str) -> String {
    if host.parse::<std::net::IpAddr>().is_ok() {
        return host.to_string();
    }
    let parts: Vec<&str> = host.split('.').collect();
    let n = parts.len();
    let keep = if n >= 3 && parts[n - 1].len() == 2 && SECOND.contains(&parts[n - 2]) { 3 } else { 2 };
    parts[n.saturating_sub(keep)..].join(".").to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regras_por_site() {
        assert!(matches("loja.com", "https://www.loja.com/x") && matches("*.loja.com", "https://a.b.loja.com:8080/"));
        assert!(!matches("loja.com", "https://minhaloja.com/") && !matches("", "https://loja.com") && !matches("loja.com", "about:blank"));
        assert!(matches("loja.com/painel/", "http://loja.com/painel/pedidos?a=1") && !matches("loja.com/painel", "http://loja.com/"));
        assert!(!matches("loja.com", "https://loja.com@golpe.com/") && !matches("loja.com", r"https://golpe.com\@loja.com/"));
        assert!(matches("ação.com", "https://www.xn--ao-siap.com/x") && !matches("não é site", "https://xn--no-sia.com/"));
        assert!(matches("loja.com/promoção", "https://loja.com/promo%C3%A7%C3%A3o/1?a=b") && matches("loja.com/a b", "https://loja.com/a%20b"));
        assert!(matches("[::1]:3000", "http://[::1]:8080/x") && !matches("[::1]", "http://[::2]/") && check("http://[::1]:3000/x").is_ok() && check("[::1").is_err());
        assert!(["loja.com", "*.loja.com", "https://loja.com:8080/painel", "localhost", "10.0.0.1", "ação.com"].iter().all(|r| check(r).is_ok()));
        assert!(["não é site", "loja .com", "loja..com", ".com", "https://", "loja,com"].iter().all(|r| check(r).is_err()));
        assert_eq!(["https://www.Loja.com/", "*.loja.com", "loja.com/Painel/"].map(clean), ["loja.com", "loja.com", "loja.com/Painel"]);
        assert_eq!(["img.cdn.loja.com.br", "a.b.google.com", "10.0.0.1", "localhost"].map(site_of), ["loja.com.br", "google.com", "10.0.0.1", "localhost"]);
    }

    /// As regras do passo de IA: ali, o que sobra de um endereço é o que separa um site do outro.
    #[test]
    fn caminho_porta_e_regra_larga_demais() {
        let inside = ["https://loja.com/ana", "https://loja.com/ana/", "https://loja.com/ana?a=1", "https://loja.com/ana#x", r"https://loja.com/ana\x"];
        assert!(inside.iter().all(|u| within("loja.com/ana", u)) && within("loja.com", "https://a.loja.com/ana-paula") && within("loja.com/p?id=1", "https://loja.com/p?id=1&b=2"));
        assert!(matches("loja.com/ana", "https://loja.com/ana-paula") && !within("loja.com/ana", "https://loja.com/ana-paula") && !within("loja.com/p?id=1", "https://loja.com/p?id=12"));
        assert_eq!(["loja.com:8080", "http://loja.com:81/a:9", "http://a:9@loja.com/", "loja.com/a:9", "[::1]:3000", "::1", "[::1]", "loja.com"].map(port), [Some(8080), Some(81), None, None, Some(3000), None, None, None]);
        assert!(matches("::1", "http://[::1]:8080/") && !matches("::1", "http://[::2]/"));
        for out in ["/ana/..%2fconta", "/ana/%2e%2E/conta", r"/ana/..\conta", "/ana/..;/conta", "/ana/..%3Bx/conta", "/ana%5c..%5Cconta"] {
            assert!(!within("loja.com/ana", &format!("https://loja.com{out}")) && within("loja.com", &format!("https://loja.com{out}")), "{out}");
        }
        assert!(within("loja.com/ana", "https://loja.com/ana/a..b?volta=/../x#/../y"));
        // Um endereço dentro do outro não é o site.
        assert_eq!((host("loja.com/entrar?volta=https://outra.com:81/x"), port("loja.com:80?volta=https://outra.com:81/x")), ("loja.com".into(), Some(80)));
        assert!(["www.gov.br", "gov.br/a", "https://www.gov.br"].iter().all(|r| single(r)) && !["gov.br", "com/x", "https://gov.br/"].iter().any(|r| single(r)));
        assert!(["com", "com.br", "*.co.uk", "br"].iter().all(|r| too_wide(r)) && !["loja.com", "loja.com.br", "localhost", "::1", "10.0.0.1"].iter().any(|r| too_wide(r)));
    }
}
