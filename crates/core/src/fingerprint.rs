//! Converte a configuração de identidade do perfil em comandos do navegador.

use crate::{cdp::Cdp, ensure, model::*, t};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use windows::{core::w, Win32::{Graphics::Gdi::{EnumDisplayDevicesW, DISPLAY_DEVICEW, DISPLAY_DEVICE_PRIMARY_DEVICE}, System::Registry::{RegGetValueW, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD}}};
use std::time::{Duration, Instant};

/// Valores já decididos para uma abertura: nada aqui depende mais de "seguir o proxy".
#[derive(Debug, Clone, Default)]
pub struct Resolved {
    pub timezone: Option<String>,
    pub languages: Vec<String>,
    pub geo: Option<(f64, f64)>,
    pub webrtc: WebRtc,
    pub user_agent: Option<String>,
    /// A marca que acompanha o user agent, quando não dá para tirá-la dele.
    pub brand: Option<&'static str>,
    /// As versões completas do navegador que está aberto.
    pub versions: Option<Versions>,
    pub cpu_cores: Option<u32>,
    pub script: Option<String>,
}

/// O user agent só traz o primeiro número da versão; o resto, o navegador conta a quem pergunta.
#[derive(Debug, Clone)]
pub struct Versions {
    pub edge: Option<String>,
    pub chromium: String,
}

