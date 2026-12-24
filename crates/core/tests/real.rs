//! Testes com os navegadores instalados. Abrem janelas de verdade:
//! `cargo test -p colmeia-core --test real -- --ignored`

mod common;

use common::*;
use colmeia_core::{app::{App, OpenWith}, automation::RunBy, backup::RestoreMode, layout, model::*, session::Session};
use serde_json::{json, Value};
use std::{path::PathBuf, time::Duration};

async fn identity(engine: &str) {
    let e = env().await;
    let (proxy_port, log) = fake_proxy(e.port).await;
    let check = ProxyCheck { ok: true, ip: "1.1.1.1".into(), country_code: "JP".into(), timezone: "Asia/Tokyo".into(), latitude: 35.6, longitude: 139.7, checked_at: now(), ..Default::default() };
    e.app.store.save_proxy(&Proxy { id: "px".into(), name: "px".into(), host: "127.0.0.1".into(), port: proxy_port, username: "ana".into(), password: "123".into(), last_check: Some(check), ..Default::default() }).unwrap();

    let ext = e.dir.join("minha-ext");
    std::fs::create_dir_all(&ext).unwrap();
    std::fs::write(ext.join("manifest.json"), r#"{"manifest_version":3,"name":"Marca","version":"1.0","content_scripts":[{"matches":["http://site.test/*"],"js":["c.js"],"run_at":"document_start"}]}"#).unwrap();
    std::fs::write(ext.join("c.js"), "document.documentElement.dataset.ext='sim'").unwrap();
    colmeia_core::extensions::install_from_path(&e.app.store, &ext).unwrap();

    let mut p = profile(engine, "Identidade");
    p.proxy_id = Some("px".into());
    p.start_urls = vec!["http://site.test/inicio".into()];
    p.fingerprint = Fingerprint { cpu_cores: Some(6), memory_gb: Some(16), webgl_vendor: Some("Fornecedor X".into()), webgl_renderer: Some("Placa Y".into()), canvas_noise: true, audio_noise: true, ..Default::default() };
    let p = e.app.create_profiles(p, 1).unwrap().remove(0);
    // O site pergunta antes de ver a posição; aqui não há quem responda.
    if engine == "firefox" {
        let data = e.app.store.profile_dir(&p.id).join("data-firefox");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("prefs.js"), "user_pref(\"permissions.default.geo\", 1);\n").unwrap();
    }
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    until(&s, "location.host==='site.test' && document.readyState==='complete'").await;
    if engine != "firefox" { s.cdp.call("Browser.grantPermissions", json!({"permissions": ["geolocation"]}), None).await.unwrap(); }

    let (trap, escaped) = udp_trap();
    let v = js(&s, &r#"(async()=>{
        const canvas=()=>{const c=document.createElement('canvas');c.width=c.height=64;const x=c.getContext('2d');x.fillStyle='#3a7';x.fillRect(0,0,64,64);return c};
        const plain=canvas(), d=plain.getContext('2d').getImageData(0,0,64,64).data; let mudou=0; for(let i=0;i<d.length;i+=4) mudou+=(d[i]!==0x33||d[i+1]!==0xaa||d[i+2]!==0x77);
        const gl=document.createElement('canvas').getContext('webgl'), dbg=gl&&gl.getExtension('WEBGL_debug_renderer_info');
        const worker=await new Promise(r=>{const w=new Worker('/w.js');w.onmessage=m=>r(m.data);setTimeout(()=>r('sem resposta'),5000)});
        const ice=await new Promise(r=>{const o=[],pc=new RTCPeerConnection({iceServers:[{urls:'stun:TRAP'},{urls:'turn:TRAP',username:'a',credential:'b'}]});pc.createDataChannel('x');pc.onicecandidate=c=>c.candidate?o.push(c.candidate.candidate):r(o);pc.createOffer().then(d=>pc.setLocalDescription(d));setTimeout(()=>r(o),3000)});
        return {tz:Intl.DateTimeFormat().resolvedOptions().timeZone, off:new Date(2026,0,1).getTimezoneOffset(), lang:navigator.language, intl:Intl.DateTimeFormat().resolvedOptions().locale,
          http:await fetch('/lang').then(r=>r.text()), cores:navigator.hardwareConcurrency, mem:navigator.deviceMemory, webdriver:navigator.webdriver, ext:document.documentElement.dataset.ext||null,
          gl:dbg?[gl.getParameter(37445),gl.getParameter(37446)]:null, estavel:canvas().toDataURL()===canvas().toDataURL(), mudou, nativo:HTMLCanvasElement.prototype.toDataURL.toString().includes('[native code]'), worker, ice}
    })()"#.replace("TRAP", &trap.to_string())).await;
    println!("{engine}: {v}");
    assert_eq!((v["tz"].as_str(), v["off"].as_i64()), (Some("Asia/Tokyo"), Some(-540)));
    assert!(v["lang"].as_str().unwrap().starts_with("ja") && v["http"].as_str().unwrap().starts_with("ja") && v["intl"].as_str().unwrap().starts_with("ja"), "idioma incoerente");
    assert_eq!(v["cores"], 6);
    assert_eq!((v["worker"]["tz"].as_str(), v["worker"]["cores"].as_i64()), (Some("Asia/Tokyo"), Some(6)));
    assert_eq!(v["ext"] == "sim", engine != "leve", "extensão");
    if engine == "firefox" {
        // Aqui a placa de vídeo e o desenho ficam como o Firefox os mostra, que já é genérico.
        assert!(v["mudou"] == 0 && v["mem"].is_null(), "um Firefox de verdade não mostra isto");
    } else {
        assert!(v["gl"].is_null() || v["gl"] == json!(["Fornecedor X", "Placa Y"]));
        assert!(v["mudou"].as_i64().unwrap() > 0);
    }
    assert!(v["estavel"] == true && v["nativo"] == true);
    assert!(v["ice"].as_array().unwrap().iter().all(|c| c == "" || c.as_str().unwrap().contains(".local")), "WebRTC revelou um IP");
    assert_eq!(escaped.load(std::sync::atomic::Ordering::Relaxed), 0, "WebRTC saiu por fora do proxy");
    assert_eq!(v["webdriver"], false, "o navegador se declarou automatizado");
    assert!(log.lock().unwrap().iter().any(|l| l.contains("http://site.test/inicio")), "não passou pelo proxy");

    // Só páginas seguras recebem a posição, e este endereço conta como seguro.
    let sid = s.active_page().await.unwrap().session_id;
    s.cdp.call("Page.navigate", json!({"url": format!("http://127.0.0.1:{}/", e.port)}), Some(&sid)).await.unwrap();
    until(&s, &format!("location.host==='127.0.0.1:{}' && document.readyState==='complete'", e.port)).await;
    let at = js(&s, "new Promise(r=>{navigator.geolocation.getCurrentPosition(p=>r([p.coords.latitude,p.coords.longitude]),e=>r(e.message));setTimeout(()=>r('sem resposta'),6000)})").await;
    assert_eq!(at, json!([35.6, 139.7]));
    s.cdp.call("Page.navigate", json!({"url": "http://site.test/inicio"}), Some(&sid)).await.unwrap();
    until(&s, "location.host==='site.test' && document.readyState==='complete'").await;

    // Cookies seguem para outro motor.
    js(&s, "document.cookie='login=ok; max-age=99999; path=/'").await;
    e.app.close_many(std::slice::from_ref(&p.id)).await;
    assert!(e.app.running().is_empty());
    let other = match engine { "brave" => "edge", "edge" if std::env::var_os("CAMOUCAT").is_some() => "firefox", _ => "brave" };
    e.app.patch_profiles(std::slice::from_ref(&p.id), json!({"engineId": other}).as_object().unwrap()).unwrap();
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    until(&s, "location.host==='site.test' && document.cookie.includes('login=ok')").await;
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

