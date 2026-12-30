//! Mais testes com os navegadores instalados:
//! `cargo test -p colmeia-core --test recursos -- --ignored`

mod common;

use colmeia_core::{app::{Locked, OpenWith}, automation::RunBy, blocklist, layout, model::*, session::{FocusBy, Session}, sync::TextMode};
use common::*;
use serde_json::{json, Value};
use std::{collections::HashSet, path::Path, sync::Arc, time::Duration};

fn with_password(p: &str) -> OpenWith {
    OpenWith { password: Some(p.into()), ..Default::default() }
}

async fn mouse(s: &Session, selector: &str) {
    let p = s.active_page().await.unwrap();
    let at = s.cdp.eval(&p.session_id, &format!("(e=>{{e.scrollIntoView({{block:'center'}});const r=e.getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]}})(document.querySelector({}))", json!(selector))).await.unwrap();
    for t in ["mouseMoved", "mousePressed", "mouseReleased"] {
        s.cdp.call("Input.dispatchMouseEvent", json!({"type": t, "x": at[0], "y": at[1], "button": if t == "mouseMoved" { "none" } else { "left" }, "clickCount": 1}), Some(&p.session_id)).await.unwrap();
    }
}

async fn keys(s: &Session, text: &str) {
    let p = s.active_page().await.unwrap();
    colmeia_core::sync::type_slowly(s, &p.session_id, text, 0).await.unwrap();
}

/// O que o atalho de colar digitando faz depois de ler a área de transferência.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn cola_digitando() {
    let e = env().await;
    let mut p = profile(&motor(), "D");
    p.start_urls = vec![format!("http://127.0.0.1:{}/", e.port)];
    let id = e.app.create_profiles(p, 1).unwrap().remove(0).id;
    e.app.open(&id, OpenWith::default()).await.unwrap();
    let s = e.app.session(&id).unwrap();
    // Sem esperar a página aparecer: as primeiras letras não podem se perder.
    until(&s, "location.port && document.readyState==='complete'").await;
    // Um campo que recusa colar e outro dentro de um quadro, onde o cursor estiver.
    js(&s, "document.body.innerHTML='<textarea id=a></textarea><iframe id=q srcdoc=\"<input id=b>\"></iframe>';window.teclas=0;window.colou=0;a.onkeydown=()=>teclas++;a.onpaste=e=>{colou++;e.preventDefault()};a.focus()").await;
    let text = "Olá, coração 😀\r\n€5 & <b>fim</b>";
    colmeia_core::daily::type_at_focus(&s, text, 5).await.unwrap();
    assert_eq!(js(&s, "a.value").await, "Olá, coração 😀\n€5 & <b>fim</b>");
    assert_eq!(js(&s, "colou").await, 0);
    // Acentos, símbolos e a quebra de linha entram como texto: um Enter de verdade enviaria a mensagem num chat.
    // No Firefox o acento chega com a tecla dele, como num teclado brasileiro.
    assert_eq!(js(&s, "teclas").await, if motor() == "firefox" { 29 } else { 24 });
    until(&s, "!!q.contentDocument?.querySelector('#b')").await;
    js(&s, "q.contentDocument.querySelector('#b').focus()").await;
    colmeia_core::daily::type_at_focus(&s, "no quadro", 0).await.unwrap();
    assert_eq!(js(&s, "q.contentDocument.querySelector('#b').value").await, "no quadro");
}

/// Baixa 178 MB da internet. O Firefox instalado pelo app abre e some ao ser removido.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn baixa_o_firefox() {
    let e = env().await;
    let last = std::sync::Mutex::new((0, 0));
    let engine = colmeia_core::firefox::download(&e.app.store, |done, total| *last.lock().unwrap() = (done, total)).await.unwrap();
    let (done, total) = last.into_inner().unwrap();
    println!("{} em {}: {done} de {total} bytes", engine.name, engine.path);
    assert!(done == total && total.abs_diff(colmeia_core::firefox::OFFER.size) < 1_000_000, "{total}");
    assert_eq!(std::fs::read_dir(e.dir.join("engines")).unwrap().count(), 1, "sobraram arquivos do download");
    let p = e.app.create_profiles(Profile { start_urls: vec![format!("http://127.0.0.1:{}/", e.port)], ..profile(&engine.id, "Baixado") }, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith { headless: true, ..Default::default() }).await.unwrap();
    until(&s, "navigator.userAgent.includes('Firefox/') && !!document.querySelector('#campo')").await;
    assert!(colmeia_core::engines::remove(&e.app.store, &engine.id).await.is_err(), "removeu com um perfil aberto");
    e.app.close_all().await;
    let noted = || {
        let all = std::process::Command::new("reg").args(["query", r"HKCU\Software\Camoucat", "/s"]).output().unwrap().stdout;
        String::from_utf8_lossy(&all).lines().filter(|l| l.contains(&engine.path)).count()
    };
    println!("anotações no registro: {}", noted());
    assert!(noted() > 0, "o Firefox mudou de lugar no registro");
    colmeia_core::engines::remove(&e.app.store, &engine.id).await.unwrap();
    assert_eq!(std::fs::read_dir(e.dir.join("engines")).unwrap().count(), 0);
    assert_eq!(noted(), 0, "o caminho ficou no registro");
    assert!(e.app.store.added_engines().unwrap().iter().all(|x| x.id != engine.id));
}

/// Sem janela, sem imagens, sem anúncios, com pasta de downloads própria e consumo contado.
async fn opens_as_asked(engine: &str) {
    let e = env().await;
    let (port, log) = fake_proxy(e.port).await;
    let check = ProxyCheck { ok: true, ip: "1.1.1.1".into(), country_code: "JP".into(), timezone: "Asia/Tokyo".into(), checked_at: now(), ..Default::default() };
    e.app.store.save_proxy(&Proxy { id: "px".into(), name: "px".into(), host: "127.0.0.1".into(), port, username: "ana".into(), password: "123".into(), last_check: Some(check), ..Default::default() }).unwrap();
    std::fs::write(e.dir.join("lista.txt"), "anuncio.test\nliberado.test").unwrap();
    blocklist::import(&e.dir, &e.dir.join("lista.txt")).unwrap();
    let s = Settings { block_level: BlockLevel::Custom, block_exceptions: vec!["liberado.test".into()], ..e.app.store.settings().unwrap() };
    e.app.save_settings(s).await.unwrap();

    let mut p = profile(engine, "Pedido");
    (p.proxy_id, p.block_images, p.block_ads, p.mute) = (Some("px".into()), true, true, true);
    let firefox = engine == "firefox";
    p.launch_args = if firefox { vec![] } else { vec!["--force-dark-mode".into()] };
    p.start_urls = vec!["http://site.test/".into()];
    let p = e.app.create_profiles(p, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith { headless: true, ..Default::default() }).await.unwrap();
    until(&s, "document.readyState==='complete' && !!document.querySelector('#campo')").await;
    assert!(s.headless && s.window().is_none(), "abriu uma janela");
    let agent = js(&s, "navigator.userAgent + JSON.stringify(navigator.userAgentData?.brands ?? '')").await;
    assert!(!agent.as_str().unwrap().contains("Headless"), "{agent}");
    let sent = js(&s, "fetch('/w.js').then(()=>matchMedia('(prefers-color-scheme: dark)').matches)").await;
    assert!(firefox || engine == "leve" || sent == true, "a opção extra de abertura não valeu");

    // Com imagens bloqueadas o navegador nem pede o arquivo, e pode não avisar a página.
    js(&s, "new Promise(r=>{const i=new Image();i.onload=i.onerror=r;i.src='http://site.test/x.png';setTimeout(r,1500)}).then(()=>1)").await;
    js(&s, "Promise.allSettled(['http://x.anuncio.test/a','http://outro.test/b','http://liberado.test/c'].map(u=>fetch(u,{mode:'no-cors'})))").await;
    let seen = log.lock().unwrap().join("\n");
    assert!(seen.contains("outro.test") && seen.contains("liberado.test") && !seen.contains("anuncio.test") && !seen.contains("x.png"), "{seen}");

    js(&s, "(()=>{const a=document.createElement('a');a.href=URL.createObjectURL(new Blob(['nota']));a.download='nota.txt';document.body.append(a);a.click()})()").await;
    let file = e.app.store.profile_dir(&p.id).join("downloads/nota.txt");
    wait("download na pasta do perfil", || std::fs::read(&file).is_ok_and(|t| t == b"nota")).await;

    e.app.close_all().await;
    let usage = e.app.usage(1).unwrap();
    println!("{engine}: {:?}", usage.sites);
    let site = usage.sites.iter().find(|t| t.site == "site.test").expect("consumo do site");
    assert!(site.key == p.id && site.down > 500 && site.up > 200 && usage.days.len() == 1);
    assert!(!usage.sites.iter().any(|t| t.site == "anuncio.test"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn abertura_brave() { opens_as_asked("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn abertura_edge() { opens_as_asked("edge").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn abertura_chrome() { opens_as_asked("chrome").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn abertura_firefox() { opens_as_asked("firefox").await }

/// Com senha, fechado só existe o arquivo cifrado. Descartável não deixa nada.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn perfil_com_senha_e_descartavel() {
    let e = env().await;
    let mut p = profile(&motor(), "Segredo");
    p.start_urls = vec![format!("http://127.0.0.1:{}/", e.port)];
    let made = e.app.create_profiles(p, 3).unwrap();
    let [a, b, c] = [0, 1, 2].map(|i| made[i].id.clone());
    let dir = |id: &str| e.app.store.profile_dir(id);
    let names = |d: &Path| std::fs::read_dir(d).map(|r| r.flatten().map(|x| x.file_name().into_string().unwrap()).collect::<Vec<_>>()).unwrap_or_default();

    e.app.set_password(&a, None, Some("mel1".into())).await.unwrap();
    assert!(e.app.open(&a, OpenWith::default()).await.err().unwrap().is::<Locked>());
    let refused = e.app.open_many(std::slice::from_ref(&a), None, with_password("errada")).await.unwrap().remove(0);
    assert!(refused.locked && refused.error.contains("incorreta") && e.app.running().is_empty(), "a tela pergunta de novo: {refused:?}");
    let s = e.app.open(&a, with_password("mel1")).await.unwrap();
    until(&s, "!!document.querySelector('#campo')").await;
    js(&s, "localStorage.setItem('login','segredo-da-ana');document.cookie='sid=1;max-age=9999'").await;
    s.cdp.call("Storage.getCookies", json!({}), None).await.unwrap();
    e.app.close_many(std::slice::from_ref(&a)).await;
    assert_eq!(names(&dir(&a)), ["sealed.bin"], "sobrou algo à vista");
    let raw = std::fs::read(dir(&a).join("sealed.bin")).unwrap();
    println!("cifrado: {} KB", raw.len() / 1024);
    let s = e.app.open(&a, with_password("mel1")).await.unwrap();
    until(&s, "localStorage.getItem('login')==='segredo-da-ana' && document.cookie.includes('sid=1')").await;
    // Fechar logo depois de abrir, pelo X da janela, também cifra.
    let w = s.window().unwrap();
    // SAFETY: mensagem sem ponteiros para uma janela aberta por este teste.
    unsafe { windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(windows::Win32::Foundation::HWND(w as _)), 0x0010, Default::default(), Default::default()).unwrap(); }
    wait("cifrar depois do X", || names(&dir(&a)) == ["sealed.bin"]).await;
    drop(s);

    for (id, cleanup) in [(&b, Cleanup::Data), (&c, Cleanup::Profile)] {
        e.app.save_profile(Profile { cleanup, ..e.app.store.profile(id).unwrap() }).unwrap();
        let s = e.app.open(id, OpenWith::default()).await.unwrap();
        until(&s, "!!document.querySelector('#campo')").await;
        js(&s, "localStorage.setItem('login','x')").await;
    }
    e.app.close_all().await;
    assert_eq!(names(&dir(&b)), Vec::<String>::new());
    assert!(!dir(&c).exists() && e.app.store.profile(&c).is_err());
    let s = e.app.open(&b, OpenWith::default()).await.unwrap();
    until(&s, "!!document.querySelector('#campo')").await;
    assert_eq!(js(&s, "localStorage.getItem('login')").await, Value::Null);
    // Mudar com ele aberto só vale na próxima vez.
    e.app.save_profile(Profile { cleanup: Cleanup::Profile, ..e.app.store.profile(&b).unwrap() }).unwrap();
    e.app.close_all().await;
    assert!(e.app.store.profile(&b).is_ok(), "o perfil sumiu sem ter aberto como descartável");
}

/// A dica do campo muda e o campo é trocado enquanto se digita: a gravação precisa valer mesmo assim.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn grava_a_busca_que_se_troca() {
    let e = env().await;
    let ids: Vec<String> = e.app.create_profiles(Profile { start_urls: vec![format!("http://127.0.0.1:{}/", e.port)], ..profile(&motor(), "Busca") }, 2).unwrap().into_iter().map(|p| p.id).collect();
    let s = e.app.open(&ids[0], OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && !!document.querySelector('#campo')").await;
    e.app.start_recording(&ids[0]).await.unwrap();
    // Um endereço aberto pelo app no meio da gravação também é um passo.
    e.app.navigate(&ids[..1], &format!("http://127.0.0.1:{}/wiki", e.port), false).await.unwrap();
    until(&s, "location.pathname==='/wiki' && document.querySelector('#topo input').title.includes('Shift')").await;
    mouse(&s, "#topo input").await;
    tokio::time::sleep(Duration::from_millis(400)).await;
    keys(&s, "colmeia de abelhas").await;
    mouse(&s, "#topo button").await;
    until(&s, "location.pathname==='/busca' && document.readyState==='complete'").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let mut steps = e.app.stop_recording().await.unwrap().steps;
    println!("{}", json!(steps));
    assert_eq!(steps.iter().map(|s| json!(s)["type"].as_str().unwrap().to_string()).collect::<Vec<_>>(), ["goto", "goto", "type", "click"]);
    steps.push(Action::Eval { code: "return new URLSearchParams(location.search).get('q')".into(), name: "r".into() }.into());
    let script = e.app.save_script(Script { name: "busca".into(), steps: steps.clone(), ..Default::default() }).unwrap();
    e.app.run_script(&script.id, RunOptions { profile_ids: vec![ids[1].clone()], ..Default::default() }, RunBy::Person).unwrap();
    wait("execução", || e.app.runs().first().is_some_and(|r| r.finished_at.is_some())).await;
    let p = e.app.runs()[0].profiles[0].clone();
    assert_eq!((p.message.as_str(), p.data["r"].as_str()), ("", Some("colmeia de abelhas")), "{p:?}");
    // Roteiros já gravados com a dica antiga: ela casa no começo e deixa de casar no meio da digitação.
    let old = json!([{"type": "goto", "url": format!("http://127.0.0.1:{}/wiki", e.port)}, {"type": "type", "selector": "input[title=\"Pesquisar [alt-f]\"]", "text": "colmeia de abelhas", "delayMs": 60},
        {"type": "press", "key": "Enter"}, {"type": "eval", "code": "return new URLSearchParams(location.search).get('q')", "name": "r"}]);
    let script = e.app.save_script(Script { name: "antigo".into(), steps: serde_json::from_value(old).unwrap(), ..Default::default() }).unwrap();
    e.app.run_script(&script.id, RunOptions { profile_ids: vec![ids[1].clone()], ..Default::default() }, RunBy::Person).unwrap();
    wait("execução", || e.app.runs().iter().all(|r| r.finished_at.is_some())).await;
    let p = e.app.runs().into_iter().find(|r| r.script_name == "antigo").unwrap().profiles[0].clone();
    assert_eq!((p.message.as_str(), p.data["r"].as_str()), ("", Some("colmeia de abelhas")), "{p:?}");
    e.app.close_all().await;
}

/// Usa a página como uma pessoa, confere os passos gravados e os executa em outro perfil.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn grava_e_repete() {
    let e = env().await;
    let mut p = profile(&motor(), "Gravar");
    p.account = Account { username: "ana@x.com".into(), password: "s3nha".into(), ..Default::default() };
    p.start_urls = vec![format!("http://127.0.0.1:{}/loja", e.port)];
    let made = e.app.create_profiles(p, 2).unwrap();
    let s = e.app.open(&made[0].id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && document.title==='Loja 1'").await;
    // Campos que a loja de teste não tem.
    let form = "document.body.insertAdjacentHTML('afterbegin','<form onsubmit=\"document.title=`entrou ${u.value} ${s.value}`;return false\"><label>Conta <input id=u name=conta></label><input id=s type=password aria-label=Senha><input type=checkbox id=ok><label for=ok>Aceito</label><button>Entrar agora</button></form>')";
    js(&s, form).await;
    e.app.start_recording(&made[0].id).await.unwrap();
    assert!(e.app.start_recording(&made[1].id).await.is_err());
    mouse(&s, "#u").await;
    keys(&s, "ana@x.com").await;
    mouse(&s, "#s").await;
    keys(&s, "outra-senha").await;
    mouse(&s, "label[for=ok]").await;
    mouse(&s, "form button").await;
    until(&s, "document.title.startsWith('entrou')").await;
    mouse(&s, ".produto:nth-of-type(2) a").await;
    until(&s, "location.pathname.startsWith('/item/')").await;
    wait("passos", || futures_util::future::FutureExt::now_or_never(e.app.recording()).flatten().is_some_and(|r| r.steps.len() >= 6)).await;
    let r = e.app.stop_recording().await.unwrap();
    let text = serde_json::to_string_pretty(&r.steps).unwrap();
    println!("{text}\n{:?}", r.notes);
    assert!(!text.contains("outra-senha") && !text.contains("ana@x.com"), "vazou o que não devia");
    let kinds: Vec<String> = r.steps.iter().map(|s| json!(s)["type"].as_str().unwrap().to_string()).collect();
    assert_eq!(kinds, ["goto", "type", "type", "click", "click", "click"]);
    assert!(text.contains("{{usuario}}") && text.contains("{{senha}}") && text.contains("texto=Entrar agora"));
    assert!(e.app.recording().await.is_none());
    let before = js(&s, "typeof colmeiaRec").await;
    assert_eq!(before, "undefined", "o site enxerga o gravador");

    // Repete no outro perfil, com a conta dele. O formulário entra por um passo a mais.
    e.app.save_profile(Profile { account: Account { username: "bia@x.com".into(), password: "p2".into(), ..Default::default() }, ..e.app.store.profile(&made[1].id).unwrap() }).unwrap();
    let mut steps = r.steps.clone();
    steps.insert(1, Action::Eval { code: form.into(), name: String::new() }.into());
    steps.insert(6, Action::Eval { code: "return document.title".into(), name: "titulo da vez".into() }.into());
    let script = e.app.save_script(Script { name: "gravado".into(), steps, ..Default::default() }).unwrap();
    e.app.run_script(&script.id, RunOptions { profile_ids: vec![made[1].id.clone()], headless: true, close_after: true, ..Default::default() }, RunBy::Person).unwrap();
    let run = finished(&e.app).await;
    assert_eq!((run.profiles[0].status.as_str(), run.profiles[0].message.as_str()), ("done", ""));
    assert_eq!(run.profiles[0].data["titulo da vez"], "entrou bia@x.com p2");
    e.app.close_all().await;
}

/// Um link aberto em outra aba com Ctrl vira a abertura dela no endereço, e não um clique que trocaria a página. Fechar o navegador não acrescenta passos.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn grava_link_aberto_em_outra_aba() {
    let e = env().await;
    let p = e.app.create_profiles(Profile { start_urls: vec![format!("http://127.0.0.1:{}/loja", e.port)], ..profile(&motor(), "Aba") }, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && document.title==='Loja 1'").await;
    let sid = s.active_page().await.unwrap().session_id;
    e.app.start_recording(&p.id).await.unwrap();
    let at = s.cdp.eval(&sid, "(e=>{e.scrollIntoView({block:'center'});const r=e.getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})(document.querySelector('.produto:nth-of-type(2) a'))").await.unwrap();
    for kind in ["mousePressed", "mouseReleased"] {
        s.cdp.call("Input.dispatchMouseEvent", json!({"type": kind, "x": at[0], "y": at[1], "button": "left", "buttons": 1, "clickCount": 1, "modifiers": 2}), Some(&sid)).await.unwrap();
    }
    wait("a aba do item", || s.pages().iter().any(|p| p.url.contains("/item/"))).await;
    let steps = || futures_util::future::FutureExt::now_or_never(e.app.recording()).flatten().map(|r| r.steps).unwrap_or_default();
    wait("o passo da aba", || steps().len() >= 2).await;
    // Duas abas fechadas em seguida são dois passos.
    let mut more = vec![];
    for (i, path) in ["lista", "jogo"].iter().enumerate() {
        more.push(s.open_tab(&format!("http://127.0.0.1:{}/{path}", e.port), json!({})).await.unwrap());
        tab(&s, &format!("/{path}")).await;
        wait("o passo dela", || steps().len() >= 3 + i).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    for t in more.iter().rev() { let p = s.pages().into_iter().find(|p| p.target_id == *t).unwrap(); s.close_tab(&p).await.unwrap(); }
    wait("os dois fechamentos", || steps().len() >= 6).await;
    let kinds: Vec<String> = steps().iter().skip(2).map(|s| json!(s)["type"].as_str().unwrap().to_string()).collect();
    assert_eq!(kinds, ["openTab", "openTab", "closeTab", "closeTab"], "{:?}", steps());
    tokio::time::sleep(Duration::from_millis(1200)).await;
    e.app.close_all().await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    let steps: Vec<Value> = e.app.stop_recording().await.unwrap().steps.iter().map(|s| json!(s)).collect();
    assert_eq!(steps.len(), 6, "fechar o navegador não é um passo: {steps:?}");
    assert!(steps[1]["type"] == "openTab" && steps[1]["url"].as_str().unwrap().contains("/item/"), "{steps:?}");
}

/// Fechar uma aba de trás também é um passo: sem ele, os números das abas seguintes só valeriam para quem gravou.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn grava_aba_fechada_atras() {
    let e = env().await;
    let at = |path: &str| format!("http://127.0.0.1:{}/{path}", e.port);
    let made = e.app.create_profiles(Profile { start_urls: vec![at("loja")], ..profile(&motor(), "Atrás") }, 3).unwrap();
    let s = e.app.open(&made[0].id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && document.title==='Loja 1'").await;
    let first = s.active_page().await.unwrap().target_id;
    e.app.start_recording(&made[0].id).await.unwrap();
    let steps = || futures_util::future::FutureExt::now_or_never(e.app.recording()).flatten().map(|r| r.steps).unwrap_or_default();
    let mut more = vec![];
    for (i, path) in ["lista", "jogo"].iter().enumerate() {
        more.push(s.open_tab(&at(path), json!({})).await.unwrap());
        wait("o passo da aba", || steps().len() >= 2 + i).await;
        // Quem saiu da frente ainda acende por um instante, para a miniatura.
        tokio::time::sleep(Duration::from_millis(900)).await;
    }
    let behind = s.pages().into_iter().find(|p| p.target_id == more[0]).unwrap();
    s.close_tab(&behind).await.unwrap();
    wait("o passo de fechar", || steps().len() >= 4).await;
    for (i, t) in [&first, &more[1]].into_iter().enumerate() {
        s.cdp.call("Target.activateTarget", json!({"targetId": t}), None).await.unwrap();
        wait("a troca de aba", || steps().len() >= 5 + i).await;
        // O Firefox demora a esconder a que saiu, e só depois disso ela percebe que voltou.
        tokio::time::sleep(Duration::from_millis(900)).await;
    }
    let mut recorded = e.app.stop_recording().await.unwrap().steps;
    e.app.close_all().await;
    assert_eq!(json!(recorded), json!([
        {"type": "goto", "url": at("loja")}, {"type": "openTab", "url": at("lista")}, {"type": "openTab", "url": at("jogo")},
        {"type": "closeTab", "target": "#2"}, {"type": "switchTab", "target": "#1"}, {"type": "switchTab", "target": "#2"},
    ]));

    let place = |name: &str| Step::from(Action::Eval { code: "return location.pathname".into(), name: name.into() });
    recorded.push(place("fim"));
    let recorded = e.app.save_script(Script { name: "gravado".into(), steps: recorded, ..Default::default() }).unwrap();
    // Escrito à mão: pelo endereço, sem sair da atual; uma variável vazia não fecha a atual; e a atual pelo título.
    let by_hand = script(&e.app, "à mão", json!([
        {"type": "goto", "url": at("loja")}, {"type": "openTab", "url": at("lista")}, {"type": "openTab", "url": at("jogo")},
        {"type": "closeTab", "target": "/LISTA"}, place("segue"), {"type": "setVar", "name": "nada", "value": ""}, {"type": "closeTab", "target": "{{nada}}", "optional": true}, place("fica"),
        {"type": "openTab", "url": at("lista")}, {"type": "switchTab", "target": "jogo"}, {"type": "closeTab", "target": "jogo"}, place("volta à"),
        {"type": "closeTab"}, place("primeira"), {"type": "closeTab"},
    ]));
    // Cada um no seu perfil: um que já rodou reabre com as abas em que parou.
    for (at, id, status, message, want) in [
        (1, &recorded.id, "done", "", json!({"fim": "/jogo"})),
        (2, &by_hand.id, "error", "passo 15: é a única aba aberta; fechá-la encerraria o navegador", json!({"segue": "/jogo", "fica": "/jogo", "volta à": "/lista", "primeira": "/loja"})),
    ] {
        e.app.run_script(id, RunOptions { profile_ids: vec![made[at].id.clone()], headless: true, close_after: true, ..Default::default() }, RunBy::Person).unwrap();
        let run = finished(&e.app).await.profiles.remove(0);
        assert_eq!((run.status.as_str(), run.message.as_str()), (status, message), "{run:?}");
        for (name, path) in want.as_object().unwrap() { assert_eq!(&run.data[name], path, "{name}: {run:?}"); }
    }
    e.app.close_all().await;
}

/// Um roteiro gravado só conta com as abas dele: as que já estavam abertas, ao gravar ou ao repetir, não mudam nada nem são fechadas.
/// Um link aberto em outra aba logo depois de um clique é dessa pessoa, e não do clique.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn grava_com_outras_abas_abertas() {
    let e = env().await;
    let at = |path: &str| format!("http://127.0.0.1:{}/{path}", e.port);
    let made = e.app.create_profiles(Profile { start_urls: vec![at("lista"), at("jogo")], ..profile(&motor(), "Outras") }, 2).unwrap();
    let s = e.app.open(&made[0].id, OpenWith::default()).await.unwrap();
    let paths = |s: &Session| s.pages().iter().map(|p| p.url.rsplit(&format!(":{}", e.port)).next().unwrap().to_string()).collect::<Vec<_>>();
    wait("as abas do perfil", || paths(&s) == ["/lista", "/jogo"]).await;
    let old = s.pages();
    let start = s.open_tab(&at("loja"), json!({})).await.unwrap();
    until(&s, "document.readyState==='complete' && document.title==='Loja 1'").await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    e.app.start_recording(&made[0].id).await.unwrap();
    let steps = || futures_util::future::FutureExt::now_or_never(e.app.recording()).flatten().map(|r| r.steps).unwrap_or_default();
    let show = |t: String| { let s = s.clone(); async move {
        s.cdp.call("Target.activateTarget", json!({"targetId": t}), None).await.unwrap();
        tokio::time::sleep(Duration::from_millis(900)).await;
    } };
    mouse(&s, ".preco").await;
    wait("o clique", || steps().len() == 2).await;
    let sid = s.active_page().await.unwrap().session_id;
    let link = s.cdp.eval(&sid, "(r=>[r.x+r.width/2,r.y+r.height/2])(document.querySelector('.produto a').getBoundingClientRect())").await.unwrap();
    for kind in ["mousePressed", "mouseReleased"] {
        s.cdp.call("Input.dispatchMouseEvent", json!({"type": kind, "x": link[0], "y": link[1], "button": "left", "buttons": 1, "clickCount": 1, "modifiers": 2}), Some(&sid)).await.unwrap();
    }
    wait("a aba do link", || steps().len() == 3).await;
    let item = s.pages().last().unwrap().target_id.clone();
    s.close_tab(&old[0]).await.unwrap();
    // Vai à do link e volta: no Chrome ela abre atrás.
    show(item.clone()).await;
    show(start.clone()).await;
    mouse(&s, "#nova").await;
    let popup = tab(&s, "/item/aba").await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    s.close_tab(&popup).await.unwrap();
    tokio::time::sleep(Duration::from_millis(900)).await;
    show(item.clone()).await;
    let first = s.pages().into_iter().find(|p| p.target_id == start).unwrap();
    s.close_tab(&first).await.unwrap();
    tokio::time::sleep(Duration::from_millis(900)).await;
    let mut recorded = e.app.stop_recording().await.unwrap().steps;
    e.app.close_all().await;
    let kinds: Vec<Value> = recorded.iter().map(|s| json!(s)).map(|s| json!([s["type"], s["target"]])).collect();
    assert_eq!(json!(kinds), json!([
        ["goto", null], ["click", null], ["openTab", null], ["switchTab", "#1"], ["click", null], ["switchTab", "#1"], ["switchTab", "#2"], ["closeTab", "#1"],
    ]), "{}", json!(recorded));

    recorded.push(Action::Eval { code: "return location.pathname".into(), name: "fim".into() }.into());
    let script = e.app.save_script(Script { name: "outras".into(), steps: recorded, ..Default::default() }).unwrap();
    let s = e.app.open(&made[1].id, OpenWith::default()).await.unwrap();
    wait("as abas do outro perfil", || paths(&s) == ["/lista", "/jogo"]).await;
    // A que nasce atrás passa um instante como a mais recente.
    tokio::time::sleep(Duration::from_millis(1500)).await;
    let front = s.active_page().await.unwrap().target_id;
    let kept = s.pages().into_iter().find(|p| p.target_id != front).unwrap().target_id;
    // A segunda vez, na mesma janela, começa com as abas que a primeira deixou.
    for left in [3, 4] {
        e.app.run_script(&script.id, RunOptions { profile_ids: vec![made[1].id.clone()], ..Default::default() }, RunBy::Person).unwrap();
        let run = finished(&e.app).await.profiles.remove(0);
        assert_eq!((run.status.as_str(), run.message.as_str(), &run.data["fim"]), ("done", "", &json!("/item/Caneta")), "{run:?}");
        assert!(s.pages().len() == left && s.pages().iter().any(|p| p.target_id == kept), "a aba da pessoa fica: {:?}", paths(&s));
    }
    e.app.close_all().await;
}

/// Um botão que se chama `{{senha}}` é gravado pela posição: pelo nome, o roteiro entregaria a senha à página.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn grava_botao_com_nome_de_variavel() {
    let e = env().await;
    let p = Profile { start_urls: vec![format!("http://127.0.0.1:{}/?a={{{{senha}}}}", e.port)], ..profile(&motor(), "Chaves") };
    let id = e.app.create_profiles(p, 1).unwrap().remove(0).id;
    let s = e.app.open(&id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && !!document.querySelector('#botao')").await;
    js(&s, "document.body.insertAdjacentHTML('afterbegin','<div style=\"position:absolute;top:150px\"><button aria-label=\"{{senha}}\">um</button><button>{{senha}}</button></div>')").await;
    e.app.start_recording(&id).await.unwrap();
    for n in [1, 2] { mouse(&s, &format!("div button:nth-of-type({n})")).await; }
    wait("passos", || futures_util::future::FutureExt::now_or_never(e.app.recording()).flatten().is_some_and(|r| r.steps.len() >= 3)).await;
    let r = e.app.stop_recording().await.unwrap();
    assert!(!serde_json::to_string(&r.steps).unwrap().contains("{{"), "{:?}", r.steps);
    let sid = s.active_page().await.unwrap().session_id;
    for (step, want) in r.steps[1..].iter().zip(["um", "{{senha}}"]) {
        let selector = json!(step)["selector"].as_str().unwrap().to_string();
        let place = s.reach(&sid, &selector).await.unwrap();
        assert_eq!(s.act(&place, "read('')").await.unwrap(), json!([want]), "{selector}");
    }
    e.app.close_all().await;
}

/// Texto por janela, pausa, janela de fora, abas iguais e aviso de quem saiu do passo.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn sincronizador_completo() {
    let e = env().await;
    let home = format!("http://127.0.0.1:{}/", e.port);
    let mut p = profile(&motor(), "S");
    p.start_urls = vec![home.clone()];
    let ids: Vec<String> = e.app.create_profiles(p, 3).unwrap().into_iter().map(|p| p.id).collect();
    e.app.open_many(&ids, Some(layout::Arrange::default()), OpenWith::default()).await.unwrap();
    let s: Vec<Arc<Session>> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    for x in &s {
        until(x, "document.readyState==='complete' && !!document.querySelector('#campo')").await;
        js(x, "document.querySelector('#campo').focus()").await;
    }
    let value = "document.querySelector('#campo').value";
    e.app.start_sync(&ids[0], &ids).await.unwrap();
    e.app.type_in(&ids, "um\ndois\ntres", TextMode::Lines, 5).await.unwrap();
    for (x, want) in s.iter().zip(["um", "dois", "tres"]) {
        assert_eq!(js(x, value).await, want, "digitar em todas não pode ser repetido pelo sincronizador");
    }
    assert!(e.app.type_in(&ids, "só uma", TextMode::Lines, 0).await.is_err());

    e.app.sync_member(&ids[2], false).await.unwrap();
    mouse(&s[0], "#botao").await;
    until(&s[1], "document.querySelector('#botao').textContent==='clicado 1'").await;
    e.app.pause_sync(None).await;
    mouse(&s[0], "#botao").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(js(&s[1], "document.querySelector('#botao').textContent").await, "clicado 1");
    assert_eq!(js(&s[2], "document.querySelector('#botao').textContent").await, "ir");
    assert_eq!(e.app.pause_sync(None).await, Some(false));
    e.app.sync_member(&ids[2], true).await.unwrap();

    // Sem repetir abas, a principal fica com uma a mais: o app avisa e sabe igualar.
    let options = SyncOptions { tabs: false, urls: false, delay_min_ms: 200, delay_max_ms: 300, ..Default::default() };
    e.app.save_settings(Settings { sync: options, ..e.app.store.settings().unwrap() }).await.unwrap();
    s[0].cdp.call("Target.createTarget", json!({"url": format!("{home}jogo")}), None).await.unwrap();
    let lost = || futures_util::future::FutureExt::now_or_never(e.app.sync_status()).flatten().map(|x| x.lost).unwrap_or_default();
    for _ in 0..120 { if lost().len() == 2 { break; } tokio::time::sleep(Duration::from_millis(100)).await; }
    assert!(lost()[&ids[1]].contains("1 abas; a principal tem 2"), "{:?}", lost());
    e.app.match_tabs().await.unwrap();
    for x in &s[1..] { tab(x, "/jogo").await; }
    for _ in 0..120 { if lost().is_empty() { break; } tokio::time::sleep(Duration::from_millis(100)).await; }
    assert!(lost().is_empty(), "{:?}", lost());
    assert_eq!(e.app.close_other_tabs(&ids).await.unwrap(), 3);
    for x in &s { wait("uma aba", || x.pages().len() == 1).await; assert!(x.pages()[0].url.ends_with("/jogo")); }
    e.app.close_all().await;
}

/// O que o app faz em todas as janelas não é repetido da principal para as outras, e uma pausa não deixa teclas apertadas nelas.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn agir_em_todas_nao_sai_em_dobro() {
    let e = env().await;
    let home = format!("http://127.0.0.1:{}/", e.port);
    let ids: Vec<String> = e.app.create_profiles(Profile { start_urls: vec![home.clone()], ..profile(&motor(), "Dobro") }, 3).unwrap().into_iter().map(|p| p.id).collect();
    e.app.open_many(&ids, Some(layout::Arrange::default()), OpenWith::default()).await.unwrap();
    let s: Vec<Arc<Session>> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    for x in &s { until(x, "document.readyState==='complete' && !!document.querySelector('#campo')").await; }
    e.app.start_sync(&ids[0], &ids).await.unwrap();
    let paths = |x: &Session| x.pages().iter().map(|p| p.url.rsplit('/').next().unwrap_or("").to_string()).collect::<Vec<_>>();

    for (path, want) in [("jogo", vec!["", "jogo"]), ("lista", vec!["", "jogo", "lista"])] {
        e.app.navigate(&ids, &format!("{home}{path}"), true).await.unwrap();
        for x in &s { wait("a página em cada janela", || paths(x).iter().any(|p| p == path)).await; }
        tokio::time::sleep(Duration::from_millis(1500)).await;
        for (i, x) in s.iter().enumerate() { assert_eq!(paths(x), want, "janela {i}"); }
    }
    // Sem aba nova, o endereço é aberto uma vez só em cada uma.
    e.app.navigate(&ids, &format!("{home}entrar"), false).await.unwrap();
    for x in &s { until(x, "location.pathname==='/entrar' && document.readyState==='complete'").await; js(x, "window.minha=1").await; }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for (i, x) in s.iter().enumerate() {
        assert_eq!((paths(x), js(x, "window.minha").await), (vec!["".to_string(), "jogo".into(), "entrar".into()], json!(1)), "janela {i}: a página abriu de novo");
    }

    // Fechar na principal a aba da esquerda não troca a que está à frente nas outras.
    let gone = s[0].pages().remove(0);
    s[0].close_tab(&gone).await.unwrap();
    for x in &s { wait("a primeira aba fechar", || x.pages().len() == 2).await; }
    tokio::time::sleep(Duration::from_millis(1200)).await;
    for (i, x) in s.iter().enumerate() { assert!(x.active_page().await.unwrap().url.ends_with("/entrar"), "janela {i} foi para outra aba: {:?}", x.active_page().await.unwrap().url); }

    // Uma aba aberta na principal fica à frente em todas: nenhuma volta sozinha para a anterior.
    let new = s[0].open_tab("about:blank", json!({})).await.unwrap();
    let sid = s[0].pages().into_iter().find(|p| p.target_id == new).unwrap().session_id;
    s[0].cdp.call("Page.navigate", json!({"url": format!("{home}lista"), "transitionType": "typed"}), Some(&sid)).await.unwrap();
    for x in &s { tab(x, "/lista").await; }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for (i, x) in s.iter().enumerate() { assert!(x.active_page().await.unwrap().url.ends_with("/lista"), "janela {i} voltou para {:?}", x.active_page().await.unwrap().url); }

    for (x, id) in s.iter().zip(&ids) { e.app.show_page(id, &tab(x, "/jogo").await.target_id).await.unwrap(); until(x, "location.pathname==='/jogo'").await; }
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert_eq!(e.app.close_other_tabs(&ids).await.unwrap(), 6);
    tokio::time::sleep(Duration::from_millis(1000)).await;
    for (i, x) in s.iter().enumerate() { assert_eq!(paths(x), ["jogo"], "janela {i}"); }

    // Pausar com Ctrl apertado, como faz o atalho: a soltura ainda chega às outras.
    for x in &s { js(x, "window.teclas=[];for(const t of ['keydown','keyup'])addEventListener(t,e=>teclas.push(t+e.key),true)").await; }
    let sid = s[0].active_page().await.unwrap().session_id;
    let ctrl = async |down: bool| {
        let (kind, m) = if down { ("rawKeyDown", 2) } else { ("keyUp", 0) };
        s[0].cdp.call("Input.dispatchKeyEvent", json!({"type": kind, "key": "Control", "code": "ControlLeft", "windowsVirtualKeyCode": 17, "modifiers": m}), Some(&sid)).await.unwrap();
    };
    ctrl(true).await;
    until(&s[1], "teclas.join()==='keydownControl'").await;
    assert_eq!(e.app.pause_sync(None).await, Some(true));
    ctrl(false).await;
    until(&s[1], "teclas.join()==='keydownControl,keyupControl'").await;
    // O que elas não viram apertar não chega solto.
    ctrl(true).await;
    e.app.pause_sync(None).await;
    ctrl(false).await;
    ctrl(true).await;
    ctrl(false).await;
    until(&s[1], "teclas.length>=4").await;
    println!("{} depois da pausa: {}", motor(), js(&s[1], "teclas.join()").await);
    e.app.close_all().await;
}

/// Abrir um link em outra aba com Ctrl, Shift, o botão do meio ou o teclado abre uma aba só em cada janela.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn link_em_outra_aba_nao_sai_em_dobro() {
    let e = env().await;
    let p = Profile { start_urls: vec![format!("http://127.0.0.1:{}/", e.port)], ..profile(&motor(), "Ctrl") };
    let ids: Vec<String> = e.app.create_profiles(p, 2).unwrap().into_iter().map(|p| p.id).collect();
    e.app.open_many(&ids, Some(layout::Arrange::default()), OpenWith::default()).await.unwrap();
    let s: Vec<Arc<Session>> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    for x in &s {
        until(x, "document.readyState==='complete' && !!document.querySelector('#botao')").await;
        js(x, "document.body.insertAdjacentHTML('afterbegin','<p style=\"position:absolute;top:150px;font:30px sans-serif\">'+['um','dois','tres','quatro','nada'].map(n=>`<a id=${n} href=/item/${n}>${n}</a> `).join('')+'</p>')").await;
    }
    e.app.start_sync(&ids[0], &ids).await.unwrap();
    let home = s[0].pages()[0].clone();
    let paths = |x: &Session| x.pages().iter().map(|p| p.url.rsplit('/').next().unwrap_or("").to_string()).collect::<Vec<_>>();
    let mut want = vec![String::new()];
    for (id, button, modifiers) in [("um", "left", 2), ("dois", "middle", 0), ("tres", "left", 8), ("quatro", "", 2)] {
        for x in &s { x.cdp.call("Target.activateTarget", json!({"targetId": x.pages()[0].target_id}), None).await.unwrap(); }
        tokio::time::sleep(Duration::from_millis(400)).await;
        let sid = Some(home.session_id.as_str());
        if button.is_empty() {
            for x in &s { x.cdp.eval(&x.pages()[0].session_id, &format!("document.querySelector('#{id}').focus()")).await.unwrap(); }
            for kind in ["keyDown", "keyUp"] {
                s[0].cdp.call("Input.dispatchKeyEvent", json!({"type": kind, "key": "Enter", "code": "Enter", "windowsVirtualKeyCode": 13, "text": if kind == "keyDown" { "\r" } else { "" }, "modifiers": modifiers}), sid).await.unwrap();
            }
        } else {
            let at = s[0].cdp.eval(&home.session_id, &format!("(()=>{{const r=document.querySelector('#{id}').getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]}})()")).await.unwrap();
            for (kind, count) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 1)] {
                s[0].cdp.call("Input.dispatchMouseEvent", json!({"type": kind, "x": at[0], "y": at[1], "button": if count == 0 { "none" } else { button }, "clickCount": count, "modifiers": modifiers}), sid).await.unwrap();
            }
        }
        want.push(id.into());
        for (i, x) in s.iter().enumerate() { wait(&format!("{} abrir em outra aba na janela {i}", want[want.len() - 1]), || paths(x).contains(&want[want.len() - 1])).await; }
        tokio::time::sleep(Duration::from_millis(1200)).await;
        for (i, x) in s.iter().enumerate() { assert_eq!(paths(x), want, "{} com {button} {modifiers}, janela {i}", motor()); }
    }
    // O site cancela este clique e nenhuma aba nasce: uma aba nova pedida logo depois continua sendo repetida.
    for x in &s { x.cdp.call("Target.activateTarget", json!({"targetId": x.pages()[0].target_id}), None).await.unwrap(); }
    tokio::time::sleep(Duration::from_millis(400)).await;
    for x in &s { x.cdp.eval(&x.pages()[0].session_id, "document.querySelector('#nada').addEventListener('click',e=>{e.preventDefault();window.viu=1})").await.unwrap(); }
    let at = s[0].cdp.eval(&home.session_id, "(()=>{const r=document.querySelector('#nada').getBoundingClientRect();return [r.x+r.width/2,r.y+r.height/2]})()").await.unwrap();
    for (kind, count) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 1)] {
        s[0].cdp.call("Input.dispatchMouseEvent", json!({"type": kind, "x": at[0], "y": at[1], "button": if count == 0 { "none" } else { "left" }, "clickCount": count, "modifiers": 2}), Some(&home.session_id)).await.unwrap();
    }
    tokio::time::sleep(Duration::from_millis(1000)).await;
    for (i, x) in s.iter().enumerate() { assert_eq!((x.cdp.eval(&x.pages()[0].session_id, "window.viu").await.unwrap(), paths(x)), (json!(1), want.clone()), "janela {i}"); }
    s[0].open_tab("about:blank", json!({})).await.unwrap();
    for x in &s { wait("a aba nova chegar", || x.pages().len() == want.len() + 1).await; }
    e.app.close_all().await;
}