pub fn resolve(fp: &Fingerprint, proxy: Option<&ProxyCheck>) -> Result<Resolved> {
    let pick = |source: Source| match source {
        Source::Proxy => proxy,
        _ => None,
    };
    // Um valor manual em branco não pode virar, sem aviso, o deste computador.
    let timezone = match fp.timezone_source {
        Source::Custom => Some(fp.timezone.clone().filter(|t| !t.trim().is_empty()).with_context(|| t!("preencha o fuso horário do perfil ou escolha Acompanhar o proxy"))?),
        s => pick(s).map(|c| c.timezone.clone()),
    };
    let languages = match fp.language_source {
        Source::Custom => Some(fp.languages.clone()).filter(|l| !l.is_empty()).with_context(|| t!("preencha os idiomas do perfil ou escolha Acompanhar o proxy"))?,
        s => pick(s).map(|c| languages_for(&c.country_code)).unwrap_or_default(),
    };
    for l in &languages {
        ensure!(!l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'), "idioma inválido: {l}");
    }
    let geo = match fp.geo_source {
        Source::Custom => Some(fp.latitude.zip(fp.longitude).with_context(|| t!("preencha a latitude e a longitude do perfil ou escolha Acompanhar o proxy"))?),
        s => pick(s).map(|c| (c.latitude, c.longitude)),
    };
    if let Some((lat, lon)) = geo {
        ensure!(lat.abs() <= 90.0 && lon.abs() <= 180.0, "localização inválida: a latitude vai de -90 a 90, e a longitude, de -180 a 180");
    }
    Ok(Resolved {
        timezone,
        languages,
        geo,
        webrtc: fp.webrtc,
        user_agent: fp.user_agent.clone().filter(|u| !u.trim().is_empty()),
        brand: None,
        versions: None,
        cpu_cores: fp.cpu_cores,
        script: script(fp),
    })
}

fn script(fp: &Fingerprint) -> Option<String> {
    let some = |v: &Option<String>| v.clone().filter(|s| !s.is_empty());
    let (vendor, renderer) = (some(&fp.webgl_vendor), some(&fp.webgl_renderer));
    let no_webrtc = fp.webrtc == WebRtc::Disabled;
    let needed = fp.memory_gb.is_some() || vendor.is_some() || renderer.is_some() || fp.canvas_noise || fp.audio_noise || no_webrtc;
    needed.then(|| {
        let cfg = json!({
            "seed": fp.seed, "memoryGb": fp.memory_gb, "webglVendor": vendor, "webglRenderer": renderer,
            "canvasNoise": fp.canvas_noise, "audioNoise": fp.audio_noise, "noWebrtc": no_webrtc,
        });
        include_str!("fingerprint.js").replace("__CFG__", &cfg.to_string())
    })
}

impl Resolved {
    /// Aplica tudo a um alvo ainda pausado e o libera. Os comandos saem em ordem, sem esperar
    /// resposta entre um e outro, para a página não perceber demora. Um alvo que não é `fresh` já tem
    /// o script no documento de agora: repetir somaria o ruído duas vezes.
    pub async fn apply(&self, cdp: &Cdp, session: &str, target_type: &str, fresh: bool, attach: Value) -> Result<()> {
        let page = matches!(target_type, "page" | "iframe");
        let mut cmds: Vec<(&str, Value)> = vec![];
        if page {
            // Sem isto o navegador aceita scripts de início de página, mas não os executa.
            cmds.push(("Page.enable", json!({})));
        }
        if let Some(tz) = &self.timezone {
            cmds.push(("Emulation.setTimezoneOverride", json!({"timezoneId": tz})));
        }
        if let Some(n) = self.cpu_cores {
            cmds.push(("Emulation.setHardwareConcurrencyOverride", json!({"hardwareConcurrency": n})));
        }
        if let Some(ua) = &self.user_agent {
            cmds.push(("Emulation.setUserAgentOverride", user_agent_params(ua, self.brand, self.versions.as_ref(), &self.languages)));
        }
        if page {
            if let Some((lat, lon)) = self.geo {
                cmds.push(("Emulation.setGeolocationOverride", json!({"latitude": lat, "longitude": lon, "accuracy": 50})));
            }
        }
        if let Some(src) = &self.script {
            if page {
                cmds.push(("Page.addScriptToEvaluateOnNewDocument", json!({"source": src, "runImmediately": fresh})));
            } else if fresh {
                cmds.push(("Runtime.evaluate", json!({"expression": src})));
            }
        }
        cmds.push(("Target.setAutoAttach", attach));
        cmds.push(("Runtime.runIfWaitingForDebugger", json!({})));
        let replies: Vec<_> = cmds.into_iter().map(|(m, p)| cdp.send(m, p, Some(session))).collect::<Result<_>>()?;
        // Com o computador ocupado, uma aba de fundo passa muitos segundos sem processador.
        let end = Instant::now() + Duration::from_secs(60);
        for r in replies {
            if let Err(e) = r.wait(end.saturating_duration_since(Instant::now())).await {
                tracing::debug!("{target_type}: {e:#}");
            }
        }
        Ok(())
    }
}

/// As marcas com que o Chromium se apresenta. Uma é inventada, e ela e a ordem mudam a cada versão, pela mesma conta que ele faz.
///
/// Com `Chromium` por marca, é o Chromium puro, que não tem outra.
fn brands(major: usize, brand: (&str, &str), chromium: &str, full: bool) -> Value {
    const SIGNS: [&str; 11] = [" ", "(", ":", "-", ".", "/", ")", ";", "=", "?", "_"];
    const PLACES: [[usize; 3]; 6] = [[0, 1, 2], [0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]];
    let invented = format!("Not{}A{}Brand", SIGNS[major % 11], SIGNS[(major + 1) % 11]);
    let version = format!("{}{}", ["8", "99", "24"][major % 3], if full { ".0.0.0" } else { "" });
    if brand.0 == "Chromium" {
        let mut list = [json!({"brand": invented, "version": version}), json!({"brand": "Chromium", "version": chromium})];
        list.rotate_left(major % 2);
        return json!(list);
    }
    let mut list = [Value::Null, Value::Null, Value::Null];
    for (place, (b, v)) in PLACES[major % 6].into_iter().zip([(invented.as_str(), version.as_str()), ("Chromium", chromium), brand]) {
        list[place] = json!({"brand": b, "version": v});
    }
    json!(list)
}

/// A versão do Windows no formato que o Chromium informa, que não é a do nome comercial.
fn windows_version() -> String {
    let (mut v, mut size) = (0u32, 4u32);
    // SAFETY: `size` traz o tamanho de `v`, e os dois vivem durante a chamada.
    let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, w!(r"SOFTWARE\Microsoft\WindowsRuntime\WellKnownContracts"), w!("Windows.Foundation.UniversalApiContract"), RRF_RT_REG_DWORD, None, Some(&raw mut v as _), Some(&mut size)) };
    if r.is_ok() { format!("{}.{}.0", v >> 16, v & 0xffff) } else { "19.0.0".into() }
}

