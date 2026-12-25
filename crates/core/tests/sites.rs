//! Os mesmos recursos em sites de verdade. Precisa de internet, e um site que mudar pode quebrar um teste.
//! Só páginas públicas: nada de contas, e os únicos formulários enviados são buscas e os de sites feitos para treino.
//! `cargo test -p colmeia-core --test sites -- --ignored --test-threads=1`

mod common;

use colmeia_core::{app::OpenWith, automation::{Run, RunBy, RunProfile}, backup::RestoreMode, layout, model::*, reach::{pick, FIND}, session::Session};
use common::*;
use serde_json::{json, Value};
use std::{path::PathBuf, sync::{Arc, Mutex}, time::{Duration, Instant}};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream}};

async fn play(e: &Env, ids: &[String], steps: Value) -> Run {
    let s = script(&e.app, "roteiro", steps);
    e.app.run_script(&s.id, RunOptions { profile_ids: ids.to_vec(), at_once: 4, ..Default::default() }, RunBy::Person).unwrap();
    finished(&e.app).await
}

async fn run(e: &Env, id: &str, steps: Value) -> RunProfile {
    play(e, &[id.to_string()], steps).await.profiles.remove(0)
}

fn new(e: &Env, p: Profile) -> String {
    e.app.create_profiles(p, 1).unwrap().remove(0).id
}

fn table(run: &Run, name: &str) -> colmeia_core::sheet::Sheet {
    colmeia_core::sheet::read(&PathBuf::from(&run.results_dir).join(name)).unwrap()
}