/// Recortar na principal só apaga nas outras: a área de transferência é uma para todas.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn recortar_nas_outras_so_apaga() {
    let e = env().await;
    let p = Profile { start_urls: vec![format!("http://127.0.0.1:{}/", e.port)], ..profile(&motor(), "X") };
    let ids: Vec<String> = e.app.create_profiles(p, 2).unwrap().into_iter().map(|p| p.id).collect();
    e.app.open_many(&ids, Some(layout::Arrange::default()), OpenWith::default()).await.unwrap();
    let s: Vec<Arc<Session>> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    for x in &s {
        until(x, "document.readyState==='complete' && !!document.querySelector('#campo')").await;
        js(x, "document.querySelector('#campo').focus()").await;
    }
    e.app.start_sync(&ids[0], &ids).await.unwrap();
    e.app.type_in(&ids, "um\ndois", TextMode::Lines, 0).await.unwrap();
    // A principal não chega a recortar, para o teste não mexer no que a pessoa copiou.
    js(&s[0], "addEventListener('keydown',e=>e.preventDefault())").await;
    js(&s[1], "window.recortes=0;addEventListener('cut',()=>recortes++)").await;
    let sid = s[0].active_page().await.unwrap().session_id;
    let press = async |key: &str, code: &str, n: u32| for t in ["rawKeyDown", "keyUp"] {
        s[0].cdp.call("Input.dispatchKeyEvent", json!({"type": t, "key": key, "code": code, "windowsVirtualKeyCode": n, "modifiers": 2}), Some(&sid)).await.unwrap();
    };
    press("a", "KeyA", 65).await;
    press("x", "KeyX", 88).await;
    until(&s[1], "document.querySelector('#campo').value===''").await;
    assert_eq!(js(&s[1], "recortes").await, 0, "a outra janela recortou");
    // Sem nada selecionado, nada some.
    e.app.type_in(&ids[1..], "ab", TextMode::Same, 0).await.unwrap();
    press("x", "KeyX", 88).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(js(&s[1], "document.querySelector('#campo').value").await, "ab");
    assert_eq!(js(&s[1], "recortes").await, 0, "sem nada selecionado, um editor recortaria a linha inteira");
    // Num campo dentro de um componente.
    for x in &s {
        js(x, "{const h=document.body.appendChild(document.createElement('div'));h.attachShadow({mode:'open'}).innerHTML='<input>';window.dentro=h.shadowRoot.firstChild;dentro.value='segredo';dentro.focus()}").await;
    }
    press("a", "KeyA", 65).await;
    press("x", "KeyX", 88).await;
    until(&s[1], "dentro.value===''").await;
    assert_eq!(js(&s[1], "recortes").await, 0);
    e.app.close_all().await;
}

/// Fechada, uma aba mantida ativa ficava na lista das que o Firefox não põe para dormir. Na troca seguinte ele tropeçava nela, e a
/// página de antes continuava na tela.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn troca_de_aba_depois_de_fechar_uma_ativa() {
    let e = env().await;
    let url = |p: &str| format!("http://127.0.0.1:{}/item/{p}", e.port);
    let p = Profile { start_urls: ["a", "b", "c", "d"].map(url).to_vec(), keep_alive: true, ..profile(&motor(), "Ativas") };
    let p = e.app.create_profiles(p, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    for x in ["a", "b", "c", "d"] { tab(&s, &format!("/item/{x}")).await; }
    let show = async |x: &str| {
        let page = tab(&s, &format!("/item/{x}")).await;
        // O Firefox desfaz o que prepara para trocar de aba um instante depois de cada troca, e na próxima começa do zero.
        tokio::time::sleep(Duration::from_millis(1500)).await;
        e.app.show_page(&p.id, &page.target_id).await.unwrap();
        until(&s, &format!("location.pathname==='/item/{x}'")).await;
    };
    show("b").await;
    // Uma que está na frente e uma que está atrás.
    s.close_tab(&tab(&s, "/item/b").await).await.unwrap();
    show("a").await;
    show("d").await;
    s.close_tab(&tab(&s, "/item/c").await).await.unwrap();
    show("a").await;
    show("d").await;
    e.app.close_all().await;
}

/// O mesmo com uma aba descarregada, que continua na barra mas sem página. E a que muda de janela, como faz a página Jogos, segue ativa
/// na outra, sem que o site perceba.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn aba_ativa_descarregada_ou_em_outra_janela_firefox() {
    let e = env().await;
    let dir = e.dir.join("abas");
    std::fs::create_dir_all(&dir).unwrap();
    let manifest = json!({"manifest_version": 3, "name": "abas", "version": "1.0", "permissions": ["tabs"], "background": {"scripts": ["f.js"]}});
    std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
    // Faz com a aba do fim do endereço o que a pessoa faria pelo menu dela ou arrastando.
    std::fs::write(dir.join("f.js"), "chrome.tabs.onUpdated.addListener(async (id, info, from) => {
        const [, what, x] = /(descarrega|volta|recarrega|junta)-(.)$/.exec(info.status === 'complete' ? from.url : '') ?? [];
        const tab = what && (await chrome.tabs.query({})).find((t) => t.url.endsWith('/item/' + x));
        if (what === 'descarrega') await chrome.tabs.discard(tab.id);
        if (what === 'recarrega') { await chrome.tabs.discard(tab.id); await new Promise((r) => setTimeout(r, 700)); }
        if (what === 'volta' || what === 'recarrega') await chrome.tabs.update(tab.id, { active: true });
        if (what === 'junta') await chrome.tabs.move(tab.id, { windowId: from.windowId, index: -1 });
    })").unwrap();
    let extension = colmeia_core::extensions::install_from_path(&e.app.store, &dir).unwrap().id;
    let url = |p: &str| format!("http://127.0.0.1:{}/item/{p}", e.port);
    let p = Profile { start_urls: ["a", "b", "c", "d"].map(url).to_vec(), keep_alive: true, extension_ids: vec![extension], ..profile("firefox", "Ativas") };
    let p = e.app.create_profiles(p, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    for x in ["a", "b", "c", "d"] { tab(&s, &format!("/item/{x}")).await; }
    let show = async |x: &str| {
        let page = tab(&s, &format!("/item/{x}")).await;
        tokio::time::sleep(Duration::from_millis(1500)).await;
        e.app.show_page(&p.id, &page.target_id).await.unwrap();
        until(&s, &format!("location.pathname==='/item/{x}'")).await;
    };
    let ask = async |what: &str| drop(s.open_tab(&url(what), json!({"background": true})).await.unwrap());
    let has = |x: &str| s.pages().iter().any(|p| p.url.ends_with(&format!("/item/{x}")));
    let asleep = async |sid: &str| s.cdp.eval(sid, "[document.visibilityState, ...mudou].join()").await.unwrap();

    show("d").await;
    ask("descarrega-b").await;
    wait("a aba descarregada", || !has("b")).await;
    show("c").await;
    show("d").await;
    ask("volta-b").await;
    wait("a aba de volta", || has("b")).await;
    until(&s, "location.pathname==='/item/b'").await;
    // O Firefox só põe uma aba para dormir um instante depois de sair dela.
    let behind = async |x: &str| {
        show("d").await;
        tokio::time::sleep(Duration::from_millis(1000)).await;
        s.cdp.eval(&tab(&s, &format!("/item/{x}")).await.session_id, "document.visibilityState").await.unwrap()
    };
    assert_eq!(behind("b").await, "visible", "a que voltou não segue ativa");
    ask("recarrega-c").await;
    until(&s, "location.pathname==='/item/c'").await;
    assert_eq!(behind("c").await, "visible", "a que voltou logo não segue ativa");
    // Descarregada enquanto a pessoa desliga o modo, ela não pode voltar ativa.
    ask("descarrega-b").await;
    wait("a aba descarregada de novo", || !has("b")).await;
    let keep = |on: bool| e.app.patch_profiles(std::slice::from_ref(&p.id), json!({"keepAlive": on}).as_object().unwrap()).unwrap();
    keep(false);
    tokio::time::sleep(Duration::from_millis(500)).await;
    ask("volta-b").await;
    until(&s, "location.pathname==='/item/b'").await;
    assert_eq!(behind("b").await, "hidden", "voltou ativa com o modo desligado");
    keep(true);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(behind("b").await, "visible", "ligado de novo");

    let sid = tab(&s, "/item/a").await.session_id;
    s.cdp.eval(&sid, "window.mudou=[];document.addEventListener('visibilitychange',()=>mudou.push(document.visibilityState))").await.unwrap();
    let window = async || s.cdp.call("Colmeia.window", json!({}), Some(&sid)).await.map(|w| w.as_str().unwrap().to_string());
    let moved = async |from: String| loop {
        tokio::time::sleep(Duration::from_millis(200)).await;
        if let Some(now) = window().await.ok().filter(|now| *now != from) { return now; }
    };
    let main = window().await.unwrap();
    s.cdp.call("Colmeia.detach", json!({}), Some(&sid)).await.unwrap();
    let own = tokio::time::timeout(Duration::from_secs(10), moved(main.clone())).await.expect("não mudou de janela");
    layout::minimize(isize::from_str_radix(own.trim_start_matches("0x"), 16).unwrap());
    tokio::time::sleep(Duration::from_millis(1000)).await;
    assert_eq!(asleep(&sid).await, "visible", "na janela nova");
    show("c").await;
    show("d").await;
    // Era a única da janela dela, que fecha.
    ask("junta-a").await;
    assert_eq!(tokio::time::timeout(Duration::from_secs(10), moved(own)).await.expect("não voltou"), main);
    show("c").await;
    show("a").await;
    show("d").await;
    assert_eq!(asleep(&sid).await, "visible", "de volta à primeira");
    e.app.close_all().await;
}

/// A aba de um link, lida e fechada na principal, sai da conta nas outras: o que vem depois cai na aba certa. Uma janelinha que
/// nas outras ainda não terminou continua aberta, e igualar as abas a fecha.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn fechar_a_aba_do_link_nao_troca_as_outras() {
    let e = env().await;
    let p = Profile { start_urls: vec![format!("http://127.0.0.1:{}/", e.port)], ..profile(&motor(), "Links") };
    let ids: Vec<String> = e.app.create_profiles(p, 2).unwrap().into_iter().map(|p| p.id).collect();
    e.app.open_many(&ids, Some(layout::Arrange::default()), OpenWith::default()).await.unwrap();
    let s: Vec<Arc<Session>> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    let links = "document.body.insertAdjacentHTML('afterbegin','<p style=\"position:absolute;top:150px;font:30px sans-serif\"><a id=um target=_blank href=/item/um>um</a> <a id=dois target=_blank href=/item/dois>dois</a> \
        <button id=mini onclick=\"const w=open(`/item/mini`,`m`,`width=300,height=300`);if(window.fecha)setTimeout(()=>w.close(),1200)\">mini</button></p>')";
    for x in &s {
        until(x, "document.readyState==='complete' && !!document.querySelector('#botao')").await;
        js(x, links).await;
    }
    js(&s[0], "window.fecha=1").await;
    let has = |x: &Session, path: &str| x.pages().iter().any(|p| p.url.ends_with(path));
    let front = async |x: &Arc<Session>, path: &str| until(x, &format!("location.pathname==='{path}' && document.readyState==='complete' && !!document.querySelector('#campo')")).await;

    e.app.start_sync(&ids[0], &ids).await.unwrap();

    mouse(&s[0], "#um").await;
    for x in &s { front(x, "/item/um").await; }
    s[0].close_tab(&tab(&s[0], "/item/um").await).await.unwrap();
    front(&s[0], "/").await;
    front(&s[1], "/").await;

    mouse(&s[0], "#dois").await;
    for x in &s { front(x, "/item/dois").await; }
    tokio::time::sleep(Duration::from_millis(500)).await; // a aba nova da principal começa a ser acompanhada
    assert!(has(&s[1], "/item/um"), "ainda não era para ter fechado");
    mouse(&s[0], "#campo").await;
    keys(&s[0], "certo").await;
    let value = async |path: &str| { let p = tab(&s[1], path).await; s[1].cdp.eval(&p.session_id, "document.querySelector('#campo').value").await.unwrap_or_default() };
    for _ in 0..50 { if value("/item/dois").await == "certo" { break; } tokio::time::sleep(Duration::from_millis(100)).await; }
    assert_eq!(value("/item/dois").await, "certo", "a digitação caiu em outra aba");

    // Uma aba aberta à mão depois disso fecha a dela, e não a do link.
    let new = s[0].open_tab("about:blank", json!({})).await.unwrap();
    wait("a aba nova chegar", || has(&s[1], "about:blank")).await;
    let new = s[0].pages().into_iter().find(|p| p.target_id == new).unwrap();
    s[0].close_tab(&new).await.unwrap();
    wait("a aba nova fechar", || !has(&s[1], "about:blank")).await;
    assert!(has(&s[1], "/item/dois") && has(&s[0], "/item/dois"));
    wait("a do primeiro link fechar", || !has(&s[1], "/item/um")).await;
    s[0].close_tab(&tab(&s[0], "/item/dois").await).await.unwrap();
    front(&s[0], "/").await;
    front(&s[1], "/").await;

    // A janelinha se fecha na principal, e na outra o login ainda está em curso.
    mouse(&s[0], "#mini").await;
    for x in &s { tab(x, "/item/mini").await; }
    wait("a da principal fechar", || s[0].pages().len() == 1).await;
    mouse(&s[0], "#botao").await;
    let home = tab(&s[1], "/").await.session_id;
    for _ in 0..50 { if s[1].cdp.eval(&home, "botao.textContent").await.unwrap() == "clicado 1" { break; } tokio::time::sleep(Duration::from_millis(100)).await; }
    assert_eq!(s[1].cdp.eval(&home, "botao.textContent").await.unwrap(), "clicado 1");
    let lost = || futures_util::future::FutureExt::now_or_never(e.app.sync_status()).flatten().map(|x| x.lost).unwrap_or_default();
    wait("o aviso da que sobrou", || lost().get(&ids[1]).is_some_and(|t| t.contains("já fechou"))).await;
    assert!(has(&s[1], "/item/mini") && !has(&s[1], "/item/dois"), "{:?}", s[1].pages());
    e.app.match_tabs().await.unwrap();
    wait("igualar fechar a janelinha", || s[1].pages().len() == 1).await;
    assert!(has(&s[1], "/"));
    e.app.close_all().await;
}

/// Link de outro programa pela regra do site, e modo ativo só nos sites escolhidos.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn links_e_ativo_por_site() {
    let e = env().await;
    let mut p = profile(&motor(), "Links");
    (p.keep_alive, p.keep_alive_sites) = (true, vec!["127.0.0.1/jogo".into(), "localhost/jogo".into()]);
    p.start_urls = vec![format!("http://127.0.0.1:{}/", e.port)];
    let p = e.app.create_profiles(p, 1).unwrap().remove(0);
    let url = format!("http://127.0.0.1:{}/jogo", e.port);
    e.app.receive_link(&url).await.unwrap();
    assert_eq!(e.app.links(), std::slice::from_ref(&url));
    e.app.hide_all(true).await.unwrap();
    let answer = e.app.answer_link(&p.id, &url, true, OpenWith::default()).await.unwrap();
    assert!(answer.ok, "{answer:?}");
    assert!(!e.app.is_hidden(), "o link abriu fora da vista");
    let s = e.app.session(&p.id).unwrap();
    let game = tab(&s, "/jogo").await;
    if motor() != "firefox" {
        // Aberto pelo app, não digitado: o sincronizador não o leva às outras janelas. E Voltar não leva a uma página vazia.
        until(&s, "location.pathname==='/jogo'&&document.readyState==='complete'").await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        let past = s.cdp.call("Page.getNavigationHistory", json!({}), Some(&game.session_id)).await.unwrap();
        assert!(past["entries"].as_array().unwrap().len() == 1 && past["entries"][0]["transitionType"] == "auto_toplevel", "{past}");
    }
    assert!(e.app.links().is_empty() && e.app.store.settings().unwrap().link_rules[0].site == "127.0.0.1");
    e.app.receive_link(&url.replace("/jogo", "/item/x")).await.unwrap();
    let other = tab(&s, "/item/x").await;
    assert!(e.app.links().is_empty(), "a regra do site não foi usada");
    until(&s, "location.pathname==='/item/x'").await;
    wait("só o jogo ativo", || s.emulates_focus(&game.session_id) && !s.emulates_focus(&other.session_id)).await;
    let count = "(async()=>{const a=n.quadros;await new Promise(r=>setTimeout(r,1000));return n.quadros-a})()";
    let n = s.cdp.eval(&game.session_id, count).await.unwrap();
    println!("quadros por segundo do jogo escondido: {n}");
    assert!(n.as_u64().unwrap() > 20);
    // Outro site é outro processo do navegador, e o jogo continua no mesmo ritmo.
    s.cdp.call("Page.navigate", json!({"url": url.replace("127.0.0.1", "localhost")}), Some(&game.session_id)).await.unwrap();
    wait("o jogo no outro site", || s.pages().iter().any(|p| p.target_id == game.target_id && p.url.contains("localhost"))).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let n = s.cdp.eval(&game.session_id, count).await.unwrap();
    println!("quadros por segundo no outro site: {n}");
    assert!(n.as_u64().unwrap() > 20);
    // Sair do site do jogo solta a aba.
    s.cdp.call("Page.navigate", json!({"url": url.replace("/jogo", "/item/y")}), Some(&game.session_id)).await.unwrap();
    wait("soltar a aba", || !s.emulates_focus(&game.session_id)).await;
    e.app.close_all().await;
}

/// O jogo não prende a janela do perfil no app: ela volta quando a aba dele fecha e quando alguém pede para vê-la. Um link abre em outra.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn jogo_devolve_a_janela_do_perfil() {
    use colmeia_core::{games::Tile, layout::Rect};
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
    let (e, engine) = (env().await, motor());
    let home = format!("http://127.0.0.1:{}/", e.port);
    let p = e.app.create_profiles(Profile { start_urls: vec![format!("{home}jogo"), home.clone()], ..profile(&engine, "Volta") }, 1).unwrap().remove(0);
    let ids = [p.id.clone()];
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    let game = tab(&s, "/jogo").await;
    let host = host_window();
    let w = s.window().unwrap();
    let place = |h: isize| {
        let mut r = Default::default();
        unsafe { GetWindowRect(HWND(h as _), &mut r).unwrap() };
        Rect { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top }
    };
    let at = || place(w);
    let style = || unsafe { GetWindowLongPtrW(HWND(w as _), GWL_STYLE) };
    let own = || unsafe { GetWindow(HWND(w as _), GW_OWNER) }.map_or(true, |o| o.is_invalid());
    let (before, look) = (at(), style());
    let same = |a: Rect| [(a.x, before.x), (a.y, before.y), (a.w, before.w), (a.h, before.h)].iter().all(|(a, b)| (a - b).abs() < 3);
    let tile = |t: &str| [Tile { profile_id: p.id.clone(), target_id: t.into(), spot: Rect { x: 10, y: 60, w: 600, h: 500 } }];
    let dock = async |t: &str, shown: bool| {
        let done = e.app.show_games(host, &tile(t), true, true).await;
        assert!(done.iter().all(|d| d.error.is_empty()), "{engine}: {done:?}");
        if !shown { e.app.show_games(host, &tile(t), false, false).await; }
        tokio::time::sleep(Duration::from_millis(500)).await;
        assert!(e.app.games().len() == 1 && (at().x < -5000) != shown, "{engine}: {:?}", at());
    };

    // Fora da página Jogos, quem pede para ver o perfil o recebe de volta.
    dock(&game.target_id, false).await;
    e.app.windows(&ids, "focus").await.unwrap();
    assert!(e.app.games().is_empty() && same(at()) && own() && style() == look, "{engine}: {:?} {before:?}", at());
    dock(&game.target_id, false).await;
    let first = tab(&s, "/").await.target_id;
    e.app.show_page(&p.id, &first).await.unwrap();
    assert!(e.app.games().is_empty() && same(at()) && s.active_page().await.unwrap().target_id == first);

    // Um link de outro programa abre à vista, e o jogo fica onde estava.
    dock(&game.target_id, false).await;
    e.app.open_link(&p.id, &format!("{home}lista"), OpenWith::default()).await.unwrap();
    let link = tab(&s, "/lista").await;
    let all = layout::windows_of(s.pid);
    let other = all.iter().find(|x| **x != w).copied().expect("o link não ganhou uma janela");
    assert!(all.len() == 2 && e.app.games().len() == 1 && at().x < -5000, "{engine}: {:?} {:?}", all.len(), at());
    assert!(place(other).x > -5000, "{engine}: o link abriu fora da vista, em {:?}", place(other));
    assert_eq!(s.cdp.eval(&game.session_id, "document.visibilityState").await.unwrap(), "visible", "{engine}: outra aba ficou por cima do jogo");
    // De novo, como quem alterna entre as duas: o navegador estica a janela do jogo outra vez, e ela volta ao lugar.
    for turn in 0..2 {
        unsafe { SetWindowPos(HWND(w as _), None, 0, 0, 1500, 900, SWP_NOZORDER | SWP_NOACTIVATE).unwrap() };
        for _ in 0..3 { e.app.check_games(false).await; tokio::time::sleep(Duration::from_millis(200)).await; }
        assert!(at().x < -5000, "{engine}: ficou à vista na vez {turn}: {:?}", at());
    }
    s.close_tab(&link).await.unwrap();
    wait("a janela do link fechar", || layout::windows_of(s.pid).len() == 1).await;

    // Ctrl+W no jogo, com outra aba na mesma janela.
    dock(&game.target_id, true).await;
    s.close_tab(&game).await.unwrap();
    wait("a aba do jogo fechar", || s.pages().len() == 1).await;
    // O último pedido da tela ainda traz a aba que fechou.
    e.app.show_games(host, &tile(&game.target_id), false, false).await;
    for _ in 0..10 { e.app.check_games(true).await; tokio::time::sleep(Duration::from_millis(200)).await; }
    assert!(e.app.games().is_empty() && same(at()) && own() && style() == look, "{engine}: a janela ficou presa em {:?}, antes {before:?}", at());

    // Em tela cheia, ela também se organiza.
    if !s.cdp.is_firefox() {
        let id = s.cdp.call("Browser.getWindowForTarget", json!({"targetId": s.pages()[0].target_id}), None).await.unwrap()["windowId"].clone();
        s.cdp.call("Browser.setWindowBounds", json!({"windowId": id, "bounds": {"windowState": "fullscreen"}}), None).await.unwrap();
        tokio::time::sleep(Duration::from_millis(600)).await;
        let full = at();
        e.app.arrange(&ids, &layout::Arrange { columns: 2, ..Default::default() }).await.unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        let state = s.cdp.call("Browser.getWindowBounds", json!({"windowId": id}), None).await.unwrap();
        assert_eq!(state["bounds"]["windowState"], "normal", "{engine}: {full:?} {:?}", at());
    }
    e.app.close_all().await;
}

/// Num perfil aberto sem janela, o link abriria onde ninguém vê: ele espera na lista, e a pessoa fica sabendo.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn link_nao_abre_em_perfil_sem_janela() {
    let e = env().await;
    let home = format!("http://127.0.0.1:{}/", e.port);
    let p = e.app.create_profiles(Profile { start_urls: vec![home.clone()], ..profile(&motor(), "Roteiro") }, 1).unwrap().remove(0);
    e.app.store.edit_settings(|s| { s.link_rules = vec![LinkRule { site: "127.0.0.1".into(), profile_id: p.id.clone() }]; Ok(()) }).unwrap();
    let s = e.app.open(&p.id, OpenWith { headless: true, ..Default::default() }).await.unwrap();
    until(&s, "!!document.querySelector('#campo')").await;
    let (mut events, url) = (e.app.subscribe(), format!("{home}jogo"));
    let why = e.app.receive_link(&url).await.unwrap();
    assert!(why.is_some_and(|w| w.contains("sem janela")), "quem abre o app pelo link repete o motivo");
    assert_eq!(e.app.links(), std::slice::from_ref(&url));
    let told: Vec<Value> = std::iter::from_fn(|| events.try_recv().ok()).filter(|x| x.kind == "notice").map(|x| x.payload).collect();
    assert!(told.len() == 1 && told[0]["ok"] == false && told[0]["text"].to_string().contains("sem janela"), "{told:?}");
    // Escolher o perfil à mão dá no mesmo, e o link continua lá.
    let answer = e.app.answer_link(&p.id, &url, true, OpenWith::default()).await.unwrap();
    assert!(!answer.ok && answer.error.contains("sem janela") && e.app.links() == [url], "{answer:?}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(s.pages().len(), 1, "a aba abriu escondida");
    e.app.close_all().await;
}