/// Os client hints precisam contar a mesma história que o user agent.
fn user_agent_params(ua: &str, brand: Option<&str>, versions: Option<&Versions>, languages: &[String]) -> Value {
    let (platform, hint) = if ua.contains("Windows") {
        ("Win32", "Windows")
    } else if ua.contains("Macintosh") {
        ("MacIntel", "macOS")
    } else {
        ("Linux x86_64", "Linux")
    };
    let mut params = json!({"userAgent": ua, "platform": platform});
    if !languages.is_empty() {
        params["acceptLanguage"] = json!(languages.join(","));
    }
    let version = |name: &str| ua.split(name).nth(1).and_then(|s| s.split(' ').next());
    if let Some(told) = version("Chrome/") {
        let major = told.split('.').next().unwrap_or(told);
        // As versões do navegador aberto só servem se o user agent disser que é ele. O Brave não conta a dele a ninguém.
        let real = |v: Option<&str>, told: &str| v.filter(|v| brand.is_none_or(|b| b == "Chromium") && v.split('.').next() == told.split('.').next()).unwrap_or(told).to_string();
        let chromium = real(versions.map(|v| v.chromium.as_str()), told);
        let (name, own) = match version("Edg/") {
            Some(told) => ("Microsoft Edge", real(versions.and_then(|v| v.edge.as_deref()), told)),
            None => (brand.unwrap_or("Google Chrome"), chromium.clone()),
        };
        let seed = major.parse().unwrap_or_default();
        params["userAgentMetadata"] = json!({
            "brands": brands(seed, (name, major), major, false), "fullVersionList": brands(seed, (name, &own), &chromium, true), "fullVersion": own, "platform": hint,
            "platformVersion": match hint { "Windows" => windows_version(), "macOS" => "15.5.0".into(), _ => String::new() },
            "architecture": if hint == "macOS" { "arm" } else { "x86" }, "bitness": "64", "model": "", "mobile": false, "wow64": false, "formFactors": ["Desktop"],
        });
    }
    params
}

/// Troca o computador que o perfil aparenta ser. O que diz onde a pessoa está, e o user agent, ficam como estavam.
pub fn renewed(old: &Fingerprint) -> Fingerprint {
    let new = random();
    Fingerprint {
        user_agent: old.user_agent.clone(),
        timezone_source: old.timezone_source,
        timezone: old.timezone.clone(),
        language_source: old.language_source,
        languages: old.languages.clone(),
        geo_source: old.geo_source,
        latitude: old.latitude,
        longitude: old.longitude,
        webrtc: old.webrtc,
        ..new
    }
}

/// Nome da placa e número do modelo.
type Card = (&'static str, &'static str);
/// Placas comuns de cada marca, das mais simples às mais fortes.
const CARDS: [(&str, &str, &[Card]); 3] = [
    ("VEN_10DE", "NVIDIA", &[
        ("NVIDIA GeForce GTX 1050 Ti", "1C82"), ("NVIDIA GeForce GTX 1650", "1F82"), ("NVIDIA GeForce GTX 1060 6GB", "1C03"), ("NVIDIA GeForce GTX 1660 SUPER", "21C4"),
        ("NVIDIA GeForce RTX 2060", "1F08"), ("NVIDIA GeForce RTX 3060", "2504"), ("NVIDIA GeForce RTX 4060", "2882"), ("NVIDIA GeForce RTX 3060 Ti", "2489"),
        ("NVIDIA GeForce RTX 4060 Ti", "2803"), ("NVIDIA GeForce RTX 3070", "2488"), ("NVIDIA GeForce RTX 4070", "2786"),
    ]),
    ("VEN_1002", "AMD", &[
        ("AMD Radeon(TM) Graphics", "164C"), ("AMD Radeon(TM) Graphics", "1638"), ("Radeon RX 580 Series", "67DF"), ("AMD Radeon RX 6600", "73FF"),
        ("AMD Radeon RX 7600", "7480"), ("AMD Radeon RX 5700 XT", "731F"), ("AMD Radeon RX 6700 XT", "73DF"),
    ]),
    ("VEN_8086", "Intel", &[
        ("Intel(R) UHD Graphics 620", "5917"), ("Intel(R) UHD Graphics", "9B41"), ("Intel(R) UHD Graphics 630", "3E92"), ("Intel(R) UHD Graphics 730", "4692"),
        ("Intel(R) UHD Graphics 770", "4680"), ("Intel(R) Iris(R) Xe Graphics", "9A49"), ("Intel(R) Iris(R) Xe Graphics", "46A6"),
    ]),
];

