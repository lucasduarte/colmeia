//! Endereços que nunca usam proxy: saem pela conexão do computador mesmo nos perfis que têm um.

use crate::{ensure, sites, t};
use anyhow::{Context, Result};
use std::net::IpAddr;

#[derive(Default)]
pub struct Direct {
    sites: Vec<String>,
    /// Endereços IP e quantos bits deles contam.
    nets: Vec<(IpAddr, u8)>,
}

impl Direct {
    pub fn new(list: &[String]) -> Self {
        let mut out = Self::default();
        for item in list {
            match net(item) {
                Some(n) => out.nets.push(n),
                None => out.sites.push(item.clone()),
            }
        }
        out
    }

    /// Um site vale também para os subdomínios dele; um nome sem ponto, só para ele mesmo: `com` não é a internet inteira.
    pub fn covers(&self, host: &str) -> bool {
        let host = host.trim_end_matches('.').to_lowercase();
        match host.parse::<IpAddr>() {
            Ok(ip) => self.nets.iter().any(|n| inside(ip, *n)),
            Err(_) => self.sites.iter().any(|s| if s.contains('.') { sites::covers(s, &host) } else { *s == host }),
        }
    }
}

/// O que a pessoa escreveu ou colou, limpo e sem repetição.
pub fn clean(list: &[String]) -> Result<Vec<String>> {
    let mut out = vec![];
    for item in list.iter().flat_map(|t| t.split([',', ';', '，', '、', '；', ' ', '\n', '\t', '\r'])).filter(|t| !t.is_empty()) {
        let item = one(item)?;
        if !out.contains(&item) {
            out.push(item);
        }
    }
    Ok(out)
}

/// `https://www.banco.com.br/login`, `*.banco.com.br` e `banco.com.br` são o mesmo site.
fn one(text: &str) -> Result<String> {
    if let Some((ip, bits)) = net(text) {
        let whole = if ip.is_ipv4() { 32 } else { 128 };
        ensure!(bits >= 8, "{text} abrange endereços demais");
        return Ok(if bits == whole { ip.to_string() } else { format!("{ip}/{bits}") });
    }
    let wrong = || t!("{text} não é um endereço. Use algo como banco.com.br, 192.168.0.10 ou 192.168.0.0/24");
    ensure!(text.split_once('/').is_none_or(|(ip, _)| ip.parse::<IpAddr>().is_err()), wrong());
    // `banco. com` chega aqui em dois pedaços; aceitos, nenhum valeria para o site.
    ensure!(!text.ends_with('.'), wrong());
    let rest = text.split_once("://").map_or(text, |(_, r)| r).trim_start_matches("*.").trim_start_matches('.');
    // O mesmo leitor de endereços do navegador: acentos, maiúsculas e porta saem como ele os manda.
    let url = url::Url::parse(&format!("http://{rest}")).with_context(wrong)?;
    let host = url.host_str().with_context(wrong)?.trim_matches(['[', ']']).trim_end_matches('.');
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(ip.to_string());
    }
    // `com.br` levaria para fora do proxy quase todos os sites do país.
    let broad = |h: &str| h.contains('.') && { let inner = format!("x.{h}"); sites::site_of(&inner) == inner };
    // O `www.` de `www.gov.br` é parte do site: sem ele, sobraria o de todos.
    let host = host.strip_prefix("www.").filter(|h| h.contains('.') && !broad(h)).unwrap_or(host);
    ensure!(!host.is_empty() && host.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')), wrong());
    ensure!(!broad(host), "{text} abrange sites demais; escreva o endereço completo, como banco.{host}");
    Ok(host.to_string())
}

fn net(text: &str) -> Option<(IpAddr, u8)> {
    let (ip, bits) = text.split_once('/').map_or((text, None), |(ip, b)| (ip, Some(b)));
    let ip: IpAddr = ip.trim_matches(['[', ']']).parse().ok()?;
    let whole = if ip.is_ipv4() { 32 } else { 128 };
    let bits = bits.map_or(Some(whole), |b| b.parse().ok())?;
    (bits <= whole).then_some((ip, bits))
}

fn inside(ip: IpAddr, (base, bits): (IpAddr, u8)) -> bool {
    let number = |ip: IpAddr| match ip {
        IpAddr::V4(v4) => (u128::from(v4.to_bits()) << 96, false),
        IpAddr::V6(v6) => (v6.to_bits(), true),
    };
    let ((a, a6), (b, b6)) = (number(ip), number(base));
    a6 == b6 && (bits == 0 || (a ^ b) >> (128 - u32::from(bits)) == 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enderecos_que_nunca_usam_proxy() {
        let clean = |t: &str| super::clean(&[t.to_string()]);
        assert_eq!(clean("https://www.Banco.com.br/login?a=1, *.empresa.com\nbanco.com.br intranet localhost:8080").unwrap(), ["banco.com.br", "empresa.com", "intranet", "localhost"]);
        assert_eq!(clean("192.168.0.10; http://10.0.0.1:81/x 172.16.0.0/12 [::1] 2001:db8::/32").unwrap(), ["192.168.0.10", "10.0.0.1", "172.16.0.0/12", "::1", "2001:db8::/32"]);
        assert_eq!(clean("banco.com.br，a.com、b.com；c.com").unwrap(), ["banco.com.br", "a.com", "b.com", "c.com"]);
        let accent = clean("AÇÃO.com").unwrap();
        assert!(accent[0].starts_with("xn--") && accent == clean("https://www.ação.com/").unwrap(), "{accent:?}");
        assert_eq!(clean("painel.app.banco.com").unwrap(), ["painel.app.banco.com"]);
        // O governo atende no próprio `www.`, e a lista salva passa por aqui de novo.
        assert_eq!(clean("https://www.gov.br/receitafederal").and_then(|l| clean(&l.join(" "))).unwrap(), ["www.gov.br"]);
        assert!(Direct::new(&["www.gov.br".into()]).covers("www.gov.br") && !Direct::new(&["www.gov.br".into()]).covers("loja.gov.br"));
        for bad in ["com.br", "www.www.com.br/x com.br", "*.co.uk", "0.0.0.0/0", "10.0.0.0/33", "a..b", "*", "banco.*", "http://", "a&b.com", "banco. com", "banco."] {
            assert!(clean(bad).is_err(), "aceitou {bad}: {:?}", clean(bad));
        }

        let d = Direct::new(&clean("banco.com.br intranet 192.168.0.0/16 10.0.0.1 2001:db8::/32").unwrap());
        for yes in ["banco.com.br", "www.banco.com.br", "A.B.Banco.com.br", "banco.com.br.", "intranet", "192.168.3.4", "10.0.0.1", "2001:db8::5"] {
            assert!(d.covers(yes), "{yes} devia sair direto");
        }
        for no in ["meubanco.com.br", "banco.com.br.golpe.com", "banco.com", "x.intranet", "192.169.0.1", "10.0.0.2", "2001:db9::5", "::", ""] {
            assert!(!d.covers(no), "{no} devia usar o proxy");
        }
        assert!(!Direct::default().covers("banco.com.br"));
    }
}