/// Um assistente nas duas gerações do protocolo, do nível de leitura ao completo.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn servidor_mcp() {
    let e = env().await;
    let port = { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() };
    let set = |access, remote_delete| {
        let s = Settings { mcp_enabled: true, api_port: port, mcp_access: access, remote_delete, ..e.app.store.settings().unwrap() };
        e.app.save_settings(s)
    };
    let token = set(Access::Read, false).await.unwrap().mcp_token;
    let mut p = profile(&motor(), "IA");
    p.account.password = "segredo".into();
    p.start_urls = vec![format!("http://127.0.0.1:{}/loja", e.port)];
    let id = e.app.create_profiles(p, 1).unwrap().remove(0).id;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let url = format!("http://127.0.0.1:{port}/mcp");
    let raw = |body: Value, headers: Vec<(&'static str, String)>| {
        let mut r = http.post(&url).bearer_auth(&token).json(&body);
        for (k, v) in headers { r = r.header(k, v); }
        async move { let r = r.send().await.unwrap(); (r.status().as_u16(), r.json::<Value>().await.unwrap_or(Value::Null)) }
    };
    let call = |name: &'static str, args: Value| {
        let modern = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args, "_meta": {"io.modelcontextprotocol/protocolVersion": "2026-07-28"}}});
        raw(modern, vec![("MCP-Protocol-Version", "2026-07-28".into()), ("Mcp-Method", "tools/call".into()), ("Mcp-Name", name.into())])
    };

    assert_eq!(http.post(&url).json(&json!({})).send().await.unwrap().status(), 401);
    assert_eq!(http.post(&url).bearer_auth(&token).header("Origin", "https://site.com").json(&json!({})).send().await.unwrap().status(), 403);
    assert_eq!(http.get(&url).bearer_auth(&token).send().await.unwrap().status(), 405);
    assert_eq!(http.get(url.replace("/mcp", "/profiles")).bearer_auth(&token).send().await.unwrap().status(), 404, "a API está desligada");
    // Geração anterior: initialize, aviso e lista.
    let (_, r) = raw(json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}), vec![]).await;
    assert_eq!(r["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(raw(json!({"jsonrpc": "2.0", "method": "notifications/initialized"}), vec![]).await.0, 202);
    let (_, r) = raw(json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}), vec![("MCP-Protocol-Version", "2025-06-18".into())]).await;
    assert!(r["result"]["tools"].as_array().unwrap().iter().all(|t| t["annotations"]["readOnlyHint"] == true) && r["result"].get("resultType").is_none());
    // Geração atual.
    let discover = |v: &str| json!({"jsonrpc": "2.0", "id": 3, "method": "server/discover", "params": {"_meta": {"io.modelcontextprotocol/protocolVersion": v}}});
    let head = |v: &str, m: &str| vec![("MCP-Protocol-Version", v.to_string()), ("Mcp-Method", m.to_string())];
    let (code, r) = raw(discover("2026-07-28"), head("2026-07-28", "server/discover")).await;
    assert!(code == 200 && r["result"]["resultType"] == "complete" && r["result"]["supportedVersions"][0] == "2026-07-28");
    let (code, r) = raw(discover("2026-07-28"), head("2026-07-28", "tools/list")).await;
    assert_eq!((code, r["error"]["code"].as_i64()), (400, Some(-32020)));
    let (code, r) = raw(discover("1999-01-01"), head("1999-01-01", "server/discover")).await;
    assert_eq!((code, r["error"]["code"].as_i64(), r["error"]["data"]["requested"].as_str()), (400, Some(-32022), Some("1999-01-01")));

    let said = |r: &Value| r["result"]["content"][0]["text"].as_str().unwrap_or("").to_string();
    let (_, r) = call("list_profiles", json!({})).await;
    assert!(said(&r).contains(&id) && !r.to_string().contains("segredo"));
    let (_, r) = call("open_profile", json!({"profileId": id})).await;
    assert!(r["result"]["isError"] == true && e.app.running().is_empty(), "abriu com nível de leitura");

    set(Access::Full, false).await.unwrap();
    let (_, r) = call("open_profile", json!({"profileId": id, "headless": true})).await;
    assert_eq!(r["result"]["isError"], false, "{r}");
    let s = e.app.session(&id).unwrap();
    until(&s, "document.readyState==='complete' && document.title==='Loja 1'").await;
    let (_, r) = call("page_elements", json!({"profileId": id})).await;
    let page: Value = serde_json::from_str(&said(&r)).unwrap();
    println!("{page:#}");
    let selector = |text: &str| page["elements"].as_array().unwrap().iter().find(|x| x["text"] == text).unwrap()["selector"].as_str().unwrap().to_string();
    // O seletor de cada elemento precisa levar de volta a ele, mesmo entre botões parecidos.
    for (name, args) in [
        ("type_text", json!({"selector": "#nome", "text": "oi {{senha}} {{ nome }} {{url}} {{}} {{"})), ("select_option", json!({"selector": "#ordem", "value": "Menor preço"})),
        ("click", json!({"selector": selector("Enviar")})),
    ] {
        let mut args = args;
        args["profileId"] = json!(id);
        let (_, r) = call(name, args).await;
        assert_eq!(r["result"]["isError"], false, "{name}: {r}");
    }
    let (_, r) = call("run_javascript", json!({"profileId": id, "code": "return [document.title, document.querySelector('#nome').value, document.querySelector('#ordem').value]"})).await;
    assert_eq!(serde_json::from_str::<Value>(&said(&r)).unwrap(), json!(["enviado", "oi {{senha}} {{ nome }} {{url}} {{}} {{", "b"]));
    let (_, r) = call("read_page", json!({"profileId": id, "selector": ".produto"})).await;
    assert!(said(&r).contains("Caneta") && !said(&r).contains("Cadeira"));
    let (_, r) = call("screenshot", json!({"profileId": id})).await;
    assert!(r["result"]["content"][0]["data"].as_str().unwrap().len() > 3000);
    let (_, r) = call("navigate", json!({"profileId": id, "url": "file:///C:/Windows/win.ini"})).await;
    assert_eq!(r["result"]["isError"], true);
    let (_, r) = call("click", json!({"profileId": id, "selector": "#nada", "tabId": "x"})).await;
    assert!(said(&r).contains("aba não encontrada"));
    call("close_profile", json!({"profileId": id})).await;
    let (_, r) = call("trash_profile", json!({"profileId": id})).await;
    assert_eq!(r["result"]["isError"], true, "apagou sem permissão");
    set(Access::Full, true).await.unwrap();
    call("trash_profile", json!({"profileId": id})).await;
    assert!(e.app.store.profile(&id).unwrap().deleted_at.is_some());
    e.app.save_settings(Settings::default()).await.unwrap();
}

/// A API nova: filtros, edição sem mostrar senhas, cookies, abertura sem janela e o aviso a outro programa.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn api_completa() {
    let e = env().await;
    let calls = Arc::new(std::sync::Mutex::new(vec![]));
    let seen = calls.clone();
    let hook = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let hook_url = format!("http://127.0.0.1:{}/aviso", hook.local_addr().unwrap().port());
    let router = axum::Router::new().fallback(move |b: axum::Json<Value>| async move { seen.lock().unwrap().push(b.0); });
    tokio::spawn(async move { axum::serve(hook, router).await.unwrap() });
    let port = { std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port() };
    let token = e.app.save_settings(Settings { api_enabled: true, api_port: port, hook_url, ..Default::default() }).await.unwrap().api_token;
    let http = reqwest::Client::builder().no_proxy().build().unwrap();
    let send = |method: &str, path: &str, body: Value| {
        let mut r = http.request(method.parse().unwrap(), format!("http://127.0.0.1:{port}{path}")).bearer_auth(&token);
        if !body.is_null() { r = r.json(&body); }
        async move { let r = r.send().await.unwrap(); (r.status().as_u16(), r.json::<Value>().await.unwrap_or(Value::Null)) }
    };
    let group = send("POST", "/groups", json!({"name": "Lojas"})).await.1["id"].as_str().unwrap().to_string();
    let engine = if motor() == "firefox" { "firefox" } else { "chrome" };
    let new = json!({"profile": {"name": "Api", "engineId": engine, "groupId": group, "tags": ["br"], "account": {"username": "ana", "password": "segredo"}}, "count": 2});
    let (_, made) = send("POST", "/profiles", new).await;
    assert!(!made.to_string().contains("segredo") && made[0]["account"]["hasPassword"] == true);
    let id = made[0]["id"].as_str().unwrap().to_string();
    assert_eq!(send("GET", "/profiles?group=lojas&tag=BR", Value::Null).await.1.as_array().unwrap().len(), 2);
    assert_eq!(send("GET", "/profiles?query=api%202", Value::Null).await.1.as_array().unwrap().len(), 1);
    assert_eq!(send("GET", "/profiles?group=nada", Value::Null).await.0, 400);
    let (_, p) = send("PATCH", &format!("/profiles/{id}"), json!({"favorite": true, "notes": "x"})).await;
    assert!(p["favorite"] == true && e.app.store.profile(&id).unwrap().account.password == "segredo");
    assert_eq!(send("PATCH", &format!("/profiles/{id}"), json!({"launchArgs": ["--proxy-server=x"]})).await.0, 400);
    assert_eq!(send("POST", &format!("/profiles/{id}/cookies"), json!({"cookies": "sid=7", "site": "loja.com"})).await.1["count"], 1);
    let (_, o) = send("POST", &format!("/profiles/{id}/open"), json!({"headless": true})).await;
    // O Firefox aceita um controle por vez, e é o do app.
    assert!(o["headless"] == true && if engine == "firefox" { o["ws"].is_null() } else { o["ws"].as_str().unwrap().starts_with("ws://") }, "{o}");
    let (_, cookies) = send("GET", &format!("/profiles/{id}/cookies"), Value::Null).await;
    assert!(cookies.to_string().contains("\"7\""), "{cookies}");
    assert_eq!(send("GET", "/profiles?open=true", Value::Null).await.1.as_array().unwrap().len(), 1);
    send("POST", "/profiles/close", json!({"profileIds": [id]})).await;
    wait("os dois avisos", || calls.lock().unwrap().len() == 2).await;
    let told = calls.lock().unwrap().clone();
    assert!(told[0]["event"] == "open" && told[0]["group"] == "Lojas" && told[0]["ws"].is_string() == (engine != "firefox") && told[1]["event"] == "close");
    assert_eq!(send("DELETE", &format!("/profiles/{id}"), Value::Null).await.0, 400, "apagou sem permissão");
    e.app.save_settings(Settings { remote_delete: true, ..e.app.store.settings().unwrap() }).await.unwrap();
    assert_eq!(send("DELETE", &format!("/profiles/{id}"), Value::Null).await.0, 200);
    // A porta estava ocupada ao abrir o app: mexer em outro ajuste não desliga a API, e quem precisa dela tenta de novo.
    e.app.save_settings(Settings { api_enabled: false, ..e.app.store.settings().unwrap() }).await.unwrap();
    assert!(http.get(format!("http://127.0.0.1:{port}/profiles")).send().await.is_err());
    e.app.store.edit_settings(|s| { s.api_enabled = true; Ok(()) }).unwrap();
    let taken = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let s = e.app.save_settings(Settings { remote_delete: false, ..e.app.store.settings().unwrap() }).await.unwrap();
    assert!(s.api_enabled && e.app.store.settings().unwrap().api_enabled);
    assert!(e.app.ensure_api().await.is_err() && e.app.store.settings().unwrap().api_enabled);
    drop(taken);
    e.app.ensure_api().await.unwrap();
    assert_eq!(send("GET", "/profiles", Value::Null).await.0, 200);
    e.app.save_settings(Settings::default()).await.unwrap();
}