/// Uma placa da mesma marca da deste computador: outros sinais que a página lê continuam dizendo a marca de verdade.
/// Numa marca desconhecida, fica a real.
fn graphics(card: &str, cores: u32, draw: u8) -> Option<(String, String)> {
    let (_, maker, all) = CARDS.iter().find(|(id, ..)| card.contains(id))?;
    // Um computador modesto não aparece com uma placa forte.
    let (simple, strong) = all.split_at(all.len() / 2);
    let some = if cores <= 6 { simple } else { strong };
    let (name, model) = some[draw as usize % some.len()];
    Some((format!("Google Inc. ({maker})"), format!("ANGLE ({maker}, {name} (0x0000{model}) Direct3D11 vs_5_0 ps_5_0, D3D11)")))
}

/// O identificador da placa que mostra a tela principal, como `PCI\\VEN_10DE&DEV_2803…`.
fn display_card() -> String {
    for i in 0.. {
        let mut d = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
        // SAFETY: `d` vive durante a chamada e informa o próprio tamanho.
        if !unsafe { EnumDisplayDevicesW(None, i, &mut d, 0) }.as_bool() {
            break;
        }
        if d.StateFlags.contains(DISPLAY_DEVICE_PRIMARY_DEVICE) {
            return String::from_utf16_lossy(&d.DeviceID).trim_end_matches('\0').to_uppercase();
        }
    }
    String::new()
}

/// Identidade nova e coerente: tudo segue o proxy e os números são de PCs comuns.
pub fn random() -> Fingerprint {
    let mut b = [0u8; 8];
    getrandom::fill(&mut b).expect("gerador aleatório do sistema");
    let (cores, memory) = [(4, 8), (6, 16), (8, 16), (8, 8), (12, 16), (12, 32), (16, 32)][b[4] as usize % 7];
    let (vendor, renderer) = graphics(&display_card(), cores, b[5]).unzip();
    Fingerprint {
        seed: u32::from_le_bytes(b[..4].try_into().unwrap()),
        cpu_cores: Some(cores),
        memory_gb: Some(memory),
        webgl_vendor: vendor,
        webgl_renderer: renderer,
        canvas_noise: true,
        audio_noise: true,
        ..Default::default()
    }
}

