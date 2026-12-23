//! Regras escritas por site: `loja.com`, `*.loja.com` ou `loja.com/painel`.

use crate::ensure;
use anyhow::Result;

/// Um site vale também para os subdomínios dele, e um caminho vale para tudo que começa por ele.
pub fn matches(rule: &str, url: &str) -> bool {
    let (host, path) = split(rule);
    let (at, rest) = split(url);
    !host.is_empty() && covers(&host, &at) && rest.starts_with(&path)
}

pub fn covers(site: &str, host: &str) -> bool {
    host == site || host.strip_suffix(site).is_some_and(|h| h.ends_with('.'))
}

/// Host sem porta nem `*.`, em minúsculas, e o caminho sem a barra final.
fn split(address: &str) -> (String, String) {
    let rest = address.trim().split_once("://").map_or(address.trim(), |(_, r)| r);
    let cut = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len()); // o navegador lê `\` como `/`
    let (host, path) = rest.split_at(cut);
    let host = host.rsplit('@').next().unwrap_or(host);
    // `[::1]:3000`: os dois-pontos de dentro são do endereço.
    let host = host.strip_prefix('[').and_then(|h| h.split_once(']')).map_or_else(|| host.split(':').next().unwrap_or(""), |(ip, _)| ip);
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

/// `img.cdn.loja.com.br` vira `loja.com.br`. Uma aproximação serve: o resultado só agrupa o consumo.
pub fn site_of(host: &str) -> String {
    if host.parse::<std::net::IpAddr>().is_ok() {
        return host.to_string();
    }
    let parts: Vec<&str> = host.split('.').collect();
    let n = parts.len();
    let second = ["com", "net", "org", "gov", "edu", "co", "ac", "or", "ne", "go", "gob", "nom", "adv", "blog"];
    let keep = if n >= 3 && parts[n - 1].len() == 2 && second.contains(&parts[n - 2]) { 3 } else { 2 };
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
}