/// Escolha numa lista, janelinha que se fecha sozinha e endereço trocado pela própria página.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn sincroniza_listas_e_enderecos() {
    let e = env().await;
    let mut p = profile(&motor(), "L");
    let at = |path: &str| format!("http://127.0.0.1:{}/{path}", e.port);
    p.start_urls = vec![at("quadros")];
    let ids: Vec<String> = e.app.create_profiles(p, 2).unwrap().into_iter().map(|p| p.id).collect();
    e.app.open_many(&ids, Some(layout::Arrange::default()), OpenWith::default()).await.unwrap();
    let s: Vec<Arc<Session>> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    let sid = s[0].active_page().await.unwrap().session_id;
    for x in &s { until(x, "document.readyState==='complete' && !!document.querySelector('#perto')?.contentDocument?.querySelector('#fundo')").await; }
    // Sem teclado, a única forma de a escolha chegar às outras é o valor da lista.
    let options = SyncOptions { keyboard: false, ..Default::default() };
    e.app.save_settings(Settings { sync: options, ..e.app.store.settings().unwrap() }).await.unwrap();
    e.app.start_sync(&ids[0], &ids).await.unwrap();
    for frame in ["#perto", "iframe[name=longe]", "#perto >> iframe"] {
        let list = format!("{frame} >> #op");
        let place = s[0].reach(&sid, &list).await.unwrap();
        // Com o foco na lista, a tecla escolhe sem abri-la.
        s[0].emulate_focus(FocusBy::Typing, &sid, true).unwrap();
        s[0].act(&place, "focus(false, '')").await.unwrap();
        for t in ["rawKeyDown", "keyUp"] {
            s[0].cdp.call("Input.dispatchKeyEvent", json!({"type": t, "key": "ArrowDown", "code": "ArrowDown", "windowsVirtualKeyCode": 40}), Some(&place.sid)).await.unwrap();
        }
        let mut got = Value::Null;
        for _ in 0..50 {
            let follower = s[1].active_page().await.unwrap().session_id;
            let place = s[1].reach(&follower, &list).await.unwrap();
            got = s[1].act(&place, "read('')").await.unwrap();
            if got == json!(["dois"]) { break; }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert_eq!(got, json!(["dois"]), "{list} não chegou à outra janela");
    }

    // Cada janela abre e fecha a própria janelinha; repetir o fechamento fecharia a aba errada.
    let popup = "document.body.insertAdjacentHTML('afterbegin','<button id=mini onclick=\"const w=open(`/item/mini`,`m`,`width=300,height=300`);setTimeout(()=>w.close(),1200)\">mini</button>')";
    for x in &s { js(x, popup).await; }
    let (before, now) = (s[1].pages(), |x: &Session| x.pages().iter().map(|p| p.target_id.clone()).collect::<Vec<_>>());
    mouse(&s[0], "#mini").await;
    for x in &s { tab(x, "/item/mini").await; }
    for x in &s { wait("a janelinha fechar", || x.pages().len() == 1).await; }
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert_eq!(now(&s[1]), [before[0].target_id.clone()], "a outra janela perdeu a aba principal");

    // A pessoa digita um endereço, e a página depois troca o próprio endereço, como um mapa.
    s[0].cdp.call("Page.navigate", json!({"url": at("campos"), "transitionType": "typed"}), Some(&sid)).await.unwrap();
    until(&s[0], "document.title==='campos'").await;
    until(&s[1], "document.title==='campos' && document.readyState==='complete'").await;
    js(&s[1], "window.marca=1").await;
    for i in 0..3 {
        js(&s[0], &format!("history.replaceState(null,'','?zoom={i}')")).await;
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    assert_eq!(js(&s[1], "window.marca").await, 1, "a outra janela recarregou");
    e.app.close_all().await;
}

/// Uma tecla de atalho cuja soltura se perdeu não fica valendo nos cliques seguintes.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn tecla_presa_nao_contamina_o_clique() {
    let e = env().await;
    let mut p = profile(&motor(), "Teclas");
    p.start_urls = vec![format!("http://127.0.0.1:{}/", e.port)];
    let id = e.app.create_profiles(p, 1).unwrap().remove(0).id;
    let s = e.app.open(&id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && !!document.querySelector('#campo')").await;
    js(&s, "window.vistos=[];addEventListener('mousedown',e=>vistos.push(e.shiftKey,e.ctrlKey))").await;
    let sid = s.active_page().await.unwrap().session_id;
    for (key, code, n, m) in [("Shift", "ShiftLeft", 16, 8), ("Control", "ControlLeft", 17, 10)] {
        s.cdp.call("Input.dispatchKeyEvent", json!({"type": "rawKeyDown", "key": key, "code": code, "windowsVirtualKeyCode": n, "modifiers": m}), Some(&sid)).await.unwrap();
    }
    mouse(&s, "#campo").await;
    keys(&s, "aB").await;
    assert_eq!(js(&s, "[...vistos, document.querySelector('#campo').value]").await, json!([false, false, "aB"]));
    // Como num Alt+Tab: o texto que vem depois não pode virar atalho.
    s.cdp.call("Input.dispatchKeyEvent", json!({"type": "rawKeyDown", "key": "Alt", "code": "AltLeft", "windowsVirtualKeyCode": 18, "modifiers": 1}), Some(&sid)).await.unwrap();
    keys(&s, "cd").await;
    assert_eq!(js(&s, "document.querySelector('#campo').value").await, "aBcd");
    e.app.close_all().await;
}

/// O clique vale para o mesmo botão, mesmo que noutra janela ele esteja em outro lugar, fora da tela, num quadro ou
/// numa página que ainda não abriu.
async fn clicks_follow_the_element(engines: [&str; 3]) {
    let e = env().await;
    let url = |p: &str| format!("http://127.0.0.1:{}{p}", e.port);
    let ids: Vec<String> = engines.iter().map(|m| e.app.create_profiles(Profile { start_urls: vec![url("/")], ..profile(m, m) }, 1).unwrap().remove(0).id).collect();
    e.app.open_many(&ids, Some(layout::Arrange::default()), OpenWith::default()).await.unwrap();
    let s: Vec<Arc<Session>> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    for x in &s { until(x, "document.readyState==='complete' && !!document.querySelector('#botao')").await; }
    js(&s[1], "botao.style.top='230px'").await;
    js(&s[2], "botao.style.top='2400px'").await;
    e.app.start_sync(&ids[0], &ids).await.unwrap();
    let text = "document.querySelector('#botao').textContent";
    mouse(&s[0], "#botao").await;
    for x in &s { until(x, &format!("{text}==='clicado 1'")).await; }
    // Onde não há botão nenhum, vale a posição.
    for x in &s { js(x, "scrollTo(0,0);addEventListener('mousedown',e=>window.foi=[Math.round(e.clientX/innerWidth*100),Math.round(e.clientY/innerHeight*100)]);1").await; }
    let sid = s[0].active_page().await.unwrap().session_id;
    for t in ["mousePressed", "mouseReleased"] { s[0].cdp.call("Input.dispatchMouseEvent", json!({"type": t, "x": 400, "y": 200, "button": "left", "clickCount": 1}), Some(&sid)).await.unwrap(); }
    let want = until(&s[0], "window.foi").await;
    for x in &s[1..] {
        let got = until(x, "window.foi").await;
        assert!((0..2).all(|i| (got[i].as_i64().unwrap() - want[i].as_i64().unwrap()).abs() <= 1), "{got} em vez de {want}");
    }

    // Uma janela mais lenta: o clique espera a página nova em vez de cair na antiga.
    let slow = s[1].active_page().await.unwrap().session_id;
    let going = { let (s, slow, to) = (s[1].clone(), slow.clone(), url("/devagar")); tokio::spawn(async move { s.cdp.call("Page.navigate", json!({"url": to}), Some(&slow)).await }) };
    tokio::time::sleep(Duration::from_millis(500)).await;
    mouse(&s[0], "#botao").await;
    until(&s[2], &format!("{text}==='clicado 2'")).await;
    until(&s[1], &format!("location.pathname==='/devagar' && {text}==='clicado 1'")).await;
    let _ = going.await;

    // Dentro de quadros, do mesmo site e de outro.
    e.app.pause_sync(Some(true)).await;
    e.app.navigate(&ids, &url("/quadros"), false).await.unwrap();
    for x in &s { until(x, "location.pathname==='/quadros' && document.readyState==='complete' && document.querySelectorAll('iframe').length===2").await; }
    js(&s[1], "document.body.insertAdjacentHTML('afterbegin','<div style=height:170px></div>')").await;
    js(&s[2], "document.body.insertAdjacentHTML('afterbegin','<div style=height:1700px></div>')").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    e.app.pause_sync(Some(false)).await;
    for (at, name) in [("#perto >> #b", "perto"), ("iframe[name=longe] >> #b", "longe"), ("#perto >> iframe >> #b", "fundo"), ("meu-campo >> button", "sombra")] {
        let sid = s[0].active_page().await.unwrap().session_id;
        let place = s[0].reach(&sid, at).await.unwrap();
        let p = s[0].act(&place, "aim()").await.unwrap();
        let place = s[0].reach(&sid, at).await.unwrap();
        for t in ["mouseMoved", "mousePressed", "mouseReleased"] {
            let (x, y) = place.out(p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap());
            let event = json!({"type": t, "x": x, "y": y, "button": if t == "mouseMoved" { "none" } else { "left" }, "clickCount": 1});
            s[0].cdp.call("Input.dispatchMouseEvent", event, Some(&place.mouse)).await.unwrap();
        }
        for (x, engine) in s.iter().zip(engines) {
            let mut got = json!(null);
            for _ in 0..40 {
                let sid = x.active_page().await.unwrap().session_id;
                let place = x.reach(&sid, at).await.unwrap();
                got = x.act(&place, "read('')").await.unwrap()[0].clone();
                if got.as_str().is_some_and(|t| t.starts_with("clicado") || t == "foi") { break; }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
            assert!(got.as_str().is_some_and(|t| t == format!("clicado {name}") || t == "foi"), "{engine}, {at}: {got}");
        }
    }
    e.app.close_all().await;
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn clique_no_mesmo_elemento() { clicks_follow_the_element(["brave", "edge", "chrome"]).await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn clique_no_mesmo_elemento_com_firefox() { clicks_follow_the_element(["brave", "firefox", "firefox"]).await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn clique_no_mesmo_elemento_do_firefox() { clicks_follow_the_element(["firefox", "brave", "firefox"]).await }

/// As portas UDP que o navegador e os processos dele abrem em 7 segundos, olhadas de fora: ele não anota no registro as que usa para achar aparelhos.
fn udp_ports(root: u32) -> tokio::task::JoinHandle<std::collections::BTreeSet<(u16, u32)>> {
    tokio::task::spawn_blocking(move || {
        // Uma porta nossa, para provar que a leitura enxerga.
        let ours = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
        let mine = (ours.local_addr().unwrap().port(), std::process::id());
        let mut open = std::collections::BTreeSet::new();
        for turn in 0..28 {
            let born = born_from(root);
            assert!(!born.is_empty(), "os processos do navegador não foram achados");
            let tree: Vec<u32> = [root, std::process::id()].into_iter().chain(born).collect();
            for kind in ["UDP", "UDPv6"] {
                let out = std::process::Command::new("netstat").args(["-ano", "-p", kind]).output().unwrap();
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    let f: Vec<&str> = line.split_whitespace().collect();
                    if f.len() == 4 && f[3].parse().is_ok_and(|p| tree.contains(&p)) {
                        let Some(port) = f[1].rsplit(':').next().and_then(|n| n.parse::<u16>().ok()) else { continue };
                        if open.insert((port, f[3].parse().unwrap())) { println!("{kind} {} aberta por {} na volta {turn}; o navegador é {root}", f[1], f[3]); }
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        assert!(open.remove(&mine), "o netstat não mostrou nem a nossa porta: {open:?}");
        open
    })
}

/// O que um site pode fazer pela parte de chamadas: procurar o servidor da chamada, o outro lado e um aparelho da casa.
/// Ela não pergunta ao navegador como o resto da página, e já escapou do proxy.
const CALL: &str = "(async()=>{const c=new RTCPeerConnection({iceServers:[{urls:'stun:estun.exemplo.test:3478'},{urls:'turn:turno.exemplo.test:3478?transport=tcp',username:'a',credential:'b'}]}),o=new RTCPeerConnection();
    c.createDataChannel('x');await c.setLocalDescription(await c.createOffer());await o.setRemoteDescription(c.localDescription);await o.setLocalDescription(await o.createAnswer());await c.setRemoteDescription(o.localDescription);
    for(const h of ['aparelho-da-casa.local','chamada.exemplo.test'])await c.addIceCandidate({candidate:`candidate:1 1 udp 2113937151 ${h} 54321 typ host`,sdpMid:'0',sdpMLineIndex:0}).catch(()=>0);self.chamada=[c,o];return 1})()";

/// O proxy de teste, já conferido, com o nome `px`.
fn save_px(e: &Env, port: u16) {
    let check = ProxyCheck { ok: true, ip: "1.1.1.1".into(), country_code: "BR".into(), timezone: "America/Sao_Paulo".into(), checked_at: now(), ..Default::default() };
    e.app.store.save_proxy(&Proxy { id: "px".into(), name: "px".into(), host: "127.0.0.1".into(), port, username: "ana".into(), password: "123".into(), last_check: Some(check), ..Default::default() }).unwrap();
}

/// O que impede a procura de nomes faz o navegador pôr um aviso na primeira aba, e o app a troca: nenhuma fica mais baixa que a outra.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn perfil_com_proxy_abre_sem_aviso() {
    // O Firefox não recebe a opção, e o motor leve não tem janela.
    if matches!(&*motor(), "firefox" | "leve") { return; }
    let e = env().await;
    let (port, _log) = fake_proxy(e.port).await;
    save_px(&e, port);
    for urls in [vec!["http://site.test/a", "http://site.test/b"], vec![]] {
        let mut focus = vec![];
        for proxied in [false, true] {
            if !proxied && !urls.is_empty() { continue; }
            let p = Profile { proxy_id: proxied.then(|| "px".into()), start_urls: urls.iter().map(|u| u.to_string()).collect(), ..profile(&motor(), "Aviso") };
            let p = e.app.create_profiles(p, 1).unwrap().remove(0);
            let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
            wait("as abas", || s.pages().len() == urls.len().max(1) && s.pages().iter().all(|p| urls.is_empty() || p.url.contains("site.test"))).await;
            tokio::time::sleep(Duration::from_millis(500)).await;
            focus.push(js(&s, "document.hasFocus()").await);
            let mut heights = vec![];
            // Uma aba a mais, que nunca tem o aviso, serve de medida.
            s.open_tab("about:blank", json!({})).await.unwrap();
            for page in s.pages() {
                s.cdp.call("Target.activateTarget", json!({"targetId": page.target_id}), None).await.unwrap();
                tokio::time::sleep(Duration::from_millis(500)).await;
                let m = s.cdp.call("Page.getLayoutMetrics", json!({}), Some(&page.session_id)).await.unwrap();
                heights.push(m["cssLayoutViewport"]["clientHeight"].as_i64().unwrap());
            }
            println!("{} com {} sites, proxy {proxied}: {heights:?}, cursor na página: {focus:?}", motor(), urls.len());
            assert!(!proxied || heights.len() == urls.len().max(1) + 1 && heights.iter().all(|h| *h == heights[0]), "{heights:?}");
            e.app.close_all().await;
        }
        // Sem site para abrir, o cursor fica na barra de endereço, como num perfil sem proxy.
        assert!(focus.iter().all(|f| *f == focus[0]), "a troca da aba tirou o cursor do lugar: {focus:?}");
    }
}

/// Com proxy, a primeira aba é trocada enquanto o som é desligado: o perfil mudo não pode acabar com som.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn perfil_mudo_com_proxy_abre_mudo() {
    if motor() == "leve" { return; }
    let e = env().await;
    let (port, _log) = fake_proxy(e.port).await;
    save_px(&e, port);
    let p = Profile { proxy_id: Some("px".into()), start_urls: vec!["http://site.test/ritmo".into()], mute: true, ..profile(&motor(), "Mudo") };
    let p = e.app.create_profiles(p, 1).unwrap().remove(0);
    for turn in 0..3 {
        let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
        wait("a página", || s.pages().iter().any(|p| p.url.ends_with("ritmo"))).await;
        assert_eq!(quiet_tabs(&s).await.get("ritmo"), Some(&true), "volta {turn}");
        assert!(e.app.running().iter().flat_map(|r| &r.pages).any(|p| p.url.ends_with("ritmo") && p.muted), "o app não sabe que está mudo");
        e.app.close_all().await;
    }
}

/// Uma VPN que a pessoa ligou num perfil com proxy continua funcionando, embora o navegador precise achar o servidor dela sozinho.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn vpn_ligada_num_perfil_com_proxy_continua_abrindo_sites() {
    if matches!(&*motor(), "firefox" | "leve") { return; }
    let e = env().await;
    let (port, _log) = fake_proxy(e.port).await;
    save_px(&e, port);
    // Fora do endereço que o app sempre deixa passar, como o de uma VPN de verdade.
    let l = tokio::net::TcpListener::bind("127.0.0.2:0").await.unwrap();
    let vpn = l.local_addr().unwrap().port();
    tokio::spawn(async move {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        while let Ok((mut c, _)) = l.accept().await {
            tokio::spawn(async move {
                let _ = c.read(&mut [0; 4096]).await;
                let _ = c.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 24\r\nConnection: close\r\n\r\n<title>pela vpn</title>\r\n").await;
            });
        }
    });
    let ext = e.dir.join("vpn");
    std::fs::create_dir_all(&ext).unwrap();
    std::fs::write(ext.join("manifest.json"), r#"{"manifest_version":3,"name":"VPN","version":"1.0","permissions":["proxy"],"background":{"service_worker":"f.js"}}"#).unwrap();
    std::fs::write(ext.join("f.js"), format!("chrome.proxy.settings.set({{value:{{mode:'fixed_servers',rules:{{singleProxy:{{scheme:'http',host:'127.0.0.2',port:{vpn}}}}}}}}})")).unwrap();
    let ext = colmeia_core::extensions::install_from_path(&e.app.store, &ext).unwrap();
    let p = Profile { proxy_id: Some("px".into()), extension_ids: vec![ext.id], ..profile(&motor(), "VPN") };
    let p = e.app.create_profiles(p, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    let begun = std::time::Instant::now();
    loop {
        let page = s.pages().remove(0);
        s.go(&page.session_id, "http://site.test/").unwrap();
        tokio::time::sleep(Duration::from_millis(700)).await;
        if js(&s, "document.title").await == "pela vpn" { break; }
        assert!(begun.elapsed() < Duration::from_secs(20), "nenhum site abre com a VPN ligada");
    }
}

/// O navegador que se reinicia por conta própria deixaria outro no lugar: sem a identidade do perfil, fora do app e gravando nos mesmos dados.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn navegador_que_se_reinicia_nao_escapa() {
    // O motor leve não tem de onde pedir.
    if motor() == "leve" { return; }
    let e = env().await;
    let p = Profile { start_urls: vec![format!("http://127.0.0.1:{}/", e.port)], ..profile(&motor(), "Reinicia") };
    let p = e.app.create_profiles(p, 1).unwrap().remove(0);
    let mut events = e.app.subscribe();
    for _ in 0..2 {
        let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
        until(&s, "!!document.querySelector('#campo')").await;
        let (root, begun) = (s.pid, std::time::Instant::now());
        if motor() == "firefox" {
            let tab = s.open_tab("about:profiles", json!({})).await.unwrap();
            wait("a página de perfis", || s.pages().iter().any(|p| p.target_id == tab)).await;
            let sid = s.pages().into_iter().find(|p| p.target_id == tab).unwrap().session_id;
            for _ in 0..100 {
                if s.cdp.eval(&sid, "(()=>{const b=document.getElementById('restart-button');if(b)setTimeout(()=>b.click(),100);return !!b})()").await.is_ok_and(|v| v == true) { break; }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        } else {
            let page = if motor() == "edge" { "edge://restart" } else { "chrome://restart" };
            let _ = s.cdp.call("Target.createTarget", json!({"url": page}), None).await;
        }
        tokio::time::timeout(Duration::from_secs(40), s.gone()).await.expect("o navegador não se reiniciou");
        println!("{}: fechado {:.1} s depois", motor(), begun.elapsed().as_secs_f32());
        // Os de apoio do que saiu primeiro podem levar um instante a mais.
        wait("tudo fechar", || born_from(root).is_empty()).await;
        assert!(e.app.session(&p.id).is_none());
        let mut told = false;
        while let Ok(x) = events.try_recv() { told |= x.kind == "notice" && x.payload["text"].as_str().is_some_and(|t| t.contains("Reinicia: o navegador ia se reiniciar") && t.contains("abra-o de novo")); }
        assert!(told, "a pessoa não ficou sabendo");
    }
}

/// Nenhum nome de site é procurado por este computador quando há proxy.
async fn names_stay_in_proxy(engine: &str) {
    let e = env().await;
    let (port, _log) = fake_proxy(e.port).await;
    let check = ProxyCheck { ok: true, ip: "1.1.1.1".into(), country_code: "BR".into(), timezone: "America/Sao_Paulo".into(), checked_at: now(), ..Default::default() };
    e.app.store.save_proxy(&Proxy { id: "px".into(), name: "px".into(), host: "127.0.0.1".into(), port, username: "ana".into(), password: "123".into(), last_check: Some(check), ..Default::default() }).unwrap();
    // A primeira volta, sem proxy, prova que uma procura apareceria.
    for proxied in [false, true] {
        let log = e.dir.join(format!("rede-{proxied}.json"));
        let mut p = profile(engine, "DNS");
        p.proxy_id = proxied.then(|| "px".into());
        p.start_urls = vec![if proxied { "http://site.test/".into() } else { format!("http://127.0.0.1:{}/", e.port) }];
        p.launch_args = vec![format!("--log-net-log={}", log.display())];
        let p = e.app.create_profiles(p, 1).unwrap().remove(0);
        let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
        until(&s, "document.readyState==='complete' && !!document.querySelector('#campo')").await;
        // Dicas que o navegador costuma adiantar por conta própria.
        js(&s, "for(const [r,h] of [['dns-prefetch','antes'],['preconnect','conecta'],['prefetch','busca']]){const l=document.createElement('link');l.rel=r;l.href=`https://${h}.exemplo.test/`;document.head.append(l)}").await;
        js(&s, "Promise.allSettled([fetch('https://direto.exemplo.test/',{mode:'no-cors'}),new Promise(r=>{const w=new WebSocket('wss://socket.exemplo.test/');w.onerror=w.onopen=r})]).then(()=>1)").await;
        assert_eq!(js(&s, CALL).await, 1);
        // Um endereço que não vai ao proxy e não abre: a página de erro poderia testar o DNS deste computador.
        // No motor leve, que não tem janela, a aba nova passaria a ser a da frente.
        let calling = s.active_page().await.unwrap().session_id;
        s.open_tab("http://127.0.0.2:18999/", json!({"background": true})).await.unwrap();
        tokio::time::sleep(Duration::from_secs(3)).await;
        // Um endereço deste computador na chamada mostraria ao site a rede de verdade.
        let own = s.cdp.eval(&calling, "chamada[0].localDescription.sdp.split('\\n').filter(l=>l.startsWith('a=candidate')&&!l.includes(' relay ')).length").await.unwrap();
        assert!((own == 0) == proxied, "{engine}, proxy {proxied}: {own} endereços na chamada");
        e.app.close_all().await;
        let text = std::fs::read_to_string(&log).unwrap();
        let kinds = text.split("\"logEventTypes\"").nth(1).unwrap();
        let code = |name: &str| kinds.split(&format!("\"{name}\":")).nth(1).and_then(|t| t.chars().take_while(char::is_ascii_digit).collect::<String>().parse::<u64>().ok());
        let events: Vec<Value> = text.lines().filter_map(|l| serde_json::from_str(l.trim_end_matches(',')).ok()).collect();
        // O do motor leve, que não tem janela nem serviços próprios, passa pouco de 300.
        assert!(events.len() > 300 && text.trim_end().ends_with('}'), "o registro não foi lido até o fim: {} eventos", events.len());
        // Só o trabalho que chega ao sistema ou a um servidor de nomes conta como procura.
        let mut asked = vec![];
        for kind in ["HOST_RESOLVER_MANAGER_JOB", "HOST_RESOLVER_SYSTEM_TASK", "HOST_RESOLVER_DNS_TASK", "DNS_TRANSACTION"].into_iter().filter_map(code) {
            asked.extend(events.iter().filter(|v| v["type"] == kind).map(Value::to_string));
        }
        println!("{engine}, proxy {proxied}: {} linhas no registro, {} procuras", text.lines().count(), asked.len());
        assert!(text.contains("direto.exemplo.test"), "o registro não tem a visita");
        assert!(asked.is_empty() == proxied, "{engine} procurou por fora do proxy:\n{}", asked.join("\n"));
        // O servidor da chamada continua sendo alcançado, com o nome entregue ao proxy.
        assert!(!proxied || text.contains("CONNECT turno.exemplo.test:3478"), "{engine} não chegou ao servidor da chamada");
        // Nem a internet nem um aparelho da casa.
        let dials = code("TCP_CONNECT_ATTEMPT").expect("o registro mudou de nomes");
        let direct: Vec<_> = events.iter().filter(|v| v["type"] == dials).filter_map(|v| v["params"]["address"].as_str()?.parse::<std::net::SocketAddr>().ok())
            .filter(|a| !a.ip().is_loopback()).collect();
        println!("{engine}, proxy {proxied}: {} ligações diretas", direct.len());
        assert!(!proxied || direct.is_empty(), "{engine} falou com alguém por fora do proxy: {direct:?}");
        // O teste do DNS seguro nem sempre cai dentro da visita, por isso conta também a intenção de fazê-lo.
        assert!(!proxied || !text.contains("dns-query{?dns}"), "{engine} ia testar o DNS seguro por fora do proxy");
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn dns_brave() { names_stay_in_proxy("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn dns_edge() { names_stay_in_proxy("edge").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn dns_chrome() { names_stay_in_proxy("chrome").await }

/// Uma página que oferece transmitir a tela não faz o navegador perguntar por TVs e Chromecast na rede da casa.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn nao_procura_aparelhos_na_rede() {
    let (e, firefox) = (env().await, motor() == "firefox");
    let mut p = profile(&motor(), "Rede");
    p.start_urls = vec![format!("http://127.0.0.1:{}/", e.port)];
    let p = e.app.create_profiles(p, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && !!document.querySelector('#campo')").await;
    let watch = udp_ports(s.pid);
    let asked = js(&s, "(async()=>{const soon=p=>Promise.race([p,new Promise(r=>setTimeout(r,3000,'sem resposta'))]);const v=document.createElement('video');v.src='/som.mp4';document.body.append(v);
        // Pedir a transmissão com um clique começa a procura mesmo num navegador que o firewall não conhece.
        if(typeof PresentationRequest!=='undefined')soon(new PresentationRequest('https://tela.test/').start().catch(()=>0));
        return {tela:typeof PresentationRequest==='undefined'?null:await soon(new PresentationRequest('https://tela.test/').getAvailability().then(a=>'há aparelho: '+a.value,e=>e.name)),
            video:v.remote?await soon(v.remote.watchAvailability(()=>{}).then(()=>'vigia',e=>e.name)):null,
            }})()").await;
    // O site recebe a mesma resposta de uma casa sem TV: o perfil não se destaca por isto.
    if !firefox { assert_eq!((&asked["tela"], &asked["video"]), (&json!("há aparelho: false"), &json!("vigia")), "{asked}"); }
    let mut open = watch.await.unwrap();
    e.app.close_all().await;
    // A procura sai do processo principal; as portas do processo de rede são de sites e de nomes. A 5353 é onde os aparelhos respondem.
    open.retain(|(port, pid)| *port == 5353 || !firefox && *pid == s.pid);
    assert!(open.is_empty(), "{} procurou aparelhos na rede, pelas portas {open:?}", motor());
}

/// O Firefox anota as procuras em outro registro.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn dns_firefox() {
    let e = env().await;
    let (port, _log) = fake_proxy(e.port).await;
    let check = ProxyCheck { ok: true, ip: "1.1.1.1".into(), country_code: "BR".into(), timezone: "America/Sao_Paulo".into(), checked_at: now(), ..Default::default() };
    e.app.store.save_proxy(&Proxy { id: "px".into(), name: "px".into(), host: "127.0.0.1".into(), port, username: "ana".into(), password: "123".into(), last_check: Some(check), ..Default::default() }).unwrap();
    // Uma extensão pode pedir um nome direto ao navegador, sem visitar site nenhum.
    let ext = e.dir.join("nomes");
    std::fs::create_dir_all(&ext).unwrap();
    std::fs::write(ext.join("manifest.json"), r#"{"manifest_version":2,"name":"Nomes","version":"1.0","permissions":["dns"],"background":{"scripts":["f.js"]}}"#).unwrap();
    std::fs::write(ext.join("f.js"), "browser.dns.resolve('extensao.exemplo.test',['canonical_name']).catch(()=>0)").unwrap();
    let ext = colmeia_core::extensions::install_from_path(&e.app.store, &ext).unwrap();
    for proxied in [false, true] {
        let log = e.dir.join(format!("rede-{proxied}"));
        let mut p = profile("firefox", "DNS");
        p.extension_ids = vec![ext.id.clone()];
        p.proxy_id = proxied.then(|| "px".into());
        p.start_urls = vec![if proxied { "http://site.test/".into() } else { format!("http://127.0.0.1:{}/", e.port) }];
        p.launch_args = vec!["--MOZ_LOG=nsHostResolver:5,nsHttp:3".into(), format!("--MOZ_LOG_FILE={}", log.display())];
        let p = e.app.create_profiles(p, 1).unwrap().remove(0);
        let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
        until(&s, "document.readyState==='complete' && !!document.querySelector('#campo')").await;
        js(&s, "for(const [r,h] of [['dns-prefetch','antes'],['preconnect','conecta'],['prefetch','busca']]){const l=document.createElement('link');l.rel=r;l.href=`https://${h}.exemplo.test/`;document.head.append(l)}").await;
        js(&s, "Promise.allSettled([fetch('https://direto.exemplo.test/',{mode:'no-cors'}),new Promise(r=>{const w=new WebSocket('wss://socket.exemplo.test/');w.onerror=w.onopen=r})]).then(()=>1)").await;
        tokio::time::sleep(Duration::from_secs(3)).await;
        // O que roda no próprio computador continua abrindo pelo nome.
        let sid = s.pages()[0].session_id.clone();
        s.cdp.call("Page.navigate", json!({"url": format!("http://localhost:{}/jogo", e.port)}), Some(&sid)).await.unwrap();
        until(&s, "location.hostname==='localhost' && !!window.n").await;
        e.app.close_all().await;
        let files: Vec<_> = std::fs::read_dir(&*e.dir).unwrap().flatten().filter(|f| f.file_name().to_string_lossy().starts_with(&format!("rede-{proxied}"))).collect();
        let text: String = files.iter().map(|f| String::from_utf8_lossy(&std::fs::read(f.path()).unwrap()).into_owned()).collect();
        // Só conta o que chega às filas que perguntam ao Windows; recusado antes disso, nada sai do computador.
        let asked: Vec<&str> = text.lines().filter(|l| l.contains("DNS Resolver #")).collect();
        println!("firefox, proxy {proxied}: {} linhas no registro, {} procuras", text.lines().count(), asked.len());
        assert!(text.contains("direto.exemplo.test"), "o registro não tem a visita");
        assert!(asked.is_empty() == proxied, "o Firefox procurou por fora do proxy:\n{}", asked.join("\n"));
        assert!(proxied || asked.iter().any(|l| l.contains("extensao.exemplo.test")), "a extensão não pediu o nome");
    }
}

/// Janela anônima não entra nas abas salvas, e uma extensão trocada sem mudar a versão vale na próxima abertura.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn anonimas_e_extensao_trocada() {
    let e = env().await;
    let ext = e.dir.join("ext");
    std::fs::create_dir_all(&ext).unwrap();
    std::fs::write(ext.join("manifest.json"), r#"{"manifest_version":3,"name":"Marca","version":"1.0","content_scripts":[{"matches":["http://127.0.0.1/*"],"js":["c.js"],"run_at":"document_start"}]}"#).unwrap();
    let install = |text: &str| {
        std::fs::write(ext.join("c.js"), format!("document.documentElement.dataset.ext='{text}'")).unwrap();
        colmeia_core::extensions::install_from_path(&e.app.store, &ext).unwrap();
    };
    install("antes");
    let mut p = profile(&motor(), "Anônima");
    p.start_urls = vec![format!("http://127.0.0.1:{}/inicio", e.port)];
    let id = e.app.create_profiles(p, 1).unwrap().remove(0).id;
    let s = e.app.open(&id, OpenWith::default()).await.unwrap();
    until(&s, "document.documentElement.dataset.ext==='antes'").await;
    if motor() != "firefox" {
        let c = s.cdp.call("Target.createBrowserContext", json!({}), None).await.unwrap();
        s.cdp.call("Target.createTarget", json!({"url": format!("http://127.0.0.1:{}/escondida", e.port), "browserContextId": c["browserContextId"], "newWindow": true}), None).await.unwrap();
        tab(&s, "/escondida").await;
    }
    e.app.close_all().await;
    let saved: Vec<String> = serde_json::from_slice(&colmeia_core::secret::read_file(&e.app.store.profile_dir(&id).join("tabs.bin")).unwrap()).unwrap();
    assert!(saved.len() == 1 && saved[0].ends_with("/inicio"), "{saved:?}");

    install("depois");
    let s = e.app.open(&id, OpenWith::default()).await.unwrap();
    until(&s, "document.documentElement.dataset.ext==='depois'").await;
    e.app.close_all().await;
}

/// O painel lado a lado mostra também as abas de trás, e elas não podem perceber.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "abre um navegador de verdade"]
async fn fotografa_abas_escondidas() {
    let e = env().await;
    let (at, engine) = (|x: &str| format!("http://127.0.0.1:{}/{x}", e.port), motor());
    let p = e.app.create_profiles(Profile { start_urls: vec![at(""), at("campos"), at("loja")], ..profile(&engine, "Fotos") }, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    for _ in 0..150 {
        if s.pages().len() == 3 && s.pages().iter().all(|p| !p.title.is_empty()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let front = s.active_page().await.unwrap().target_id;
    let all: Vec<String> = s.pages().into_iter().map(|p| p.target_id).collect();
    // A primeira foto de uma aba nunca vista faz o navegador montar a página; o que conta é o depois.
    e.app.photos(Some(&all), 480).await;
    for page in s.pages() {
        let watch = "window.log=[];for(const e of ['resize','focus','blur','visibilitychange','scroll'])addEventListener(e,()=>log.push(e),true);1";
        s.cdp.eval(&page.session_id, watch).await.unwrap();
    }
    let mut before = vec![];
    for turn in 0..6 {
        let photos = e.app.photos(Some(&all), 480).await;
        assert_eq!(photos.len(), 3);
        for x in &photos {
            assert_eq!(x.front, x.target_id == front);
            assert!(x.image.as_ref().is_some_and(|i| i.starts_with("/9j/")), "volta {turn}: sem a imagem de {}", x.target_id);
        }
        before = photos;
    }
    for page in s.pages() {
        s.cdp.eval(&page.session_id, "document.body.innerHTML='';document.documentElement.style.background='rgb(255,0,0)';1").await.unwrap();
    }
    let after = e.app.photos(Some(&all), 480).await;
    for x in &after {
        assert!(before.iter().any(|b| b.target_id == x.target_id && b.image != x.image), "a foto não acompanhou a página");
    }
    for page in s.pages() {
        let seen = s.cdp.eval(&page.session_id, "JSON.stringify([log.filter(x=>x!=='scroll'),document.visibilityState])").await.unwrap();
        let state = if page.target_id == front { "visible" } else { "hidden" };
        assert_eq!(seen.as_str().unwrap(), format!("[[],\"{state}\"]"), "{} percebeu a foto", page.url);
    }
    assert_eq!(s.active_page().await.unwrap().target_id, front, "a aba da frente mudou");
    e.app.close_all().await;
}

/// Se o processo roda no modo econômico do Windows.
fn saves_power(pid: u32) -> bool {
    use windows::Win32::{Foundation::CloseHandle, System::Threading::*};
    let mut state = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ..Default::default() };
    // SAFETY: `state` tem o tamanho informado, e o handle é fechado uma única vez.
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).unwrap();
        GetProcessInformation(h, ProcessPowerThrottling, &mut state as *mut _ as _, size_of_val(&state) as u32).unwrap();
        let _ = CloseHandle(h);
    }
    state.StateMask & PROCESS_POWER_THROTTLING_EXECUTION_SPEED != 0
}

/// Modo eco: o limite vale para a página, o iframe de outro site e o worker, muda na hora e não deixa rastro.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "abre um navegador de verdade"]
async fn eco_limita_os_quadros() {
    let e = env().await;
    let (at, engine) = (|x: &str| format!("http://127.0.0.1:{}/{x}", e.port), motor());
    let p = e.app.create_profiles(Profile { start_urls: vec![at("ritmo"), at("campos")], eco: true, eco_fps: 20, keep_alive: true, ..profile(&engine, "Eco") }, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    for _ in 0..50 {
        if s.pages().len() == 2 && s.pages().iter().any(|p| p.title == "Ritmo") {
            break;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    let game = s.pages().into_iter().find(|p| p.url.ends_with("/ritmo")).expect("a aba do jogo");
    e.app.show_page(&p.id, &game.target_id).await.unwrap();
    // Quadros por segundo da página, que guardou a função ao começar, do iframe e do worker.
    let rates = || async {
        tokio::time::sleep(Duration::from_millis(700)).await;
        let v = s.cdp.eval(&game.session_id, "(async()=>{const a=[...counts()],t=performance.now();await new Promise(r=>setTimeout(r,2000));return JSON.stringify(counts().map((x,i)=>Math.round((x-a[i])*1000/(performance.now()-t))))})()").await.unwrap();
        serde_json::from_str::<Vec<u32>>(v.as_str().unwrap()).unwrap()
    };
    let near = |v: &[u32], n: u32| v.iter().all(|x| x.abs_diff(n) <= 2);
    let r = rates().await;
    println!("{engine} perfil a 20: {r:?}");
    // No Firefox, o controle não alcança os workers.
    let covered = if s.cdp.is_firefox() { 3 } else { 4 };
    assert!(near(&r[..covered], 20), "perfil a 20: {r:?}");
    // A página recebe tudo como do navegador: cancelar, erro numa função e os textos das funções.
    let page = s.cdp.eval(&game.session_id, "(async()=>{const r=[];const id=requestAnimationFrame(()=>r.push('cancelado'));cancelAnimationFrame(id);addEventListener('error',(e)=>{r.push(e.message);e.preventDefault()},{once:true});requestAnimationFrame(()=>{throw new Error('meu erro')});await new Promise(k=>requestAnimationFrame(t=>{r.push(typeof t);k()}));try{requestAnimationFrame(1)}catch(e){r.push(e.name)}r.push(typeof id,requestAnimationFrame.name,requestAnimationFrame.length,/native code/.test(requestAnimationFrame),Object.getOwnPropertySymbols(window).length);return JSON.stringify(r)})()").await.unwrap();
    assert!(page.as_str().unwrap().contains("meu erro\",\"number\",\"TypeError\",\"number\",\"requestAnimationFrame\",1,true,0]") && !page.to_string().contains("cancelado"), "{page}");
    assert!(saves_power(s.pid), "o Windows não está poupando o navegador");
    e.app.eco_tab(&p.id, &game.target_id, Some(8)).await.unwrap();
    let r = rates().await;
    println!("{engine} aba a 8: {r:?}");
    assert!(near(&r[..covered], 8), "aba a 8: {r:?}");
    assert_eq!(s.pages().iter().filter(|p| p.own_eco.is_some()).count(), 1);
    // Uma página guardada na memória pelo navegador volta com o limite de agora, e não com o de quando saiu.
    s.cdp.eval(&game.session_id, "location.href='/campos';1").await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    e.app.eco_tab(&p.id, &game.target_id, Some(25)).await.unwrap();
    s.cdp.eval(&game.session_id, "history.back();1").await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let r = rates().await;
    println!("{engine} de volta pelo histórico, a 25: {r:?}");
    assert!(near(&r[..covered], 25), "de volta pelo histórico: {r:?}");
    // Sair bem na hora em que um quadro ia ser desenhado não pode parar a animação para sempre.
    for turn in 0..12 {
        tokio::time::sleep(Duration::from_millis(turn * 7 % 40)).await;
        s.cdp.eval(&game.session_id, "location.href='/campos';1").await.unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
        s.cdp.eval(&game.session_id, "history.back();1").await.unwrap();
        tokio::time::sleep(Duration::from_millis(400)).await;
    }
    let r = rates().await;
    println!("{engine} depois de várias voltas, a 25: {r:?}");
    assert!(near(&r[..covered], 25), "depois de várias voltas: {r:?}");
    e.app.eco_tab(&p.id, &game.target_id, Some(8)).await.unwrap();
    // O limite próprio acompanha a aba em outra página e acaba quando o perfil muda.
    s.cdp.eval(&game.session_id, "location.reload();1").await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let r = rates().await;
    println!("{engine} depois de recarregar: {r:?}");
    assert!(near(&r[..covered], 8), "aba recarregada: {r:?}");
    let mut events = e.app.subscribe();
    e.app.patch_profiles(std::slice::from_ref(&p.id), json!({"ecoFps": 12}).as_object().unwrap()).unwrap();
    // O aviso já saiu: esperar por ele deixaria passar por este o de uma aba qualquer. Sem ele, a tela seguia com o limite antigo.
    assert!(std::iter::from_fn(|| events.try_recv().ok()).any(|e| e.kind == "sessions"), "a tela não soube do limite novo");
    let r = rates().await;
    println!("{engine} perfil a 12: {r:?}");
    assert!(near(&r[..covered], 12) && s.pages().iter().all(|p| p.own_eco.is_none()), "perfil a 12: {r:?}");
    e.app.eco_tab(&p.id, &game.target_id, Some(0)).await.unwrap();
    let r = rates().await;
    println!("{engine} aba sem eco: {r:?}");
    assert!(r[..covered].iter().all(|x| *x > 40), "aba sem eco: {r:?}");
    // Escolher para o perfil o mesmo limite que ele já tinha também vale para a aba.
    e.app.patch_profiles(std::slice::from_ref(&p.id), json!({"eco": true, "ecoFps": 12}).as_object().unwrap()).unwrap();
    assert!(s.pages().iter().all(|p| p.own_eco.is_none()), "a aba ficou de fora do que foi pedido para o perfil");
    e.app.patch_profiles(std::slice::from_ref(&p.id), json!({"eco": false}).as_object().unwrap()).unwrap();
    s.cdp.eval(&game.session_id, "location.reload();1").await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    let r = rates().await;
    println!("{engine} desligado: {r:?}");
    assert!(r.iter().all(|x| *x > 40), "desligado: {r:?}");
    assert!(!saves_power(s.pid), "o Windows continua poupando o navegador");
    e.app.close_all().await;
}

/// O navegador guarda a página na memória ao sair dela e a devolve como estava. Preparar de novo o que já estava
/// preparado somaria o ruído duas vezes, e o site veria a identidade mudar.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn identidade_nao_muda_ao_voltar_no_historico() {
    let e = env().await;
    let page = |x: &str| format!("http://127.0.0.1:{}/{x}", e.port);
    let fingerprint = Fingerprint { seed: 4321, canvas_noise: true, ..Default::default() };
    for eco in [false, true] {
        let p = e.app.create_profiles(Profile { start_urls: vec![page("marcas")], fingerprint: fingerprint.clone(), eco, eco_fps: 20, ..profile(&motor(), "Volta") }, 1).unwrap().remove(0);
        let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
        until(&s, "document.readyState==='complete' && typeof marks==='function'").await;
        tokio::time::sleep(Duration::from_secs(1)).await;
        let sid = s.active_page().await.unwrap().session_id;
        let marks = || async { s.cdp.eval(&sid, "marks().then(JSON.stringify)").await.unwrap().as_str().unwrap().to_string() };
        let before = marks().await;
        for turn in 0..2 {
            s.cdp.eval(&sid, "window.kept=1;location.href='/campos';1").await.unwrap();
            tokio::time::sleep(Duration::from_millis(1500)).await;
            assert!(s.pages()[0].url.ends_with("/campos"));
            s.cdp.eval(&sid, "history.back();1").await.unwrap();
            tokio::time::sleep(Duration::from_millis(1500)).await;
            assert!(s.pages()[0].url.ends_with("/marcas"), "o app ficou com o endereço antigo: {}", s.pages()[0].url);
            assert_eq!(s.cdp.eval(&sid, "window.kept").await.unwrap(), 1, "a página foi carregada de novo, e não devolvida");
            let after = marks().await;
            println!("{} eco={eco} volta {turn}: {before} -> {after}", motor());
            assert_eq!(before, after, "a identidade mudou");
        }
        e.app.close_all().await;
    }
}

/// O motor leve entra no lugar do motor do perfil só para uma tarefa: os logins vão e voltam, e nada aparece na tela.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn motor_leve_nas_tarefas() {
    let e = env().await;
    let engine = e.app.store.added_engines().unwrap().into_iter().find(|x| x.kind == EngineKind::Light).expect("defina LEVE");
    let site = format!("http://127.0.0.1:{}", e.port);
    let mut p = profile(&motor(), "Tarefa");
    p.start_urls = vec![format!("{site}/")];
    let ids: Vec<String> = e.app.create_profiles(p, 3).unwrap().into_iter().map(|p| p.id).collect();
    let id = &ids[0];
    let s = e.app.open(id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && location.port!==''").await;
    js(&s, "document.cookie='login=normal; max-age=99999'; document.cookie='some=1'").await;
    e.app.close_all().await;

    let light = || OpenWith { light: true, ..Default::default() };
    let s = e.app.open(id, light()).await.unwrap();
    until(&s, "document.cookie.includes('login=normal') && document.cookie.includes('some=1')").await;
    assert!(s.headless && s.window().is_none() && e.app.store.profile_dir(id).join("data-light").exists());
    // Ele não toca som nem tem o que esconder: esconder tudo não é um erro.
    e.app.hide_all(true).await.unwrap();
    e.app.hide_all(false).await.unwrap();
    assert!(e.app.running().iter().flat_map(|r| &r.pages).all(|p| p.muted));
    let target = s.pages()[0].target_id.clone();
    assert!(e.app.mute_tab(id, &target, true).await.is_ok() && e.app.mute_tab(id, &target, false).await.unwrap_err().to_string().contains("não toca som"));
    js(&s, "document.cookie='login=leve; max-age=99999'; document.cookie='some=; max-age=0'").await;
    e.app.close_all().await;
    let s = e.app.open(id, OpenWith::default()).await.unwrap();
    until(&s, "document.cookie.includes('login=leve') && !document.cookie.includes('some=1')").await;
    assert_eq!(e.app.store.profile(id).unwrap().engine_id.as_deref(), Some(motor().as_str()), "o perfil trocou de motor");
    e.app.close_all().await;

    // Um roteiro em três perfis, por um agendamento.
    let steps = json!([
        {"type": "goto", "url": format!("{site}/loja")}, {"type": "click", "selector": "texto=Próxima"}, {"type": "screenshot"},
        {"type": "eval", "code": "return [document.title, document.cookie].join('|')", "name": "visto"},
    ]);
    let script = e.app.save_script(Script { name: "Leve".into(), steps: serde_json::from_value(steps).unwrap(), ..Default::default() }).unwrap();
    let options = RunOptions { profile_ids: ids.clone(), at_once: 3, close_after: true, light: true, ..Default::default() };
    let when = When::Every { minutes: 1 };
    e.app.save_schedule(Schedule { script_id: script.id.clone(), when, enabled: true, options: options.clone(), ..Default::default() }).unwrap();
    e.app.fire_due(chrono::Local::now() + chrono::Duration::minutes(2)).unwrap();
    let engines: std::collections::HashSet<bool> = { wait("os três abrirem", || e.app.running().len() == 3).await; e.app.running().iter().map(|r| r.headless).collect() };
    assert_eq!(engines, [true].into());
    let run = finished(&e.app).await;
    for (i, p) in run.profiles.iter().enumerate() {
        assert_eq!((p.status.as_str(), p.message.as_str()), ("done", ""), "{p:?}");
        assert!(p.data["visto"].as_str().unwrap().starts_with(if i == 0 { "Loja 2|login=leve" } else { "Loja 2|" }), "{p:?}");
    }
    assert_eq!(walk(Path::new(&run.results_dir), "png"), 3);
    wait("fecharem", || e.app.running().is_empty()).await;

    // Sem ele no computador, a pessoa fica sabendo antes de qualquer coisa abrir.
    e.app.store.delete_engine(&engine.id).unwrap();
    for error in [e.app.run_script(&script.id, options, RunBy::Person).unwrap_err(), e.app.open(id, light()).await.err().unwrap()] {
        assert!(error.to_string().contains("baixe em Motores"), "{error:#}");
    }
}

fn walk(dir: &Path, ext: &str) -> usize {
    std::fs::read_dir(dir).unwrap().flatten().map(|e| if e.path().is_dir() { walk(&e.path(), ext) } else { usize::from(e.path().extension().is_some_and(|x| x == ext)) }).sum()
}

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn abertura_leve() { opens_as_asked("leve").await }

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn dns_leve() { names_stay_in_proxy("leve").await }

/// Baixa 124 MB do Google: é o que acontece com um motor que veio no backup e não está no computador.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn baixa_o_motor_leve() {
    let e = env().await;
    let (version, url) = colmeia_core::engines::light_version().await.unwrap();
    println!("{version} {url}");
    let id = format!("leve-{version}");
    e.app.store.save_engine(&Engine { id: id.clone(), name: "Motor leve".into(), kind: EngineKind::Light, path: r"X:\nada.exe".into(), version: version.clone(), origin: "downloaded".into() }).unwrap();
    let mut events = e.app.subscribe();
    e.app.fetch_missing_engines().await;
    let mut seen = vec![];
    while let Ok(x) = events.try_recv() { seen.push((x.kind, x.payload)); }
    assert!(seen.iter().any(|(k, p)| k == "download" && p["percent"] == 100 && p["version"] == json!(id)), "sem progresso");
    assert!(seen.iter().any(|(k, p)| k == "notice" && p["ok"] == true), "{seen:?}");
    let engine = colmeia_core::engines::light(&e.app.store).unwrap();
    assert!(engine.id == id && Path::new(&engine.path).starts_with(e.dir.join("engines")));
    let made = e.app.create_profiles(profile(&motor(), "Leve"), 1).unwrap().remove(0);
    let s = e.app.open(&made.id, OpenWith { light: true, ..Default::default() }).await.unwrap();
    assert_eq!(js(&s, "1+1").await, 2);
    e.app.close_all().await;
    colmeia_core::engines::remove(&e.app.store, &id).await.unwrap();
    assert!(!e.dir.join("engines").join(&id).exists());
}

/// Um quadro de outro site nasce parado, à espera da identidade. Com o eco em uso, ele já ficou parado para sempre.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn quadros_de_outro_site_carregam_com_o_eco() {
    let e = env().await;
    e.app.change_settings(&json!({"autoEco": true, "autoEcoFps": 6})).await.unwrap();
    let at = |n: usize| format!("http://127.0.0.1:{}/ritmo?{n}", e.port);
    let p = e.app.create_profiles(Profile { start_urls: (0..4).map(at).collect(), ..profile(&motor(), "Quadros") }, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith { headless: true, ..Default::default() }).await.unwrap();
    wait("as quatro abas", || s.pages().iter().filter(|p| p.url.contains("/ritmo?")).count() == 4).await;
    let mut stuck = vec![];
    for round in 1..=25 {
        for (i, page) in s.pages().iter().enumerate() {
            let there = at(round * 10 + i);
            s.cdp.eval(&page.session_id, &format!("location.href='{there}';1")).await.unwrap();
        }
        for (i, page) in s.pages().iter().enumerate() {
            let there = at(round * 10 + i);
            // Pronta só quando todos os quadros terminaram; o contador é o do quadro de outro site.
            let look = format!("location.href==='{there}' && document.readyState==='complete' && counts()[2]>=0");
            let begun = std::time::Instant::now();
            while s.cdp.eval(&page.session_id, &look).await.unwrap_or_default() != json!(true) {
                if begun.elapsed() > Duration::from_secs(15) { stuck.push((round, i)); break; }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        }
    }
    assert!(stuck.is_empty(), "quadros parados (volta, aba): {stuck:?}");
    e.app.close_all().await;
}

/// Eco automático: quem sai da frente cai para poucos quadros e volta na hora; quem a pessoa quer rodando não cai.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn eco_automatico() {
    let (e, engine) = (env().await, motor());
    let base = Profile { start_urls: vec![format!("http://127.0.0.1:{}/ritmo", e.port)], ..profile(&engine, "Auto") };
    let ids: Vec<String> = e.app.create_profiles(base, 2).unwrap().into_iter().map(|p| p.id).collect();
    let mut open = vec![];
    for id in &ids {
        let s = e.app.open(id, OpenWith::default()).await.unwrap();
        until(&s, "document.readyState==='complete' && !!window.counts").await;
        open.push(s);
    }
    e.app.arrange(&ids, &Default::default()).await.unwrap();
    let covered = if open[0].cdp.is_firefox() { 3 } else { 4 };
    // O menor e o maior ritmo entre a página, os quadros e o worker de cada janela.
    let rates = || async {
        tokio::time::sleep(Duration::from_millis(900)).await;
        let mut out = vec![];
        for r in futures_util::future::join_all(open.iter().map(|s| js(s, "(async()=>{const a=[...counts()],t=performance.now();await new Promise(r=>setTimeout(r,1500));return counts().map((x,i)=>Math.round((x-a[i])*1000/(performance.now()-t)))})()"))).await {
            let v: Vec<u64> = r.as_array().unwrap()[..covered].iter().map(|x| x.as_u64().unwrap()).collect();
            out.push((*v.iter().min().unwrap(), *v.iter().max().unwrap()));
        }
        out
    };
    let free = |r: (u64, u64)| r.0 > 40;
    let at = |r: (u64, u64), n: u64| r.0 + 2 >= n && r.1 <= n + 2;
    let (none, now) = (0, Duration::ZERO);
    let resting = |app: &colmeia_core::app::App| -> Vec<(u32, bool)> { ids.iter().map(|id| app.running().into_iter().find(|r| r.profile_id == *id).map(|r| (r.pages[0].eco, r.pages[0].resting)).unwrap()).collect() };

    // Desligado, sair da frente não muda nada.
    e.app.rest_behind(none, now).await;
    let r = rates().await;
    println!("{engine} desligado: {r:?}");
    assert!(free(r[0]) && free(r[1]) && resting(&e.app) == [(0, false); 2]);

    e.app.change_settings(&json!({"autoEco": true, "autoEcoFps": 6})).await.unwrap();
    // Uma saída rápida não conta.
    e.app.rest_behind(none, Duration::from_secs(60)).await;
    assert_eq!(resting(&e.app), [(0, false); 2]);
    // Estas páginas guardaram a função de desenhar antes de ele ser ligado: só obedecem depois de recarregadas.
    for s in &open { js(s, "location.reload()").await; }
    tokio::time::sleep(Duration::from_secs(2)).await;
    e.app.rest_behind(open[0].pid, now).await;
    let r = rates().await;
    println!("{engine} a primeira na frente: {r:?}");
    assert!(free(r[0]) && at(r[1], 6) && resting(&e.app) == [(0, false), (6, true)], "{r:?}");
    assert!(!saves_power(open[0].pid) && saves_power(open[1].pid), "o Windows não acompanhou");
    // Um perfil aberto já com ele ligado obedece sem recarregar.
    let late = e.app.create_profiles(Profile { start_urls: vec![format!("http://127.0.0.1:{}/ritmo", e.port)], ..profile(&engine, "Depois") }, 1).unwrap().remove(0);
    let s = e.app.open(&late.id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && counts()[3]>60").await;
    e.app.rest_behind(open[0].pid, now).await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    let v = js(&s, "(async()=>{const a=[...counts()];await new Promise(r=>setTimeout(r,2000));return counts().map((x,i)=>(x-a[i])/2)})()").await;
    println!("{engine} aberto depois: {v}");
    assert!(v.as_array().unwrap()[..covered].iter().all(|x| (4.0..=8.0).contains(&x.as_f64().unwrap())), "{v}");
    s.close().await;
    // Troca de janela.
    e.app.rest_behind(open[1].pid, now).await;
    let r = rates().await;
    println!("{engine} a segunda na frente: {r:?}");
    assert!(at(r[0], 6) && free(r[1]), "{r:?}");
    assert!(saves_power(open[0].pid) && !saves_power(open[1].pid), "o Windows não acompanhou");
    // Uma página nova aberta fora da frente já nasce limitada.
    js(&open[0], "location.reload()").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert!(at(rates().await[0], 6));

    // A escolha da pessoa vale mais: um limite menor continua, e a aba sem eco não cai.
    let tab = |i: usize| open[i].pages()[0].target_id.clone();
    e.app.eco_tab(&ids[0], &tab(0), Some(3)).await.unwrap();
    e.app.eco_tab(&ids[1], &tab(1), Some(0)).await.unwrap();
    e.app.rest_behind(none, now).await;
    let r = rates().await;
    println!("{engine} escolhas da pessoa: {r:?}");
    assert!(at(r[0], 3) && free(r[1]) && resting(&e.app) == [(3, false), (0, false)], "{r:?}");
    for (i, id) in ids.iter().enumerate() { e.app.eco_tab(id, &tab(i), None).await.unwrap(); }
    // Mantida ativa e em automação também não.
    e.app.patch_profiles(&ids[..1], json!({"keepAlive": true}).as_object().unwrap()).unwrap();
    let working = open[1].automate();
    e.app.rest_behind(none, now).await;
    let r = rates().await;
    println!("{engine} ativa e em roteiro: {r:?}");
    assert!(free(r[0]) && free(r[1]) && resting(&e.app) == [(0, false); 2], "{r:?}");
    drop(working);
    e.app.patch_profiles(&ids[..1], json!({"keepAlive": false}).as_object().unwrap()).unwrap();
    e.app.start_sync(&ids[0], &ids).await.unwrap();
    e.app.rest_behind(none, now).await;
    assert_eq!(resting(&e.app), [(0, false); 2], "uma janela do sincronizador descansou");
    e.app.stop_sync().await;
    e.app.rest_behind(none, now).await;
    assert_eq!(resting(&e.app), [(6, true); 2]);

    e.app.change_settings(&json!({"autoEco": false})).await.unwrap();
    e.app.rest_behind(none, now).await;
    let r = rates().await;
    println!("{engine} desligado de novo: {r:?}");
    assert!(free(r[0]) && free(r[1]) && !saves_power(open[0].pid), "{r:?}");
    e.app.close_all().await;
}

/// Faz o papel da janela do app.
fn host_window() -> isize {
    use windows::{core::w, Win32::{Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::WindowsAndMessaging::*}};
    unsafe extern "system" fn answer(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        // SAFETY: repassa o que o Windows mandou.
        unsafe { DefWindowProcW(h, m, w, l) }
    }
    let (tx, rx) = std::sync::mpsc::channel();
    // SAFETY: a janela e as mensagens dela ficam nesta linha de execução.
    std::thread::spawn(move || unsafe {
        let i = GetModuleHandleW(None).unwrap();
        let c = WNDCLASSW { lpfnWndProc: Some(answer), hInstance: i.into(), lpszClassName: w!("colmeia-teste"), ..Default::default() };
        RegisterClassW(&c);
        let h = CreateWindowExW(Default::default(), w!("colmeia-teste"), w!("app"), WS_OVERLAPPEDWINDOW | WS_VISIBLE, 60, 40, 1300, 900, None, None, Some(i.into()), None).unwrap();
        tx.send(h.0 as isize).unwrap();
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    });
    rx.recv().unwrap()
}

/// O jogo aparece dentro do app sem as barras do navegador, acompanha a janela dele e volta a ser uma janela comum no fim.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn modo_jogos() {
    use colmeia_core::{games::Tile, layout::Rect};
    use windows::Win32::{Foundation::*, Graphics::Gdi::*, UI::WindowsAndMessaging::*};
    let (e, engine) = (env().await, motor());
    let url = format!("http://127.0.0.1:{}/jogo", e.port);
    let ids: Vec<String> = e.app.create_profiles(Profile { start_urls: vec![url.clone()], ..profile(&engine, "Jogo") }, 2).unwrap().into_iter().map(|p| p.id).collect();
    let (a, b) = tokio::join!(e.app.open(&ids[0], OpenWith::default()), e.app.open(&ids[1], OpenWith::default()));
    let open = [a.unwrap(), b.unwrap()];
    for s in &open { until(s, "document.readyState==='complete' && !!window.n").await; }
    let fox = open[0].cdp.is_firefox();
    let host = host_window();
    let tab = |i: usize| open[i].pages()[0].target_id.clone();
    let tile = |i: usize, t: &str, r: (i32, i32, i32, i32)| Tile { profile_id: ids[i].clone(), target_id: t.into(), spot: Rect { x: r.0, y: r.1, w: r.2, h: r.3 } };
    // O que se vê da janela, na tela: o lugar dela com o recorte.
    let seen = |w: isize| unsafe {
        let (mut r, mut c) = (RECT::default(), RECT::default());
        GetWindowRect(HWND(w as _), &mut r).unwrap();
        let cut = CreateRectRgn(0, 0, 0, 0);
        if GetWindowRgn(HWND(w as _), cut).0 == 0 { return (r.left, r.top, r.right - r.left, r.bottom - r.top); }
        GetRgnBox(cut, &mut c);
        let _ = DeleteObject(cut.into());
        (r.left + c.left, r.top + c.top, c.right - c.left, c.bottom - c.top)
    };
    let origin = || unsafe { let mut p = POINT::default(); let _ = ClientToScreen(HWND(host as _), &mut p); (p.x, p.y) };
    let on = |r: (i32, i32, i32, i32)| { let o = origin(); (o.0 + r.0, o.1 + r.1, r.2, r.3) };
    let size = "[Math.round(innerWidth*devicePixelRatio),Math.round(innerHeight*devicePixelRatio)]";
    let page = |s: Arc<Session>, t: String| async move { let sid = s.pages().into_iter().find(|p| p.target_id == t).unwrap().session_id; s.cdp.eval(&sid, size).await.unwrap() };
    let windows: Vec<isize> = open.iter().map(|s| s.window().unwrap()).collect();
    let before: Vec<_> = windows.iter().map(|w| (seen(*w), unsafe { GetWindowLongPtrW(HWND(*w as _), GWL_STYLE) })).collect();
    // O Brave disfarça a altura da janela que conta às páginas: quem mede é o teste.
    let bars = |w: isize, inner: Value| i64::from(seen(w).3) - inner[1].as_i64().unwrap();
    let common = bars(windows[0], page(open[0].clone(), tab(0)).await);
    assert!(common > 40, "a janela comum tem barras: {common}");

    // Dois lado a lado. Um estava escondido sozinho, e depois todos: o jogo os traz para dentro do app.
    let (left, right) = ((10, 60, 600, 500), (620, 60, 500, 500));
    e.app.hide_profiles(&ids[..1], true).await;
    e.app.hide_all(true).await.unwrap();
    wait("as janelas sumirem", || open.iter().take(2).all(|s| s.window().is_none())).await;
    let done = e.app.show_games(host, &[tile(0, &tab(0), left), tile(1, &tab(1), right)], true, true).await;
    assert!(done.iter().all(|d| d.error.is_empty()) && done.len() == 2 && !e.app.is_hidden(), "{done:?}");
    tokio::time::sleep(Duration::from_millis(600)).await;
    for (i, r) in [left, right].into_iter().enumerate() {
        assert_eq!(seen(windows[i]), on(r), "{engine} jogo {i}");
        for _ in 0..50 { if page(open[i].clone(), tab(i)).await == json!([r.2, r.3]) { break; } tokio::time::sleep(Duration::from_millis(100)).await; }
        assert_eq!(page(open[i].clone(), tab(i)).await, json!([r.2, r.3]), "{engine}: a página ocupa o espaço todo");
        assert_eq!(js(&open[i], "document.hasFocus()").await, true, "os dois jogos se veem em uso");
    }
    let games = e.app.games();
    assert_eq!(games.iter().map(|g| (g.target_id.clone(), g.covered)).collect::<Vec<_>>(), vec![(tab(0), false), (tab(1), false)]);

    // O app anda, e eles vão junto.
    unsafe { SetWindowPos(HWND(host as _), None, 200, 120, 1200, 800, SWP_NOZORDER | SWP_NOACTIVATE).unwrap() };
    e.app.follow_games();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!((seen(windows[0]), seen(windows[1])), (on(left), on(right)));

    // Outra divisão, e um deles fora da vista: continua rodando.
    let top = (0, 0, 900, 300);
    e.app.show_games(host, &[tile(0, &tab(0), top), tile(1, &tab(1), (0, 0, 0, 0))], true, true).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(seen(windows[0]), on(top));
    assert_eq!(page(open[0].clone(), tab(0)).await, json!([900, 300]));
    let far = seen(windows[1]);
    assert!(far.0 < -5000, "{far:?}");
    let n = js(&open[1], "n.quadros").await.as_i64().unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    assert!(js(&open[1], "n.quadros").await.as_i64().unwrap() - n > 30, "o jogo escondido segue rodando");

    // O sincronizador usava a mesma aba e parou: o jogo continua se vendo em uso.
    let sid = open[1].pages()[0].session_id.clone();
    for on in [true, false] { open[1].emulate_focus(FocusBy::Sync, &sid, on).unwrap(); }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(js(&open[1], "document.hasFocus()").await, true, "{engine}: o jogo perdeu o foco");

    // Quem sai da tela cheia pelo teclado, ou um jogo que pede a tela inteira, continua no lugar dele.
    if !fox {
        let w = open[0].cdp.call("Browser.getWindowForTarget", json!({"targetId": tab(0)}), None).await.unwrap()["windowId"].clone();
        open[0].cdp.call("Browser.setWindowBounds", json!({"windowId": w, "bounds": {"windowState": "normal"}}), None).await.unwrap();
        tokio::time::sleep(Duration::from_millis(500)).await;
        e.app.check_games(true).await;
        tokio::time::sleep(Duration::from_millis(500)).await;
        e.app.check_games(true).await;
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!((seen(windows[0]), page(open[0].clone(), tab(0)).await), (on(top), json!([900, 300])), "{engine}: depois do F11");
    }
    js(&open[0], "document.documentElement.requestFullscreen().then(()=>1,e=>String(e))").await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    for _ in 0..2 { e.app.check_games(true).await; tokio::time::sleep(Duration::from_millis(400)).await; }
    assert_eq!((seen(windows[0]), page(open[0].clone(), tab(0)).await), (on(top), json!([900, 300])), "{engine}: pedindo a tela inteira");
    js(&open[0], "document.exitFullscreen().then(()=>1,()=>1)").await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    for _ in 0..2 { e.app.check_games(true).await; tokio::time::sleep(Duration::from_millis(400)).await; }
    assert_eq!((seen(windows[0]), page(open[0].clone(), tab(0)).await), (on(top), json!([900, 300])), "{engine}: ao sair dela");

    // Um link abre outra aba por cima; dá para voltar.
    open[0].cdp.call("Target.createTarget", json!({"url": format!("http://127.0.0.1:{}/", e.port)}), None).await.unwrap();
    wait("a aba nova", || open[0].pages().len() == 2).await;
    e.app.check_games(true).await;
    assert!(e.app.games()[0].covered, "{engine}: a aba nova cobre o jogo");
    let game = tab(0);
    e.app.uncover_game(&game).await.unwrap();
    e.app.check_games(true).await;
    assert!(!e.app.games()[0].covered);

    // Duas abas do mesmo perfil: a segunda ganha uma janela própria.
    let extra = open[0].pages().into_iter().find(|p| p.target_id != game).unwrap().target_id;
    let (up, down) = ((0, 0, 700, 300), (0, 310, 700, 300));
    let done = e.app.show_games(host, &[tile(0, &game, up), tile(0, &extra, down), tile(1, &tab(1), (710, 0, 480, 610))], true, true).await;
    assert!(done.len() == 1 && done[0].error.is_empty(), "{done:?}");
    assert_eq!(done[0].now == extra, fox, "no Chromium a página recarrega em outra janela");
    // Uma janela nova do Firefox ainda ganha uma borda depois de aberta; o app mede de novo a cada meio segundo.
    for _ in 0..2 { tokio::time::sleep(Duration::from_millis(400)).await; e.app.check_games(true).await; }
    tokio::time::sleep(Duration::from_millis(300)).await;
    for (t, r) in [(&game, up), (&done[0].now, down)] { assert_eq!(page(open[0].clone(), t.clone()).await, json!([r.2, r.3])); }
    let two = layout::windows_of(open[0].pid);
    assert_eq!(two.len(), 2);
    for r in [up, down] { assert!(two.iter().any(|w| seen(*w) == on(r)), "{engine}: cada jogo na sua janela"); }
    assert_eq!(open[0].pages().len(), 2);

    // Outra página do app na tela: ninguém os vê, e nada é devolvido ainda.
    e.app.show_games(host, &[tile(0, &game, up), tile(0, &done[0].now, down), tile(1, &tab(1), right)], false, false).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(windows.iter().all(|w| seen(*w).0 < -5000));

    // Fora da lista, a janela volta a ser como era.
    e.app.show_games(host, &[tile(1, &tab(1), right)], true, true).await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    let near = |a: (i32, i32, i32, i32), b: (i32, i32, i32, i32)| (a.0 - b.0).abs() < 3 && (a.1 - b.1).abs() < 3 && (a.2 - b.2).abs() < 3 && (a.3 - b.3).abs() < 3;
    assert!(near(seen(windows[0]), before[0].0), "{engine}: {:?} {:?}", seen(windows[0]), before[0].0);
    unsafe {
        assert_eq!(GetWindowLongPtrW(HWND(windows[0] as _), GWL_STYLE), before[0].1);
        assert!(GetWindow(HWND(windows[0] as _), GW_OWNER).map_or(true, |o| o.is_invalid()));
    }
    let back = bars(windows[0], page(open[0].clone(), game.clone()).await);
    assert!((back - common).abs() < 3, "{engine}: as barras voltam: {back} {common}");

    // Maximizada antes, maximizada depois.
    unsafe { let _ = ShowWindow(HWND(windows[0] as _), SW_SHOWMAXIMIZED); }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let done = e.app.show_games(host, &[tile(0, &game, up), tile(1, &tab(1), right)], true, true).await;
    assert!(done.iter().all(|d| d.error.is_empty()), "{done:?}");
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!((seen(windows[0]), page(open[0].clone(), game.clone()).await), (on(up), json!([up.2, up.3])), "{engine}: vinda de maximizada");
    e.app.show_games(host, &[tile(1, &tab(1), right)], true, true).await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(unsafe { IsZoomed(HWND(windows[0] as _)) }.as_bool(), "{engine}: volta maximizada");

    // Fechado no meio do jogo, o perfil abre depois no tamanho de antes.
    e.app.close_many(&ids).await;
    e.app.wait_closing().await;
    assert!(e.app.games().is_empty());
    let s = e.app.open(&ids[1], OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete'").await;
    let again = seen(s.window().unwrap());
    println!("{engine} antes {:?} depois {again:?}", before[1].0);
    assert!((again.2 - before[1].0.2).abs() < 30 && (again.3 - before[1].0.3).abs() < 30, "{engine}: {again:?}");
    assert!(bars(s.window().unwrap(), js(&s, size).await) > 40);
    e.app.close_all().await;
}

/// Como o próprio navegador diz que cada aba está: pelo endereço, muda ou não.
async fn quiet_tabs(s: &Arc<Session>) -> std::collections::HashMap<String, bool> {
    let name = |u: &str| u.rsplit('/').next().unwrap_or("").to_string();
    if s.cdp.is_firefox() {
        let mut out = std::collections::HashMap::new();
        for p in s.pages() { out.insert(name(&p.url), s.cdp.call("Colmeia.mute", json!({"on": null}), Some(&p.session_id)).await.unwrap() == true); }
        return out;
    }
    let id = s.cdp.call("Target.createTarget", json!({"url": "chrome://bookmarks/", "background": true}), None).await.unwrap()["targetId"].as_str().unwrap().to_string();
    wait("a página do navegador", || s.pages().iter().any(|p| p.target_id == id)).await;
    let sid = s.pages().into_iter().find(|p| p.target_id == id).unwrap().session_id;
    for _ in 0..40 {
        if s.cdp.eval(&sid, "document.readyState==='complete'&&!!chrome.tabs?.query").await.is_ok_and(|v| v == true) { break; }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let all = s.cdp.eval(&sid, "chrome.tabs.query({}).then(l=>l.map(t=>[t.url,t.mutedInfo.muted]))").await.unwrap();
    s.cdp.call("Target.closeTarget", json!({"targetId": id}), None).await.unwrap();
    wait("ela fechar", || !s.pages().iter().any(|p| p.target_id == id)).await;
    all.as_array().unwrap().iter().filter(|t| t[0].as_str().unwrap().starts_with("http")).map(|t| (name(t[0].as_str().unwrap()), t[1] == true)).collect()
}

/// Silencia por perfil, por aba e deixa só uma tocando, com o silêncio do próprio navegador. A extensão que pede isso não sobra.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn som_por_perfil_e_por_aba() {
    let (e, engine) = (env().await, motor());
    let url = |p: &str| format!("http://127.0.0.1:{}/{p}", e.port);
    let mk = |name: &str, urls: &[&str], mute: bool| e.app.create_profiles(Profile { start_urls: urls.iter().map(|u| url(u)).collect(), mute, ..profile(&engine, name) }, 1).unwrap().remove(0).id;
    let (x, y) = (mk("X", &["jogo", "marcas"], false), mk("Y", &["ritmo"], true));
    let (a, b) = tokio::join!(e.app.open(&x, OpenWith::default()), e.app.open(&y, OpenWith::default()));
    let (a, b) = (a.unwrap(), b.unwrap());
    wait("as abas", || a.pages().iter().filter(|p| p.url.contains("127")).count() == 2 && b.pages().iter().any(|p| p.url.contains("ritmo"))).await;
    let tab = |s: &Arc<Session>, p: &str| s.pages().into_iter().find(|t| t.url.ends_with(p)).unwrap().target_id;
    let told = || -> std::collections::HashMap<String, bool> { e.app.running().into_iter().flat_map(|r| r.pages).map(|p| (p.url.rsplit('/').next().unwrap().to_string(), p.muted)).collect() };
    // O que o navegador diz e o que o app mostra têm de ser a mesma coisa.
    let check = |what: &'static str, want: &'static [(&'static str, bool)]| { let (a, b) = (a.clone(), b.clone()); let told = &told; async move {
        let mut real = quiet_tabs(&a).await;
        real.extend(quiet_tabs(&b).await);
        let want: std::collections::HashMap<String, bool> = want.iter().map(|(k, v)| (k.to_string(), *v)).collect();
        assert_eq!(real, want, "{what}");
        assert_eq!(told(), want, "{what}, no app");
    } };
    check("o perfil salvo sem som já abre mudo", &[("jogo", false), ("marcas", false), ("ritmo", true)]).await;

    let t = std::time::Instant::now();
    e.app.mute_tab(&x, &tab(&a, "jogo"), true).await.unwrap();
    println!("{engine}: silenciar uma aba levou {:?}", t.elapsed());
    check("uma aba só", &[("jogo", true), ("marcas", false), ("ritmo", true)]).await;
    assert_eq!(js(&a, "navigator.webdriver === true").await, false, "silenciar fez o navegador se declarar automatizado");
    e.app.mute_profiles(std::slice::from_ref(&y), false).await.unwrap();
    check("o som do perfil volta sem reabrir", &[("jogo", true), ("marcas", false), ("ritmo", false)]).await;
    assert!(!e.app.store.profile(&y).unwrap().mute);

    // Só um toca. Uma aba nova dos outros nasce muda, e a página muda de endereço sem voltar a tocar.
    e.app.solo_tab(Some(&tab(&b, "ritmo"))).await.unwrap();
    check("só este", &[("jogo", true), ("marcas", true), ("ritmo", false)]).await;
    a.cdp.call("Target.createTarget", json!({"url": url("quadros"), "background": true}), None).await.unwrap();
    wait("a aba nova ficar muda", || told().get("quadros") == Some(&true)).await;
    let m = a.pages().into_iter().find(|p| p.url.ends_with("marcas")).unwrap();
    a.cdp.call("Page.navigate", json!({"url": url("wiki")}), Some(&m.session_id)).await.unwrap();
    wait("o outro endereço", || told().contains_key("wiki")).await;
    check("abas novas e endereços novos", &[("jogo", true), ("wiki", true), ("quadros", true), ("ritmo", false)]).await;
    // Ligar o som de mais uma mantém as outras como estavam.
    e.app.mute_tab(&x, &tab(&a, "quadros"), false).await.unwrap();
    assert_eq!(e.app.solo(), None);
    check("mais uma, além dela", &[("jogo", true), ("wiki", true), ("quadros", false), ("ritmo", false)]).await;
    // Quando a que toca sozinha fecha, as outras voltam ao que eram.
    e.app.mute_profiles(std::slice::from_ref(&x), false).await.unwrap();
    e.app.solo_tab(Some(&tab(&a, "jogo"))).await.unwrap();
    assert!(told()["ritmo"]);
    a.cdp.call("Target.closeTarget", json!({"targetId": tab(&a, "jogo")}), None).await.unwrap();
    wait("ela fechar", || !told().contains_key("jogo")).await;
    e.app.clone().check_all().await;
    check("a que tocava fechou", &[("wiki", false), ("quadros", false), ("ritmo", false)]).await;

    // Sem nada mudo, a extensão saiu. E se o navegador cair com ela dentro, a próxima abertura a tira.
    if engine != "firefox" {
        let names = |s: Arc<Session>| async move {
            let id = s.cdp.call("Target.createTarget", json!({"url": "chrome://extensions/", "background": true}), None).await.unwrap()["targetId"].as_str().unwrap().to_string();
            wait("a página de extensões", || s.pages().iter().any(|p| p.target_id == id)).await;
            let sid = s.pages().into_iter().find(|p| p.target_id == id).unwrap().session_id;
            for _ in 0..40 {
                if s.cdp.eval(&sid, "document.readyState==='complete'&&!!chrome.developerPrivate").await.is_ok_and(|v| v == true) { break; }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            let v = s.cdp.eval(&sid, "chrome.developerPrivate.getExtensionsInfo({includeDisabled:true,includeTerminated:true}).then(l=>l.map(e=>e.name))").await.unwrap();
            s.cdp.call("Target.closeTarget", json!({"targetId": id}), None).await.unwrap();
            v.to_string()
        };
        assert!(!names(b.clone()).await.contains("Colmeia"), "saiu");
        e.app.mute_profiles(std::slice::from_ref(&y), true).await.unwrap();
        let list = names(b.clone()).await;
        assert!(list.contains("Som da Colmeia"), "{list}");
        assert!(std::process::Command::new("taskkill").args(["/f", "/pid", &b.pid.to_string()]).output().unwrap().status.success());
        wait("ele cair", || e.app.session(&y).is_none()).await;
        e.app.wait_closing().await;
        e.app.mute_profiles(std::slice::from_ref(&y), false).await.unwrap();
        let b = e.app.open(&y, OpenWith::default()).await.unwrap();
        wait("a aba", || b.pages().iter().any(|p| p.url.contains("ritmo"))).await;
        let list = names(b.clone()).await;
        assert!(!list.contains("Colmeia"), "sobrou depois da queda: {list}");
    }
    e.app.close_all().await;
}

/// Um atalho some com as janelas e o som de todos; o mesmo devolve tudo, cada uma como estava.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn esconde_tudo() {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::{IsIconic, IsWindowVisible}};
    let (e, engine) = (env().await, motor());
    let base = Profile { start_urls: vec![format!("http://127.0.0.1:{}/jogo", e.port)], ..profile(&engine, "Some") };
    let ids: Vec<String> = e.app.create_profiles(base, 3).unwrap().into_iter().map(|p| p.id).collect();
    let (a, b) = tokio::join!(e.app.open(&ids[0], OpenWith::default()), e.app.open(&ids[1], OpenWith::default()));
    let open = [a.unwrap(), b.unwrap()];
    for s in &open { until(s, "document.readyState==='complete' && !!window.n").await; }
    let w: Vec<isize> = open.iter().map(|s| s.window().unwrap()).collect();
    layout::minimize(w[1]);
    tokio::time::sleep(Duration::from_millis(400)).await;
    let spot = layout::visible_rect(w[0]);
    let seen = |w: isize| unsafe { IsWindowVisible(HWND(w as _)).as_bool() };
    let muted = || e.app.running().iter().flat_map(|r| &r.pages).all(|p| p.muted);
    let mut events = e.app.subscribe();

    e.app.hide_all(true).await.unwrap();
    wait("as janelas sumirem", || !seen(w[0]) && !seen(w[1])).await;
    assert!(e.app.is_hidden() && muted(), "sem som");
    let mut told = false;
    while let Ok(ev) = events.try_recv() { told |= ev.kind == "hidden" && ev.payload["hidden"] == true; }
    assert!(told, "a janela do app é avisada");
    // Um perfil que abre sozinho enquanto isso, como num agendamento, também não aparece.
    // Quem está na tela, a cada instante, enquanto ele abre.
    let (stop, seen_by) = (Arc::new(std::sync::atomic::AtomicBool::new(false)), Arc::new(std::sync::Mutex::new(std::collections::HashMap::<u32, u32>::new())));
    let watcher = std::thread::spawn({
        let (stop, seen_by) = (stop.clone(), seen_by.clone());
        move || while !stop.load(std::sync::atomic::Ordering::Relaxed) {
            for pid in owners_in_view() { *seen_by.lock().unwrap().entry(pid).or_default() += 1; }
            std::thread::sleep(Duration::from_millis(10));
        }
    });
    let began = std::time::Instant::now();
    let c = e.app.open(&ids[2], OpenWith::default()).await.unwrap();
    let took = began.elapsed();
    stop.store(true, std::sync::atomic::Ordering::Relaxed);
    watcher.join().unwrap();
    let flashes = seen_by.lock().unwrap().get(&c.pid).copied().unwrap_or(0);
    println!("{engine}: abriu em {took:?}, à vista em {flashes} de umas {} olhadas", took.as_millis() / 10);
    assert!(flashes < 25, "a janela ficou à vista enquanto abria");
    until(&c, "document.readyState==='complete' && !!window.n").await;
    for _ in 0..3 { e.app.check_all().await; tokio::time::sleep(Duration::from_millis(200)).await; }
    assert!(layout::windows_of(c.pid).is_empty());
    wait("ele ficar mudo", muted).await;

    e.app.hide_all(false).await.unwrap();
    wait("as janelas voltarem", || seen(w[0]) && seen(w[1]) && c.window().is_some_and(seen)).await;
    assert!(unsafe { IsIconic(HWND(w[1] as _)) }.as_bool(), "a minimizada volta minimizada");
    assert_eq!(layout::visible_rect(w[0]), spot);
    assert!(!e.app.running().iter().flat_map(|r| &r.pages).any(|p| p.muted), "o som volta");
    until(&open[0], "document.visibilityState==='visible'").await;
    e.app.close_all().await;
}

/// Os processos com alguma janela de navegador na tela.
fn owners_in_view() -> Vec<u32> {
    use windows::{core::BOOL, Win32::{Foundation::{HWND, LPARAM}, UI::WindowsAndMessaging::{EnumWindows, GetClassNameW, GetWindowThreadProcessId, IsWindowVisible}}};
    unsafe extern "system" fn each(h: HWND, out: LPARAM) -> BOOL {
        unsafe {
            let mut class = [0u16; 64];
            let n = GetClassNameW(h, &mut class) as usize;
            let class = String::from_utf16_lossy(&class[..n]);
            if IsWindowVisible(h).as_bool() && (class.starts_with("Chrome_WidgetWin_") || class == "MozillaWindowClass") {
                let mut pid = 0;
                GetWindowThreadProcessId(h, Some(&mut pid));
                (*(out.0 as *mut Vec<u32>)).push(pid);
            }
        }
        true.into()
    }
    let mut out: Vec<u32> = vec![];
    unsafe { let _ = EnumWindows(Some(each), LPARAM(&mut out as *mut _ as isize)); }
    out.sort_unstable();
    out.dedup();
    out
}

/// Só um perfil sai da vista: os outros ficam, o som dele continua, e tudo que precisa da janela a traz de volta.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn esconde_um() {
    use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::{IsIconic, IsWindowVisible}};
    let (e, engine) = (env().await, motor());
    let url = |p: &str| format!("http://127.0.0.1:{}{p}", e.port);
    let base = Profile { start_urls: vec![url("/")], ..profile(&engine, "Um") };
    let ids: Vec<String> = e.app.create_profiles(base, 2).unwrap().into_iter().map(|p| p.id).collect();
    let (a, b) = tokio::join!(e.app.open(&ids[0], OpenWith::default()), e.app.open(&ids[1], OpenWith::default()));
    let open = [a.unwrap(), b.unwrap()];
    for s in &open { until(s, "document.readyState==='complete' && !!document.querySelector('#botao')").await; }
    let w: Vec<isize> = open.iter().map(|s| s.window().unwrap()).collect();
    layout::place(w[0], layout::Rect { x: 140, y: 80, w: 860, h: 620 }).unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    let spot = layout::visible_rect(w[0]);
    let seen = |w: isize| unsafe { IsWindowVisible(HWND(w as _)).as_bool() };
    let marks = || { let r = e.app.running(); ids.iter().map(|id| r.iter().find(|r| r.profile_id == *id).is_some_and(|r| r.hidden)).collect::<Vec<_>>() };
    let one = std::slice::from_ref(&ids[0]);
    let settle = async || for _ in 0..3 { e.app.check_all().await; tokio::time::sleep(Duration::from_millis(150)).await; };

    e.app.hide_profiles(one, true).await;
    wait("a janela sumir", || !seen(w[0])).await;
    assert!(seen(w[1]) && !e.app.is_hidden());
    assert_eq!(marks(), [true, false]);
    assert!(!e.app.running().iter().flat_map(|r| &r.pages).any(|p| p.muted), "o som continua");
    // Outra janela dele, enquanto isso, também não aparece. No Firefox, só a página abre janelas.
    if !open[0].cdp.is_firefox() {
        open[0].cdp.call("Target.createTarget", json!({"url": url("/nova"), "newWindow": true}), None).await.unwrap();
        let new = tab(&open[0], "/nova").await;
        settle().await;
        assert!(layout::windows_of(open[0].pid).is_empty(), "{:?}", layout::windows_of(open[0].pid));
        open[0].cdp.call("Target.closeTarget", json!({"targetId": new.target_id}), None).await.unwrap();
        wait("a outra janela fechar", || open[0].pages().len() == 1).await;
    }
    // A janela de escolher arquivo vai e volta com ele.
    if !open[0].cdp.is_firefox() {
        e.app.hide_profiles(one, false).await;
        let sid = open[0].active_page().await.unwrap().session_id;
        let ask = "(()=>{const i=document.createElement('input');i.type='file';document.body.append(i);i.showPicker()})()";
        open[0].cdp.call("Runtime.evaluate", json!({"expression": ask, "userGesture": true}), Some(&sid)).await.unwrap();
        let mut dialog = 0;
        wait("a janela de arquivos abrir", || { dialog = layout::owned_by(&[w[0]]).first().copied().unwrap_or(0); dialog != 0 }).await;
        e.app.hide_profiles(one, true).await;
        wait("a de arquivos sumir junto", || !seen(w[0]) && !seen(dialog)).await;
        settle().await;
        e.app.hide_profiles(one, false).await;
        wait("a de arquivos voltar junto", || seen(w[0]) && seen(dialog)).await;
        unsafe { windows::Win32::UI::WindowsAndMessaging::PostMessageW(Some(HWND(dialog as _)), windows::Win32::UI::WindowsAndMessaging::WM_CLOSE, Default::default(), Default::default()).unwrap(); }
        wait("a de arquivos fechar", || !seen(dialog)).await;
        e.app.hide_profiles(one, true).await;
        wait("a janela sumir de novo", || !seen(w[0])).await;
    }
    // A miniatura continua, e organizar ou minimizar não mexem nele.
    let photo = e.app.photos(None, 480).await.into_iter().find(|p| p.profile_id == ids[0]).unwrap();
    assert!(photo.image.is_some_and(|i| i.len() > 500), "sem miniatura escondido");
    assert_eq!(e.app.arrange(&ids, &layout::Arrange::default()).await.unwrap(), 1);
    e.app.windows(one, "minimize").await.unwrap();
    settle().await;
    assert!(!seen(w[0]) && seen(w[1]));
    // O conjunto guarda o lugar dele mesmo assim.
    let kit = e.app.save_kit(None, "Fora da vista", &ids).unwrap();
    let kept = kit.seats[0].spot.expect("o lugar se perdeu");
    let was = spot.unwrap();
    assert!([kept.x - was.x, kept.y - was.y, kept.w - was.w, kept.h - was.h].iter().all(|d| d.abs() <= 2), "{kept:?} em vez de {was:?}");

    // Esconder tudo e devolver deixa cada um como estava.
    e.app.hide_all(true).await.unwrap();
    wait("a outra sumir", || !seen(w[1])).await;
    e.app.hide_all(false).await.unwrap();
    wait("a outra voltar", || seen(w[1])).await;
    settle().await;
    assert!(!seen(w[0]) && marks()[0], "quem estava escondido sozinho continua");

    // Escondido, ele ainda acompanha o sincronizador, que no fim ou ao sair dele não deixa a página se dizendo em uso.
    let hidden = open[0].active_page().await.unwrap().session_id;
    assert!(!open[0].emulates_focus(&hidden));
    e.app.start_sync(&ids[1], &ids).await.unwrap();
    mouse(&open[1], "#botao").await;
    for s in &open { until(s, "document.querySelector('#botao').textContent==='clicado 1'").await; }
    assert!(open[0].emulates_focus(&hidden));
    e.app.sync_member(&ids[0], false).await.unwrap();
    assert!(!open[0].emulates_focus(&hidden), "fora do sincronizador");
    e.app.sync_member(&ids[0], true).await.unwrap();
    mouse(&open[1], "#botao").await;
    for s in &open { until(s, "document.querySelector('#botao').textContent==='clicado 2'").await; }
    assert!(open[0].emulates_focus(&hidden));
    e.app.stop_sync().await;
    assert!(!open[0].emulates_focus(&hidden), "sincronizador parado");

    // Comandar é com a janela à vista.
    e.app.start_sync(&ids[0], &ids).await.unwrap();
    assert!(seen(w[0]) && !marks()[0]);
    e.app.stop_sync().await;
    e.app.hide_profiles(one, true).await;
    wait("sumir outra vez", || !seen(w[0])).await;

    // Mostrar traz para a frente, no mesmo lugar.
    e.app.windows(one, "focus").await.unwrap();
    assert!(seen(w[0]), "volta antes de responder");
    assert_eq!((marks()[0], layout::visible_rect(w[0])), (false, spot));
    until(&open[0], "document.visibilityState==='visible'").await;

    // Mostrar uma aba dele também o traz; e a minimizada volta minimizada.
    e.app.hide_profiles(one, true).await;
    wait("sumir de novo", || !seen(w[0])).await;
    e.app.navigate(one, &url("/nova"), true).await.unwrap();
    let new = tab(&open[0], "/nova").await;
    e.app.show_page(&ids[0], &new.target_id).await.unwrap();
    assert!(seen(w[0]) && !marks()[0]);
    layout::minimize(w[0]);
    tokio::time::sleep(Duration::from_millis(300)).await;
    e.app.hide_profiles(one, true).await;
    wait("a minimizada sumir", || !seen(w[0])).await;
    e.app.hide_profiles(one, false).await;
    assert!(seen(w[0]) && unsafe { IsIconic(HWND(w[0] as _)) }.as_bool());

    // Fechado escondido, abre à vista.
    e.app.hide_profiles(one, true).await;
    wait("sumir para fechar", || !seen(w[0])).await;
    e.app.close_many(one).await;
    e.app.wait_closing().await;
    let again = e.app.open(&ids[0], OpenWith::default()).await.unwrap();
    wait("ele abrir à vista", || again.window().is_some_and(seen)).await;
    settle().await;
    assert!(again.window().is_some_and(seen) && !marks()[0]);
    e.app.close_all().await;
}

/// Salva quem está aberto e onde, e um clique abre tudo de novo nos mesmos lugares.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn conjuntos() {
    use colmeia_core::layout::Rect;
    let (e, engine) = (env().await, motor());
    let base = Profile { start_urls: vec![format!("http://127.0.0.1:{}/jogo", e.port)], ..profile(&engine, "Junto") };
    let ids: Vec<String> = e.app.create_profiles(base, 3).unwrap().into_iter().map(|p| p.id).collect();
    let (a, b) = tokio::join!(e.app.open(&ids[0], OpenWith::default()), e.app.open(&ids[1], OpenWith::default()));
    let open = [a.unwrap(), b.unwrap()];
    let spots = [Rect { x: 120, y: 90, w: 820, h: 610 }, Rect { x: 980, y: 140, w: 700, h: 560 }];
    for (s, r) in open.iter().zip(spots) { layout::place(s.window().unwrap(), r).unwrap(); }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let near = |a: Option<Rect>, b: Rect| a.is_some_and(|a| (a.x - b.x).abs() <= 2 && (a.y - b.y).abs() <= 2 && (a.w - b.w).abs() <= 2 && (a.h - b.h).abs() <= 2);
    let kit = e.app.save_kit(None, " Loja ", &ids).unwrap();
    assert_eq!((kit.name.as_str(), kit.seats.len(), kit.seats[2].spot), ("Loja", 3, None));
    assert!(near(kit.seats[0].spot, spots[0]) && near(kit.seats[1].spot, spots[1]), "{kit:?}");
    assert!(e.app.save_kit(None, "loja", &ids).is_err(), "nome repetido");
    e.app.close_all().await;
    e.app.wait_closing().await;

    let out = e.app.open_kit(&kit.id, &[], OpenWith::default()).await.unwrap();
    assert!(out.len() == 3 && out.iter().all(|o| o.ok), "{out:?}");
    tokio::time::sleep(Duration::from_millis(700)).await;
    let at = |i: usize| layout::visible_rect(e.app.session(&ids[i]).unwrap().window().unwrap());
    for (i, r) in spots.into_iter().enumerate() { assert!(near(at(i), r), "{engine} {i}: {:?} {r:?}", at(i)); }

    // Já abertos, só voltam ao lugar. Um fechado mantém o que tinha ao salvar de novo, e um maximizado volta maximizado.
    layout::place(e.app.session(&ids[0]).unwrap().window().unwrap(), Rect { x: 10, y: 10, w: 600, h: 500 }).unwrap();
    e.app.close_many(&ids[1..2]).await;
    e.app.wait_closing().await;
    unsafe { let _ = windows::Win32::UI::WindowsAndMessaging::ShowWindow(windows::Win32::Foundation::HWND(e.app.session(&ids[2]).unwrap().window().unwrap() as _), windows::Win32::UI::WindowsAndMessaging::SW_SHOWMAXIMIZED); }
    tokio::time::sleep(Duration::from_millis(500)).await;
    let again = e.app.save_kit(Some(&kit.id), "Loja", &ids).unwrap();
    assert!(near(again.seats[0].spot, Rect { x: 10, y: 10, w: 600, h: 500 }) && near(again.seats[1].spot, spots[1]) && again.seats[2].maximized, "{again:?}");
    e.app.close_many(&ids[2..]).await;
    e.app.wait_closing().await;
    assert!(e.app.open_kit(&kit.id, &[], OpenWith::default()).await.unwrap().iter().all(|o| o.ok));
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(near(at(1), spots[1]), "{:?}", at(1));
    assert!(layout::is_maximized(e.app.session(&ids[2]).unwrap().window().unwrap()));
    e.app.close_all().await;
    e.app.wait_closing().await;

    // Num monitor que não está mais ligado, a janela abre onde dá. Um perfil apagado sai do conjunto.
    let mut lost = e.app.store.kits().unwrap().remove(0);
    lost.seats[0].spot = Some(Rect { x: 40_000, y: 100, w: 800, h: 600 });
    e.app.store.save_kit(&lost).unwrap();
    e.app.trash(&ids[1..], true).unwrap();
    e.app.purge(&ids[1..2]).unwrap();
    assert_eq!(e.app.store.kits().unwrap()[0].seats.len(), 2);
    assert_eq!(e.app.open_kit(&kit.id, &[], OpenWith::default()).await.unwrap().len(), 1, "o que está na lixeira não abre");
    tokio::time::sleep(Duration::from_millis(500)).await;
    let r = at(0).unwrap();
    assert!(layout::monitors().iter().any(|m| r.x < m.work.x + m.work.w && r.x + r.w > m.work.x), "{r:?}");
    e.app.close_all().await;
}

/// Tudo o que um site pode ler: a página desde a primeira linha, quadros, janela aberta por ela, os workers e os cabeçalhos dos pedidos.
const CONFESSES: &str = r#"<!doctype html><title>quem</title><script>
const eu=()=>({robo:navigator.webdriver,ua:navigator.userAgent,marcas:(navigator.userAgentData?.brands??[]).map(b=>b.brand).join()});
const onde=location.search.slice(1)||'página', vi=window.vi={}; vi[onde]=eu();
if(onde!=='página')(window.opener??parent).postMessage([onde,vi[onde]],'*');
else{addEventListener('message',e=>vi[e.data[0]]=e.data[1]);
 const w="const v=JSON.stringify({ua:navigator.userAgent,marcas:(navigator.userAgentData?.brands??[]).map(b=>b.brand).join()});";
 document.write(`<iframe src="/quem?quadro"></iframe><iframe src="http://localhost:${location.port}/quem?outro-site"></iframe>`);
 new Worker('/quem.js?worker').onmessage=e=>vi.worker=JSON.parse(e.data);
 const s=new SharedWorker('/quem.js?compartilhado');s.port.onmessage=e=>vi.compartilhado=JSON.parse(e.data);s.port.start();
 navigator.serviceWorker.register('/quem.js?servico').then(async()=>{const r=await navigator.serviceWorker.ready;navigator.serviceWorker.onmessage=e=>vi.servico=JSON.parse(e.data);r.active.postMessage(1)}).catch(e=>vi.servico={ua:'erro '+e});}
</script>"#;
const CONFESSES_WORKER: &str = "const v=JSON.stringify({ua:navigator.userAgent,marcas:(navigator.userAgentData?.brands??[]).map(b=>b.brand).join()});
if(location.search==='?worker')postMessage(v);onconnect=e=>e.ports[0].postMessage(v);onmessage=e=>e.source?.postMessage(v);fetch('/visita'+location.search);";

const OTHER_AGENT: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/158.0.0.0 Safari/537.36";

/// Nenhum motor, de nenhum jeito de abrir, se declara automatizado para os sites.
async fn never_confesses(engine: &str, modes: &[(bool, Option<&str>)]) {
    use axum::{extract::Request, response::{Html, IntoResponse}, Router};
    let e = env().await;
    let log: Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = log.clone();
    let router = Router::new().fallback(move |req: Request| {
        let all: Vec<String> = req.headers().iter().map(|(k, v)| format!("{k}: {}", v.to_str().unwrap_or("?"))).collect();
        seen.lock().unwrap().push(format!("{} | {}", req.uri(), all.join(" | ")));
        let js = req.uri().path() == "/quem.js";
        async move { if js { ([("content-type", "text/javascript")], CONFESSES_WORKER).into_response() } else { Html(CONFESSES).into_response() } }
    });
    tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
    let (mut tall, mut usual) = (None, None);
    for &(headless, agent) in modes {
        log.lock().unwrap().clear();
        let mut p = profile(engine, "Quem");
        p.fingerprint.user_agent = agent.map(String::from);
        p.start_urls = vec![format!("http://127.0.0.1:{port}/quem")];
        let p = e.app.create_profiles(p, 1).unwrap().remove(0);
        let s = e.app.open(&p.id, OpenWith { headless, ..Default::default() }).await.unwrap();
        until(&s, "document.readyState==='complete' && !!window.vi").await;
        let sid = s.active_page().await.unwrap().session_id;
        let _ = s.cdp.call("Runtime.evaluate", json!({"expression": "void window.open('/quem?janela')", "userGesture": true}), Some(&sid)).await;
        let mut v = Value::Null;
        for _ in 0..60 {
            v = s.cdp.eval(&sid, "window.vi").await.unwrap_or_default();
            if v.as_object().is_some_and(|o| o.len() >= 7) { break; }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        let mode = if headless { "sem janela" } else { "com janela" };
        let v = v.as_object().unwrap();
        for (k, x) in v { println!("{engine} {mode} {k}: {x}"); }
        for k in ["página", "quadro", "outro-site", "janela", "worker", "compartilhado", "servico"] { assert!(v.contains_key(k), "{engine} {mode}: faltou {k}"); }
        // Todos contam a mesma história, e nenhum se entrega.
        let told = |k: &str| v.iter().map(|(_, x)| x[k].to_string()).collect::<std::collections::BTreeSet<_>>();
        assert!(told("ua").len() == 1 && told("marcas").len() == 1, "{engine} {mode}: {v:?}");
        assert!(!v["página"]["ua"].as_str().unwrap().to_lowercase().contains("headless"));
        assert!(agent.is_none_or(|a| v["página"]["ua"] == a), "{v:?}");
        assert!(v.values().all(|x| x.get("robo").is_none_or(|r| r == false)), "{engine} {mode}: {v:?}");
        let asked = log.lock().unwrap().clone();
        assert!(asked.len() > 8, "{asked:?}");
        for h in &asked { assert!(!h.to_lowercase().contains("headless") && h.contains(v["página"]["ua"].as_str().unwrap()), "{engine} {mode} pediu {h}"); }
        if !s.cdp.is_firefox() && agent.is_none() {
            // Com e sem janela, o perfil é o mesmo navegador, até nos detalhes que só alguns sites pedem.
            let full = s.cdp.eval(&sid, "navigator.userAgentData.getHighEntropyValues(['architecture','bitness','fullVersionList','model','platformVersion','uaFullVersion','wow64','formFactors']).then(JSON.stringify)").await.unwrap();
            println!("{engine} {mode} detalhes: {full}");
            assert_eq!(*usual.get_or_insert(full.clone()), full, "{engine} se apresenta de outro jeito {mode}");
        }
        if !headless {
            // O navegador não mostra faixa de aviso por causa das opções que o app usa. O Brave disfarça a altura em alguns pixels.
            let height = s.cdp.eval(&sid, "outerHeight - innerHeight").await.unwrap().as_i64().unwrap();
            assert!((*tall.get_or_insert(height) - height).abs() < 20, "{engine}: apareceu uma faixa de aviso");
        }
        e.app.close_all().await;
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn nao_se_declara_brave() { never_confesses("brave", &[(false, None), (true, None), (false, Some(OTHER_AGENT)), (true, Some(OTHER_AGENT))]).await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn nao_se_declara_edge() { never_confesses("edge", &[(false, None), (true, None), (false, Some(OTHER_AGENT))]).await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn nao_se_declara_chrome() { never_confesses("chrome", &[(false, None), (true, None), (false, Some(OTHER_AGENT))]).await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn nao_se_declara_firefox() { never_confesses("firefox", &[(false, None), (true, None)]).await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn nao_se_declara_leve() { never_confesses("leve", &[(true, None), (true, Some(OTHER_AGENT))]).await }

/// Um navegador que se declara por conta própria não chega a abrir site nenhum.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn quem_se_declara_nao_abre() {
    let e = env().await;
    // O motor leve posto como um Chromium qualquer: o app não sabe que precisa calá-lo.
    let light = e.app.store.added_engines().unwrap().into_iter().find(|x| x.kind == EngineKind::Light).expect("defina LEVE");
    e.app.store.save_engine(&Engine { id: "falador".into(), kind: EngineKind::Chromium, ..light }).unwrap();
    let mut p = profile("falador", "Falador");
    p.start_urls = vec![format!("http://127.0.0.1:{}/", e.port)];
    let p = e.app.create_profiles(p, 1).unwrap().remove(0);
    let refused = e.app.open(&p.id, OpenWith { headless: true, ..Default::default() }).await.err().map(|x| format!("{x:#}")).unwrap_or_default();
    assert!(refused.contains("se declara automatizado"), "{refused}");
    assert!(e.app.running().is_empty());
}

/// Gerar outra identidade muda o que os sites veem, e o que se vê é o que está no perfil.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn identidade_nova() {
    let e = env().await;
    let engine = std::env::var("MOTOR").unwrap_or("brave".into());
    let mut base = profile(&engine, "Novo");
    base.start_urls = vec![format!("http://127.0.0.1:{}/", e.port)];
    base.fingerprint.canvas_noise = true;
    let id = e.app.create_profiles(base, 1).unwrap().remove(0).id;
    let mut seen = vec![];
    for turn in 0..2 {
        if turn > 0 { e.app.renew_identities(std::slice::from_ref(&id)).unwrap(); }
        let fp = e.app.store.profile(&id).unwrap().fingerprint;
        let s = e.app.open(&id, OpenWith::default()).await.unwrap();
        until(&s, "document.readyState==='complete' && !!document.querySelector('#campo')").await;
        let v = js(&s, "(()=>{const c=document.createElement('canvas');c.width=c.height=200;const x=c.getContext('2d');x.fillStyle='#3a7';x.fillRect(0,0,200,200);const g=document.createElement('canvas').getContext('webgl'),d=g?.getExtension('WEBGL_debug_renderer_info');return {cores:navigator.hardwareConcurrency,mem:navigator.deviceMemory??null,desenho:c.toDataURL(),placa:d?[g.getParameter(d.UNMASKED_VENDOR_WEBGL),g.getParameter(d.UNMASKED_RENDERER_WEBGL)]:null}})()").await;
        assert_eq!(v["cores"].as_u64(), fp.cpu_cores.map(u64::from));
        if engine != "firefox" {
            assert_eq!(v["mem"].as_u64(), fp.memory_gb.map(u64::from));
            if let (1, Some(card)) = (turn, &fp.webgl_renderer) { assert_eq!(v["placa"], json!([fp.webgl_vendor, card])); }
        }
        println!("{engine} {turn}: {} {} {}", v["cores"], v["mem"], v["placa"]);
        seen.push((fp.seed, v["desenho"].clone()));
        e.app.close_all().await;
        e.app.wait_closing().await;
    }
    assert_ne!(seen[0].0, seen[1].0);
    if engine != "firefox" { assert_ne!(seen[0].1, seen[1].1, "o desenho continuou igual"); }
}

/// Um endereço da lista sai sem proxy num perfil que tem um, e a mudança vale para quem já está aberto.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn enderecos_sem_proxy() {
    let e = env().await;
    let (port, log) = fake_proxy(e.port).await;
    let check = ProxyCheck { ok: true, ip: "1.1.1.1".into(), country_code: "BR".into(), timezone: "America/Sao_Paulo".into(), checked_at: now(), ..Default::default() };
    e.app.store.save_proxy(&Proxy { id: "px".into(), name: "px".into(), host: "127.0.0.1".into(), port, username: "ana".into(), password: "123".into(), last_check: Some(check), ..Default::default() }).unwrap();
    let p = Profile { proxy_id: Some("px".into()), start_urls: vec!["http://www.site.test/".into()], ..profile(&motor(), "Misto") };
    let id = e.app.create_profiles(p, 1).unwrap().remove(0).id;
    let s = e.app.open(&id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && !!document.querySelector('#campo')").await;
    let asked = |what: &str| log.lock().unwrap().iter().filter(|l| l.contains(what)).count();
    assert!(asked("www.site.test/") > 0);
    // `site.test` não existe fora do proxy: sem ele, a página não chega.
    let reach = async |n: u32| js(&s, &format!("fetch('/nova?{n}',{{cache:'no-store'}}).then(r=>r.status,()=>0)")).await;
    assert_eq!(reach(1).await, 200);
    let saved = e.app.change_settings(&json!({"directSites": ["https://WWW.site.test/x outro.com"]})).await.unwrap();
    assert_eq!(saved.direct_sites, ["site.test", "outro.com"]);
    assert!([json!(0), json!(502)].contains(&reach(2).await));
    assert_eq!((asked("/nova?1"), asked("/nova?2")), (1, 0), "o endereço da lista passou pelo proxy");
    e.app.change_settings(&json!({"directSites": ["outro.com"]})).await.unwrap();
    assert_eq!(reach(3).await, 200);
    assert_eq!(asked("/nova?3"), 1);
    assert!(e.app.change_settings(&json!({"directSites": ["com.br"]})).await.is_err() && e.app.store.settings().unwrap().direct_sites == ["outro.com"]);
    e.app.close_all().await;
}

/// O disco dos perfis voltou com o app aberto: a restauração que parou no meio se desfaz antes de qualquer perfil abrir.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn restauracao_pela_metade_se_desfaz_ao_abrir() {
    let e = env().await;
    let ids: Vec<String> = e.app.create_profiles(profile(&motor(), "Meio"), 2).unwrap().into_iter().map(|p| p.id).collect();
    let (store, data) = (&e.app.store, e.app.store.dir().to_path_buf());
    let away = data.join("antes-da-restauracao_x");
    let mut log = vec!["r1".to_string()];
    for id in &ids {
        let dir = store.profile_dir(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("original"), "x").unwrap();
        std::fs::create_dir_all(&away).unwrap();
        std::fs::rename(&dir, away.join(id)).unwrap();
        log.push(json!([dir, away.join(id)]).to_string());
    }
    std::fs::write(data.join("restauracao.log"), log.join("\n")).unwrap();
    // O que não tem como desfazer sozinho recusa, em vez de mexer no que está no lugar.
    assert!(e.app.backup(Some(e.dir.join("b.colmeia")), Some("senha-de-teste".into()), None, false).await.unwrap_err().to_string().contains("restauração"));
    let mut events = e.app.subscribe();
    let (a, b) = tokio::join!(e.app.open(&ids[0], OpenWith::default()), e.app.open(&ids[1], OpenWith::default()));
    a.unwrap();
    b.unwrap();
    assert!(ids.iter().all(|id| store.profile_dir(id).join("original").exists() && !away.join(id).exists()) && !store.unfinished());
    let mut told = 0;
    while let Ok(ev) = events.try_recv() {
        told += usize::from(format!("{ev:?}").contains("voltou ao que era"));
    }
    assert_eq!(told, 1);
    e.app.close_all().await;
}

/// Um site que anota o que cada página dele vê assim que começa, com a hora em que foi aberta.
async fn watching_site() -> (u16, Arc<std::sync::Mutex<Vec<Value>>>) {
    use axum::{extract::Request, response::Html, Router};
    let log: Arc<std::sync::Mutex<Vec<Value>>> = Default::default();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = log.clone();
    let router = Router::new().fallback(move |req: Request| {
        let seen = seen.clone();
        async move {
            let path = req.uri().path().to_string();
            if path == "/anota" {
                let body = axum::body::to_bytes(req.into_body(), 100_000).await.unwrap();
                seen.lock().unwrap().push(serde_json::from_slice(&body).unwrap());
            }
            let next = if path == "/antes" { r#"<script type="speculationrules">{"prerender":[{"source":"list","urls":["/depois"],"eagerness":"immediate"}]}</script><a id="ir" href="/depois">ir</a>"# } else { "" };
            Html(format!("<!doctype html><title>{path}</title><script>window.visto={{pagina:location.pathname,fuso:Intl.DateTimeFormat().resolvedOptions().timeZone,horas:new Date(0).getTimezoneOffset(),nucleos:navigator.hardwareConcurrency,antes:!!document.prerendering}};fetch('/anota',{{method:'POST',body:JSON.stringify(visto)}})</script>{next}<p>oi"))
        }
    });
    tokio::spawn(async move { axum::serve(l, router).await.unwrap() });
    (port, log)
}

fn elsewhere(name: &str) -> Profile {
    let real = std::thread::available_parallelism().unwrap().get() as u32;
    let fingerprint = Fingerprint { timezone_source: Source::Custom, timezone: Some("Asia/Tokyo".into()), cpu_cores: Some(if real == 6 { 12 } else { 6 }), ..Default::default() };
    Profile { fingerprint, ..profile(&motor(), name) }
}

/// O navegador prepara a página seguinte antes do clique: ela também precisa ver a identidade do perfil.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn pagina_adiantada_tem_a_identidade() {
    let (e, (port, log)) = (env().await, watching_site().await);
    let p = e.app.create_profiles(Profile { start_urls: vec![format!("http://127.0.0.1:{port}/antes")], ..elsewhere("Adianta") }, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && !!document.querySelector('#ir')").await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    println!("{} antes do clique: {:?}", motor(), log.lock().unwrap());
    mouse(&s, "#ir").await;
    until(&s, "location.pathname==='/depois' && document.readyState==='complete'").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let all = log.lock().unwrap().clone();
    println!("{} depois do clique: {all:?}", motor());
    assert!(all.len() >= 2 && all.iter().all(|v| v["fuso"] == "Asia/Tokyo" && v["horas"] == -540 && v["nucleos"] == p.fingerprint.cpu_cores.unwrap()), "{all:?}");
    e.app.close_all().await;
}

/// Abas que já nascem num endereço, de outro site, pedidas pelo app ou por um link. Com o computador ocupado, a página não pode
/// passar na frente da identidade.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn aba_nova_nasce_com_a_identidade() {
    let (e, (port, log)) = (env().await, watching_site().await);
    let url = |kind: &str| format!("http://localhost:{port}/{kind}");
    let p = e.app.create_profiles(Profile { start_urls: ["antes", "inicial-1", "inicial-2", "inicial-3"].map(url).to_vec(), ..elsewhere("Nasce") }, 1).unwrap().remove(0);
    let busy = Arc::new(std::sync::atomic::AtomicBool::new(true));
    // `CARGA` ocupa essa quantidade de núcleos. Sem ela, o teste não prova o caso do computador cheio, mas não trava quem o usa.
    let cores = std::env::var("CARGA").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    let load: Vec<_> = (0..cores).map(|_| { let busy = busy.clone(); std::thread::spawn(move || while busy.load(std::sync::atomic::Ordering::Relaxed) { std::hint::spin_loop() }) }).collect();
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    let mut asked = 4;
    let all_in = |asked: usize| { let log = log.clone(); async move {
        let end = std::time::Instant::now() + Duration::from_secs(30);
        while log.lock().unwrap().len() < asked && std::time::Instant::now() < end {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    } };
    all_in(asked).await;
    let first = s.pages().into_iter().find(|p| p.url.ends_with("/antes")).unwrap();
    for turn in 0..2 {
        let url = |kind: &str| url(&format!("{kind}-{turn}"));
        s.cdp.call("Target.activateTarget", json!({"targetId": first.target_id}), None).await.unwrap();
        if motor() == "firefox" {
            // Sem um clique de verdade no meio, ele barra a segunda aba que o código da página abre.
            let link = format!("(document.getElementById('elo')??document.body.appendChild(Object.assign(document.createElement('a'),{{id:'elo',target:'_blank',rel:'noopener',textContent:'elo'}}))).href='{}'", url("link"));
            js(&s, &link).await;
            mouse(&s, "#elo").await;
        } else {
            let link = format!("void window.open('{}', '_blank', 'noopener')", url("link"));
            s.cdp.call("Runtime.evaluate", json!({"expression": link, "userGesture": true}), Some(&first.session_id)).await.unwrap();
        }
        s.open_tab(&url("app"), json!({})).await.unwrap();
        asked += 2;
        all_in(asked).await;
        for p in s.pages().iter().filter(|p| p.target_id != first.target_id) {
            let _ = s.cdp.call("Target.closeTarget", json!({"targetId": p.target_id}), None).await;
        }
    }
    busy.store(false, std::sync::atomic::Ordering::Relaxed);
    load.into_iter().for_each(|t| t.join().unwrap());
    let all = log.lock().unwrap().clone();
    let wrong: Vec<_> = all.iter().filter(|v| v["fuso"] != "Asia/Tokyo" || v["nucleos"] != p.fingerprint.cpu_cores.unwrap()).collect();
    println!("{}: {} de {asked} abas viram a identidade errada, {} avisaram: {wrong:?}", motor(), wrong.len(), all.len());
    assert!(wrong.is_empty() && all.len() == asked, "{all:?}");
    e.app.close_all().await;
}

/// O navegador abre sozinho a aba de um Ctrl+clique, sem esperar o app: a identidade precisa chegar antes do site, mesmo de um que
/// responde de dentro do próprio navegador. `CARGA` ocupa essa quantidade de núcleos; em geral fica em zero, para não travar quem usa o computador.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn ctrl_clique_nasce_com_a_identidade() {
    const LOOK: &str = "<!doctype html><title>visto</title><script>navigator.sendBeacon('/visto', JSON.stringify([location.pathname, Intl.DateTimeFormat().resolvedOptions().timeZone, navigator.hardwareConcurrency]))</script>";
    let log: Arc<std::sync::Mutex<Vec<Value>>> = Default::default();
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = l.local_addr().unwrap().port();
    let seen = log.clone();
    let site = axum::Router::new()
        .route("/visto", axum::routing::post(move |body: String| { seen.lock().unwrap().push(serde_json::from_str(&body).unwrap()); async {} }))
        .route("/raiz", axum::routing::get(|| async { axum::response::Html("<title>raiz</title><a id=a style='position:absolute;left:10px;top:10px;font:40px sans-serif'>link</a>") }))
        .route("/prepara", axum::routing::get(|| async { axum::response::Html("<script>navigator.serviceWorker.register('/sw.js').then(()=>navigator.serviceWorker.ready).then(()=>document.title='pronto')</script>") }))
        .route("/sw.js", axum::routing::get(|| async {
            let answer = format!("new Response({}, {{headers: {{'content-type': 'text/html'}}}})", json!(LOOK));
            ([("content-type", "text/javascript")], format!("oninstall=()=>skipWaiting();onfetch=e=>{{if(e.request.url.includes('/dentro'))e.respondWith({answer})}}"))
        }))
        .fallback(|| async { ([("cache-control", "max-age=600")], axum::response::Html(LOOK)) });
    tokio::spawn(async move { axum::serve(l, site).await.unwrap() });

    let e = env().await;
    let p = e.app.create_profiles(Profile { start_urls: vec![format!("http://localhost:{port}/prepara")], ..elsewhere("Ctrl") }, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith { headless: true, ..Default::default() }).await.unwrap();
    until(&s, "document.title==='pronto'").await;
    let first = s.active_page().await.unwrap();
    s.cdp.call("Page.navigate", json!({"url": format!("http://127.0.0.1:{port}/raiz")}), Some(&first.session_id)).await.unwrap();
    until(&s, "document.title==='raiz' && document.readyState==='complete'").await;
    let busy = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let cores = std::env::var("CARGA").ok().and_then(|n| n.parse().ok()).unwrap_or(0);
    let load: Vec<_> = (0..cores).map(|_| { let busy = busy.clone(); std::thread::spawn(move || while busy.load(std::sync::atomic::Ordering::Relaxed) { std::hint::spin_loop() }) }).collect();
    let end = std::time::Instant::now() + Duration::from_secs(35);
    let mut asked = 0;
    // O primeiro pedido ao mesmo endereço vem da rede, e os outros, da memória do navegador.
    'all: for round in 0..40 {
        for path in ["dentro".to_string(), "guardada".to_string(), format!("rede-{round}")] {
            if std::time::Instant::now() > end { break 'all; }
            asked += 1;
            s.cdp.eval(&first.session_id, &format!("a.href='http://localhost:{port}/{path}';1")).await.unwrap();
            for kind in ["mousePressed", "mouseReleased"] {
                let click = json!({"type": kind, "x": 30, "y": 30, "button": "left", "buttons": 1, "clickCount": 1, "modifiers": 2});
                let _ = s.cdp.send("Input.dispatchMouseEvent", click, Some(&first.session_id));
            }
            let late = std::time::Instant::now() + Duration::from_secs(20);
            while log.lock().unwrap().len() < asked && std::time::Instant::now() < late { tokio::time::sleep(Duration::from_millis(10)).await; }
            for p in s.pages().iter().filter(|p| p.target_id != first.target_id) { let _ = s.close_tab(p).await; }
        }
    }
    busy.store(false, std::sync::atomic::Ordering::Relaxed);
    load.into_iter().for_each(|t| t.join().unwrap());
    let all = log.lock().unwrap().clone();
    let wrong: Vec<_> = all.iter().filter(|v| v[1] != "Asia/Tokyo" || v[2] != p.fingerprint.cpu_cores.unwrap()).collect();
    println!("{}: {} de {asked} abas do Ctrl+clique viram a identidade errada, {} avisaram: {wrong:?}", motor(), wrong.len(), all.len());
    assert!(wrong.is_empty() && all.len() == asked && asked > 20, "{asked} pedidas, {} avisaram, erradas: {wrong:?}", all.len());
    e.app.close_all().await;
}

/// Conta quanto tempo a página passaria vendo o fuso do computador.
const ZONE_WATCH: &str = "void (window.fora=0,window.antes=performance.now(),window.vigia=new MessageChannel(),vigia.port1.onmessage=()=>{const n=performance.now();if(new Date(0).getTimezoneOffset()!==-540)fora+=n-antes;antes=n;vigia.port2.postMessage(0)},vigia.port2.postMessage(0))";

/// Duas abas podem dividir o processo, inteiras ou só pelos quadros de um mesmo site: a saída de uma não pode devolver à outra o
/// fuso do computador.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn fuso_fica_quando_a_outra_aba_sai() {
    let (e, (port, _)) = (env().await, watching_site().await);
    let url = |x: &str| format!("http://127.0.0.1:{port}/{x}");
    let p = e.app.create_profiles(Profile { start_urls: vec![url("a")], ..elsewhere("Fuso") }, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && !!window.visto").await;
    let look = "[Intl.DateTimeFormat().resolvedOptions().timeZone,new Date(0).getTimezoneOffset(),new Date(0).getHours()]";
    let right = json!(["Asia/Tokyo", -540, 9]);
    let inside = format!("(async()=>{{const f=document.createElement('iframe');f.src='http://localhost:{port}/quadro';document.body.append(f);await new Promise(r=>f.onload=r);return 1}})()");
    let ways = [
        "o app fecha", "o app sai do site", "a pessoa fecha a da frente", "a pessoa sai do site na da frente", "a pessoa fecha a de tras",
        "a pessoa fecha a da frente, com um quadro igual", "a pessoa sai do site na da frente, com um quadro igual",
    ];
    for way in ways {
        let mut all = vec![];
        for turn in 0..3 {
            let first = s.active_page().await.unwrap();
            let shared = way.contains("quadro");
            let (second, seen) = if shared {
                let target = s.open_tab(&url("b"), json!({})).await.unwrap();
                wait("a segunda aba", || s.pages().iter().any(|p| p.target_id == target && p.url.ends_with("/b"))).await;
                tokio::time::sleep(Duration::from_millis(500)).await;
                let second = s.pages().into_iter().find(|p| p.target_id == target).unwrap();
                for one in [&first, &second] { s.cdp.eval(&one.session_id, &inside).await.unwrap(); }
                // No Firefox o fuso é do navegador inteiro, e tanto faz de onde se olha.
                let framed = || s.input_sessions().into_iter().find(|x| *x != second.session_id && s.page_of(x).is_some_and(|(_, page)| page.target_id == second.target_id));
                if motor() != "firefox" { wait("o quadro", || framed().is_some()).await; }
                let seen = framed().unwrap_or_else(|| second.session_id.clone());
                (second, seen)
            } else {
                s.cdp.call("Runtime.evaluate", json!({"expression": "void window.open('/b')", "userGesture": true}), Some(&first.session_id)).await.unwrap();
                let second = tab(&s, "/b").await;
                let seen = second.session_id.clone();
                (second, seen)
            };
            if way.contains("da frente") {
                s.cdp.call("Target.activateTarget", json!({"targetId": first.target_id}), None).await.unwrap();
            }
            // O tempo de a pessoa olhar a aba antes de fechar. Aqui as janelas não estão na frente, e o app confere só de segundo em segundo.
            tokio::time::sleep(Duration::from_millis(if way.contains("da frente") { 2200 } else { 200 })).await;
            assert_eq!(s.cdp.eval(&seen, look).await.unwrap(), right, "{} antes de tudo", motor());
            s.cdp.eval(&seen, ZONE_WATCH).await.unwrap();
            tokio::time::sleep(Duration::from_millis(60)).await;
            let leaves = way.contains("sai do site");
            let away = format!("http://localhost:{port}/c");
            if way == "o app sai do site" {
                s.go(&first.session_id, &away).unwrap().wait(Duration::from_secs(10)).await.unwrap();
            } else if leaves {
                s.cdp.eval(&first.session_id, &format!("void setTimeout(()=>location.href={},0)", json!(away))).await.unwrap();
            } else if way == "o app fecha" {
                s.close_tab(&first).await.unwrap();
            } else {
                s.cdp.call("Target.closeTarget", json!({"targetId": first.target_id}), None).await.unwrap();
            }
            for wait in [50, 400] {
                tokio::time::sleep(Duration::from_millis(wait)).await;
                assert_eq!(s.cdp.eval(&seen, look).await.unwrap(), right, "{}: {way}, {wait} ms", motor());
            }
            let out = s.cdp.eval(&seen, "Math.round(fora*10)/10").await.unwrap().as_f64().unwrap();
            println!("{} {way} {turn}: fuso do computador à vista por {out} ms", motor());
            all.push(out);
            // Sobra uma aba só, no mesmo endereço do começo.
            if leaves {
                assert_eq!(s.cdp.eval(&first.session_id, look).await.unwrap(), right);
                s.close_tab(&second).await.unwrap();
                s.cdp.call("Page.navigate", json!({"url": url("a")}), Some(&first.session_id)).await.unwrap();
            } else {
                s.cdp.call("Page.navigate", json!({"url": url("a")}), Some(&second.session_id)).await.unwrap();
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
        }
        // O do meio: o Windows pode tirar a página do processador durante uma das medidas, e isso conta como falha.
        all.sort_by(f64::total_cmp);
        assert!(all[1] <= if way.ends_with("a de tras") { 60.0 } else { 1.5 }, "{} {way}: {all:?} ms", motor());
    }
    e.app.close_all().await;
}

/// Fechadas em sequência, uma aba que ainda está saindo não pode receber de volta a posse do fuso.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn fuso_fica_ao_fechar_as_outras_abas() {
    let (e, (port, _)) = (env().await, watching_site().await);
    let p = e.app.create_profiles(Profile { start_urls: vec![format!("http://127.0.0.1:{port}/a")], ..elsewhere("Fuso") }, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && !!window.visto").await;
    let front = s.active_page().await.unwrap();
    let mut all = vec![];
    for turn in 0..5 {
        for x in ["/b", "/c", "/d"] {
            if motor() == "firefox" {
                // Ele só deixa um script abrir uma janela por clique, e o fuso dele não depende de quem abriu a aba.
                s.cdp.call("Target.createTarget", json!({"url": format!("http://127.0.0.1:{port}{x}")}), None).await.unwrap();
            } else {
                s.cdp.call("Runtime.evaluate", json!({"expression": format!("void window.open('{x}')"), "userGesture": true}), Some(&front.session_id)).await.unwrap();
            }
            tab(&s, x).await;
        }
        s.cdp.call("Target.activateTarget", json!({"targetId": front.target_id}), None).await.unwrap();
        tokio::time::sleep(Duration::from_millis(2200)).await;
        s.cdp.eval(&front.session_id, ZONE_WATCH).await.unwrap();
        tokio::time::sleep(Duration::from_millis(60)).await;
        assert_eq!(e.app.close_other_tabs(std::slice::from_ref(&p.id)).await.unwrap(), 3);
        tokio::time::sleep(Duration::from_millis(500)).await;
        let out = s.cdp.eval(&front.session_id, "vigia.port1.onmessage=null,Math.round(fora*10)/10").await.unwrap().as_f64().unwrap();
        println!("{} fecha as outras {turn}: fuso do computador à vista por {out} ms", motor());
        all.push(out);
        assert_eq!(s.pages().len(), 1);
    }
    all.sort_by(f64::total_cmp);
    assert!(all[2] <= 1.5, "{}: {all:?} ms", motor());
    e.app.close_all().await;
}

/// Raras vezes, o Firefox trava ao nascer. O app encerra o travado e abre outro, sem erro para a pessoa.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn firefox_travado_abre_de_novo() {
    use windows::{core::{s, PCSTR}, Win32::{Foundation::{CloseHandle, HANDLE}, System::{LibraryLoader::{GetModuleHandleA, GetProcAddress}, Threading::*}}};
    if motor() != "firefox" {
        return;
    }
    let freeze = |pid: u32| unsafe {
        let name: PCSTR = s!("NtSuspendProcess");
        let f = GetProcAddress(GetModuleHandleA(s!("ntdll.dll")).unwrap(), name).unwrap();
        // SAFETY: é a assinatura da função, e o handle está aberto.
        let f: extern "system" fn(HANDLE) -> i32 = std::mem::transmute(f);
        let h = OpenProcess(PROCESS_SUSPEND_RESUME, false, pid).unwrap();
        assert_eq!(f(h), 0);
        let _ = CloseHandle(h);
    };
    let e = env().await;
    let base = Profile { start_urls: vec![format!("http://127.0.0.1:{}/", e.port)], ..profile("firefox", "Trava") };
    let id = e.app.create_profiles(base, 1).unwrap().remove(0).id;
    let (app, one) = (e.app.clone(), id.clone());
    let opening = tokio::spawn(async move { app.open(&one, OpenWith::default()).await });
    // Ele escreve este arquivo quando passa a atender, bem antes de aceitar o controle.
    let ready = e.app.store.profile_dir(&id).join("data-firefox/WebDriverBiDiServer.json");
    for _ in 0..4000 { if ready.exists() { break; } tokio::time::sleep(Duration::from_millis(5)).await; }
    let mine = std::process::id();
    let frozen = born_from(mine);
    assert!(ready.exists() && !frozen.is_empty() && !opening.is_finished());
    frozen.iter().for_each(|pid| freeze(*pid));
    let began = std::time::Instant::now();
    let s = opening.await.unwrap().unwrap();
    println!("abriu de novo depois de {:?}", began.elapsed());
    until(&s, "document.readyState==='complete' && !!document.querySelector('#campo')").await;
    assert!(!frozen.contains(&s.pid) && born_from(mine).iter().all(|p| !frozen.contains(p)), "o travado continuou vivo");
    e.app.close_all().await;
}

/// O navegador reabre sozinho as abas fixadas, antes de o app chegar a ele.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn aba_fixada_abre_com_a_identidade() {
    if motor() == "firefox" {
        return; // Ele as guarda junto da sessão, e quem reabre a sessão é o app.
    }
    let (e, (port, log)) = (env().await, watching_site().await);
    let (up, _) = fake_proxy(port).await;
    let check = ProxyCheck { ok: true, ip: "1.1.1.1".into(), country_code: "JP".into(), timezone: "Asia/Tokyo".into(), checked_at: now(), ..Default::default() };
    e.app.store.save_proxy(&Proxy { id: "px".into(), name: "px".into(), host: "127.0.0.1".into(), port: up, username: "ana".into(), password: "123".into(), last_check: Some(check), ..Default::default() }).unwrap();
    let ext = e.dir.join("fixa");
    std::fs::create_dir_all(&ext).unwrap();
    std::fs::write(ext.join("manifest.json"), r#"{"name":"Fixa","version":"1","manifest_version":3}"#).unwrap();
    std::fs::write(ext.join("p.html"), "<!doctype html>").unwrap();
    let p = e.app.create_profiles(Profile { proxy_id: Some("px".into()), start_urls: vec!["http://site.test/fixada".into(), "http://site.test/outra".into()], ..elsewhere("Fixa") }, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && !!window.visto").await;
    let id = s.cdp.call("Extensions.loadUnpacked", json!({"path": ext}), None).await.unwrap()["id"].as_str().unwrap().to_string();
    let page = s.cdp.call("Target.createTarget", json!({"url": format!("chrome-extension://{id}/p.html")}), None).await.unwrap()["targetId"].clone();
    wait("a página da extensão", || s.pages().iter().any(|p| page == p.target_id)).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    let sid = s.pages().into_iter().find(|p| page == p.target_id).unwrap().session_id;
    let done = s.cdp.eval(&sid, "chrome.tabs.query({}).then(async l=>{for(const t of l.slice(0,1))await chrome.tabs.update(t.id,{pinned:true});return (await chrome.tabs.query({pinned:true})).length})").await.unwrap();
    assert_eq!(done, 1);
    s.cdp.call("Target.closeTarget", json!({"targetId": page}), None).await.unwrap();
    tokio::time::sleep(Duration::from_millis(800)).await;
    e.app.close_all().await;
    // Reabrindo as últimas abas, só a inicial, e a inicial outra vez: a fixada continua fixada em todas.
    for (turn, reopen) in [true, false, false].into_iter().enumerate() {
        e.app.store.edit_profile(&p.id, |p| { p.start_urls = vec!["http://site.test/inicial".into()]; p.reopen_tabs = reopen; Ok(()) }).unwrap();
        log.lock().unwrap().clear();
        let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
        // As de fundo podem ficar prontas depois que o perfil abriu.
        wait("as duas abas", || s.pages().iter().filter(|p| p.url.contains("site.test")).count() == 2).await;
        tokio::time::sleep(Duration::from_secs(2)).await;
        let all = log.lock().unwrap().clone();
        let mut urls: Vec<_> = s.pages().iter().map(|p| p.url.replace("http://site.test", "")).collect();
        println!("{} {turn}: abas {urls:?}, avisos {:?}, visto {all:?}", motor(), s.problems.lock().unwrap());
        assert!(!all.is_empty() && all.iter().all(|v| v["fuso"] == "Asia/Tokyo" && v["nucleos"] == p.fingerprint.cpu_cores.unwrap()), "{all:?}");
        urls.sort();
        assert_eq!(urls, if reopen { ["/fixada", "/outra"] } else { ["/fixada", "/inicial"] });
        e.app.close_all().await;
        if motor() == "edge" {
            // Ele não guarda as fixadas entre uma abertura e outra.
            break;
        }
        let kept: Vec<_> = ["Secure Preferences", "Preferences"].iter().filter_map(|f| std::fs::read_to_string(e.app.store.profile_dir(&p.id).join(format!("data-{}/Default/{f}", motor()))).ok()).filter_map(|t| serde_json::from_str::<Value>(&t).unwrap().get("pinned_tabs").cloned()).collect();
        println!("{} {turn}: fixadas {kept:?}", motor());
        assert!(kept.iter().any(|l| l[0]["url"] == "http://site.test/fixada"), "{kept:?}");
    }
    let copy = e.app.store.profile_dir(&p.id).join(format!("data-{}/abas-fixadas.json", motor()));
    assert!(!copy.exists());
    if motor() == "edge" {
        return;
    }
    // O navegador cai, e não as anota de volta.
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert!(copy.exists() && std::process::Command::new("taskkill").args(["/F", "/PID", &s.pid.to_string()]).output().unwrap().status.success());
    s.gone().await;
    e.app.wait_closing().await;
    assert!(copy.exists());
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    tokio::time::sleep(Duration::from_secs(1)).await;
    println!("{}: depois da queda {:?}, avisos {:?}", motor(), s.pages().iter().map(|p| &p.url).collect::<Vec<_>>(), s.problems.lock().unwrap());
    assert_eq!(s.pages().iter().filter(|p| p.url.ends_with("/fixada")).count(), 1);
    e.app.close_all().await;
    assert!(!copy.exists());
}

/// Um navegador que não chega a abrir as abas não pode apagar a lista delas, nem os logins que ainda ia receber.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn abertura_que_falha_guarda_as_abas() {
    let (e, (port, _)) = (env().await, watching_site().await);
    let url = |x: &str| format!("http://127.0.0.1:{port}/{x}");
    let p = e.app.create_profiles(Profile { start_urls: vec![url("a"), url("b"), url("c")], reopen_tabs: true, ..elsewhere("Guarda") }, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    wait("as três abas", || s.pages().iter().filter(|p| p.url.contains("127.0.0.1")).count() == 3).await;
    until(&s, "location.port!=='' && (document.cookie='visita=1; max-age=99999')").await;
    e.app.close_all().await;
    // Só está na cópia do app. A abertura que falhava punha no lugar dela a lista do navegador, que ainda não o tinha.
    e.app.import_cookies(&p.id, "login=guardado", &url("")).await.unwrap();
    // Nomes que as páginas aceitam e o navegador não aplica: os sites veriam o fuso do computador.
    let bad: &[&str] = if motor() == "firefox" { &["Nao/Existe"] } else { &["Nao/Existe", "asia/tokyo", "+09:00"] };
    for zone in bad {
        e.app.store.edit_profile(&p.id, |p| { p.fingerprint.timezone = Some(zone.to_string()); p.start_urls = vec![]; Ok(()) }).unwrap();
        let error = format!("{:#}", e.app.open(&p.id, OpenWith::default()).await.err().unwrap());
        assert!(error.contains("fuso"), "{zone}: {error}");
        e.app.wait_closing().await;
        let kept = e.app.export_cookies(&p.id).await.unwrap();
        assert!(kept.iter().any(|c| c["name"] == "login" && c["value"] == "guardado"), "{zone}: o login se perdeu: {kept:?}");
    }
    e.app.store.edit_profile(&p.id, |p| { p.fingerprint.timezone = Some("Asia/Tokyo".into()); Ok(()) }).unwrap();
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    wait("as abas de volta", || s.pages().iter().filter(|p| p.url.contains("127.0.0.1")).count() == 3).await;
    until(&s, "document.cookie.includes('login=guardado')").await;
    e.app.close_all().await;
}

/// Com "fechar no fim", o roteiro só fecha o que ele mesmo abriu. Fechava também o que a pessoa ainda estava abrindo.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn roteiro_nao_fecha_o_perfil_que_a_pessoa_abria() {
    let e = env().await;
    let id = e.app.create_profiles(profile(&motor(), "Abrindo"), 1).unwrap().remove(0).id;
    let s = script(&e.app, "curto", json!([{"type": "eval", "code": "return 1", "name": "x"}]));
    let start = || e.app.run_script(&s.id, RunOptions { profile_ids: vec![id.clone()], close_after: true, ..Default::default() }, RunBy::Person).unwrap();
    start();
    assert_eq!(finished(&e.app).await.profiles[0].status, "done");
    assert!(e.app.session(&id).is_none(), "o que o roteiro abriu ficou aberto");
    e.app.wait_closing().await;

    let (app, who) = (e.app.clone(), id.clone());
    let person = tokio::spawn(async move { app.open(&who, OpenWith::default()).await });
    wait("a pessoa começar a abrir", || !e.app.opening().is_empty()).await;
    start();
    assert!(e.app.session(&id).is_none(), "o perfil abriu antes de o roteiro começar: nada foi provado");
    assert_eq!(finished(&e.app).await.profiles[0].status, "done");
    let mine = person.await.unwrap().unwrap();
    assert!(e.app.session(&id).is_some_and(|now| Arc::ptr_eq(&now, &mine)) && !mine.cdp.is_closed(), "o roteiro fechou o perfil da pessoa");
    e.app.close_all().await;
}

/// O roteiro usa o perfil já aberto como está. Pedia para abri-lo, e isso trazia a janela para a frente de quem digitava em outra.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn roteiro_nao_traz_a_janela_para_a_frente() {
    let e = env().await;
    let id = e.app.create_profiles(profile(&motor(), "Minimizado"), 1).unwrap().remove(0).id;
    let window = e.app.open(&id, OpenWith::default()).await.unwrap().window().unwrap();
    layout::minimize(window);
    wait("a janela minimizada", || layout::is_minimized(window)).await;
    let s = script(&e.app, "curto", json!([{"type": "eval", "code": "return 1", "name": "x"}]));
    e.app.run_script(&s.id, RunOptions { profile_ids: vec![id.clone()], ..Default::default() }, RunBy::Person).unwrap();
    let p = finished(&e.app).await.profiles.remove(0);
    assert_eq!((p.status.as_str(), p.message.as_str()), ("done", ""), "{p:?}");
    assert!(layout::is_minimized(window), "o roteiro mexeu na janela");
    e.app.close_all().await;
}

/// Com a conexão lenta, o perfil pode ser fechado antes de uma aba carregar. Ela volta na próxima abertura.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn aba_que_nao_carregou_volta_depois() {
    let e = env().await;
    let url = |x: &str| format!("http://127.0.0.1:{}/{x}", e.port);
    for pause in [0, 20, 60, 150, 400] {
        let p = e.app.create_profiles(Profile { start_urls: vec![url(""), url("lento?2"), url("lento?3")], reopen_tabs: true, ..elsewhere("Lenta") }, 1).unwrap().remove(0);
        let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
        wait("as três abas", || s.pages().len() == 3).await;
        tokio::time::sleep(Duration::from_millis(pause)).await;
        let at = s.pages().iter().map(|p| p.url.clone()).collect::<Vec<_>>();
        e.app.close_all().await;
        let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
        println!("{}: depois de {pause} ms, {at:?}", motor());
        wait("as três de volta", || s.pages().len() == 3 && s.pages().iter().filter(|p| p.url.contains("/lento?")).count() == 2).await;
        e.app.close_all().await;
    }
}

/// Uma aba que só baixou um arquivo ficou vazia: lembrada, baixaria tudo de novo a cada abertura.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn aba_que_baixou_um_arquivo_nao_volta() {
    let e = env().await;
    let url = |x: &str| format!("http://127.0.0.1:{}/{x}", e.port);
    let p = e.app.create_profiles(Profile { start_urls: vec![url(""), url("arquivo")], reopen_tabs: true, ..elsewhere("Arquivo") }, 1).unwrap().remove(0);
    let dir = e.app.store.profile_dir(&p.id).join("downloads");
    let files = || std::fs::read_dir(&dir).map(|r| r.flatten().map(|f| f.file_name().to_string_lossy().to_string()).collect::<Vec<_>>()).unwrap_or_default();
    e.app.open(&p.id, OpenWith::default()).await.unwrap();
    wait("o arquivo", || std::fs::read(dir.join("nota.bin")).is_ok_and(|t| t == b"nota")).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    e.app.close_all().await;
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    wait("a página de volta", || s.pages().iter().any(|p| p.url == url(""))).await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!((files(), s.pages().len()), (vec!["nota.bin".to_string()], 1), "{:?}", s.pages().iter().map(|p| &p.url).collect::<Vec<_>>());
    e.app.close_all().await;
}

/// Um perfil descartável que fecha com os primeiros sites carregando não deixa nada. Um que nem chegou a abrir um site fica como estava.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn descartavel_fechado_ao_abrir_nao_deixa_nada() {
    use windows::Win32::{Foundation::CloseHandle, System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE}};
    let (e, site) = (env().await, tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap());
    let port = site.local_addr().unwrap().port();
    // Muitos, para a queda vir com folga antes de o perfil terminar de abrir.
    let urls = (0..40).map(|i| format!("http://127.0.0.1:{port}/{i}")).collect();
    let p = e.app.create_profiles(Profile { cleanup: Cleanup::Data, start_urls: urls, ..elsewhere("Descartável") }, 1).unwrap().remove(0);
    let dir = e.app.store.profile_dir(&p.id);
    let mark = dir.join(format!("data-{}/marca.txt", motor()));
    std::fs::create_dir_all(mark.parent().unwrap()).unwrap();
    std::fs::write(&mark, "x").unwrap();
    e.app.store.edit_profile(&p.id, |p| { p.fingerprint.timezone = Some("Nao/Existe".into()); Ok(()) }).unwrap();
    let error = format!("{:#}", e.app.open(&p.id, OpenWith::default()).await.err().unwrap());
    e.app.wait_closing().await;
    assert!(error.contains("fuso") && mark.exists(), "apagou sem ter aberto nenhum site: {error}");

    e.app.store.edit_profile(&p.id, |p| { p.fingerprint.timezone = Some("Asia/Tokyo".into()); Ok(()) }).unwrap();
    // Um processo de fora pode ter como pai um número que hoje é o deste.
    let others = born_from(std::process::id());
    let falls = tokio::spawn(async move {
        if tokio::time::timeout(Duration::from_secs(60), site.accept()).await.is_err() {
            return false;
        }
        // SAFETY: são os processos do navegador deste teste, e cada handle é fechado uma única vez.
        unsafe {
            let all: Vec<_> = born_from(std::process::id()).into_iter().filter(|pid| !others.contains(pid)).filter_map(|pid| OpenProcess(PROCESS_TERMINATE, false, pid).ok()).collect();
            for h in all {
                let _ = TerminateProcess(h, 1);
                let _ = CloseHandle(h);
            }
        }
        true
    });
    let refused = e.app.open(&p.id, OpenWith::default()).await.err();
    assert!(falls.await.unwrap(), "o primeiro site não abriu: {refused:?}");
    assert!(refused.is_some(), "o perfil terminou de abrir antes de o navegador cair: nada foi provado");
    e.app.wait_closing().await;
    let left = std::fs::read_dir(&dir).map(|r| r.flatten().map(|x| x.file_name()).collect::<Vec<_>>()).unwrap_or_default();
    assert!(left.is_empty(), "{left:?}");
}

/// As extensões do perfil que estão ligadas no navegador.
async fn extensions_on(s: &Session) -> usize {
    let all = s.cdp.call("Extensions.getExtensions", json!({}), None).await.unwrap();
    all["extensions"].as_array().unwrap().iter().filter(|x| x["enabled"] != false).count()
}

/// O que a extensão "Carteira" mostra ao clicar no ícone dela.
const WALLET: &str = "<!doctype html><meta charset=utf-8><body style='width:280px;height:200px'><input id=senha placeholder=Senha><button id=entrar>Entrar</button><button id=painel>Painel</button><p id=diz></p><script src=p.js></script>";

/// Com o Firefox na principal, o que se clica na barra e nos menus dele não é repetido: está nos limites publicados.
fn has_bar() -> bool {
    let it = motor() != "firefox";
    if !it { println!("não se aplica ao Firefox"); }
    it
}

/// Clica na barra da principal como a pessoa: o app só vê o ponto da tela. `leave`: os balões abertos se fecham antes.
async fn click_bar(e: &Env, main: isize, class: &str, named: &str, leave: bool) {
    use colmeia_core::bar;
    let mut at = vec![];
    for _ in 0..60 {
        // Logo depois de abrir, os botões ainda andam na barra.
        let mut now = bar::buttons_of(main, class);
        now.retain(|b| b.0.contains(named) && b.0 != "Close this view");
        now.sort_by_key(|b| b.1);
        if !now.is_empty() && now == at { break; }
        at = now;
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
    // O Chrome guarda no balão outro "Fechar", que não aparece, à esquerda do que se vê.
    let (name, x, y) = if named == "Close" { at.last() } else { at.first() }.unwrap_or_else(|| panic!("a principal não mostra {class}")).clone();
    println!("{}: {class} {name:?} em {x},{y}", motor());
    // O menu de outra janela pode estar por cima.
    for b in bar::bubbles(main) {
        use windows::Win32::{Foundation::HWND, UI::WindowsAndMessaging::*};
        let _ = unsafe { SetWindowPos(HWND(b as _), Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
    }
    e.app.follow_click(x, y, move || bar::click_at(x, y, leave)).await.unwrap();
}

/// O Edge guarda as extensões no menu delas: são dois cliques, e o segundo é num balão.
async fn click_extension(e: &Env, main: isize, name: &str, leave: bool) {
    if motor() != "edge" { return click_bar(e, main, "ToolbarActionView", name, leave).await; }
    click_bar(e, main, "ExtensionsHubButton", "", leave).await;
    click_bar(e, main, "ExtensionsMenuButton", name, leave).await;
}

/// Põe no app uma extensão com esta ação, e este código no fundo dela.
fn install_action(e: &Env, name: &str, action: Value, code: &str) -> String {
    let dir = e.dir.join(name);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("manifest.json"), json!({"manifest_version": 3, "name": name, "version": "1.0", "action": action, "permissions": ["storage", "contextMenus"], "background": {"service_worker": "f.js"}}).to_string()).unwrap();
    std::fs::write(dir.join("f.js"), code).unwrap();
    colmeia_core::extensions::install_from_path(&e.app.store, &dir).unwrap().id
}

/// O fim do endereço de cada aba.
fn paths(s: &Session) -> Vec<String> {
    s.pages().iter().map(|p| p.url.rsplit('/').next().unwrap_or("").to_string()).collect()
}

/// Os cliques na barra do navegador e nas extensões não chegam a página nenhuma, e mesmo assim são repetidos: em cada janela o
/// botão está em outro lugar e escrito em outra língua.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn cliques_na_barra_sao_repetidos() {
    if !has_bar() { return; }
    use axum::{extract::Request, response::Html, Router};
    use colmeia_core::bar;
    let e = env().await;
    let text = "Este é um texto comprido em português, escrito para o navegador perceber a língua da página e oferecer a tradução. A padaria da esquina abre cedo, e o cheiro do pão quente atravessa a rua inteira. ".repeat(12);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let home = format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port());
    let page = move |req: Request| { let html = format!("<!doctype html><html lang=pt><title>{}</title><p>{text}</p><button id=b onclick='this.textContent=1+(+this.textContent||0)'>0</button>", req.uri().path()); async { Html(html) } };
    tokio::spawn(async move { axum::serve(l, Router::new().fallback(page)).await.unwrap() });

    let (dir, code) = (e.dir.join("Carteira"), format!("entrar.onclick=()=>diz.textContent='entrou '+senha.value;painel.onclick=()=>chrome.tabs.create({{url:'{home}painel'}})"));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("p.html"), WALLET).unwrap();
    std::fs::write(dir.join("p.js"), code).unwrap();
    let extensions = [
        install_action(&e, "Carteira", json!({"default_popup": "p.html"}), ""),
        install_action(&e, "Direta", json!({}), &format!("chrome.action.onClicked.addListener(()=>chrome.tabs.create({{url:'{home}direta'}}))")),
        install_action(&e, "Tesoura", json!({}), "chrome.action.onClicked.addListener(t=>chrome.tabs.remove(t.id))"),
    ];
    let mut ids = vec![];
    for (name, lang) in [("Principal", "en-US"), ("Alemã", "de-DE"), ("Portuguesa", "ja-JP")] {
        let fingerprint = Fingerprint { language_source: Source::Custom, languages: vec![lang.into()], ..Default::default() };
        ids.push(e.app.create_profiles(Profile { extension_ids: extensions.to_vec(), start_urls: vec![home.clone()], fingerprint, ..profile(&motor(), name) }, 1).unwrap().remove(0).id);
    }
    e.app.open_many(&ids, Some(layout::Arrange::default()), OpenWith::default()).await.unwrap();
    let s: Vec<Arc<Session>> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    for x in &s { until(x, "document.readyState==='complete' && !!document.querySelector('#b')").await; }
    // O navegador pode desligar uma extensão logo depois de abrir, e o app a liga de novo: isso fecharia o balão dela.
    tokio::time::sleep(Duration::from_secs(7)).await;
    e.app.start_sync(&ids[0], &ids).await.unwrap();
    let w: Vec<isize> = s.iter().map(|x| x.window().unwrap()).collect();
    let main = w[0];
    if motor() == "chrome" {
        // O convite para entrar na conta se recolhe sozinho uns segundos depois e leva os ícones junto.
        let place = || bar::buttons_of(main, "ToolbarActionView").iter().map(|b| b.1).max();
        let first = place();
        for _ in 0..60 { if place() != first { break; } tokio::time::sleep(Duration::from_millis(250)).await; }
    }

    let open = || w.iter().map(|w| bar::bubbles(*w).len()).collect::<Vec<_>>();
    // Só os da extensão: numa página em outra língua, o da tradução também se abre.
    let wallets = async || {
        let mut n = vec![];
        for x in &s {
            let all = x.cdp.call("Target.getTargets", json!({"filter": [{"type": "page"}]}), None).await.unwrap();
            n.push(all["targetInfos"].as_array().unwrap().iter().filter(|t| t["url"].as_str().unwrap().ends_with("/p.html")).count());
        }
        n
    };
    // Com o balão dela aberto, o clique no ícone só o fecha.
    let click = async |class: &str, named: &str| { let leave = wallets().await[0] == 0; click_bar(&e, main, class, named, leave).await };
    let click_extension = async |name: &str| { let leave = wallets().await[0] == 0; click_extension(&e, main, name, leave).await };
    let words = |class: &str| w.iter().map(|w| bar::buttons_of(*w, class).into_iter().map(|b| b.0).collect::<Vec<_>>()).collect::<Vec<_>>();
    println!("extensões: {:?}", words("ToolbarActionView"));
    let settle = async |n: usize, what: &str| {
        let mut now = vec![];
        for _ in 0..120 { now = wallets().await; if now.iter().all(|x| *x == n) { return; } tokio::time::sleep(Duration::from_millis(100)).await; }
        panic!("{what}: {now:?}, balões {:?}", open());
    };
    // Um ponto da página da principal.
    let mut r = Default::default();
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(windows::Win32::Foundation::HWND(main as _), &mut r).unwrap() };
    let (x, y) = (r.left + 60, r.bottom - 60);
    // O balão da extensão abre em todas, e o que se faz nele também é repetido.
    click_extension("Carteira").await;
    let mut seen = vec![];
    for _ in 0..80 { seen.push((wallets().await, open(), s[0].popups().len())); if !s[0].popups().is_empty() { break; } tokio::time::sleep(Duration::from_millis(50)).await; }
    seen.dedup();
    assert!(!s[0].popups().is_empty(), "o balão na principal: {seen:?}");
    let sid = s[0].popups()[0].session_id.clone();
    let inside = async |x: &Session, js: &str| match x.popups().first() { Some(p) => x.cdp.eval(&p.session_id, js).await.unwrap_or_default(), None => Value::Null };
    let push = async |selector: &str| {
        let at = s[0].cdp.eval(&sid, &format!("(r=>[r.x+r.width/2,r.y+r.height/2])({selector}.getBoundingClientRect())")).await.unwrap();
        for t in ["mouseMoved", "mousePressed", "mouseReleased"] {
            s[0].cdp.call("Input.dispatchMouseEvent", json!({"type": t, "x": at[0], "y": at[1], "button": if t == "mouseMoved" { "none" } else { "left" }, "clickCount": 1}), Some(&sid)).await.unwrap();
        }
    };
    for _ in 0..100 { if s[0].cdp.eval(&sid, "document.readyState==='complete' && !!painel.onclick").await.is_ok_and(|v| v == true) { break; } tokio::time::sleep(Duration::from_millis(100)).await; }
    tokio::time::sleep(Duration::from_millis(400)).await;
    push("senha").await;
    colmeia_core::sync::type_slowly(&s[0], &sid, "segredo", 20).await.unwrap();
    push("entrar").await;
    for (i, x) in s.iter().enumerate() {
        let mut said = Value::Null;
        for _ in 0..60 { said = inside(x, "diz.textContent").await; if said == "entrou segredo" { break; } tokio::time::sleep(Duration::from_millis(100)).await; }
        assert_eq!(said, "entrou segredo", "janela {i}, balões {:?}", open());
    }
    // A aba que a extensão abre nasce uma vez só em cada uma.
    push("painel").await;
    for x in &s { wait("o painel em cada janela", || paths(x).len() > 1).await; }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for (i, x) in s.iter().enumerate() { assert_eq!(paths(x), ["", "painel"], "janela {i}"); }
    // Trocar de aba fecha o balão da principal, como num navegador comum. Nas outras ele ganha um tempo para terminar.
    settle(0, "depois do painel").await;

    // Clicar fora fecha o balão, na principal e nas outras.
    click_extension("Carteira").await;
    settle(1, "abrir").await;
    e.app.follow_click(x, y, || {}).await.unwrap();
    settle(0, "depois de clicar na página").await;
    // Clicar duas vezes no ícone abre e fecha.
    if motor() != "edge" {
        click_extension("Carteira").await;
        settle(1, "abrir").await;
        tokio::time::sleep(Duration::from_millis(600)).await;
        click_extension("Carteira").await;
        settle(0, "depois do segundo clique no ícone").await;
    }
    // A que não tem balão age direto, e a aba dela também não se repete.
    click_extension("Direta").await;
    for x in &s { wait("a aba da outra extensão", || paths(x).len() > 2).await; }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for (i, x) in s.iter().enumerate() { assert_eq!(paths(x), ["", "painel", "direta"], "janela {i}"); }

    // Nem a que ela fecha: cada janela fecha a sua, e só ela.
    click_extension("Tesoura").await;
    for x in &s { wait("a aba da extensão fechar", || paths(x).len() < 3).await; }
    tokio::time::sleep(Duration::from_millis(2500)).await;
    for (i, x) in s.iter().enumerate() { assert_eq!(paths(x), ["", "painel"], "janela {i}"); }

    // A tradução, escrita em outra língua em cada janela.
    println!("na barra: {:?}, balões {:?}", words("PageActionView"), open());
    // O que há no balão da tradução: no Edge é uma lista de línguas.
    let choice = if motor() == "edge" { "Combobox" } else { "TabbedPaneTab" };
    let shown = || words(choice).iter().all(|w| !w.is_empty());
    let hidden = || words(choice).iter().all(|w| w.is_empty());
    for x in &w { bar::fold_all(*x); }
    wait("nenhum balão de tradução", &hidden).await;
    click("PageActionView", "Trans").await;
    wait("o balão de tradução em cada janela", &shown).await;
    println!("no balão: {:?}", words(choice));
    // E o que se clica dentro dele.
    click("ImageButton", "Close").await;
    wait("o balão de tradução fechar pelo botão dele", &hidden).await;

    // O menu que o botão direito abre na página também é do navegador.
    let right_click = async || {
        let at = js(&s[0], "(r=>[r.x+r.width/2,r.y+r.height/2])(b.getBoundingClientRect())").await;
        let page = s[0].active_page().await.unwrap();
        for t in ["mouseMoved", "mousePressed", "mouseReleased"] {
            s[0].cdp.send("Input.dispatchMouseEvent", json!({"type": t, "x": at[0], "y": at[1], "button": if t == "mouseMoved" { "none" } else { "right" }, "clickCount": 1}), Some(&page.session_id)).unwrap();
        }
        wait("o menu da página em cada janela", || words("MenuItemView").iter().all(|w| !w.is_empty())).await;
    };
    let no_menu = || words("MenuItemView").iter().all(|w| w.is_empty());
    for x in &s { js(x, "window.minha=1").await; }
    right_click().await;
    println!("menu da página: {:?}", words("MenuItemView"));
    click("MenuItemView", if motor() == "edge" { "Refresh" } else { "Reload" }).await;
    for x in &s { until(x, "window.minha===undefined && document.readyState==='complete'").await; }
    wait("os menus fecharem", &no_menu).await;
    // Fechado sem escolher nada, o das outras também se fecha.
    right_click().await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    bar::fold_all(main);
    wait("os menus das outras fecharem", &no_menu).await;

    // Um item que abre outra aba já a abre em cada janela: nenhuma ganha uma a mais.
    right_click().await;
    click("MenuItemView", "View page source").await;
    for x in &s { wait("o código da página em cada janela", || paths(x).len() == 3).await; }
    tokio::time::sleep(Duration::from_millis(2500)).await;
    for (i, x) in s.iter().enumerate() { assert_eq!(paths(x).len(), 3, "janela {i}: {:?}", paths(x)); }
    let source = s[0].pages().into_iter().find(|p| p.url.starts_with("view-source:")).unwrap();
    s[0].close_tab(&source).await.unwrap();
    for x in &s { wait("o código da página fechar", || paths(x) == ["", "painel"]).await; }

    // Voltar pelo menu: uma vez só, embora a página tenha vindo de um endereço digitado.
    for page in ["zero", "meio", "fim"] {
        e.app.navigate(&ids, &format!("{home}{page}"), false).await.unwrap();
        for x in &s { until(x, &format!("location.pathname==='/{page}' && document.readyState==='complete'")).await; }
    }
    tokio::time::sleep(Duration::from_millis(1000)).await;
    right_click().await;
    click("MenuItemView", "Back").await;
    for x in &s { until(x, "location.pathname==='/meio' && document.readyState==='complete'").await; js(x, "window.minha=1").await; }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for (i, x) in s.iter().enumerate() { assert_eq!(js(x, "[location.pathname, window.minha]").await, json!(["/meio", 1]), "janela {i}"); }

    // Voltar pela barra: a página volta em todas, uma vez só.
    for page in ["um", "dois"] {
        e.app.navigate(&ids, &format!("{home}{page}"), false).await.unwrap();
        for x in &s { until(x, &format!("location.pathname==='/{page}' && document.readyState==='complete'")).await; }
    }
    tokio::time::sleep(Duration::from_millis(1000)).await;
    click("BackForwardButton", "Back").await;
    for x in &s { until(x, "location.pathname==='/um' && document.readyState==='complete'").await; js(x, "window.minha=1").await; }
    tokio::time::sleep(Duration::from_millis(1500)).await;
    for (i, x) in s.iter().enumerate() { assert_eq!(js(x, "[location.pathname, window.minha]").await, json!(["/um", 1]), "janela {i}"); }
    click("ReloadButton", "").await;
    for x in &s { until(x, "window.minha===undefined && document.readyState==='complete'").await; }
    // O endereço digitado logo depois ainda vale, e voltar também se repete com os cliques desligados.
    e.app.navigate(&ids[..1], &format!("{home}tres"), false).await.unwrap();
    for x in &s { until(x, "location.pathname==='/tres' && document.readyState==='complete'").await; }
    let set = |mouse: bool| e.app.save_settings(Settings { sync: SyncOptions { mouse, ..Default::default() }, ..e.app.store.settings().unwrap() });
    set(false).await.unwrap();
    click("BackForwardButton", "Back").await;
    for x in &s { until(x, "location.pathname==='/um' && document.readyState==='complete'").await; }
    set(true).await.unwrap();

    // Em pausa, o clique fica só na principal.
    click_extension("Carteira").await;
    settle(1, "abrir").await;
    e.app.pause_sync(Some(true)).await;
    e.app.follow_click(x, y, || {}).await.unwrap();
    for _ in 0..50 { if wallets().await[0] == 0 { break; } tokio::time::sleep(Duration::from_millis(100)).await; }
    tokio::time::sleep(Duration::from_millis(1200)).await;
    assert_eq!(wallets().await, [0, 1, 1], "em pausa, só a principal muda");
    e.app.pause_sync(Some(false)).await;
    e.app.stop_sync().await;
    for x in &s {
        let all = x.cdp.call("Target.getTargets", json!({"filter": [{"type": "page"}]}), None).await.unwrap();
        assert!(all["targetInfos"].as_array().unwrap().iter().all(|t| !t["url"].as_str().unwrap().ends_with("/p.html") || t["attached"] == false), "{all}");
    }
}

/// Janelas iguais em sincronia, uma principal e as outras. `wallet`: com a extensão "Carteira", cujo balão é `p.html`.
async fn in_sync(count: usize, wallet: bool) -> (Env, Vec<String>, Vec<Arc<Session>>, String) {
    use axum::{extract::Request, response::Html, Router};
    let e = env().await;
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let home = format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port());
    // `/pede` só pede quando é recarregada. Pede o lugar: o Edge responde sozinho a um pedido de avisos, só com um sino na barra.
    let page = |req: Request| { let html = format!("<!doctype html><html lang=en><title>{0}</title><p>{0}</p><a id=elo href='{0}+'>elo</a>\
        <script>if(location.pathname==='/pede'&&performance.getEntriesByType('navigation')[0].type==='reload')navigator.geolocation.getCurrentPosition(()=>window.resposta='deixou',e=>window.resposta=e.message)</script>", req.uri().path()); async { Html(html) } };
    tokio::spawn(async move { axum::serve(l, Router::new().fallback(page)).await.unwrap() });
    if wallet {
        let dir = e.dir.join("Carteira");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("p.html"), WALLET).unwrap();
        std::fs::write(dir.join("p.js"), "").unwrap();
        install_action(&e, "Carteira", json!({"default_popup": "p.html"}), "");
    }
    let fingerprint = Fingerprint { language_source: Source::Custom, languages: vec!["en-US".into()], ..Default::default() };
    let ids: Vec<String> = e.app.create_profiles(Profile { start_urls: vec![home.clone()], fingerprint, ..profile(&motor(), "Igual") }, count).unwrap().into_iter().map(|p| p.id).collect();
    e.app.open_many(&ids, Some(layout::Arrange::default()), OpenWith::default()).await.unwrap();
    let s: Vec<Arc<Session>> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    for x in &s { until(x, "document.readyState==='complete' && !!document.querySelector('#elo')").await; }
    // O navegador pode desligar uma extensão logo depois de abrir, e o app a liga de novo: isso fecharia o balão dela.
    if wallet { tokio::time::sleep(Duration::from_secs(7)).await; }
    e.app.start_sync(&ids[0], &ids).await.unwrap();
    (e, ids, s, home)
}

/// Os balões da "Carteira" em cada janela: se o app acompanha cada um.
async fn wallets(s: &[Arc<Session>]) -> Vec<Vec<bool>> {
    let mut all = vec![];
    for x in s {
        let found = x.cdp.call("Target.getTargets", json!({"filter": [{"type": "page"}]}), None).await.unwrap();
        all.push(found["targetInfos"].as_array().unwrap().iter().filter(|t| t["url"].as_str().unwrap().ends_with("/p.html")).map(|t| t["attached"] == true).collect());
    }
    all
}

/// Espera os balões da "Carteira" ficarem como se quer.
async fn wallets_are(s: &[Arc<Session>], what: &str, ok: impl Fn(&[Vec<bool>]) -> bool) {
    let mut now = vec![];
    for _ in 0..100 {
        now = wallets(s).await;
        if ok(&now) { return; }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("não aconteceu: {what}: {now:?}");
}

/// Abre o menu do botão direito na página. Não espera a resposta: ela só vem com o menu fechado.
async fn open_menu(s: &Session) {
    let (at, page) = (js(s, "(r=>[r.x+20,r.y+r.height/2])(document.querySelector('p').getBoundingClientRect())").await, s.active_page().await.unwrap());
    for t in ["mousePressed", "mouseReleased"] {
        s.cdp.send("Input.dispatchMouseEvent", json!({"type": t, "x": at[0], "y": at[1], "button": "right", "clickCount": 1}), Some(&page.session_id)).unwrap();
    }
}

/// Voltar pelo teclado não chega à barra: as outras janelas só sabem que a página mudou. Logo depois de um voltar pelo menu da
/// página, ele era tomado pela repetição daquele, e as outras ficavam para trás.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn voltar_pelo_teclado_depois_do_menu_da_pagina_ainda_vale() {
    if !has_bar() { return; }
    use colmeia_core::bar;
    let (e, ids, s, home) = in_sync(2, false).await;
    for page in ["um", "dois"] {
        e.app.navigate(&ids, &format!("{home}{page}"), false).await.unwrap();
        for x in &s { until(x, &format!("location.pathname==='/{page}' && document.readyState==='complete'")).await; }
    }
    tokio::time::sleep(Duration::from_millis(1000)).await;
    // Voltar de um link para a última página digitada não é avisado às outras, e a marca do menu fica para o próximo voltar.
    mouse(&s[0], "#elo").await;
    for x in &s { until(x, "location.pathname==='/dois+' && document.readyState==='complete'").await; }
    open_menu(&s[0]).await;
    let w: Vec<isize> = s.iter().map(|x| x.window().unwrap()).collect();
    wait("o menu nas duas", || w.iter().all(|w| !bar::buttons_of(*w, "MenuItemView").is_empty())).await;
    click_bar(&e, w[0], "MenuItemView", "Back", true).await;
    for x in &s { until(x, "location.pathname==='/dois' && document.readyState==='complete'").await; }
    // Para o sincronizador, é o mesmo que Alt+seta.
    js(&s[0], "void history.back()").await;
    for x in &s { until(x, "location.pathname==='/um' && document.readyState==='complete'").await; js(x, "window.minha=1").await; }
    tokio::time::sleep(Duration::from_millis(2500)).await;
    for (i, x) in s.iter().enumerate() { assert_eq!(js(x, "[location.pathname, window.minha]").await, json!(["/um", 1]), "janela {i}"); }
}

/// O pedido que a página faz ao recarregar é a pessoa quem responde, em cada janela. Ele contava como um balão aberto pelo clique
/// na barra, e o sincronizador o fechava com o próximo.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn pedido_de_permissao_depois_de_recarregar_espera_a_pessoa() {
    if !has_bar() { return; }
    use colmeia_core::bar;
    let (e, ids, s, home) = in_sync(2, true).await;
    let w: Vec<isize> = s.iter().map(|x| x.window().unwrap()).collect();
    e.app.navigate(&ids, &format!("{home}pede"), false).await.unwrap();
    for x in &s { until(x, "location.pathname==='/pede' && document.readyState==='complete'").await; }
    tokio::time::sleep(Duration::from_millis(1000)).await;
    click_bar(&e, w[0], "ReloadButton", "", true).await;
    let asking = || w.iter().all(|w| bar::bubbles(*w).len() == 1);
    wait("o pedido nas duas", &asking).await;
    // Os balões que aparecem no segundo depois de um clique são tidos como dele.
    tokio::time::sleep(Duration::from_millis(1200)).await;
    click_extension(&e, w[0], "Carteira", false).await;
    wallets_are(&s, "o balão nas duas", |n| n.iter().all(|n| n.len() == 1)).await;
    let mut r = Default::default();
    unsafe { windows::Win32::UI::WindowsAndMessaging::GetWindowRect(windows::Win32::Foundation::HWND(w[0] as _), &mut r).unwrap() };
    e.app.follow_click(r.left + 60, r.bottom - 60, || {}).await.unwrap();
    wallets_are(&s, "o balão fechar nas duas", |n| n.iter().all(|n| n.is_empty())).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    for (i, x) in s.iter().enumerate() { assert_eq!(js(x, "navigator.permissions.query({name:'geolocation'}).then(p=>[p.state, window.resposta ?? 'sem resposta'])").await, json!(["prompt", "sem resposta"]), "janela {i}"); }
    assert!(asking(), "o pedido saiu da vista");
    // O Edge conta a caixa do pedido como mais uma página, e ela abria uma aba em branco na outra janela.
    for x in &s { assert_eq!(paths(x), ["pede"]); }
}