fn languages_for(country: &str) -> Vec<String> {
    let list: &[&str] = match country.to_ascii_uppercase().as_str() {
        "BR" => &["pt-BR", "pt", "en-US", "en"],
        "PT" | "AO" | "MZ" => &["pt-PT", "pt", "en-US", "en"],
        "US" => &["en-US", "en"],
        "GB" | "IE" => &["en-GB", "en"],
        "CA" => &["en-CA", "en"],
        "AU" | "NZ" => &["en-AU", "en"],
        "IN" => &["en-IN", "en", "hi"],
        "ES" => &["es-ES", "es", "en"],
        "MX" => &["es-MX", "es", "en"],
        "AR" => &["es-AR", "es", "en"],
        "CO" | "CL" | "PE" | "EC" | "UY" | "PY" | "BO" | "VE" | "CR" | "PA" | "DO" | "GT" => &["es-419", "es", "en"],
        "FR" => &["fr-FR", "fr", "en"],
        "BE" | "NL" => &["nl-NL", "nl", "en"],
        "DE" | "AT" => &["de-DE", "de", "en"],
        "CH" => &["de-CH", "de", "fr", "en"],
        "IT" => &["it-IT", "it", "en"],
        "PL" => &["pl-PL", "pl", "en"],
        "RO" => &["ro-RO", "ro", "en"],
        "CZ" => &["cs-CZ", "cs", "en"],
        "HU" => &["hu-HU", "hu", "en"],
        "GR" => &["el-GR", "el", "en"],
        "SE" => &["sv-SE", "sv", "en"],
        "NO" => &["nb-NO", "nb", "en"],
        "DK" => &["da-DK", "da", "en"],
        "FI" => &["fi-FI", "fi", "en"],
        "RU" | "BY" => &["ru-RU", "ru", "en"],
        "UA" => &["uk-UA", "uk", "en"],
        "TR" => &["tr-TR", "tr", "en"],
        "IL" => &["he-IL", "he", "en"],
        "AE" | "SA" | "EG" | "MA" => &["ar", "en"],
        "JP" => &["ja", "en"],
        "KR" => &["ko-KR", "ko", "en"],
        "CN" => &["zh-CN", "zh", "en"],
        "TW" | "HK" => &["zh-TW", "zh", "en"],
        "VN" => &["vi-VN", "vi", "en"],
        "TH" => &["th-TH", "th", "en"],
        "ID" => &["id-ID", "id", "en"],
        _ => &["en-US", "en"],
    };
    list.iter().map(|s| s.to_string()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokyo() -> ProxyCheck {
        ProxyCheck { ok: true, country_code: "JP".into(), timezone: "Asia/Tokyo".into(), latitude: 35.6, longitude: 139.7, ..Default::default() }
    }

    #[test]
    fn segue_o_proxy_ou_o_valor_manual() {
        let r = resolve(&Fingerprint::default(), Some(&tokyo())).unwrap();
        assert_eq!((r.timezone.as_deref(), r.languages[0].as_str(), r.geo), (Some("Asia/Tokyo"), "ja", Some((35.6, 139.7))));
        let fp = Fingerprint { timezone_source: Source::Custom, timezone: Some("Europe/Paris".into()), language_source: Source::System, ..Default::default() };
        let r = resolve(&fp, Some(&tokyo())).unwrap();
        assert_eq!((r.timezone.as_deref(), r.languages.len()), (Some("Europe/Paris"), 0));
        assert!(resolve(&Fingerprint::default(), None).unwrap().timezone.is_none());
    }

    #[test]
    fn valor_manual_em_branco_e_recusado() {
        let by_hand = Fingerprint { timezone_source: Source::Custom, timezone: Some("Europe/Paris".into()), language_source: Source::Custom, languages: vec!["fr".into()], geo_source: Source::Custom, latitude: Some(48.8), longitude: Some(2.3), ..Default::default() };
        let r = resolve(&by_hand, Some(&tokyo())).unwrap();
        assert_eq!((r.timezone.as_deref(), r.languages, r.geo), (Some("Europe/Paris"), vec!["fr".to_string()], Some((48.8, 2.3))));
        for (fp, field) in [
            (Fingerprint { timezone: None, ..by_hand.clone() }, "fuso"), (Fingerprint { timezone: Some(" ".into()), ..by_hand.clone() }, "fuso"),
            (Fingerprint { languages: vec![], ..by_hand.clone() }, "idiomas"), (Fingerprint { longitude: None, ..by_hand.clone() }, "longitude"),
        ] {
            let e = resolve(&fp, Some(&tokyo())).unwrap_err().to_string();
            assert!(e.contains(field), "{e}");
        }
        let real = Fingerprint { timezone_source: Source::System, language_source: Source::System, geo_source: Source::System, ..Default::default() };
        assert!(resolve(&real, None).is_ok() && resolve(&Fingerprint::default(), None).is_ok());
    }

    #[test]
    fn idioma_nao_injeta_argumento() {
        let fp = Fingerprint { language_source: Source::Custom, languages: vec!["pt --x".into()], ..Default::default() };
        assert!(resolve(&fp, None).is_err());
    }

    #[test]
    fn script_so_quando_preciso() {
        assert!(script(&Fingerprint::default()).is_none());
        let s = script(&Fingerprint { seed: 7, canvas_noise: true, ..Default::default() }).unwrap();
        assert!(s.contains("\"seed\":7") && !s.contains("__CFG__"));
    }

    #[test]
    fn client_hints_acompanham_o_user_agent() {
        let p = user_agent_params("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/150.0.0.0 Safari/537.36", None, None, &[]);
        assert_eq!((p["platform"].as_str(), p["userAgentMetadata"]["platform"].as_str()), (Some("MacIntel"), Some("macOS")));
        assert!(p["userAgentMetadata"]["brands"].as_array().unwrap().contains(&json!({"brand": "Google Chrome", "version": "150"})));
        // Um user agent de outra versão não ganha a versão completa deste navegador.
        let v = Versions { edge: None, chromium: "159.0.8154.60".into() };
        let p = user_agent_params("Windows Chrome/150.0.0.0 Safari/537.36", None, Some(&v), &[]);
        assert_eq!(p["userAgentMetadata"]["fullVersion"], "150.0.0.0");
    }

    /// O que os navegadores de verdade informam, medido na versão 159.
    #[test]
    fn marcas_iguais_as_do_navegador() {
        let v = Versions { edge: Some("159.0.4402.72".into()), chromium: "159.0.8154.113".into() };
        let of = |ua: &str, brand| user_agent_params(ua, brand, Some(&v), &[])["userAgentMetadata"].take();
        let list = |name: &str, own: &str, chromium: &str, other: &str| json!([{"brand": name, "version": own}, {"brand": "Not/A)Brand", "version": other}, {"brand": "Chromium", "version": chromium}]);
        let edge = of("Windows Chrome/159.0.0.0 Safari/537.36 Edg/159.0.0.0", None);
        assert_eq!((&edge["brands"], &edge["fullVersionList"]), (&list("Microsoft Edge", "159", "159", "8"), &list("Microsoft Edge", "159.0.4402.72", "159.0.8154.113", "8.0.0.0")));
        assert_eq!(of("Windows Chrome/159.0.0.0 Safari/537.36", None)["fullVersionList"], list("Google Chrome", "159.0.8154.113", "159.0.8154.113", "8.0.0.0"));
        assert_eq!(of("Windows Chrome/159.0.0.0 Safari/537.36", Some("Brave"))["fullVersionList"], list("Brave", "159.0.0.0", "159.0.0.0", "8.0.0.0"));
        // O Chromium puro não tem outra marca.
        let pure = of("Windows Chrome/159.0.0.0 Safari/537.36", Some("Chromium"))["fullVersionList"].take();
        assert_eq!(pure, json!([{"brand": "Chromium", "version": "159.0.8154.113"}, {"brand": "Not/A)Brand", "version": "8.0.0.0"}]));
    }

    #[test]
    fn identidade_nova_troca_o_computador_e_mantem_o_lugar() {
        let old = Fingerprint { seed: 1, timezone_source: Source::Custom, timezone: Some("Asia/Tokyo".into()), languages: vec!["ja".into()], latitude: Some(1.0), user_agent: Some("x".into()), ..Default::default() };
        let new = renewed(&old);
        assert_ne!(new.seed, old.seed);
        assert!(new.cpu_cores.is_some() && new.memory_gb.is_some() && new.canvas_noise && new.audio_noise);
        assert_eq!((new.timezone, new.languages, new.latitude, new.user_agent), (old.timezone, old.languages, old.latitude, old.user_agent));
        // A placa é da mesma marca, e condiz com o resto.
        let (vendor, card) = graphics(r"PCI\VEN_10DE&DEV_2803", 4, 1).unwrap();
        assert_eq!((vendor.as_str(), card.as_str()), ("Google Inc. (NVIDIA)", "ANGLE (NVIDIA, NVIDIA GeForce GTX 1650 (0x00001F82) Direct3D11 vs_5_0 ps_5_0, D3D11)"));
        assert!((0..=255).all(|n| graphics("VEN_8086", 16, n).unwrap().1.starts_with("ANGLE (Intel, Intel(R)")));
        assert!(graphics("", 8, 0).is_none());
    }
}