/// O primeiro navegador comanda os outros.
async fn syncs(engines: [&str; 3]) {
    let e = env().await;
    let mut base = profile(engines[0], "Sinc");
    base.start_urls = vec![format!("http://127.0.0.1:{}/", e.port)];
    let ids: Vec<String> = e.app.create_profiles(base, 3).unwrap().into_iter().map(|p| p.id).collect();
    for (id, engine) in ids.iter().zip(engines) {
        e.app.patch_profiles(std::slice::from_ref(id), json!({"engineId": engine}).as_object().unwrap()).unwrap();
    }
    let arrange = layout::Arrange { gap: 6, ..Default::default() };
    let out = e.app.open_many(&ids, Some(arrange.clone()), OpenWith::default()).await.unwrap();
    assert!(out.iter().all(|o| o.ok), "{out:?}");
    let s: Vec<_> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    for x in &s { until(x, "document.readyState==='complete' && !!document.querySelector('#campo')").await; }

    // `deviceMemory` só existe em origem segura; 127.0.0.1 conta como segura.
    for ((x, id), engine) in s.iter().zip(&ids).zip(engines) {
        let mut fp = e.app.store.profile(id).unwrap().fingerprint;
        if engine == "firefox" { fp.memory_gb = None; }
        let v = js(x, "new Promise(r=>{const w=new Worker('/w.js');w.onmessage=m=>r({mem:navigator.deviceMemory,cores:navigator.hardwareConcurrency,worker:m.data})})").await;
        println!("esperado {:?} {:?}, obtido {v}", fp.memory_gb, fp.cpu_cores);
        for got in [&v, &v["worker"]] {
            assert_eq!((got["mem"].as_f64(), got["cores"].as_u64()), (fp.memory_gb.map(f64::from), fp.cpu_cores.map(u64::from)));
        }
    }

    let work = layout::monitors().into_iter().find(|m| m.primary).unwrap().work;
    let want = layout::plan(3, &[work], &arrange).unwrap();
    for (x, w) in s.iter().zip(&want) {
        let got = layout::visible_rect(x.window().expect("janela")).unwrap();
        println!("janela {got:?} esperado {w:?}");
        assert!([got.x - w.x, got.y - w.y, got.w - w.w, got.h - w.h].iter().all(|d| d.abs() <= 2), "fora do lugar");
    }

    // Age na principal com eventos reais do navegador e confere nas outras.
    e.app.start_sync(&ids[0], &ids).await.unwrap();
    let sid = s[0].active_page().await.unwrap().session_id;
    let click = |x: i32, y: i32| { let (s, sid) = (s[0].clone(), sid.clone()); async move {
        for t in ["mouseMoved", "mousePressed", "mouseReleased"] {
            s.cdp.call("Input.dispatchMouseEvent", json!({"type": t, "x": x, "y": y, "button": if t == "mouseMoved" {"none"} else {"left"}, "clickCount": 1}), Some(&sid)).await.unwrap();
        }
    }};
    click(60, 100).await;
    click(100, 35).await;
    colmeia_core::sync::type_text(&s[0], &sid, "Oi 123");
    s[0].cdp.call("Input.dispatchMouseEvent", json!({"type": "mouseWheel", "x": 200, "y": 300, "deltaX": 0, "deltaY": 400}), Some(&sid)).await.unwrap();
    for x in &s[1..] {
        until(x, "document.querySelector('#botao').textContent==='clicado 1'").await;
        until(x, "document.querySelector('#campo').value==='Oi 123'").await;
        until(x, "window.rolou>100").await;
    }
    e.app.stop_sync().await;
    click(60, 100).await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(js(&s[1], "document.querySelector('#botao').textContent").await, "clicado 1", "continuou sincronizando depois de parar");

    // Roteiro nos três, com texto diferente por perfil.
    let steps = vec![
        Action::Goto { url: format!("http://127.0.0.1:{}/?r", e.port) },
        Action::Type { selector: "#campo".into(), text: "{{nome}} ação".into(), clear: false, delay_ms: 0 },
        Action::Click { selector: "#botao".into() },
        Action::Extract { selector: "#campo".into(), name: "valor".into(), attribute: String::new(), pattern: String::new(), all: false },
        Action::Eval { code: "return document.querySelector('#botao').textContent".into(), name: String::new() },
        Action::Screenshot,
    ];
    e.app.store.save_script(&Script { id: "s1".into(), name: "r".into(), steps: steps.into_iter().map(Step::from).collect(), ..Default::default() }).unwrap();
    e.app.run_script("s1", RunOptions { profile_ids: ids.clone(), at_once: 3, close_after: true, ..Default::default() }, RunBy::Person).unwrap();
    let run = finished(&e.app).await;
    for (i, p) in run.profiles.iter().enumerate() {
        assert_eq!((p.status.as_str(), p.message.as_str()), ("done", ""));
        assert_eq!(p.data["valor"], format!("Sinc {} ação", i + 1));
        assert_eq!(p.data["javascript 5"], "clicado 1");
        assert!(std::fs::metadata(p.data["captura 6"].as_str().unwrap()).unwrap().len() > 1000);
    }
    assert_eq!(e.app.running().len(), 3, "o roteiro só deve fechar o que ele abriu");

    // Fechar pela janela, como o usuário faria.
    let w = s[2].window().unwrap();
    // SAFETY: mensagem sem ponteiros para uma janela aberta por este teste.
    unsafe { windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(windows::Win32::Foundation::HWND(w as _)), 0x0010, Default::default(), Default::default()).unwrap(); }
    for _ in 0..100 { if e.app.running().len() == 2 { break; } tokio::time::sleep(Duration::from_millis(100)).await; }
    assert_eq!(e.app.running().len(), 2);
    e.app.close_all().await;
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn sincroniza_organiza_e_automatiza() { syncs(["brave"; 3]).await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn sincroniza_firefox() { syncs(["firefox"; 3]).await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn sincroniza_chromium_comanda_firefox() { syncs(["brave", "firefox", "edge"]).await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn sincroniza_firefox_comanda_chromium() { syncs(["firefox", "brave", "edge"]).await }

/// Quadros e temporizadores por segundo do jogo.
async fn speed(s: &Session, sid: &str) -> (u64, u64) {
    // Com o computador ocupado, a aba aparece antes de a página dela carregar.
    for _ in 0..100 {
        if s.cdp.eval(sid, "typeof n==='object'").await.is_ok_and(|v| v == json!(true)) { break; }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let r = s.cdp.eval(sid, "(async()=>{const a={...n},t=performance.now();await new Promise(r=>{const w=new Worker(URL.createObjectURL(new Blob(['setTimeout(()=>postMessage(0),1500)'])));w.onmessage=r});\
        const s=(performance.now()-t)/1000;return [(n.quadros-a.quadros)/s,(n.timers-a.timers)/s]})()").await.unwrap();
    (r[0].as_f64().unwrap() as u64, r[1].as_f64().unwrap() as u64)
}

/// Modo ativo: a aba escondida roda como se estivesse na tela, e o app ainda sabe qual está na frente.
async fn stays_alive(engine: &str) {
    let e = env().await;
    let url = |p: &str| format!("http://127.0.0.1:{}{p}", e.port);
    let mut p = profile(engine, "Ativo");
    p.start_urls = vec![url("/frente"), url("/jogo")];
    let p = e.app.create_profiles(p, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    let (front, game) = (tab(&s, "/frente").await, tab(&s, "/jogo").await);
    let sid = game.session_id.as_str();
    tokio::time::sleep(Duration::from_millis(1200)).await;
    let set = |on: bool| e.app.patch_profiles(std::slice::from_ref(&p.id), json!({"keepAlive": on}).as_object().unwrap()).unwrap();
    let on_top = async || s.active_page().await.unwrap().target_id;
    let activate = async |target: &str| {
        s.cdp.call("Target.activateTarget", json!({"targetId": target}), None).await.unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
    };

    // Num perfil comum também: aberta atrás, a aba do jogo não passa por ser a da frente.
    assert_eq!(on_top().await, front.target_id);
    layout::minimize(s.window().unwrap());
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(e.app.photos(None, 480).await[0].target_id, front.target_id, "comum e minimizada");
    layout::focus(s.window().unwrap());
    tokio::time::sleep(Duration::from_millis(500)).await;
    let (frames, _) = speed(&s, sid).await;
    assert!(frames < 5, "sem o modo ativo a aba escondida deveria parar, e fez {frames} quadros");
    assert!(engine == "firefox" || idle_processes(s.pid) > 0, "o navegador deixou de baixar a prioridade das abas de fundo");
    set(true);
    tokio::time::sleep(Duration::from_millis(700)).await;
    if engine != "firefox" { wait("a prioridade normal da aba ativa", || idle_processes(s.pid) == 0).await; }
    let (frames, timers) = speed(&s, sid).await;
    assert!(frames > 25 && timers > 25, "escondida: {frames} quadros e {timers} temporizadores por segundo");
    s.cdp.eval(sid, "ev.length=0").await.unwrap();
    assert_eq!(on_top().await, front.target_id, "a que está na frente não mudou");

    // Uma aba aberta atrás não passa por ser a da frente; ao mostrar outra, o app percebe.
    s.cdp.call("Target.createTarget", json!({"url": url("/nova"), "background": true}), None).await.unwrap();
    let new = tab(&s, "/nova").await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(on_top().await, front.target_id, "a aba aberta atrás não está na frente");
    e.app.show_page(&p.id, &new.target_id).await.unwrap();
    tokio::time::sleep(Duration::from_millis(400)).await;
    assert_eq!(on_top().await, new.target_id);

    // As miniaturas renovam a captura que mantém a aba ativa, e a página não pode notar.
    for _ in 0..3 {
        assert!(s.photo(&game, 480).await.unwrap().starts_with("/9j/"), "a miniatura não é um JPEG");
        let all = e.app.photos(None, 480).await;
        assert_eq!((all.len(), &all[0].target_id), (1, &new.target_id));
        assert!(all[0].image.is_some());
    }
    layout::minimize(s.window().unwrap());
    tokio::time::sleep(Duration::from_millis(700)).await;
    let (frames, timers) = speed(&s, sid).await;
    // O Firefox não desenha com a janela minimizada, mas o resto da página continua.
    assert!((frames > 25 || engine == "firefox") && timers > 25, "minimizada: {frames} quadros e {timers} temporizadores por segundo");
    assert!(e.app.photos(None, 480).await[0].image.is_some(), "sem miniatura minimizada");
    s.cdp.call("Page.reload", json!({}), Some(sid)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    if engine == "firefox" { layout::focus(s.window().unwrap()); }
    let (frames, _) = speed(&s, sid).await;
    assert!(frames > 25, "depois de recarregar: {frames} quadros por segundo");
    assert_eq!(s.cdp.eval(sid, "ev").await.unwrap(), json!([]), "a página percebeu alguma coisa");

    // Desligado, tudo volta ao normal, e a foto de uma janela minimizada também passa despercebida.
    set(false);
    tokio::time::sleep(Duration::from_millis(700)).await;
    let (frames, _) = speed(&s, sid).await;
    assert!(frames < 5, "desligado, ainda fez {frames} quadros");
    s.cdp.eval(&new.session_id, "window.ev=[];document.addEventListener('visibilitychange',()=>ev.push(document.visibilityState));document.visibilityState").await.unwrap();
    let all = e.app.photos(None, 480).await;
    assert_eq!(all[0].target_id, new.target_id, "minimizada, vale a última que esteve na frente");
    assert!(all[0].image.is_some());
    assert_eq!(s.cdp.eval(&new.session_id, "ev").await.unwrap(), json!([]));

    // Guardado no perfil, vale desde a abertura, também para a aba que nunca foi mostrada.
    activate(&front.target_id).await;
    set(true);
    s.close().await;
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    let game = tab(&s, "/jogo").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    if engine != "firefox" { wait("a prioridade normal ao reabrir", || idle_processes(s.pid) == 0).await; }
    let (frames, _) = speed(&s, &game.session_id).await;
    assert!(frames > 25, "ao reabrir: {frames} quadros por segundo");
    assert_ne!(s.active_page().await.unwrap().target_id, game.target_id);
    s.close().await;
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn ativo_brave() { stays_alive("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn ativo_edge() { stays_alive("edge").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn ativo_chrome() { stays_alive("chrome").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn ativo_firefox() { stays_alive("firefox").await }

/// Nada do Windows ou dos navegadores da pessoa pode aparecer num perfil novo.
async fn starts_empty(engine: &str) {
    let e = env().await;
    let mut p = profile(engine, "Isolado");
    p.start_urls = vec![format!("http://127.0.0.1:{}/", e.port)];
    let p = e.app.create_profiles(p, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    // O Edge leva alguns segundos para entrar na conta do Windows.
    tokio::time::sleep(Duration::from_secs(14)).await;
    drop(s);
    e.app.close_all().await;
    let data = e.app.store.profile_dir(&p.id).join(format!("data-{engine}"));
    let read = |f: &str| std::fs::read(data.join(f)).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok()).unwrap_or_default();
    let (prefs, secure, state) = (read("Default/Preferences"), read("Default/Secure Preferences"), read("Local State"));
    assert!(prefs["profile"]["name"] == "Isolado", "preferências não lidas");
    assert_eq!(prefs["account_info"].as_array().map_or(0, Vec::len), 0, "entrou numa conta");
    for info in state["profile"]["info_cache"].as_object().into_iter().flatten().map(|(_, v)| v) {
        assert!(["user_name", "gaia_id"].iter().all(|k| info[k].as_str().unwrap_or("").is_empty()), "perfil ligado a uma conta");
    }
    // 5 e 10 são partes do próprio navegador; sem manifesto, é só uma reserva de nome.
    let foreign: Vec<&Value> = [&prefs, &secure].into_iter().flat_map(|p| p["extensions"]["settings"].as_object()).flat_map(|m| m.values())
        .filter(|x| x["manifest"].is_object() && ![5, 10].contains(&x["location"].as_i64().unwrap_or(0))).map(|x| &x["manifest"]["name"]).collect();
    assert!(foreign.is_empty(), "extensões de fora: {foreign:?}");
    fn links(v: &Value) -> usize {
        usize::from(v["type"] == "url") + v["children"].as_array().map_or(0, |c| c.iter().map(links).sum())
    }
    assert_eq!(read("Default/Bookmarks")["roots"].as_object().map_or(0, |r| r.values().map(links).sum()), 0, "favoritos de fora");
    let count = |file: &str, sql: &str| rusqlite::Connection::open(data.join("Default").join(file)).unwrap().query_row(sql, [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(count("Login Data", "select count(*) from logins"), 0, "senhas de fora");
    let history = rusqlite::Connection::open(data.join("Default/History")).unwrap();
    let urls: Vec<String> = history.prepare("select url from urls where url not like 'http://127.0.0.1:%'").unwrap().query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
    println!("visitou: {:?}", urls.iter().map(|u| u.split(['?', '#']).next().unwrap().to_string()).collect::<Vec<_>>());
    assert!(urls.is_empty(), "histórico de fora");
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn isolado_brave() { starts_empty("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn isolado_edge() { starts_empty("edge").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn isolado_chrome() { starts_empty("chrome").await }

/// O mesmo no Firefox, que guarda tudo em outro formato, e nenhuma pasta dele no usuário do Windows.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn isolado_firefox() {
    let e = env().await;
    let site = format!("http://127.0.0.1:{}/", e.port);
    let p = e.app.create_profiles(Profile { start_urls: vec![site.clone()], ..profile("firefox", "Isolado") }, 1).unwrap().remove(0);
    let traces = || ["APPDATA", "LOCALAPPDATA"].iter().filter(|v| PathBuf::from(std::env::var_os(v).unwrap()).join("camoucat").exists()).count();
    let before = traces();
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    tokio::time::sleep(Duration::from_secs(10)).await;
    drop(s);
    e.app.close_all().await;
    // Outro Firefox aberto no começo pode ter saído, e a pasta com ele.
    assert!(traces() <= before, "o Firefox deixou pastas no usuário do Windows");
    let data = e.app.store.profile_dir(&p.id).join("data-firefox");
    let list = |file: &str, sql: &str| rusqlite::Connection::open(data.join(file)).unwrap().prepare(sql).unwrap().query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap).collect::<Vec<_>>();
    println!("favoritos: {:?}", list("places.sqlite", "select p.url from moz_bookmarks b join moz_places p on p.id=b.fk"));
    assert_eq!(list("places.sqlite", "select p.url from moz_historyvisits v join moz_places p on p.id=v.place_id"), [site], "histórico de fora");
    assert!(!data.join("logins.json").exists(), "senhas de fora");
    let addons: Value = serde_json::from_slice(&std::fs::read(data.join("extensions.json")).unwrap()).unwrap();
    let foreign: Vec<_> = addons["addons"].as_array().unwrap().iter().filter(|a| !a["location"].as_str().unwrap().starts_with("app-")).map(|a| &a["id"]).collect();
    println!("partes do navegador: {:?}", addons["addons"].as_array().unwrap().iter().map(|a| format!("{} {}", a["id"], a["location"])).collect::<Vec<_>>());
    assert!(foreign.is_empty(), "extensões de fora: {foreign:?}");
}

/// Fecha pela janela, como o usuário, e pelo app; nos dois casos as abas e o login temporário voltam.
async fn tabs_come_back(engine: &str) {
    let e = env().await;
    let url = |path: &str| format!("http://127.0.0.1:{}/{path}", e.port);
    let mut p = profile(engine, "Abas");
    p.start_urls = vec![url("inicio")];
    let p = e.app.create_profiles(p, 1).unwrap().remove(0);
    // Com várias abas, o Brave pergunta antes de fechar a janela; aqui não há quem responda.
    let prefs = e.app.store.profile_dir(&p.id).join("data-brave/Default");
    std::fs::create_dir_all(&prefs).unwrap();
    std::fs::write(prefs.join("Preferences"), r#"{"brave":{"enable_window_closing_confirm":false}}"#).unwrap();
    let open = |s: &Session| { let mut u: Vec<String> = s.pages().into_iter().map(|p| p.url).collect(); u.sort(); u };
    let wait = async |s: &Session, want: &[String]| {
        for _ in 0..80 { if open(s) == want { return; } tokio::time::sleep(Duration::from_millis(100)).await; }
        let lines: Vec<String> = s.pages().iter().map(|p| format!("{} {}", p.target_id, p.url)).collect();
        panic!("abas {:?}, esperado {want:?}, conexão {}, abertos {:?}\n{}", open(s), if s.cdp.is_closed() { "caída" } else { "de pé" }, e.app.running().len(), lines.join("\n"));
    };

    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    until(&s, "location.pathname==='/inicio' && document.readyState==='complete'").await;
    // Sem validade: o navegador sozinho perderia este cookie ao fechar.
    js(&s, "document.cookie='temporario=1; path=/'; location.href='/produto?id=7'").await;
    until(&s, "location.pathname==='/produto'").await;
    s.cdp.call("Target.createTarget", json!({"url": url("carrinho"), "background": true}), None).await.unwrap();
    let want = [url("carrinho"), url("produto?id=7")];
    wait(&s, &want).await;
    e.app.close_all().await;

    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    wait(&s, &want).await;
    until(&s, "document.cookie.includes('temporario=1')").await;
    let Some(w) = s.window() else { return e.app.close_all().await };
    // SAFETY: mensagem sem ponteiros para uma janela aberta por este teste.
    unsafe { windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(windows::Win32::Foundation::HWND(w as _)), 0x0010, Default::default(), Default::default()).unwrap(); }
    for _ in 0..100 { if e.app.running().is_empty() { break; } tokio::time::sleep(Duration::from_millis(100)).await; }
    assert!(e.app.running().is_empty());
    let saved = |e: &Env| serde_json::from_slice::<Vec<String>>(&colmeia_core::secret::read_file(&e.app.store.profile_dir(&p.id).join("tabs.bin")).unwrap()).unwrap();
    assert_eq!(saved(&e), [url("produto?id=7"), url("carrinho")]);

    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    wait(&s, &want).await;
    e.app.close_all().await;

    // Desligado, volta às páginas iniciais.
    e.app.patch_profiles(std::slice::from_ref(&p.id), json!({"reopenTabs": false}).as_object().unwrap()).unwrap();
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    wait(&s, &[url("inicio")]).await;
    e.app.close_all().await;
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn abas_brave() { tabs_come_back("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn abas_edge() { tabs_come_back("edge").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn abas_chrome() { tabs_come_back("chrome").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn abas_firefox() { tabs_come_back("firefox").await }

/// Percorre as páginas de uma loja, filtra por preço e monta uma planilha.
async fn collects(engine: &str) {
    let e = env().await;
    let id = e.app.create_profiles(profile(engine, "Coleta"), 1).unwrap().remove(0).id;
    let sub = script(&e.app, "Guardar", json!([
        {"type": "if", "condition": {"test": "compare", "left": "{{preco}}", "op": "greater", "right": "1.000"}, "steps": [{"type": "break"}], "otherwise": [
            {"type": "saveRow", "file": "precos", "columns": "Produto = {{produto}}\nPreço = {{preco}}\nPágina = {{titulo}}\nVolta = {{volta}}"}]},
    ]));
    let main = script(&e.app, "Coletar", json!([
        {"type": "goto", "url": format!("http://127.0.0.1:{}/loja", e.port)},
        {"type": "while", "condition": {"test": "exists", "selector": ".produto"}, "max": 5, "steps": [
            {"type": "forElements", "selector": ".produto", "steps": [
                {"type": "extract", "selector": "{{elemento}} >> h2", "name": "Produto"},
                {"type": "if", "condition": {"test": "compare", "left": "{{produto}}", "op": "equals", "right": "cadeira"}, "steps": [{"type": "continue"}]},
                {"type": "extract", "selector": "{{elemento}} >> .preco", "name": "Preço", "pattern": "R\\$ ([\\d.,]+)"},
                {"type": "runScript", "scriptId": sub.id}]},
            {"type": "saveRow", "file": "voltas", "columns": "Volta = {{volta}}"},
            {"type": "if", "condition": {"test": "missing", "selector": "texto=Próxima"}, "steps": [{"type": "break"}]},
            {"type": "click", "selector": "text=próxima"}]},
        {"type": "extract", "selector": ".produto a", "name": "links", "attribute": "href", "all": true},
        {"type": "setVar", "name": "vistos", "value": ""},
        {"type": "forItems", "list": "links", "steps": [{"type": "setVar", "name": "vistos", "value": "{{vistos}}{{volta}}:{{item}} "}]},
        {"type": "eval", "code": "return [vars.vistos, vars.links.length, document.title]", "name": "fim"},
    ]));
    e.app.run_script(&main.id, RunOptions { profile_ids: vec![id], close_after: true, ..Default::default() }, RunBy::Person).unwrap();
    let run = finished(&e.app).await;
    let p = &run.profiles[0];
    assert_eq!((p.status.as_str(), p.message.as_str(), run.problem.as_str()), ("done", "", ""));
    let site = format!("http://127.0.0.1:{}/item", e.port);
    assert_eq!(p.data["fim"], json!([format!("1:{site}/Mesa 2:{site}/L%C3%A1pis "), 2, "Loja 2"]));
    let table = |name: &str| colmeia_core::sheet::read(&PathBuf::from(&run.results_dir).join(name)).unwrap();
    let t = table("precos.xlsx");
    assert_eq!(t.columns, ["Produto", "Preço", "Página", "Volta"]);
    assert_eq!(t.rows.iter().map(|r| r.cells.clone()).collect::<Vec<_>>(), [["Caneta", "4,90", "Loja 1", "1"], ["Lápis", "2,50", "Loja 2", "2"]]);
    assert_eq!(table("voltas.xlsx").rows.iter().map(|r| r.cells[0].clone()).collect::<Vec<_>>(), ["1", "2"], "a volta de fora se perdeu");
    assert_eq!(p.saved, 4);

    // O app reaberto ainda mostra a execução.
    let again = App::new(&e.dir).unwrap().runs();
    assert_eq!((again.len(), again[0].id == run.id, again[0].profiles[0].saved), (1, true, 4));
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn coleta_brave() { collects("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn coleta_edge() { collects("edge").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn coleta_chrome() { collects("chrome").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn coleta_firefox() { collects("firefox").await }

/// Formulário, abas, planilha de entrada, falhas toleradas, limite de tempo e cancelamento.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn formularios_abas_planilha_e_falhas() {
    let e = env().await;
    let ids: Vec<String> = e.app.create_profiles(profile(&motor(), "Conta"), 2).unwrap().into_iter().map(|p| p.id).collect();
    let shop = format!("http://127.0.0.1:{}/loja", e.port);
    let photo = e.dir.join("foto 1.png");
    std::fs::write(&photo, b"x").unwrap();
    let options = |ids: &[String]| RunOptions { profile_ids: ids.to_vec(), at_once: 2, ..Default::default() };

    let form = script(&e.app, "Formulário", json!([
        {"type": "goto", "url": shop},
        {"type": "type", "selector": "#nome", "text": "novo{{sorteio:!}}", "clear": true, "delayMs": 20},
        {"type": "type", "selector": "#nome", "text": " mais"},
        {"type": "select", "selector": "#ordem", "value": "menor preço"},
        {"type": "extract", "selector": "#nome", "name": "nome"},
        {"type": "setVar", "name": "ordem", "value": "{{titulo}}"},
        {"type": "upload", "selector": "#arq", "path": photo},
        {"type": "click", "selector": "texto=Enviar arquivo"},
        {"type": "extract", "selector": "xpath=//button[1]", "name": "arquivo"},
        {"type": "click", "selector": "texto=Enviar"},
        {"type": "setVar", "name": "clicou", "value": "{{titulo}}"},
        {"type": "waitFor", "selector": "#nao-existe >> 2", "timeoutMs": 300, "optional": true},
        {"type": "click", "selector": "#nova"},
        {"type": "waitFor", "selector": "#campo", "timeoutMs": 8000},
        {"type": "openTab", "url": shop},
        {"type": "setVar", "name": "aba3", "value": "{{titulo}}"},
        {"type": "switchTab", "target": "/item/aba"},
        {"type": "extract", "selector": "#botao", "name": "botao"},
        {"type": "closeTab"},
        {"type": "switchTab", "target": "ENVIADO"},
        {"type": "eval", "code": "return [vars.ordem, vars.clicou, vars.aba3, document.title].join('|')", "name": "resumo"},
        {"type": "stop", "message": "acabou"},
        {"type": "goto", "url": "http://nunca.test"},
    ]));
    e.app.run_script(&form.id, options(&ids[..1]), RunBy::Person).unwrap();
    let p = finished(&e.app).await.profiles.remove(0);
    assert_eq!((p.status.as_str(), p.message.as_str()), ("done", ""), "{p:?}");
    assert_eq!((&p.data["nome"], &p.data["arquivo"], &p.data["botao"]), (&json!("novo! mais"), &json!("enviado foto 1.png"), &json!("ir")));
    assert_eq!((&p.data["resumo"], &p.data["encerrado"]), (&json!("ordem b|enviado|Loja 1|enviado"), &json!("acabou")));
    assert!(p.log.len() == 1 && p.log[0].contains("passo 12: elemento não encontrado: #nao-existe >> 2"), "{:?}", p.log);
    assert!(e.app.running().len() == 1, "sem “fechar no fim”, a janela fica");

    // Todas as linhas, repartidas; a que falha não derruba as outras.
    let data = e.dir.join("dados.csv");
    std::fs::write(&data, "Usuário;Alvo\nana;#nome\nbia;#nome\ncaio;#sumiu\nduda;#nome\n").unwrap();
    let rows = script(&e.app, "Linhas", json!([
        {"type": "goto", "url": shop},
        {"type": "if", "condition": {"test": "exists", "selector": "{{alvo}}"}, "steps": [
            {"type": "saveRow", "file": "saida", "columns": "Quem = {{usuario}}\nPerfil = {{perfil}}\nLinha = {{linha}}"}],
         "otherwise": [{"type": "stop", "error": true, "message": "sem campo para {{usuario}}", "optional": true}]},
    ]));
    e.app.run_script(&rows.id, RunOptions { data_file: Some(data.to_string_lossy().into()), data_mode: DataMode::All, ..options(&ids) }, RunBy::Person).unwrap();
    let run = finished(&e.app).await;
    let by = |i: usize| (run.profiles[i].status.as_str(), run.profiles[i].message.as_str(), run.profiles[i].saved, run.profiles[i].rows);
    assert_eq!(by(0), ("error", "1 de 2 linhas falharam. A primeira foi a linha 4: passo 2.2: sem campo para caio", 1, 2));
    assert_eq!(by(1), ("done", "", 2, 2));
    assert!(PathBuf::from(run.profiles[0].data["tela na falha"].as_str().unwrap()).is_file());
    let out = colmeia_core::sheet::read(&PathBuf::from(&run.results_dir).join("saida.xlsx")).unwrap();
    let mut got: Vec<_> = out.rows.iter().map(|r| r.cells.join("/")).collect();
    got.sort();
    assert_eq!(got, ["ana/Conta 1/2", "bia/Conta 2/3", "duda/Conta 2/5"]);
    let few = e.app.run_script(&rows.id, RunOptions { data_file: Some("C:/nao/existe.xlsx".into()), ..options(&ids) }, RunBy::Person);
    assert!(few.unwrap_err().to_string().contains("não foi encontrada"));

    // Uma repetição sem espera nenhuma ainda obedece ao cancelamento e ao limite de tempo.
    let forever = json!([{"type": "repeat", "times": "100000", "steps": [{"type": "setVar", "name": "x", "value": "{{volta}}"}, {"type": "eval", "code": ""}]}]);
    let slow = script(&e.app, "Sem fim", forever);
    let id = e.app.run_script(&slow.id, options(&ids[..1]), RunBy::Person).unwrap();
    // Outro roteiro no mesmo perfil espera a vez, e pode ser cancelado enquanto espera.
    let second = e.app.run_script(&rows.id, options(&ids[..1]), RunBy::Person).unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let find = |id: &str| e.app.runs().into_iter().find(|r| r.id == id).unwrap();
    assert_eq!((find(&id).profiles[0].status.as_str(), find(&second).profiles[0].status.as_str()), ("running", "waiting"));
    for id in [&second, &id] {
        e.app.cancel_run(id);
        tokio::time::sleep(Duration::from_millis(400)).await;
        let r = find(id);
        assert!(r.finished_at.is_some() && r.profiles[0].status == "cancelled", "{r:?}");
    }
    assert_eq!(e.app.running().len(), 2, "cancelar não fecha as janelas");
    e.app.close_all().await;
}

/// Perfis fechados e janelas umas sobre as outras: nenhuma tecla pode se perder ao abrir.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn roteiro_em_perfis_fechados() {
    let e = env().await;
    let site = format!("http://127.0.0.1:{}/", e.port);
    let mut base = profile(&motor(), "Conta");
    base.start_urls = vec![site.clone()];
    let ids: Vec<String> = e.app.create_profiles(base, 5).unwrap().into_iter().map(|p| p.id).collect();
    let steps = vec![
        Action::Goto { url: site },
        Action::Type { selector: "#campo".into(), text: "{{nome}} é nº {{indice}}".into(), clear: false, delay_ms: 0 },
        Action::Click { selector: "#botao".into() },
        Action::Eval { code: "return document.querySelector('#campo').value + '|' + document.querySelector('#botao').textContent".into(), name: String::new() },
    ];
    e.app.store.save_script(&Script { id: "s1".into(), name: "r".into(), steps: steps.into_iter().map(Step::from).collect(), ..Default::default() }).unwrap();
    e.app.run_script("s1", RunOptions { profile_ids: ids.clone(), at_once: 5, close_after: true, ..Default::default() }, RunBy::Person).unwrap();
    let run = finished(&e.app).await;
    for (i, p) in run.profiles.iter().enumerate() {
        assert_eq!((p.data["javascript 4"].as_str(), p.message.as_str()), (Some(format!("Conta {0} é nº {0}|clicado 1", i + 1).as_str()), ""));
    }
    assert!(e.app.running().is_empty());
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn api_backup_e_restauracao() {
    let (a, b) = (env().await, env().await);
    let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
    let set = a.app.save_settings(Settings { api_enabled: true, api_port: port, backup_password: "senha-de-teste".into(), ..Default::default() }).await.unwrap();
    let http = reqwest::Client::new();
    let base = format!("http://127.0.0.1:{port}");
    assert_eq!(http.get(format!("{base}/profiles")).send().await.unwrap().status(), 401);
    let busy = b.app.save_settings(Settings { api_enabled: true, api_port: port, ..Default::default() }).await;
    assert!(busy.is_err() && !b.app.store.settings().unwrap().api_enabled, "porta ocupada ficou como ligada");
    let site = format!("http://127.0.0.1:{}/", a.port);
    let made: Value = http.post(format!("{base}/profiles")).bearer_auth(&set.api_token).json(&json!({"profile": {"name": "Via API", "engineId": if motor() == "firefox" { "firefox" } else { "edge" }, "startUrls": [site]}})).send().await.unwrap().json().await.unwrap();
    let id = made[0]["id"].as_str().unwrap().to_string();
    let opened: Value = http.post(format!("{base}/profiles/{id}/open")).bearer_auth(&set.api_token).send().await.unwrap().json().await.unwrap();
    assert!(motor() == "firefox" || opened["ws"].as_str().unwrap().starts_with("ws://127.0.0.1:"), "{opened}");
    let s = a.app.session(&id).unwrap();
    until(&s, "document.readyState==='complete' && location.port!==''").await;
    js(&s, "localStorage.setItem('carrinho','3 itens'); document.cookie='login=ok; max-age=99999'").await;

    let live = a.app.backup(None, None, None, false).await.unwrap();
    assert_eq!(live.partial, ["Via API"]);
    http.post(format!("{base}/profiles/{id}/close")).bearer_auth(&set.api_token).send().await.unwrap().error_for_status().unwrap();
    let info = a.app.backup(Some(a.dir.join("cheio.colmeia")), None, None, false).await.unwrap();
    println!("backup: {} KB", info.bytes / 1024);
    assert!(info.partial.is_empty());

    for file in [&live.path, &info.path] {
        let r = b.app.restore(file.into(), Some("senha-de-teste".into()), RestoreMode::Replace).await.unwrap();
        // A porta da API está com o outro app: o resto volta, e ela fica desligada.
        let back = b.app.store.settings().unwrap();
        assert!(r.added == 1 && r.settings && !back.api_enabled && back.api_token == set.api_token && back.api_port == port);
        let s = b.app.open(&id, OpenWith::default()).await.unwrap();
        until(&s, "document.cookie.includes('login=ok')").await;
        assert!(b.app.restore(file.into(), None, RestoreMode::Merge).await.is_err(), "restaurou com navegador aberto");
        if *file == info.path {
            until(&s, "localStorage.getItem('carrinho')==='3 itens'").await;
        }
        b.app.close_all().await;
    }
    a.app.save_settings(Settings::default()).await.unwrap(); // desliga a API, que segura o banco
}

/// Os logins e os dados dos sites vão com a pasta dos perfis, para outra pasta ou outro disco (`OUTRO_DISCO`), e
/// dali para um app recém-instalado.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn pasta_dos_perfis_e_app_zerado() {
    let (a, b) = (env().await, env().await);
    let away = std::env::var("OUTRO_DISCO").map_or_else(|_| a.dir.with_extension("disco"), |d| PathBuf::from(d).join(format!("colmeia-teste-{}", new_id())));
    std::fs::create_dir_all(&away).unwrap();
    let ext = a.dir.join("minha-ext");
    std::fs::create_dir_all(&ext).unwrap();
    std::fs::write(ext.join("manifest.json"), r#"{"manifest_version":3,"name":"Marca","version":"1.0","permissions":["storage"],"content_scripts":[{"matches":["http://127.0.0.1/*"],"js":["c.js"]}]}"#).unwrap();
    std::fs::write(ext.join("c.js"), "chrome.storage.local.get('vezes',({vezes=0})=>{document.documentElement.dataset.vezes=vezes+1;chrome.storage.local.set({vezes:vezes+1})})").unwrap();
    colmeia_core::extensions::install_from_path(&a.app.store, &ext).unwrap();
    let mut p = profile(&motor(), "Mudança");
    p.start_urls = vec![format!("http://127.0.0.1:{}/", a.port)];
    let id = a.app.create_profiles(p, 1).unwrap().remove(0).id;
    let s = a.app.open(&id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && document.documentElement.dataset.vezes==='1'").await;
    js(&s, "localStorage.setItem('carrinho','3 itens'); document.cookie='login=ok; max-age=99999'; document.cookie='sessao=ok'").await;
    js(&s, "new Promise(r=>{const o=indexedDB.open('banco',1);o.onupgradeneeded=()=>o.result.createObjectStore('x');o.onsuccess=()=>{const t=o.result.transaction('x','readwrite');t.objectStore('x').put('guardado','k');t.oncomplete=()=>r(1)}})").await;
    js(&s, "location.href='/item/dois'").await;
    until(&s, "document.readyState==='complete' && document.documentElement.dataset.vezes==='2'").await;
    let refused = a.app.move_profiles(Some(away.clone()), false).await.unwrap_err().to_string();
    assert!(refused.contains("feche todos os navegadores"), "{refused}");
    a.app.close_all().await;

    let intact = |s: std::sync::Arc<Session>, visits: u32| async move {
        until(&s, &format!("location.pathname==='/item/dois' && document.documentElement.dataset.vezes==='{visits}'")).await;
        assert_eq!(js(&s, "[document.cookie.includes('login=ok'), document.cookie.includes('sessao=ok'), localStorage.getItem('carrinho')]").await, json!([true, true, "3 itens"]));
        assert_eq!(js(&s, "new Promise(r=>{const o=indexedDB.open('banco');o.onsuccess=()=>{const g=o.result.transaction('x').objectStore('x').get('k');g.onsuccess=()=>r(g.result)}})").await, "guardado");
    };
    let start = std::time::Instant::now();
    let m = a.app.move_profiles(Some(away.clone()), false).await.unwrap();
    println!("mudou {m:?} em {:?}", start.elapsed());
    assert!(m.profiles == 1 && m.leftover.is_none() && !a.app.store.own_profiles_dir().join(&id).exists());
    intact(a.app.open(&id, OpenWith::default()).await.unwrap(), 3).await;
    assert!(away.join(&id).join(format!("data-{}", motor())).exists() && !a.app.store.own_profiles_dir().join(&id).exists(), "abriu na pasta antiga");
    a.app.close_all().await;

    a.app.save_kit(None, "Mudou", std::slice::from_ref(&id)).unwrap();
    a.app.save_settings(Settings { window_gap: 21, backup_password: "senha-de-teste".into(), ..a.app.store.settings().unwrap() }).await.unwrap();
    assert_eq!(a.app.store.profiles_dir(), away, "salvar os ajustes desfez a escolha da pasta");
    let file = a.dir.join("tudo.colmeia");
    assert!(a.app.backup(Some(file.clone()), None, None, false).await.unwrap().partial.is_empty());
    // Num app zerado, com a senha digitada: a salva ainda não existe lá.
    let r = b.app.restore(file, Some("senha-de-teste".into()), RestoreMode::Replace).await.unwrap();
    let there = b.app.store.settings().unwrap();
    assert!(r.settings && r.previous.is_none() && there.window_gap == 21 && there.backup_password == "senha-de-teste" && there.profiles_dir.is_empty());
    let kits = b.app.store.kits().unwrap();
    assert!(kits.len() == 1 && kits[0].name == "Mudou" && kits[0].seats[0].profile_id == id, "{kits:?}");
    intact(b.app.open(&id, OpenWith::default()).await.unwrap(), 4).await;
    b.app.close_all().await;

    a.app.move_profiles(None, false).await.unwrap();
    intact(a.app.open(&id, OpenWith::default()).await.unwrap(), 4).await;
    a.app.close_all().await;
    assert_eq!(std::fs::read_dir(&away).unwrap().count(), 0, "sobrou algo na outra pasta");
    std::fs::remove_dir(&away).unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn identidade_leve() { identity("leve").await }

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn abas_leve() { tabs_come_back("leve").await }

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn coleta_leve() { collects("leve").await }