/// O balão de uma extensão que o app acompanha não se fecha com um clique fora. Uma janela que saía da sincronia com um aberto ficava
/// com ele preso.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn janela_tirada_da_sincronia_solta_o_balao() {
    if !has_bar() { return; }
    let (e, ids, s, _) = in_sync(3, true).await;
    click_extension(&e, s[0].window().unwrap(), "Carteira", true).await;
    wallets_are(&s, "o balão em cada janela", |n| n.iter().all(|n| n.len() == 1)).await;
    wait("o balão na principal", || !s[0].popups().is_empty()).await;
    // As outras só passam a acompanhar o delas com o que se faz no da principal.
    let sid = s[0].popups()[0].session_id.clone();
    for i in 0..80 {
        if wallets(&s).await == [[true]; 3] { break; }
        let _ = s[0].cdp.call("Input.dispatchMouseEvent", json!({"type": "mouseMoved", "x": 20 + i, "y": 120, "button": "none"}), Some(&sid)).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // Uma ação ainda em curso, ao ver a janela fora, também soltaria o balão.
    tokio::time::sleep(Duration::from_millis(2000)).await;
    assert_eq!(wallets(&s).await, [[true]; 3]);
    e.app.sync_member(&ids[1], false).await.unwrap();
    wallets_are(&s, "a que saiu soltar o balão, e só ela", |n| n == [[true], [false], [true]]).await;
}