/// the-internet.herokuapp.com junta numa página cada coisa que costuma quebrar um robô.
async fn practice(engine: &str) {
    let e = env().await;
    let id = new(&e, profile(engine, "Prática"));
    let file = e.dir.join("anexo-colmeia.txt");
    std::fs::write(&file, "arquivo de teste").unwrap();
    let site = "https://the-internet.herokuapp.com";
    let cases = [
        ("lista", json!([
            {"type": "goto", "url": format!("{site}/dropdown")},
            {"type": "select", "selector": "#dropdown", "value": "option 2"},
            {"type": "extract", "selector": "#dropdown", "name": "r"}]), json!("2")),
        ("caixas", json!([
            {"type": "goto", "url": format!("{site}/checkboxes")},
            {"type": "click", "selector": "#checkboxes input >> 1"},
            {"type": "click", "selector": "#checkboxes input >> 2"},
            {"type": "eval", "code": "return [...document.querySelectorAll('#checkboxes input')].map(e=>e.checked)", "name": "r"}]), json!([true, false])),
        ("campo que liga depois", json!([
            {"type": "goto", "url": format!("{site}/dynamic_controls")},
            {"type": "click", "selector": "texto=Enable"},
            {"type": "type", "selector": "#input-example input", "text": "agora sim"},
            {"type": "click", "selector": "texto=Remove"},
            {"type": "waitFor", "selector": "texto=It's gone!"},
            {"type": "if", "condition": {"test": "exists", "selector": "#checkbox"}, "steps": [{"type": "stop", "error": true, "message": "a caixa ainda está lá"}]},
            {"type": "extract", "selector": "#input-example input", "name": "r"}]), json!("agora sim")),
        ("aparece depois", json!([
            {"type": "goto", "url": format!("{site}/dynamic_loading/2")},
            {"type": "click", "selector": "#start button"},
            {"type": "extract", "selector": "#finish h4", "name": "r"}]), json!("Hello World!")),
        ("escondido até carregar", json!([
            {"type": "goto", "url": format!("{site}/dynamic_loading/1")},
            {"type": "click", "selector": "texto=Start"},
            {"type": "while", "condition": {"test": "missing", "selector": "#finish"}, "max": 40, "steps": [{"type": "wait", "minMs": 250, "maxMs": 300}]},
            {"type": "extract", "selector": "#finish", "name": "r"}]), json!("Hello World!")),
        ("quadros antigos", json!([
            {"type": "goto", "url": format!("{site}/nested_frames")},
            {"type": "extract", "selector": "frame[name=frame-top] >> frame[name=frame-middle] >> #content", "name": "meio"},
            {"type": "extract", "selector": "frame[name=frame-bottom] >> body", "name": "baixo"},
            {"type": "eval", "code": "return vars.meio + ' ' + vars.baixo", "name": "r"}]), json!("MIDDLE BOTTOM")),
        ("componente", json!([
            {"type": "goto", "url": format!("{site}/shadowdom")},
            {"type": "extract", "selector": "my-paragraph >> 2 >> li", "name": "r", "all": true}]), json!(["Let's have some different text!", "In a list!"])),
        ("arquivo", json!([
            {"type": "goto", "url": format!("{site}/upload")},
            {"type": "upload", "selector": "#file-upload", "path": file},
            {"type": "click", "selector": "#file-submit"},
            {"type": "extract", "selector": "#uploaded-files", "name": "r"}]), json!("anexo-colmeia.txt")),
        ("outra aba", json!([
            {"type": "goto", "url": format!("{site}/windows")},
            {"type": "click", "selector": "texto=Click Here"},
            {"type": "extract", "selector": "h3", "name": "nova"},
            {"type": "closeTab"},
            {"type": "extract", "selector": "h3", "name": "antiga"},
            {"type": "eval", "code": "return [vars.nova, vars.antiga]", "name": "r"}]), json!(["New Window", "Opening a new window"])),
        ("perguntas", json!([
            {"type": "goto", "url": format!("{site}/javascript_alerts")},
            {"type": "click", "selector": "texto=Click for JS Alert"},
            {"type": "extract", "selector": "#result", "name": "um"},
            {"type": "click", "selector": "texto=Click for JS Confirm"},
            {"type": "extract", "selector": "#result", "name": "dois"},
            {"type": "eval", "code": "return [vars.um, vars.dois]", "name": "r"}]), json!(["You successfully clicked an alert", "You clicked: Ok"])),
        ("mouse por cima", json!([
            {"type": "goto", "url": format!("{site}/hovers")},
            {"type": "hover", "selector": ".figure >> 2"},
            {"type": "click", "selector": ".figure >> 2 >> a"},
            {"type": "eval", "code": "return location.pathname", "name": "r"}]), json!("/users/2")),
        ("teclas", json!([
            {"type": "goto", "url": format!("{site}/key_presses")},
            {"type": "type", "selector": "#target", "text": "a"},
            {"type": "press", "key": "ArrowLeft"},
            {"type": "extract", "selector": "#result", "name": "r"}]), json!("You entered: LEFT")),
        ("rolagem sem fim", json!([
            {"type": "goto", "url": format!("{site}/infinite_scroll")},
            {"type": "repeat", "times": "4", "steps": [{"type": "scroll", "y": 3000}, {"type": "wait", "minMs": 700, "maxMs": 900}]},
            {"type": "eval", "code": "return document.querySelectorAll('.jscroll-added').length >= 4", "name": "r"}]), json!(true)),
        ("aviso por cima", json!([
            {"type": "goto", "url": format!("{site}/entry_ad")},
            {"type": "waitFor", "selector": ".modal"},
            {"type": "click", "selector": ".modal-footer p"},
            {"type": "while", "condition": {"test": "exists", "selector": ".modal"}, "max": 20, "steps": [{"type": "wait", "minMs": 150, "maxMs": 200}]},
            {"type": "eval", "code": "return getComputedStyle(document.querySelector('#modal')).display", "name": "r"}]), json!("none")),
        ("página que não existe", json!([
            {"type": "goto", "url": format!("{site}/status_codes/404")},
            {"type": "extract", "selector": "#content p", "name": "r", "pattern": "a (\\d+) status"}]), json!("404")),
        ("elementos que somem e voltam", json!([
            {"type": "goto", "url": format!("{site}/add_remove_elements/")},
            {"type": "repeat", "times": "3", "steps": [{"type": "click", "selector": "texto=Add Element"}]},
            {"type": "click", "selector": ".added-manually"},
            {"type": "eval", "code": "return document.querySelectorAll('.added-manually').length", "name": "r"}]), json!(2)),
        ("editor de texto num quadro", json!([
            {"type": "goto", "url": format!("{site}/iframe")},
            {"type": "extract", "selector": "#mce_0_ifr >> #tinymce", "name": "r"}]), json!("Your content goes here.")),
        ("números com setas", json!([
            {"type": "goto", "url": format!("{site}/inputs")},
            {"type": "type", "selector": "input[type=number]", "text": "41", "clear": true},
            {"type": "press", "key": "ArrowUp"},
            {"type": "extract", "selector": "input[type=number]", "name": "r"}]), json!("42")),
        ("controle deslizante", json!([
            {"type": "goto", "url": format!("{site}/horizontal_slider")},
            {"type": "type", "selector": "input[type=range]", "text": "3.5"},
            {"type": "extract", "selector": "#range", "name": "r"}]), json!("3.5")),
        ("botões que mudam de id", json!([
            {"type": "goto", "url": format!("{site}/challenging_dom")},
            {"type": "click", "selector": ".button.alert"},
            {"type": "extract", "selector": "tbody tr >> 3 >> td >> 1", "name": "r"}]), json!("Iuvaret2")),
        ("redirecionamento", json!([
            {"type": "goto", "url": format!("{site}/redirector")},
            {"type": "click", "selector": "#redirect"},
            {"type": "extract", "selector": "h3", "name": "r"}]), json!("Status Codes")),
    ];
    let mut wrong = vec![];
    for (name, steps, want) in cases {
        let started = Instant::now();
        let p = run(&e, &id, steps).await;
        let ok = p.message.is_empty() && p.data["r"] == want;
        println!("{engine} {name}: {} em {:.1} s", if ok { "ok" } else { "FALHOU" }, started.elapsed().as_secs_f32());
        if !ok { wrong.push(format!("{name}: queria {want}, veio {} {} {:?}", p.data["r"], p.message, p.log)); }
    }
    e.app.close_all().await;
    assert!(wrong.is_empty(), "{engine}\n{}", wrong.join("\n"));
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn pratica_brave() { practice("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn pratica_edge() { practice("edge").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn pratica_chrome() { practice("chrome").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn pratica_firefox() { practice("firefox").await }

/// Percorre uma loja e uma página que cresce ao rolar, e guarda tudo em planilhas.
async fn shops(engine: &str) {
    let e = env().await;
    let id = new(&e, profile(engine, "Loja"));
    let r = play(&e, &[id], json!([
        {"type": "goto", "url": "https://books.toscrape.com/"},
        {"type": "click", "selector": "texto=Travel"},
        {"type": "extract", "selector": "h1", "name": "secao"},
        {"type": "goto", "url": "https://books.toscrape.com/catalogue/page-49.html"},
        {"type": "while", "condition": {"test": "exists", "selector": ".product_pod"}, "max": 9, "steps": [
            {"type": "forElements", "selector": ".product_pod", "steps": [
                {"type": "extract", "selector": "{{elemento}} >> h3 a", "name": "livro", "attribute": "title"},
                {"type": "extract", "selector": "{{elemento}} >> .price_color", "name": "preco"},
                {"type": "if", "condition": {"test": "compare", "left": "{{preco}}", "op": "greater", "right": "50"}, "steps": [
                    {"type": "saveRow", "file": "caros", "columns": "Livro = {{livro}}\nPreço = {{preco}}"}]},
                {"type": "saveRow", "file": "livros", "columns": "Livro = {{livro}}\nPreço = {{preco}}\nPágina = {{url}}"}]},
            {"type": "if", "condition": {"test": "missing", "selector": "li.next a"}, "steps": [{"type": "break"}]},
            {"type": "click", "selector": "li.next a"}]},
        {"type": "goto", "url": "https://quotes.toscrape.com/scroll"},
        {"type": "waitFor", "selector": ".quote"},
        {"type": "setVar", "name": "antes", "value": "0"},
        {"type": "while", "condition": {"test": "compare", "left": "{{antes}}", "op": "less", "right": "100"}, "max": 30, "steps": [
            {"type": "scroll", "y": 20000}, {"type": "wait", "minMs": 400, "maxMs": 600},
            {"type": "eval", "code": "return document.querySelectorAll('.quote').length", "name": "antes"}]},
        {"type": "extract", "selector": ".quote .author", "name": "autores", "all": true},
        {"type": "goto", "url": "https://quotes.toscrape.com/js-delayed/?delay=4000"},
        {"type": "extract", "selector": ".quote .author", "name": "atrasado"},
    ])).await;
    e.app.close_all().await;
    let p = &r.profiles[0];
    assert_eq!((p.status.as_str(), p.message.as_str()), ("done", ""), "{p:?}");
    let (all, dear) = (table(&r, "livros.xlsx"), table(&r, "caros.xlsx"));
    println!("{engine}: {} livros, {} acima de 50, primeiro {:?}, {} autores", all.rows.len(), dear.rows.len(), all.rows[0].cells, p.data["autores"].as_array().unwrap().len());
    assert_eq!((p.data["secao"].as_str(), all.rows.len()), (Some("Travel"), 40));
    let price = |c: &str| c.trim_start_matches('£').parse::<f64>().unwrap();
    assert_eq!(dear.rows.len(), all.rows.iter().filter(|r| price(&r.cells[1]) > 50.0).count());
    assert_eq!((p.data["autores"].as_array().unwrap().len(), p.data["atrasado"].as_str()), (100, Some("Albert Einstein")));
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn loja_brave() { shops("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn loja_edge() { shops("edge").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn loja_chrome() { shops("chrome").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn loja_firefox() { shops("firefox").await }

/// Busca, navegação e exemplos dentro de quadros de outros sites.
async fn reading(engine: &str) {
    let e = env().await;
    let id = new(&e, profile(engine, "Leitura"));
    let cases = [
        ("W3Schools", json!([
            {"type": "goto", "url": "https://www.w3schools.com/html/tryit.asp?filename=tryhtml_elem_select"},
            {"type": "select", "selector": "#iframeResult >> #cars", "value": "Audi"},
            {"type": "extract", "selector": "#iframeResult >> #cars", "name": "r"}]), json!("audi")),
        ("MDN", json!([
            {"type": "goto", "url": "https://developer.mozilla.org/pt-BR/docs/Web/HTML/Element/select"},
            {"type": "extract", "selector": "h1", "name": "r", "pattern": "(select)"}]), json!("select")),
        ("Hacker News", json!([
            {"type": "goto", "url": "https://news.ycombinator.com/"},
            {"type": "extract", "selector": ".titleline > a", "name": "titulos", "all": true},
            {"type": "click", "selector": "texto=More"},
            {"type": "eval", "code": "return [vars.titulos.length, location.search]", "name": "r"}]), json!([30, "?p=2"])),
        ("GitHub", json!([
            {"type": "goto", "url": "https://github.com/tauri-apps/tauri"},
            {"type": "click", "selector": "a[href='/tauri-apps/tauri/blob/dev/README.md'], a[href='/tauri-apps/tauri/blob/dev/LICENSE_MIT']"},
            {"type": "while", "condition": {"test": "compare", "left": "{{volta}}", "op": "less", "right": "40"}, "max": 40, "steps": [
                {"type": "eval", "code": "return location.pathname.includes('/blob/')", "name": "foi"},
                {"type": "if", "condition": {"test": "compare", "left": "{{foi}}", "op": "equals", "right": "true"}, "steps": [{"type": "break"}]},
                {"type": "wait", "minMs": 200, "maxMs": 250}]},
            {"type": "eval", "code": "return location.pathname.includes('/blob/dev/')", "name": "r"}]), json!(true)),
    ];
    let mut wrong = vec![];
    for (name, steps, want) in cases {
        let started = Instant::now();
        let p = run(&e, &id, steps).await;
        let ok = p.message.is_empty() && p.data["r"] == want;
        println!("{engine} {name}: {} em {:.1} s", if ok { "ok" } else { "FALHOU" }, started.elapsed().as_secs_f32());
        if !ok { wrong.push(format!("{name}: queria {want}, veio {} {} {:?} {}", p.data["r"], p.message, p.log, json!(p.data))); }
    }
    e.app.close_all().await;
    assert!(wrong.is_empty(), "{engine}\n{}", wrong.join("\n"));
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn leitura_brave() { reading("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn leitura_edge() { reading("edge").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn leitura_chrome() { reading("chrome").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn leitura_firefox() { reading("firefox").await }

/// Em páginas grandes, o seletor que o gravador e o assistente dão a cada elemento precisa levar de volta a ele, e rápido.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn seletores() {
    let e = env().await;
    let id = new(&e, profile(&motor(), "Seletores"));
    let s = e.app.open(&id, OpenWith::default()).await.unwrap();
    let audit = format!("((find, pick) => {{ const {{selector, visible}} = pick(find, new Map()), wait = performance.now(); \
        const all = find('a[href],button,input:not([type=hidden]),select,textarea,summary,[role=button],[role=link],[role=tab],[role=checkbox],[role=combobox]').filter(visible), found = performance.now(); \
        const some = all.length > 250 ? all.filter((_, i) => i % Math.ceil(all.length / 250) === 0) : all; \
        const names = some.map((e) => [e, selector(e)]), named = performance.now(); \
        const bad = names.filter(([e, s]) => {{ const hit = find(s).find(visible); return !(hit && (hit === e || e.contains(hit))) }}).map(([e, s]) => s + '  <-  ' + e.outerHTML.slice(0, 120)); \
        return {{total: all.length, amostra: some.length, busca: Math.round(found - wait), nomes: Math.round(named - found), volta: Math.round(performance.now() - named), nos: document.querySelectorAll('*').length, bad}} }})({FIND}, {})", pick());
    let mut wrong = vec![];
    for url in [
        "https://developer.mozilla.org/pt-BR/docs/Web/HTML/Element/input", "https://github.com/tauri-apps/tauri", "https://www.youtube.com/@NASA/videos",
        "https://www.uol.com.br/", "https://news.ycombinator.com/", "https://web.dev/", "https://www.google.com/maps", "https://duckduckgo.com/", "https://books.toscrape.com/", "https://www.w3schools.com/html/", "https://www.gov.br/pt-br",
    ] {
        let p = run(&e, &id, json!([{"type": "goto", "url": url}, {"type": "wait", "minMs": 2500, "maxMs": 2500}])).await;
        if !p.message.is_empty() { wrong.push(format!("{url}: {}", p.message)); continue; }
        let sid = s.active_page().await.unwrap().session_id;
        match s.cdp.eval(&sid, &audit).await {
            Ok(v) => {
                println!("{url}: {} elementos em {} nós, busca {} ms, nomes {} ms, volta {} ms, {} errados", v["total"], v["nos"], v["busca"], v["nomes"], v["volta"], v["bad"].as_array().unwrap().len());
                wrong.extend(v["bad"].as_array().unwrap().iter().map(|b| format!("{url}: {}", b.as_str().unwrap())));
                if v["total"].as_u64().unwrap() == 0 { wrong.push(format!("{url}: nenhum elemento")); }
            }
            Err(err) => wrong.push(format!("{url}: {err:#}")),
        }
    }
    e.app.close_all().await;
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Proxy com senha que sai pela internet deste computador e anota os destinos.
async fn real_proxy() -> (u16, Arc<Mutex<Vec<String>>>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let (port, log) = (l.local_addr().unwrap().port(), Arc::new(Mutex::new(vec![])));
    let seen = log.clone();
    tokio::spawn(async move {
        loop {
            let (mut c, _) = l.accept().await.unwrap();
            let seen = seen.clone();
            tokio::spawn(async move {
                let mut buf = vec![];
                while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    if c.read_buf(&mut buf).await.unwrap_or(0) == 0 { return; }
                }
                let text = String::from_utf8_lossy(&buf).into_owned();
                let to = text.split(' ').nth(1).unwrap_or("").to_string();
                if !text.contains("Proxy-Authorization: Basic YW5hOjEyMw==") || !text.starts_with("CONNECT") {
                    let _ = c.write_all(b"HTTP/1.1 407 X\r\nContent-Length: 0\r\n\r\n").await;
                    return;
                }
                seen.lock().unwrap().push(to.clone());
                let Ok(mut up) = TcpStream::connect(&to).await else { return };
                if c.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.is_err() { return; }
                let _ = tokio::io::copy_bidirectional(&mut c, &mut up).await;
            });
        }
    });
    (port, log)
}

async fn go(s: &Session, url: &str) -> String {
    let sid = s.active_page().await.unwrap().session_id;
    s.cdp.call("Page.navigate", json!({"url": url}), Some(&sid)).await.unwrap();
    let host = url.split('/').nth(2).unwrap();
    until(s, &format!("location.host.endsWith({}) && document.readyState==='complete'", json!(host))).await;
    sid
}

/// O que um servidor de verdade recebe tem de combinar com o que a página vê e com o que o perfil diz.
async fn identity(engine: &str) {
    let e = env().await;
    let (port, log) = real_proxy().await;
    let mut proxy = Proxy { id: "px".into(), name: "px".into(), host: "127.0.0.1".into(), port, username: "ana".into(), password: "123".into(), ..Default::default() };
    // A consulta de verdade, com o serviço que diz o país. O IP não aparece na saída do teste.
    let c = e.app.check_proxy(proxy.clone()).await.unwrap().last_check.unwrap();
    println!("{engine}: consulta do proxy ok={} país={} fuso={} {} ms {}", c.ok, c.country_code, c.timezone, c.latency_ms, c.error);
    assert!(c.ok, "{}", c.error);
    proxy.last_check = Some(ProxyCheck { country_code: "PT".into(), timezone: "Europe/Lisbon".into(), latitude: 38.72, longitude: -9.14, ..c.clone() });
    e.app.store.save_proxy(&proxy).unwrap();
    let id = new(&e, Profile { proxy_id: Some("px".into()), ..profile(engine, "Identidade") });
    let fp = e.app.store.profile(&id).unwrap().fingerprint;
    let s = e.app.open(&id, OpenWith::default()).await.unwrap();

    go(&s, "https://httpbin.org/headers").await;
    let v = js(&s, "(async()=>{const h=(await fetch('/headers').then(r=>r.json())).headers;return {h,ua:navigator.userAgent,lang:navigator.languages.join(','),brands:navigator.userAgentData?.brands.map(b=>b.brand+' '+b.version).join(', '),plat:navigator.userAgentData?.platform,tz:Intl.DateTimeFormat().resolvedOptions().timeZone,cores:navigator.hardwareConcurrency}})()").await;
    println!("{engine}: idioma {} / {}, {} núcleos (perfil {:?}), {}", v["lang"], v["h"]["Accept-Language"], v["cores"], fp.cpu_cores, v["ua"]);
    assert_eq!(v["h"]["User-Agent"], v["ua"]);
    assert!(v["h"]["Accept-Language"].as_str().unwrap().starts_with("pt-PT") && v["lang"].as_str().unwrap().starts_with("pt-PT"));
    assert_eq!((v["tz"].as_str(), v["cores"].as_u64()), (Some("Europe/Lisbon"), fp.cpu_cores.map(u64::from)));
    if engine != "firefox" {
        let sent = v["h"]["Sec-Ch-Ua"].as_str().unwrap().replace("\";v=\"", " ").replace('"', "");
        assert_eq!(sent, v["brands"].as_str().unwrap(), "o cabeçalho e a página dizem navegadores diferentes");
        assert_eq!(v["h"]["Sec-Ch-Ua-Platform"].as_str().unwrap().trim_matches('"'), v["plat"].as_str().unwrap());
    }

    go(&s, "https://browserleaks.com/webrtc").await;
    tokio::time::sleep(Duration::from_secs(6)).await;
    let text = js(&s, "document.body.innerText").await.as_str().unwrap().to_string();
    let part = text.split("WebRTC").skip(1).collect::<Vec<_>>().join("WebRTC");
    println!("{engine}: {}", part.lines().filter(|l| !l.trim().is_empty() && !l.contains(&c.ip)).take(16).collect::<Vec<_>>().join(" | "));
    let sdp = js(&s, "new Promise(r=>{const o=[],p=new RTCPeerConnection({iceServers:[{urls:'stun:stun.l.google.com:19302'}]});p.createDataChannel('x');p.onicecandidate=c=>c.candidate?o.push(c.candidate.candidate):r(o);p.createOffer().then(d=>p.setLocalDescription(d));setTimeout(()=>r(o),5000)})").await;
    assert!(sdp.as_array().unwrap().iter().all(|x| x == "" || x.as_str().unwrap().contains(".local")), "o WebRTC entregou um endereço a um servidor de verdade");

    // Os sites que examinam o navegador: aqui só interessa o que se contradiz.
    go(&s, "https://bot.sannysoft.com/").await;
    tokio::time::sleep(Duration::from_secs(4)).await;
    println!("{engine} sannysoft: {}", js(&s, "[...document.querySelectorAll('td.failed,td.warn')].map(e=>e.parentElement.innerText.replace(/\\s+/g,' ')).join(' | ')||'nada estranho'").await);
    go(&s, "https://abrahamjuliot.github.io/creepjs/").await;
    tokio::time::sleep(Duration::from_secs(12)).await;
    println!("{engine} creepjs: {}", js(&s, "document.body.innerText.split('\\n').map(l=>l.trim()).filter(l=>/lie|lisbon|timezone|mismatch|stealth|headless|trust|worker|device:|cores|language|lang:|gpu/i.test(l)).slice(0,40).join(' | ')").await);

    let hosts = log.lock().unwrap().clone();
    for h in ["httpbin.org:443", "browserleaks.com:443", "bot.sannysoft.com:443", "abrahamjuliot.github.io:443"] { assert!(hosts.iter().any(|x| x == h), "{h} não passou pelo proxy"); }
    let u = e.app.usage(1).unwrap();
    let total: u64 = u.sites.iter().map(|s| s.down).sum();
    println!("{engine}: {} sites no consumo, {} KB recebidos", u.sites.len(), total / 1024);
    let mut top: Vec<_> = u.sites.iter().map(|s| (s.down / 1024, s.site.as_str())).collect();
    top.sort_by(|a, b| b.cmp(a));
    println!("{engine}: {:?}", &top[..top.len().min(8)]);
    assert!(total > 200_000 && u.sites.iter().any(|s| s.site.contains("browserleaks.com")));
    e.app.close_all().await;
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn identidade_brave() { identity("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn identidade_edge() { identity("edge").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn identidade_chrome() { identity("chrome").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn identidade_firefox() { identity("firefox").await }

async fn mouse(s: &Session, selector: &str) {
    let sid = s.active_page().await.unwrap().session_id;
    let mut last = Value::Null;
    for _ in 0..60 {
        let at = s.reach(&sid, selector).await.unwrap();
        let p = s.act(&at, "aim()").await.unwrap_or(Value::Null);
        if !p.is_null() && p == last {
            for t in ["mouseMoved", "mousePressed", "mouseReleased"] {
                let (x, y) = at.out(p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap());
                let event = json!({"type": t, "x": x, "y": y, "button": if t == "mouseMoved" { "none" } else { "left" }, "clickCount": 1});
                s.cdp.call("Input.dispatchMouseEvent", event, Some(&at.mouse)).await.unwrap();
            }
            return;
        }
        last = p;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("não achei {selector}");
}

/// Três navegadores diferentes no mesmo site: o que se faz no primeiro acontece nos outros.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn sincroniza_tres_motores() {
    let e = env().await;
    let home = "https://quotes.toscrape.com/";
    let ids: Vec<String> = ["brave", "edge", "firefox"].iter().map(|m| new(&e, Profile { start_urls: vec![home.into()], ..profile(m, m) })).collect();
    let out = e.app.open_many(&ids, Some(layout::Arrange::default()), OpenWith::default()).await.unwrap();
    assert!(out.iter().all(|o| o.ok), "{out:?}");
    let s: Vec<_> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    for x in &s { until(x, "document.readyState==='complete' && !!document.querySelector('.quote')").await; }
    e.app.start_sync(&ids[0], &ids).await.unwrap();
    let sid = s[0].active_page().await.unwrap().session_id;
    s[0].cdp.call("Input.dispatchMouseEvent", json!({"type": "mouseWheel", "x": 300, "y": 300, "deltaX": 0, "deltaY": 900}), Some(&sid)).await.unwrap();
    for x in &s[1..] { until(x, "scrollY>200").await; }
    mouse(&s[0], ".quote >> 6 >> texto=(about)").await;
    let first = until(&s[0], "location.pathname.startsWith('/author/') && document.readyState==='complete' && document.querySelector('h3').innerText").await;
    for x in &s[1..] { until(x, &format!("document.querySelector('h3')?.innerText==={first}")).await; }
    println!("link seguido nos três: {first}");
    // Endereço digitado na principal.
    e.app.navigate(&ids[..1], "https://books.toscrape.com/", false).await.unwrap();
    for x in &s { until(x, "location.host==='books.toscrape.com' && document.readyState==='complete'").await; }
    mouse(&s[0], "texto=Poetry").await;
    for x in &s { until(x, "document.querySelector('h1')?.innerText==='Poetry'").await; }
    let lost = e.app.sync_status().await.unwrap().lost;
    println!("fora do passo: {lost:?}");
    e.app.close_all().await;
}

/// Grava uma visita de verdade e repete em outro perfil.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn grava_e_repete() {
    let e = env().await;
    let ids: Vec<String> = (0..2).map(|_| new(&e, Profile { start_urls: vec!["https://quotes.toscrape.com/".into()], ..profile(&motor(), "Gravar") })).collect();
    let s = e.app.open(&ids[0], OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && !!document.querySelector('.quote')").await;
    e.app.start_recording(&ids[0]).await.unwrap();
    mouse(&s, "texto=humor").await;
    until(&s, "location.pathname.startsWith('/tag/humor') && document.readyState==='complete'").await;
    mouse(&s, ".quote >> 2 >> texto=(about)").await;
    let author = until(&s, "location.pathname.startsWith('/author/') && document.readyState==='complete' && document.querySelector('h3').innerText").await;
    e.app.navigate(&ids[..1], "https://the-internet.herokuapp.com/login", false).await.unwrap();
    until(&s, "location.pathname==='/login' && document.readyState==='complete'").await;
    mouse(&s, "#username").await;
    let sid = s.active_page().await.unwrap().session_id;
    colmeia_core::sync::type_slowly(&s, &sid, "colmeia de abelhas", 30).await.unwrap();
    for t in ["keyDown", "keyUp"] { s.cdp.call("Input.dispatchKeyEvent", json!({"type": t, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "text": if t == "keyDown" { "\r" } else { "" }}), Some(&sid)).await.unwrap(); }
    until(&s, "!!document.querySelector('#flash.error') && document.readyState==='complete'").await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    let r = e.app.stop_recording().await.unwrap();
    println!("{author}\n{}\n{:?}", r.steps.iter().map(|s| json!(s).to_string()).collect::<Vec<_>>().join("\n"), r.notes);
    let mut steps = json!(r.steps);
    // O texto enviado não volta na página; confere antes do Enter e, no fim, a resposta do site.
    let enter = steps.as_array().unwrap().iter().rposition(|s| s["type"] == "press").unwrap();
    steps.as_array_mut().unwrap().insert(enter, json!({"type": "eval", "code": "return document.querySelector('#username').value", "name": "r"}));
    steps.as_array_mut().unwrap().push(json!({"type": "waitFor", "selector": "#flash.error"}));
    let p = run(&e, &ids[1], steps).await;
    assert_eq!((p.message.as_str(), p.data["r"].as_str()), ("", Some("colmeia de abelhas")), "{p:?}");
    e.app.close_all().await;
}

/// Um vídeo e um desenho em 3D de verdade continuam rodando atrás de outra aba e com a janela minimizada.
async fn alive(engine: &str) {
    let e = env().await;
    let id = new(&e, Profile { keep_alive: true, mute: true, start_urls: vec!["https://example.com/".into(), "https://webglsamples.org/aquarium/aquarium.html".into(), "https://www.w3schools.com/html/html5_video.asp".into()], ..profile(engine, "Ativo") });
    let s = e.app.open(&id, OpenWith::default()).await.unwrap();
    let find = async |part: &str| { for _ in 0..150 { if let Some(p) = s.pages().into_iter().find(|p| p.url.contains(part)) { return p.session_id; } tokio::time::sleep(Duration::from_millis(100)).await; } panic!("sem {part}: {:?}", s.pages()) };
    let (fish, video) = (find("aquarium").await, find("html5_video").await);
    tokio::time::sleep(Duration::from_secs(6)).await;
    let started = s.cdp.eval(&video, "(async()=>{const v=document.querySelector('video');if(!v)return 'sem vídeo: '+document.body.innerText.slice(0,200);v.muted=true;v.loop=true;await Promise.race([v.play().catch(e=>e.message),new Promise(r=>setTimeout(r,4000))]);return [v.paused,v.readyState,v.currentTime]})()").await.unwrap();
    println!("{engine}: vídeo {started}");
    let frames = "new Promise(r=>{let n=0;const t=performance.now();(function f(){n++;if(performance.now()-t>2000)r(n/2);else requestAnimationFrame(f)})();setTimeout(()=>r(n/2),4000)})";
    // O vídeo é curto e recomeça: conta quanto andou.
    s.cdp.eval(&video, "(()=>{const v=document.querySelector('video');let l=v.currentTime;window.andou=0;v.addEventListener('timeupdate',()=>{if(v.currentTime>l)andou+=v.currentTime-l;l=v.currentTime})})()").await.unwrap();
    for (state, small) in [("atrás de outra aba", false), ("minimizada", true)] {
        if small { layout::minimize(s.window().unwrap()); tokio::time::sleep(Duration::from_secs(1)).await; }
        let before = s.cdp.eval(&video, "window.andou").await.unwrap().as_f64().unwrap();
        let fps = s.cdp.eval(&fish, frames).await.unwrap().as_f64().unwrap();
        tokio::time::sleep(Duration::from_secs(6)).await;
        let v = s.cdp.eval(&video, "[window.andou,document.visibilityState]").await.unwrap();
        println!("{engine}, {state}: vídeo andou {:.1} s, aquário a {fps:.0} quadros por segundo, página se vê {}", v[0].as_f64().unwrap() - before, v[1]);
        assert!(v[0].as_f64().unwrap() - before > 4.0, "o vídeo parou {state}");
        assert!(fps > 10.0 || (small && engine == "firefox"), "o aquário parou {state}: {fps}");
        let photos = e.app.photos(None, 480).await;
        assert!(photos[0].image.is_some(), "sem miniatura {state}");
    }
    e.app.close_all().await;
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn ativo_brave() { alive("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn ativo_edge() { alive("edge").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn ativo_chrome() { alive("chrome").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn ativo_firefox() { alive("firefox").await }

/// Cookies, dados do site e abas sobrevivem a fechar, a um backup restaurado em outra pasta e à troca de navegador.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn sessao_backup_e_troca() {
    let e = env().await;
    let id = new(&e, Profile { start_urls: vec!["https://httpbin.org/cookies/set?colmeia=guardado".into()], ..profile("brave", "Sessão") });
    let s = e.app.open(&id, OpenWith::default()).await.unwrap();
    until(&s, "location.pathname==='/cookies' && document.readyState==='complete'").await;
    // O do site some ao fechar, como em qualquer navegador; este tem data.
    js(&s, "document.cookie='lembrado=sim; max-age=864000; path=/; secure; samesite=lax'; localStorage.setItem('carrinho','3 itens'); 1").await;
    s.cdp.call("Target.createTarget", json!({"url": "https://books.toscrape.com/"}), None).await.unwrap();
    tab(&s, "books.toscrape.com/").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    e.app.close_all().await;
    let file = e.app.backup(Some(e.dir.join("copia.zip")), Some("segredo-longo".into()), None, false).await.unwrap();
    println!("backup: {file:?}");

    let look = "fetch('/cookies').then(r=>r.json()).then(v=>[v.cookies.lembrado||null,localStorage.getItem('carrinho')])";
    let check = async |app: &Arc<colmeia_core::app::App>, id: &str, data: bool, what: &str| {
        let s = app.open(id, OpenWith::default()).await.unwrap();
        let loja = tab(&s, "books.toscrape.com/").await;
        let bin = tab(&s, "httpbin.org/cookies").await;
        for _ in 0..80 { if s.cdp.eval(&bin.session_id, "document.readyState==='complete' && location.host==='httpbin.org'").await.unwrap_or_default() == true { break; } tokio::time::sleep(Duration::from_millis(150)).await; }
        let v = s.cdp.eval(&bin.session_id, look).await.unwrap();
        println!("{what}: {v}, abas {:?}", s.pages().iter().map(|p| p.url.clone()).collect::<Vec<_>>());
        assert_eq!(v[0], "sim", "{what}");
        if data { assert_eq!(v[1], "3 itens", "{what}"); }
        assert_ne!(loja.session_id, bin.session_id);
        app.close_all().await;
    };
    check(&e.app, &id, true, "reaberto").await;
    let other = env().await;
    other.app.restore(e.dir.join("copia.zip"), Some("segredo-longo".into()), RestoreMode::Merge).await.unwrap();
    check(&other.app, &id, true, "restaurado em outra pasta").await;
    for engine in ["edge", "chrome", "firefox", "brave"] {
        e.app.patch_profiles(std::slice::from_ref(&id), json!({"engineId": engine}).as_object().unwrap()).unwrap();
        check(&e.app, &id, engine == "brave", engine).await;
    }
}

/// Baixa a lista de verdade e compara o mesmo portal com e sem bloqueio.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn anuncios() {
    let e = env().await;
    for (level, name) in [(BlockLevel::Light, "leve"), (BlockLevel::Normal, "normal"), (BlockLevel::Pro, "forte")] {
        e.app.save_settings(Settings { block_level: level, ..e.app.store.settings().unwrap() }).await.unwrap();
        let started = Instant::now();
        let n = e.app.update_blocklist(None).await.unwrap();
        println!("lista {name}: {n} domínios em {:.1} s, {}", started.elapsed().as_secs_f32(), e.app.blocklist_info().unwrap());
        assert!(n > 20_000);
    }
    let engine = motor();
    let mut seen = vec![];
    for block in [false, true] {
        let id = new(&e, Profile { block_ads: block, ..profile(&engine, if block { "Com bloqueio" } else { "Sem bloqueio" }) });
        let s = e.app.open(&id, OpenWith::default()).await.unwrap();
        // O próprio Brave bloqueia anúncios; aqui só vale o que a lista faz.
        go(&s, "https://www.uol.com.br/").await;
        tokio::time::sleep(Duration::from_secs(6)).await;
        let v = js(&s, "(async()=>{const t=['https://securepubads.g.doubleclick.net/tag/js/gpt.js','https://www.googletagmanager.com/gtm.js?id=x','https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js'];const r=[];for(const u of t)r.push(await fetch(u,{mode:'no-cors'}).then(()=>true,()=>false));return {anuncios:r,titulo:document.title,links:document.querySelectorAll('a[href]').length,fotos:[...document.images].filter(i=>i.naturalWidth>50).length}})()").await;
        println!("bloqueio {block}: {v}");
        assert!(v["links"].as_u64().unwrap() > 80 && v["fotos"].as_u64().unwrap() > 5, "o portal quebrou");
        seen.push(v["anuncios"].clone());
        e.app.close_all().await;
    }
    assert_eq!(seen[1], json!([false, false, false]), "passou anúncio");
    let u = e.app.usage(1).unwrap();
    println!("consumo por perfil: {:?}", u.sites.iter().fold(std::collections::BTreeMap::<&str, u64>::new(), |mut m, t| { *m.entry(&t.key).or_default() += t.down / 1024; m }));
}

/// Extensões das lojas de verdade, instaladas pelo app e funcionando em cada navegador.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn extensoes_das_lojas() {
    let e = env().await;
    // Bloqueiam o anúncio da página de teste: dá para ver que rodam, e não só que estão na lista.
    let lite = colmeia_core::extensions::install_from_store(&e.app.store, "https://chromewebstore.google.com/detail/ublock-origin-lite/ddkjiahejlhfcafbddmgiahcphecmpfh", "").await.unwrap();
    let full = colmeia_core::extensions::install_from_store(&e.app.store, "https://addons.mozilla.org/pt-BR/firefox/addon/ublock-origin/", "").await.unwrap();
    println!("{} {} / {} {} só Firefox: {}", lite.name, lite.version, full.name, full.version, full.firefox_only);
    for engine in ["brave", "edge", "chrome", "firefox"] {
        for with in [false, true] {
            let mut p = profile(engine, engine);
            let mine = if engine == "firefox" { &full.id } else { &lite.id };
            p.excluded_extension_ids = [&lite.id, &full.id].into_iter().filter(|x| !with || *x != mine).cloned().collect();
            let id = new(&e, p);
            let s = e.app.open(&id, OpenWith::default()).await.unwrap();
            tokio::time::sleep(Duration::from_secs(6)).await;
            go(&s, "https://books.toscrape.com/").await;
            let v = js(&s, "(async()=>{const o=[];for(const u of ['https://securepubads.g.doubleclick.net/tag/js/gpt.js','https://pagead2.googlesyndication.com/pagead/js/adsbygoogle.js','https://static.ads-twitter.com/uwt.js','https://cdn.taboola.com/libtrc/unip/1/tfa.js','https://static.criteo.net/js/ld/ld.js'])o.push(await new Promise(r=>{const s=document.createElement('script');s.src=u;s.onload=()=>r('passou');s.onerror=()=>r('bloqueado');document.head.append(s)}));return o.join(' ')})()").await;
            println!("{engine}, extensão {with}: {v}");
            // Os dois primeiros ela troca por imitações sem efeito, para o site não quebrar.
            assert_eq!(v == "passou passou bloqueado bloqueado bloqueado", with, "{engine}");
            e.app.close_all().await;
        }
    }
}

/// O que um perfil novo e parado do Brave gasta do proxy, sem e com a opção de poupar, medido pela própria página de consumo.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn brave_poupa_o_proxy() {
    let e = env().await;
    let (port, _log) = real_proxy().await;
    let check = ProxyCheck { ok: true, ip: "1.1.1.1".into(), country_code: "BR".into(), timezone: "America/Sao_Paulo".into(), checked_at: chrono::Utc::now().to_rfc3339(), ..Default::default() };
    e.app.store.save_proxy(&Proxy { id: "px".into(), name: "px".into(), host: "127.0.0.1".into(), port, username: "ana".into(), password: "123".into(), last_check: Some(check), ..Default::default() }).unwrap();
    let mut open = vec![];
    for on in [false, true] {
        e.app.change_settings(&json!({"braveSavesProxy": on})).await.unwrap();
        let id = new(&e, Profile { proxy_id: Some("px".into()), ..profile("brave", if on { "Poupa" } else { "Normal" }) });
        open.push((e.app.open(&id, OpenWith::default()).await.unwrap(), id));
    }
    // O Brave espalha os downloads pelo primeiro minuto.
    tokio::time::sleep(Duration::from_secs(55)).await;
    for (s, _) in &open {
        go(s, "https://books.toscrape.com/").await;
        assert_eq!(js(s, "document.querySelectorAll('.product_pod').length").await, 20, "a navegação continua normal");
    }
    e.app.close_all().await;
    let usage = e.app.usage(1).unwrap();
    let spent: Vec<u64> = open.iter().map(|(_, id)| {
        let mut sites: Vec<_> = usage.sites.iter().filter(|t| t.key == *id).map(|t| ((t.down + t.up) / 1024, t.site.as_str())).collect();
        sites.sort_by(|a, b| b.cmp(a));
        let parts: Vec<_> = std::fs::read_dir(e.app.store.profile_dir(id).join("data-brave")).unwrap().flatten().filter(|d| d.path().is_dir()).map(|d| d.file_name().to_string_lossy().into_owned()).collect();
        let kb = sites.iter().map(|s| s.0).sum();
        println!("{kb} KB, os maiores {:?}\n   pastas: {}", &sites[..sites.len().min(5)], parts.join(", "));
        kb
    }).collect();
    assert!(spent[0] > 20_000 && spent[1] < 3_000, "{spent:?} KB");
}