/// Uma janela sem a extensão e outra de outro motor não têm o que apertar: as abas delas continuam as da principal, e voltar funciona.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn cliques_na_barra_com_janelas_diferentes() {
    if !has_bar() { return; }
    use axum::{extract::Request, response::Html, Router};
    use colmeia_core::bar;
    let e = env().await;
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let home = format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port());
    let page = |req: Request| { let html = format!("<!doctype html><html lang=en><title>{0}</title><p>{0}</p>", req.uri().path()); async { Html(html) } };
    tokio::spawn(async move { axum::serve(l, Router::new().fallback(page)).await.unwrap() });
    let direct = install_action(&e, "Direta", json!({}), &format!("chrome.action.onClicked.addListener(()=>chrome.tabs.create({{url:'{home}direta'}}))"));
    let mut ids = vec![];
    let account = install_action(&e, "Conta", json!({}), "chrome.action.onClicked.addListener(()=>chrome.tabs.create({url:'conta.html'}));chrome.contextMenus.create({id:'so',title:'Só aqui'},()=>chrome.runtime.lastError)");
    std::fs::write(e.app.store.extension_dir(&account).join("conta.html"), "<title>Conta</title>").unwrap();
    // Uma extensão nova vale para todos os perfis, menos os que a dispensam.
    for (engine, excluded_extension_ids) in [(motor(), vec![]), (motor(), vec![direct, account]), ("firefox".to_string(), vec![])] {
        ids.push(e.app.create_profiles(Profile { excluded_extension_ids, start_urls: vec![home.clone()], ..profile(&engine, &engine) }, 1).unwrap().remove(0).id);
    }
    e.app.open_many(&ids, Some(layout::Arrange::default()), OpenWith::default()).await.unwrap();
    let s: Vec<Arc<Session>> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    for x in &s { until(x, "document.readyState==='complete' && !!document.querySelector('p')").await; }
    tokio::time::sleep(Duration::from_secs(7)).await;
    e.app.start_sync(&ids[0], &ids).await.unwrap();
    let main = s[0].window().unwrap();
    click_extension(&e, main, "Direta", true).await;
    for x in &s { wait("uma aba a mais em cada janela", || x.pages().len() == 2).await; }
    assert_eq!(paths(&s[0]), ["", "direta"]);
    let page = s[0].pages().remove(1);
    s[0].close_tab(&page).await.unwrap();
    for x in &s { wait("a aba fechar em cada janela", || paths(x) == [""]).await; }
    // Onde a extensão não está, uma aba vazia guarda o lugar da página dela, e sai junto.
    click_extension(&e, main, "Conta", true).await;
    for x in &s { wait("o lugar da página da extensão", || x.pages().len() == 2).await; }
    assert_eq!(paths(&s[0]), ["", "conta.html"]);
    let page = s[0].pages().remove(1);
    s[0].close_tab(&page).await.unwrap();
    tokio::time::sleep(Duration::from_secs(11)).await;
    for x in &s { wait("a aba vazia sair", || paths(x) == [""]).await; }
    for page in ["um", "dois"] {
        e.app.navigate(&ids, &format!("{home}{page}"), false).await.unwrap();
        for x in &s { until(x, &format!("location.pathname==='/{page}' && document.readyState==='complete'")).await; }
    }
    tokio::time::sleep(Duration::from_millis(1000)).await;
    for (button, page) in [("Back", "um"), ("Forward", "dois")] {
        click_bar(&e, main, "BackForwardButton", button, true).await;
        for x in &s { until(x, &format!("location.pathname==='/{page}' && document.readyState==='complete'")).await; }
        tokio::time::sleep(Duration::from_millis(1500)).await;
        for (i, x) in s.iter().enumerate() { assert_eq!(js(x, "location.pathname").await, json!(format!("/{page}")), "janela {i}"); }
    }
    for x in &s { js(x, "window.minha=1").await; }
    click_bar(&e, main, "ReloadButton", "", true).await;
    for x in &s { until(x, "window.minha===undefined && document.readyState==='complete'").await; }

    // Um item que a extensão põe no menu da página, e a outra janela não tem: lá ele ficava aberto e engolia o clique seguinte.
    for x in &s { js(x, "window.cliques=0;addEventListener('click',()=>cliques++);1").await; }
    let menus = || s[..2].iter().map(|x| bar::buttons_of(x.window().unwrap(), "MenuItemView").into_iter().map(|b| b.0).collect::<Vec<_>>()).collect::<Vec<_>>();
    open_menu(&s[0]).await;
    wait("o menu nas duas", || menus().iter().all(|n| !n.is_empty())).await;
    assert_eq!(menus().iter().map(|n| n.iter().any(|n| n == "Só aqui")).collect::<Vec<_>>(), [true, false]);
    click_bar(&e, main, "MenuItemView", "Só aqui", true).await;
    wait("o menu das duas fechar", || menus().iter().all(|n| n.is_empty())).await;
    mouse(&s[0], "p").await;
    for x in &s { until(x, "cliques===1").await; }
}

/// Voltar, recarregar e as extensões agem na aba que está à frente, que em cada janela pode ser outra; e o menu do botão direito
/// dentro de um balão se fecha sem levar o balão junto.
#[tokio::test(flavor = "multi_thread")]
#[ignore = "abre navegadores de verdade"]
async fn cliques_na_barra_agem_na_aba_certa() {
    if !has_bar() { return; }
    use axum::{extract::Request, response::Html, Router};
    use colmeia_core::bar;
    let e = env().await;
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let home = format!("http://127.0.0.1:{}/", l.local_addr().unwrap().port());
    // A imagem de `/presa` nunca chega: a página continua carregando.
    let page = |req: Request| async move {
        let path = req.uri().path().to_string();
        if path == "/nunca" { tokio::time::sleep(Duration::from_secs(120)).await; }
        Html(format!("<!doctype html><html lang=en><title>{path}</title><p>{path}</p>{}", if path == "/presa" { "<img src=nunca>" } else { "" }))
    };
    tokio::spawn(async move { axum::serve(l, Router::new().fallback(page)).await.unwrap() });
    // O balão mostra uma página em cada janela, como o de uma carteira com e sem conta.
    let dir = e.dir.join("Carteira");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("p.html"), "<!doctype html><body style='width:280px;height:200px'><script src=i.js></script>").unwrap();
    std::fs::write(dir.join("i.js"), "location.replace(navigator.language.startsWith('en')?'conta.html':'nova.html')").unwrap();
    for page in ["conta", "nova"] { std::fs::write(dir.join(format!("{page}.html")), WALLET).unwrap(); }
    std::fs::write(dir.join("p.js"), "entrar.onclick=()=>diz.textContent='entrou '+senha.value").unwrap();
    let extensions = [
        install_action(&e, "Carteira", json!({"default_popup": "p.html"}), ""),
        install_action(&e, "Tesoura", json!({}), "chrome.action.onClicked.addListener(t=>chrome.tabs.remove(t.id))"),
    ];
    let mut ids = vec![];
    for (name, lang) in [("Principal", "en-US"), ("Alemã", "de-DE")] {
        let fingerprint = Fingerprint { language_source: Source::Custom, languages: vec![lang.into()], ..Default::default() };
        ids.push(e.app.create_profiles(Profile { extension_ids: extensions.to_vec(), start_urls: vec![home.clone(), format!("{home}b")], fingerprint, ..profile(&motor(), name) }, 1).unwrap().remove(0).id);
    }
    e.app.open_many(&ids, Some(layout::Arrange::default()), OpenWith::default()).await.unwrap();
    let s: Vec<Arc<Session>> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    for x in &s { wait("as duas abas", || paths(x) == ["", "b"]).await; }
    tokio::time::sleep(Duration::from_secs(if motor() == "chrome" { 22 } else { 7 })).await;
    let main = s[0].window().unwrap();
    let front = async |x: &Session, i: usize| { x.cdp.call("Target.activateTarget", json!({"targetId": x.pages()[i].target_id}), None).await.unwrap(); };
    let eval = async |x: &Session, i: usize, js: &str| x.cdp.eval(&x.pages()[i].session_id, js).await.unwrap_or_default();
    let becomes = async |i: usize, tab: usize, js: &str| {
        for _ in 0..80 { if eval(&s[i], tab, js).await == true { return; } tokio::time::sleep(Duration::from_millis(100)).await; }
        panic!("janela {i}, aba {tab}: {js}");
    };
    front(&s[0], 1).await;
    front(&s[1], 0).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    e.app.start_sync(&ids[0], &ids).await.unwrap();

    // Recarregar a segunda aba da principal recarrega a segunda das outras, e não a que elas mostram.
    for x in &s { for i in 0..2 { eval(x, i, "window.minha=1").await; } }
    click_bar(&e, main, "ReloadButton", "", true).await;
    for i in 0..2 { becomes(i, 1, "window.minha===undefined && document.readyState==='complete'").await; }
    for (i, x) in s.iter().enumerate() { assert_eq!(eval(x, 0, "window.minha").await, 1, "janela {i}"); }

    // Com a página da outra ainda carregando, recarregar é recarregar, e não parar.
    eval(&s[1], 1, "location.href='/presa'").await;
    becomes(1, 1, "location.pathname==='/presa' && !!document.querySelector('img') && (window.minha=1)===1").await;
    click_bar(&e, main, "ReloadButton", "", true).await;
    becomes(1, 1, "window.minha===undefined && !!document.querySelector('img')").await;
    // E parar é parar: a que já tinha terminado não recarrega.
    eval(&s[1], 1, "location.href='/pronta'").await;
    eval(&s[0], 1, "location.href='/presa'").await;
    becomes(1, 1, "location.pathname==='/pronta' && document.readyState==='complete' && (window.minha=1)===1").await;
    becomes(0, 1, "location.pathname==='/presa' && !!document.querySelector('img') && document.readyState==='interactive'").await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    click_bar(&e, main, "ReloadButton", "", true).await;
    becomes(0, 1, "document.readyState==='complete'").await;
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(eval(&s[1], 1, "[location.pathname, window.minha]").await, json!(["/pronta", 1]));

    // O balão com outra página não atrasa o que se faz nele.
    click_extension(&e, main, "Carteira", true).await;
    wait("o balão na principal", || !s[0].popups().is_empty()).await;
    let sid = s[0].popups()[0].session_id.clone();
    for _ in 0..80 { if s[0].cdp.eval(&sid, "document.readyState==='complete' && !!window.entrar?.onclick").await.is_ok_and(|v| v == true) { break; } tokio::time::sleep(Duration::from_millis(100)).await; }
    tokio::time::sleep(Duration::from_millis(800)).await;
    let mouse = async |kind: &str, button: &str, at: &Value| { s[0].cdp.call("Input.dispatchMouseEvent", json!({"type": kind, "x": at[0], "y": at[1], "button": button, "clickCount": 1}), Some(&sid)).await.unwrap(); };
    let place = async |what: &str| s[0].cdp.eval(&sid, &format!("(r=>[r.x+r.width/2,r.y+r.height/2])({what}.getBoundingClientRect())")).await.unwrap();
    let field = place("senha").await;
    for t in ["mousePressed", "mouseReleased"] { mouse(t, "left", &field).await; }
    colmeia_core::sync::type_slowly(&s[0], &sid, "segredo", 20).await.unwrap();
    for i in 0..40 { mouse("mouseMoved", "none", &json!([20 + i * 5, 120])).await; tokio::time::sleep(Duration::from_millis(45)).await; }
    let at = place("entrar").await;
    for t in ["mousePressed", "mouseReleased"] { mouse(t, "left", &at).await; }
    let started = std::time::Instant::now();
    let said = async |x: &Session| match x.popups().first() { Some(p) => x.cdp.eval(&p.session_id, "location.pathname+' '+window.diz?.textContent").await.unwrap_or_default(), None => Value::Null };
    for _ in 0..80 { if said(&s[1]).await == "/nova.html entrou segredo" { break; } tokio::time::sleep(Duration::from_millis(100)).await; }
    assert_eq!((said(&s[0]).await, said(&s[1]).await), (json!("/conta.html entrou segredo"), json!("/nova.html entrou segredo")));
    println!("no balão com outra página: {:?}", started.elapsed());

    // O menu do botão direito, dentro do balão: fechado sem escolher nada, só ele se fecha.
    let w: Vec<isize> = s.iter().map(|x| x.window().unwrap()).collect();
    let menus = || w.iter().map(|w| bar::buttons_of(*w, "MenuItemView").len()).collect::<Vec<_>>();
    for t in ["mousePressed", "mouseReleased"] { s[0].cdp.send("Input.dispatchMouseEvent", json!({"type": t, "x": field[0], "y": field[1], "button": "right", "clickCount": 1}), Some(&sid)).unwrap(); }
    wait("o menu em cada janela", || menus().iter().all(|n| *n > 0)).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    bar::fold(main, &[]);
    wait("os menus fecharem", || menus().iter().all(|n| *n == 0)).await;
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert_eq!((said(&s[0]).await, said(&s[1]).await), (json!("/conta.html entrou segredo"), json!("/nova.html entrou segredo")), "os balões continuam abertos");
    bar::fold_all(main);
    wait("o balão da outra fechar", || w.iter().all(|w| bar::bubbles(*w).is_empty())).await;

    // A extensão que fecha a aba em uso fecha a mesma nas outras.
    front(&s[1], 0).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    click_extension(&e, main, "Tesoura", true).await;
    for x in &s { wait("a segunda aba fechar", || paths(x) == [""]).await; }
}

/// Uma extensão pode abrir uma página assim que entra, e o site dela também só pode ver a identidade do perfil.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn boas_vindas_da_extensao_tem_a_identidade() {
    let (e, (port, log)) = (env().await, watching_site().await);
    let install = |name: &str, extra: Value, code: &str| {
        let dir = e.dir.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let mut manifest = json!({"manifest_version": 3, "name": name, "version": "1.0"});
        manifest.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        std::fs::write(dir.join("manifest.json"), manifest.to_string()).unwrap();
        std::fs::write(dir.join("f.js"), code).unwrap();
        colmeia_core::extensions::install_from_path(&e.app.store, &dir).unwrap().id
    };
    let welcome = format!("chrome.runtime.onInstalled.addListener(() => chrome.tabs.create({{url: 'http://127.0.0.1:{port}/boasvindas'}}))");
    let background = if motor() == "firefox" { json!({"scripts": ["f.js"]}) } else { json!({"service_worker": "f.js"}) };
    let mut ids = vec![install("boas-vindas", json!({"background": background}), &welcome)];
    // As que entram depois dela dão tempo à página.
    ids.extend((0..5).map(|i| install(&format!("vazia-{i}"), json!({}), "")));
    let p = e.app.create_profiles(Profile { extension_ids: ids.clone(), start_urls: vec![format!("http://127.0.0.1:{port}/inicial")], ..elsewhere("Boas-vindas") }, 1).unwrap().remove(0);
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    let saw = |page: &str| log.lock().unwrap().iter().any(|v| v["pagina"] == page);
    wait("a inicial e a de boas-vindas", || saw("/inicial") && saw("/boasvindas")).await;
    // O navegador pode desligar uma extensão logo depois de abrir, e o app a liga de novo.
    tokio::time::sleep(Duration::from_secs(7)).await;
    let right = || {
        let all = log.lock().unwrap().clone();
        println!("{}: {all:?}", motor());
        assert!(all.iter().all(|v| v["fuso"] == "Asia/Tokyo" && v["horas"] == -540 && v["nucleos"] == p.fingerprint.cpu_cores.unwrap()), "{all:?}");
    };
    right();
    if motor() != "firefox" {
        assert_eq!(extensions_on(&s).await, ids.len());
    }
    e.app.close_all().await;
    // Nas próximas aberturas elas já nascem com o navegador, que guarda as que recebeu. Tiradas do perfil, saem dele também.
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && !!window.visto").await;
    tokio::time::sleep(Duration::from_secs(2)).await;
    right();
    e.app.close_all().await;
    // Uma extensão instalada vale para todos: além de não escolhida, precisa estar tirada deste.
    e.app.store.edit_profile(&p.id, |p| { p.extension_ids.clear(); p.excluded_extension_ids = ids.clone(); Ok(()) }).unwrap();
    let s = e.app.open(&p.id, OpenWith::default()).await.unwrap();
    until(&s, "document.readyState==='complete' && !!window.visto").await;
    if motor() != "firefox" {
        assert_eq!(extensions_on(&s).await, 0);
    }
    e.app.close_all().await;
}

/// Vivaldi, Opera e outros têm numeração própria: sem janela, os sites precisam ver a versão do Chromium, e não a deles.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn motor_com_numeracao_propria() {
    let (e, (port, _)) = (env().await, watching_site().await);
    let light = e.app.store.added_engines().unwrap().into_iter().find(|x| x.kind == EngineKind::Light).expect("defina LEVE");
    // O mesmo programa, que não traz a versão no arquivo: vale a que o app anotou.
    assert!(!light.version.starts_with("7."));
    e.app.store.save_engine(&Engine { id: "outro".into(), version: "7.1.3570.39".into(), origin: "custom".into(), ..light.clone() }).unwrap();
    let look = "Promise.all([navigator.userAgent, navigator.userAgentData.getHighEntropyValues(['fullVersionList'])]).then(x => JSON.stringify(x))";
    let mut seen = vec![];
    for (name, engine) in [("Certo", light.id.as_str()), ("Outro", "outro"), ("Outro de novo", "outro")] {
        let p = e.app.create_profiles(Profile { start_urls: vec![format!("http://localhost:{port}/a")], ..profile(engine, name) }, 1).unwrap().remove(0);
        let begun = std::time::Instant::now();
        let s = e.app.open(&p.id, OpenWith { headless: true, ..Default::default() }).await.unwrap();
        until(&s, "document.readyState==='complete' && !!window.visto").await;
        let now = js(&s, look).await;
        println!("{name}, {} ms: {now}", begun.elapsed().as_millis());
        seen.push(now);
        e.app.close_all().await;
    }
    assert!(seen.iter().all(|x| *x == seen[0]) && !seen[0].to_string().contains("Chrome/7."), "{seen:#?}");
}

#[tokio::test]
async fn cada_perfil_novo_tem_cor_e_avatar_so_dele() {
    let e = env().await;
    let blank = |n: &str| Profile { color: String::new(), ..profile("brave", n) };
    // Pela tela, pela API e por planilha ao mesmo tempo.
    let many = ["Um", "Dois", "Três"].map(|n| { let (app, p) = (e.app.clone(), blank(n)); tokio::task::spawn_blocking(move || app.create_profiles(p, 5).unwrap()) });
    futures_util::future::join_all(many).await.into_iter().for_each(|r| { r.unwrap(); });
    let all = || e.app.store.all_profiles().unwrap();
    let colors = || all().into_iter().map(|p| p.color).collect::<HashSet<_>>();
    assert_eq!((all().len(), colors().len(), all().iter().map(|p| p.avatar).collect::<HashSet<_>>().len()), (15, 15, 15));
    // Uma cor escolhida vale para todos os criados com ela, e as próximas continuam diferentes.
    let red = e.app.create_profiles(Profile { color: "#ff0000".into(), ..blank("Vermelho") }, 2).unwrap();
    assert!(red.iter().all(|p| p.color == "#ff0000") && red[0].avatar != red[1].avatar);
    // Pedir outra sempre muda, e não repete a de ninguém.
    let ids: Vec<String> = red.iter().map(|p| p.id.clone()).collect();
    for _ in 0..3 {
        let before = colors();
        e.app.recolor(&ids).unwrap();
        let now: HashSet<String> = ids.iter().map(|id| e.app.store.profile(id).unwrap().color).collect();
        assert!(now.len() == 2 && now.is_disjoint(&before), "{now:?} {before:?}");
    }
    let looks: HashSet<u32> = all().iter().map(|p| p.avatar).collect();
    assert!(!looks.contains(&e.app.new_avatar().unwrap()));
    // Pela API pode vir qualquer texto.
    let paint = |c: &str| e.app.patch_profiles(&ids, json!({"color": c}).as_object().unwrap());
    assert!(paint("red").is_err() && paint("").is_err() && paint("#12ab9f").is_ok());
    assert!(e.app.create_profiles(Profile { color: "red".into(), ..blank("x") }, 1).is_err());
}

/// As plaquinhas à vista logo acima desta janela, com o lugar de cada uma.
fn plates_on(window: isize) -> Vec<(isize, windows::Win32::Foundation::RECT)> {
    use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
    let (mut found, mut last) = (vec![], None);
    let mut r = RECT::default();
    // SAFETY: só consulta as janelas.
    unsafe {
        let _ = GetWindowRect(HWND(window as _), &mut r);
        while let Ok(h) = FindWindowExW(None, last, colmeia_core::plate::CLASS, None) {
            let mut at = RECT::default();
            let mine = GetWindow(h, GW_HWNDNEXT).is_ok_and(|x| x.0 as isize == window);
            if mine && IsWindowVisible(h).as_bool() && GetWindowRect(h, &mut at).is_ok() && at.left >= r.left && at.right <= r.right && at.top >= r.top && at.bottom <= r.bottom {
                found.push((h.0 as isize, at));
            }
            last = Some(h);
        }
    }
    found
}

/// O nome, a cor e o avatar ficam no alto de cada janela, só no espaço livre da barra de título.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn plaquinha_com_o_nome_do_perfil() {
    use windows::Win32::{Foundation::*, UI::WindowsAndMessaging::*};
    let e = env().await;
    let ids: Vec<String> = ["Azul", "Café 東京"].map(|n| e.app.create_profiles(Profile { color: String::new(), ..profile(&motor(), n) }, 1).unwrap().remove(0).id).into();
    let of = |id: &str| e.app.store.profile(id).unwrap();
    assert!(of(&ids[0]).color != of(&ids[1]).color && of(&ids[0]).avatar != of(&ids[1]).avatar);
    assert!(e.app.open_many(&ids, None, Default::default()).await.unwrap().iter().all(|o| o.ok));
    e.app.arrange(&ids, &colmeia_core::layout::Arrange { gap: 8, ..Default::default() }).await.unwrap();
    let s: Vec<_> = ids.iter().map(|id| e.app.session(id).unwrap()).collect();
    let w: Vec<isize> = s.iter().map(|s| s.window().unwrap()).collect();
    let one = |w: isize| plates_on(w).first().copied();
    let wide = |r: RECT| r.right - r.left > 2 * (r.bottom - r.top);
    // Nada do navegador fica embaixo: nem aba, nem botão.
    let free = |w: isize, r: RECT| (0..=8).all(|i| {
        let (x, y) = (r.left + (r.right - 1 - r.left) * i / 8, (r.top + r.bottom) / 2);
        // SAFETY: só pergunta à janela o que há no ponto.
        unsafe { SendMessageW(HWND(w as _), WM_NCHITTEST, None, Some(LPARAM((((y as u32) << 16) | (x as u32 & 0xffff)) as isize))) }.0 as u32 == HTCAPTION
    });
    for x in &w { wait("a plaquinha com o nome", || one(*x).is_some_and(|p| wide(p.1) && free(*x, p.1))).await; }
    // Um nome maior ocupa mais lugar.
    let before = one(w[0]).unwrap().1;
    e.app.patch_profiles(&ids[..1], json!({"name": "Azul de um nome bem comprido", "color": "#f2d04c"}).as_object().unwrap()).unwrap();
    wait("o nome novo", || one(w[0]).is_some_and(|p| p.1.right - p.1.left > before.right - before.left + 30)).await;
    // Com muitas abas, encolhe em vez de cobri-las.
    for _ in 0..14 { s[0].open_tab("about:blank", json!({})).await.unwrap(); }
    tokio::time::sleep(Duration::from_millis(2500)).await;
    wait("a plaquinha dar lugar às abas", || one(w[0]).is_none_or(|p| !wide(p.1) && free(w[0], p.1))).await;
    println!("{}: com 15 abas, {:?}", motor(), one(w[0]).map(|p| p.1.right - p.1.left));
    for p in s[0].pages().into_iter().skip(1) { let _ = s[0].close_tab(&p).await; }
    wait("o nome voltar", || one(w[0]).is_some_and(|p| wide(p.1) && free(w[0], p.1))).await;
    // Maximizada, minimizada, escondida e de volta.
    let _ = unsafe { ShowWindow(HWND(w[0] as _), SW_MAXIMIZE) };
    tokio::time::sleep(Duration::from_millis(2500)).await;
    wait("a plaquinha na janela maximizada", || one(w[0]).is_some_and(|p| free(w[0], p.1))).await;
    let hwnd = one(w[0]).unwrap().0;
    let seen = || unsafe { IsWindowVisible(HWND(hwnd as _)).as_bool() };
    // Um vídeo em tela cheia tem a mesma largura da janela maximizada, mas não tem barra.
    let fox = s[0].cdp.is_firefox();
    let whole = async |on: bool| {
        if fox {
            // SAFETY: a tecla vai só para a janela do teste.
            for m in [WM_KEYDOWN, WM_KEYUP] { unsafe { PostMessageW(Some(HWND(w[0] as _)), m, WPARAM(0x7a), LPARAM(0x0057_0001)) }.unwrap(); }
            return;
        }
        let id = s[0].cdp.call("Browser.getWindowForTarget", json!({"targetId": s[0].pages()[0].target_id}), None).await.unwrap()["windowId"].clone();
        s[0].cdp.call("Browser.setWindowBounds", json!({"windowId": id, "bounds": {"windowState": if on { "fullscreen" } else { "normal" }}}), None).await.unwrap();
    };
    whole(true).await;
    wait("sumir na tela cheia", || !seen()).await;
    whole(false).await;
    wait("voltar da tela cheia", seen).await;
    e.app.windows(&ids[..1], "minimize").await.unwrap();
    wait("sumir com a janela minimizada", || !seen()).await;
    e.app.windows(&ids[..1], "focus").await.unwrap();
    wait("voltar com a janela", seen).await;
    e.app.hide_profiles(&ids[..1], true).await;
    wait("sumir com a janela escondida", || !seen()).await;
    e.app.hide_profiles(&ids[..1], false).await;
    wait("voltar com a janela escondida", || one(w[0]).is_some()).await;
    // Dá para desligar com tudo aberto.
    let set = |on: bool| colmeia_core::model::Settings { name_plate: on, ..e.app.store.settings().unwrap() };
    e.app.save_settings(set(false)).await.unwrap();
    wait("nenhuma plaquinha", || w.iter().all(|w| one(*w).is_none())).await;
    e.app.save_settings(set(true)).await.unwrap();
    wait("as duas de volta", || w.iter().all(|w| one(*w).is_some())).await;
    let left = one(w[1]).unwrap().0;
    e.app.close_all().await;
    wait("ir embora com o navegador", || !unsafe { IsWindow(Some(HWND(left as _))).as_bool() }).await;
}
