//! O que os roteiros encontram pelo caminho: quadros, componentes, campos difíceis e páginas lentas.
//! `cargo test -p colmeia-core --test roteiros -- --ignored`

mod common;

use colmeia_core::{app::OpenWith, automation::{RunBy, RunProfile}, model::*};
use common::*;
use serde_json::{json, Value};
use std::{sync::{atomic::Ordering, Arc}, time::{Duration, Instant}};

async fn run(e: &Env, id: &str, steps: Value) -> RunProfile {
    let s = script(&e.app, "roteiro", steps);
    e.app.run_script(&s.id, RunOptions { profile_ids: vec![id.into()], ..Default::default() }, RunBy::Person).unwrap();
    finished(&e.app).await.profiles.remove(0)
}

async fn frames(engine: &str) {
    let e = env().await;
    let id = e.app.create_profiles(profile(engine, "Quadros"), 1).unwrap().remove(0).id;
    let file = e.dir.join("anexo.txt");
    std::fs::write(&file, "x").unwrap();
    let mut steps = vec![
        json!({"type": "goto", "url": format!("http://127.0.0.1:{}/quadros", e.port)}),
        json!({"type": "type", "selector": "meu-campo >> input", "text": "na som"}),
        json!({"type": "type", "selector": "#sombra", "text": "bra"}),
        json!({"type": "click", "selector": "texto=Na sombra"}),
        json!({"type": "extract", "selector": "#sombra", "name": "sombra"}),
        json!({"type": "extract", "selector": "meu-campo >> button", "name": "botao"}),
    ];
    for (name, at) in [("perto", "#perto"), ("longe", "iframe[name=longe]"), ("fundo", "#perto >> iframe")] {
        steps.extend([
            json!({"type": "type", "selector": format!("{at} >> #campo"), "text": format!("texto {name}")}),
            json!({"type": "press", "key": "Enter"}),
            json!({"type": "select", "selector": format!("{at} >> #op"), "value": "dois"}),
            json!({"type": "upload", "selector": format!("{at} >> #arq"), "path": file}),
            json!({"type": "click", "selector": format!("{at} >> texto=Ir")}),
            json!({"type": "eval", "code": "return 1", "name": "x"}),
            json!({"type": "if", "condition": {"test": "exists", "selector": format!("{at} >> #escondido")}, "steps": [{"type": "stop", "error": true, "message": "escondido não conta"}]}),
            json!({"type": "extract", "selector": format!("{at} >> #campo"), "name": format!("campo {name}")}),
            json!({"type": "extract", "selector": format!("{at} >> #arq"), "name": format!("arq {name}")}),
            json!({"type": "extract", "selector": format!("{at} >> #tecla"), "name": format!("op {name}"), "attribute": "data-op"}),
            json!({"type": "extract", "selector": format!("{at} >> h2, #b"), "name": format!("resto {name}"), "all": true}),
        ]);
    }
    steps.push(json!({"type": "setVar", "name": "opcoes", "value": "-"}));
    steps.push(json!({"type": "forElements", "selector": "iframe[name=longe] >> option", "steps": [
        {"type": "extract", "selector": "{{elemento}}", "name": "o"}, {"type": "setVar", "name": "opcoes", "value": "{{opcoes}}{{o}}-"}, {"type": "eval", "code": "return vars.opcoes", "name": "opcoes"}]}));
    let p = run(&e, &id, json!(steps)).await;
    assert_eq!((p.status.as_str(), p.message.as_str()), ("done", ""), "{p:?}");
    assert_eq!((&p.data["sombra"], &p.data["botao"], &p.data["opcoes"]), (&json!("na sombra"), &json!("foi"), &json!("-um-dois-")));
    for name in ["perto", "longe", "fundo"] {
        assert_eq!(p.data[format!("campo {name}")], format!("texto {name}"));
        assert_eq!(p.data[format!("op {name}")], "dois");
        assert!(p.data[format!("arq {name}")].as_str().unwrap().ends_with("anexo.txt"));
        assert_eq!(p.data[format!("resto {name}")], json!([format!("enter {name}"), format!("clicado {name}")]));
    }

    // Uma tecla pedida à parte, como faz o assistente, vai para onde está o cursor.
    for (name, at) in [("longe", "iframe[name=longe]"), ("fundo", "#perto >> iframe"), ("perto", "#perto")] {
        let p = run(&e, &id, json!([{"type": "type", "selector": format!("{at} >> #campo"), "text": "."}])).await;
        assert_eq!(p.message, "");
        let s = e.app.session(&id).unwrap();
        let sid = s.active_page().await.unwrap().session_id;
        let place = s.reach(&sid, &format!("{at} >> #tecla")).await.unwrap();
        s.look(&place, "all[0].textContent = 'nada'").await.unwrap();
        run(&e, &id, json!([{"type": "press", "key": "Enter"}])).await;
        assert_eq!(s.act(&place, "read('')").await.unwrap(), json!([format!("enter {name}")]));
    }

    // O assistente recebe os seletores completos, e eles funcionam.
    let s = e.app.session(&id).unwrap();
    let sid = s.active_page().await.unwrap().session_id;
    for path in ["#perto >> html", "#perto >> #fundo >> html", "iframe[name=longe] >> html"] {
        let at = s.reach(&sid, path).await.unwrap();
        assert_eq!(s.eval_at(&at, "document.title").await.unwrap(), "dentro", "{path}");
    }

    if engine == "leve" {
        return e.app.close_all().await; // gravar pede uma janela
    }
    // Grava os mesmos gestos e repete numa página nova.
    e.app.start_recording(&id).await.unwrap();
    for (at, x) in [("#sombra", None), ("#perto >> #campo", None), ("iframe[name=longe] >> #campo", None), ("#perto >> iframe >> #campo", None), ("#perto >> iframe >> #b", Some(())), ("iframe[name=longe] >> #b", Some(()))] {
        let place = s.reach(&sid, at).await.unwrap();
        let p = s.act(&place, "aim()").await.unwrap();
        let place = s.reach(&sid, at).await.unwrap(); // a rolagem mudou o canto do quadro
        for t in ["mouseMoved", "mousePressed", "mouseReleased"] {
            let (x, y) = place.out(p["x"].as_f64().unwrap(), p["y"].as_f64().unwrap());
            let event = json!({"type": t, "x": x, "y": y, "button": if t == "mouseMoved" { "none" } else { "left" }, "clickCount": 1});
            s.cdp.call("Input.dispatchMouseEvent", event, Some(&place.mouse)).await.unwrap();
        }
        if x.is_none() {
            tokio::time::sleep(Duration::from_millis(200)).await;
            colmeia_core::sync::type_slowly(&s, &place.sid, "!", 0).await.unwrap();
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let r = e.app.stop_recording().await.unwrap();
    let steps = json!(r.steps);
    let got: Vec<String> = steps.as_array().unwrap().iter().filter_map(|s| s["selector"].as_str().map(|x| format!("{} {x}", s["type"].as_str().unwrap()))).collect();
    println!("{got:#?} {:?}", r.notes);
    assert_eq!(got.len(), 6, "{got:?}");
    for (g, inside) in got.iter().zip(["", "#perto >> ", "iframe[name=\"longe\"] >> ", "#perto >> #fundo >> ", "#perto >> #fundo >> ", "iframe[name=\"longe\"] >> "]) {
        assert!(g.contains(inside), "{g} deveria passar por {inside}");
    }
    let p = run(&e, &id, steps).await;
    assert_eq!((p.status.as_str(), p.message.as_str()), ("done", ""), "{p:?}");
    e.app.close_all().await;
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn quadros_brave() { frames("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn quadros_edge() { frames("edge").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn quadros_chrome() { frames("chrome").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn quadros_firefox() { frames("firefox").await }

async fn fields(engine: &str) {
    let e = env().await;
    let id = e.app.create_profiles(profile(engine, "Campos"), 1).unwrap().remove(0).id;
    let p = run(&e, &id, json!([
        {"type": "goto", "url": format!("http://127.0.0.1:{}/campos", e.port)},
        {"type": "press", "key": "Escape"},
        {"type": "click", "selector": "#tarde"},
        {"type": "click", "selector": "#coberto"},
        {"type": "click", "selector": "#preso"},
        {"type": "click", "selector": "#quebrado"},
        {"type": "type", "selector": "#rotulo", "text": "Ana"},
        {"type": "type", "selector": "#data", "text": "25/12/2026"},
        {"type": "type", "selector": "#hora", "text": "14:30"},
        {"type": "type", "selector": "#cor", "text": "#ff8800"},
        {"type": "type", "selector": "#data", "text": "ontem", "optional": true},
        {"type": "type", "selector": "#data", "text": "26/12/2026"},
        {"type": "select", "selector": "#estado", "value": "pe"},
        {"type": "select", "selector": "#cidade", "value": "olinda"},
        {"type": "if", "condition": {"test": "missing", "selector": "#oculto"}, "steps": [{"type": "eval", "code": "return 'sim'", "name": "escondido"}]},
        {"type": "extract", "selector": ".item >> 2 >> xpath=//b", "name": "relativo"},
        {"type": "extract", "selector": ".item >> 2 b", "name": "semSeta"},
        {"type": "extract", "selector": ".item >> 2 > b", "name": "filho"},
        {"type": "setVar", "name": "velho", "value": "da volta anterior"},
        {"type": "eval", "code": "return null", "name": "velho"},
        {"type": "eval", "code": "return [vars.velho, nome.value, data.value, hora.value, cor.value, cidade.value, location.hash]", "name": "valores"},
        // Um passo que falha não deixa o valor da volta anterior: o roteiro escreveria o dado de outra pessoa.
        {"type": "setVar", "name": "v1", "value": "velho"}, {"type": "setVar", "name": "v2", "value": "velho"}, {"type": "setVar", "name": "v3", "value": "velho"},
        {"type": "eval", "code": "throw 1", "name": "v1", "optional": true},
        {"type": "extract", "selector": "div[", "name": "v2", "optional": true},
        {"type": "totp", "secret": "189", "name": "v3", "optional": true},
        {"type": "eval", "code": "return [vars.v1, vars.v2, vars.v3]", "name": "falhos"},
        {"type": "scroll", "y": 900}, {"type": "scroll", "y": 900},
        {"type": "eval", "code": "return [scrollY, log]", "name": "fim"},
    ])).await;
    assert_eq!((p.status.as_str(), p.message.as_str()), ("done", ""), "{p:?}");
    assert_eq!(p.data["valores"], json!(["", "Ana", "2026-12-26", "14:30", "#ff8800", "Olinda", "#foi"]));
    assert_eq!((&p.data["escondido"], &p.data["relativo"], &p.data["fim"][0]), (&json!("sim"), &json!("B"), &json!(1800)));
    assert_eq!((&p.data["semSeta"], &p.data["filho"]), (&json!("B"), &json!("B")));
    assert_eq!(p.data["falhos"], json!(["", "", ""]));
    let log = p.data["fim"][1].to_string();
    for want in ["tecla Escape", "\"tarde\"", "\"coberto\"", "data 2026-12-25"] {
        assert!(log.contains(want), "falta {want} em {log}");
    }
    println!("{:?}", p.log);
    assert!(p.log.len() == 5 && p.log[0].contains("#preso estava embaixo de <div#capa>") && p.log[1].contains("“ontem” não serve para este campo"), "{:?}", p.log);

    // O que não tem conserto falha com o motivo, e um valor antigo não passa por novo. Cada um espera 15 segundos: vão juntos, um por perfil.
    let mut ids = vec![id.clone()];
    ids.extend(e.app.create_profiles(profile(engine, "Campos"), 2).unwrap().into_iter().map(|p| p.id));
    let home = json!([{"type": "goto", "url": format!("http://127.0.0.1:{}/campos", e.port)}]);
    for id in &ids[1..] { assert_eq!(run(&e, id, home.clone()).await.status, "done"); }
    let tries = ids.iter().zip([
        (json!({"type": "type", "selector": "#fixo", "text": "x"}), "o campo é só de leitura: #fixo"),
        (json!({"type": "click", "selector": "#nunca"}), "o elemento está desativado: #nunca"),
        (json!({"type": "type", "selector": "h7, .item", "text": "x"}), "o elemento não aceita digitação"),
    ]).map(async |(id, (step, why))| {
        let started = Instant::now();
        let s = script(&e.app, "roteiro", json!([step]));
        let run = e.app.run_script(&s.id, RunOptions { profile_ids: vec![id.clone()], ..Default::default() }, RunBy::Person).unwrap();
        let mine = || e.app.runs().into_iter().find(|r| r.id == run && r.finished_at.is_some());
        wait("a execução terminar", || started.elapsed().as_secs() > 24 || mine().is_some()).await;
        let p = mine().unwrap().profiles.remove(0);
        assert!(p.message.contains(why), "{p:?}");
        println!("{engine}: desistiu em {:.1} s, {why}", started.elapsed().as_secs_f32());
        assert!((14..25).contains(&started.elapsed().as_secs()), "esperou {:?}", started.elapsed());
    });
    futures_util::future::join_all(tries).await;
    let p = run(&e, &id, json!([{"type": "waitFor", "selector": "div[", "timeoutMs": 15000}])).await;
    assert!(p.message.ends_with("seletor inválido: div["), "{p:?}");
    e.app.close_all().await;
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn campos_brave() { fields("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn campos_edge() { fields("edge").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn campos_firefox() { fields("firefox").await }

/// Um roteiro que começava abrindo uma aba não contava a primeira: a `#1` era a que ele abriu, e voltar para a do perfil dava erro.
async fn starts_with_a_tab(engine: &str) {
    let e = env().await;
    let at = |path: &str| format!("http://127.0.0.1:{}/{path}", e.port);
    let id = e.app.create_profiles(Profile { start_urls: vec![at("a"), at("outra")], ..profile(engine, "Abas") }, 1).unwrap().remove(0).id;
    let here = |name: &str| json!({"type": "eval", "code": "return location.pathname", "name": name});
    let to = |target: &str| json!({"type": "switchTab", "target": target});
    let s = e.app.open(&id, OpenWith::default()).await.unwrap();
    for path in ["/a", "/outra"] { tab(&s, path).await; }
    // Qual das duas fica à frente depende do motor.
    let front = async || if s.active_page().await.unwrap().url.ends_with("/a") { ("/a", "/outra") } else { ("/outra", "/a") };
    let (first, _) = front().await;
    let p = run(&e, &id, json!([{"type": "openTab", "url": at("b")}, here("nova"), to("#1"), here("primeira"), to("#2"), here("segunda"), {"type": "closeTab"}, here("de volta")])).await;
    assert_eq!((p.status.as_str(), p.message.as_str()), ("done", ""), "{p:?}");
    assert_eq!(p.data, json!({"nova": "/b", "primeira": first, "segunda": "/b", "de volta": first}));
    // Começar trocando de aba também conta a em que o perfil estava.
    let (first, other) = front().await;
    let p = run(&e, &id, json!([to(other), here("outra"), to("#1"), here("primeira")])).await;
    assert_eq!((p.status.as_str(), p.message.as_str()), ("done", ""), "{p:?}");
    assert_eq!(p.data, json!({"outra": other, "primeira": first}));
    e.app.close_all().await;
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn roteiro_que_comeca_abrindo_uma_aba_conta_a_primeira_brave() { starts_with_a_tab("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn roteiro_que_comeca_abrindo_uma_aba_conta_a_primeira_firefox() { starts_with_a_tab("firefox").await }

/// Uma página que demora a responder não pode ser confundida com a anterior.
async fn slow_page(engine: &str) {
    let e = env().await;
    let id = e.app.create_profiles(profile(engine, "Lento"), 1).unwrap().remove(0).id;
    let at = |path: &str| format!("http://127.0.0.1:{}/{path}", e.port);
    let p = run(&e, &id, json!([
        {"type": "goto", "url": at("campos")},
        {"type": "goto", "url": at("lento")},
        {"type": "eval", "code": "return document.title", "name": "titulo"},
        {"type": "extract", "selector": "#onde", "name": "onde"},
    ])).await;
    assert_eq!((&p.data["titulo"], &p.data["onde"], p.message.as_str()), (&json!("lento"), &json!("página lenta"), ""), "{p:?}");
    e.app.close_all().await;
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn lento_brave() { slow_page("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn lento_firefox() { slow_page("firefox").await }

/// O perfil volta na aba em que parou, e o roteiro pede um endereço enquanto ela ainda carrega.
async fn resumed_tab(engine: &str) {
    let e = env().await;
    let id = e.app.create_profiles(profile(engine, "Retomada"), 1).unwrap().remove(0).id;
    for path in ["campos", "lento", "campos", "campos", "lento", "campos", "campos", "lento"] {
        let p = run(&e, &id, json!([
            {"type": "goto", "url": format!("http://127.0.0.1:{}/{path}", e.port)},
            {"type": "eval", "code": "return location.pathname", "name": "onde"},
        ])).await;
        assert_eq!((&p.data["onde"], p.message.as_str()), (&json!(format!("/{path}")), ""), "{p:?}");
        e.app.close_all().await;
    }
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn retomada_brave() { resumed_tab("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn retomada_firefox() { resumed_tab("firefox").await }

/// O endereço pedido leva, por redirecionamento, à mesma página que a aba já reabria: é pedido uma vez só.
async fn resumed_redirect(engine: &str) {
    let e = env().await;
    let id = e.app.create_profiles(profile(engine, "Convite"), 1).unwrap().remove(0).id;
    let to = |path: &str| json!([
        {"type": "goto", "url": format!("http://127.0.0.1:{}/{path}", e.port)},
        {"type": "eval", "code": "return location.pathname", "name": "onde"},
    ]);
    assert_eq!(run(&e, &id, to("lento")).await.message, "");
    for _ in 0..4 {
        e.app.close_all().await;
        INVITES.store(0, Ordering::Relaxed);
        let p = run(&e, &id, to("convite")).await;
        assert_eq!((&p.data["onde"], p.message.as_str(), INVITES.load(Ordering::Relaxed)), (&json!("/lento"), "", 1), "{p:?}");
    }
    e.app.close_all().await;
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn convite_brave() { resumed_redirect("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn convite_firefox() { resumed_redirect("firefox").await }

/// Abrir duas vezes ao mesmo tempo dá na mesma janela, e o login vai e volta entre os motores.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn troca_de_motor_leva_o_login_mais_novo() {
    let e = env().await;
    let mut p = profile("brave", "Troca");
    p.start_urls = vec![format!("http://127.0.0.1:{}/", e.port)];
    let id = e.app.create_profiles(p, 1).unwrap().remove(0).id;
    let (a, b) = tokio::join!(e.app.open(&id, OpenWith::default()), e.app.open(&id, OpenWith::default()));
    assert!(std::sync::Arc::ptr_eq(&a.unwrap(), &b.unwrap()), "abriu duas janelas");
    let mut order = vec!["brave", "edge", "brave"];
    if std::env::var_os("CAMOUCAT").is_some() { order.extend(["firefox", "brave", "firefox"]); }
    let mut last = String::new();
    for (i, engine) in order.iter().enumerate() {
        e.app.patch_profiles(std::slice::from_ref(&id), json!({"engineId": engine}).as_object().unwrap()).unwrap();
        let s = e.app.open(&id, OpenWith::default()).await.unwrap();
        until(&s, "document.readyState==='complete' && !!document.querySelector('#campo')").await;
        let seen = js(&s, "document.cookie").await;
        let want = if i == 1 { format!("{last}; sai=1") } else { last.clone() };
        let sorted = |t: &str| { let mut v: Vec<String> = t.split("; ").map(String::from).collect(); v.sort(); v };
        assert_eq!(sorted(seen.as_str().unwrap()), sorted(&want), "volta {i}, no {engine}");
        last = format!("login=volta{i}");
        js(&s, &format!("document.cookie='{last}; max-age=99999; path=/'")).await;
        // Sair de uma conta num motor vale também para o que o outro ainda guardava.
        match i {
            0 => drop(js(&s, "document.cookie='sai=1; max-age=99999; path=/'").await),
            1 => drop(js(&s, "document.cookie='sai=; max-age=0; path=/'").await),
            _ => {}
        }
        e.app.close_all().await;
    }
}

async fn asks(engine: &str) {
    let e = env().await;
    let id = e.app.create_profiles(profile(engine, "Avisos"), 1).unwrap().remove(0).id;
    let p = run(&e, &id, json!([
        {"type": "goto", "url": format!("http://127.0.0.1:{}/avisos", e.port)},
        {"type": "if", "condition": {"test": "exists", "selector": "texto=Esgotado"}, "steps": [{"type": "stop", "error": true, "message": "achou o que só está no script"}]},
        {"type": "click", "selector": "texto=Avisar"},
        {"type": "repeat", "times": "3", "steps": [{"type": "click", "selector": "texto=Apagar"}]},
        {"type": "click", "selector": "texto=Perguntar"},
        {"type": "click", "selector": "texto=Avisar"},
        {"type": "extract", "selector": "#r", "name": "r"},
        {"type": "click", "selector": "texto=Comprar agora"},
        {"type": "eval", "code": "return location.hash", "name": "onde"},
    ])).await;
    assert_eq!((p.status.as_str(), p.message.as_str()), ("done", ""), "{p:?}");
    println!("{engine}: {}", p.data);
    assert!(p.data["r"].as_str().unwrap().starts_with("ok sim sim sim [") && p.data["r"].as_str().unwrap().ends_with("] ok"), "{p:?}");
    assert_eq!(p.data["onde"], "#certo");
    e.app.close_all().await;
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn avisos_brave() { asks("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn avisos_firefox() { asks("firefox").await }

async fn swapped_fields(engine: &str) {
    let e = env().await;
    let id = e.app.create_profiles(profile(engine, "Trocas"), 1).unwrap().remove(0).id;
    let typed = |field: &str, text: &str| json!({"type": "type", "selector": format!("#{field}"), "text": text, "clear": true, "delayMs": 60});
    let p = run(&e, &id, json!([
        {"type": "goto", "url": format!("http://127.0.0.1:{}/trocas", e.port)},
        typed("marca", "colmeia de abelhas"), typed("vazio", "colmeia de abelhas"), typed("solto", "colmeia de abelhas"),
        typed("telefone", "(11) 98765-4321"), typed("etiqueta", "ana,bia"),
        {"type": "eval", "code": "return ['marca','vazio','solto','telefone','etiqueta'].map(i=>document.getElementById(i).value).join('|')+'|'+lista.textContent", "name": "tudo"},
    ])).await;
    assert_eq!((p.status.as_str(), p.message.as_str()), ("done", ""), "{p:?}");
    assert_eq!(p.data["tudo"], "colmeia de abelhas|colmeia de abelhas|colmeia de abelhas|11987654321|bia|ana,", "{engine}");
    e.app.close_all().await;
}
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn trocas_brave() { swapped_fields("brave").await }
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn trocas_firefox() { swapped_fields("firefox").await }

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn quadros_leve() { frames("leve").await }

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn campos_leve() { fields("leve").await }

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn roteiro_que_comeca_abrindo_uma_aba_conta_a_primeira_leve() { starts_with_a_tab("leve").await }

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn lento_leve() { slow_page("leve").await }

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn avisos_leve() { asks("leve").await }

#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn trocas_leve() { swapped_fields("leve").await }

/// A pessoa fecha o navegador durante uma pausa longa: o roteiro termina logo, com o motivo.
#[tokio::test(flavor = "multi_thread")]
#[ignore]
async fn navegador_fechado_no_meio() {
    let e = env().await;
    let id = e.app.create_profiles(profile(&motor(), "Some"), 1).unwrap().remove(0).id;
    let s = script(&e.app, "longo", json!([{"type": "goto", "url": format!("http://127.0.0.1:{}/", e.port)}, {"type": "wait", "minMs": 600_000, "maxMs": 600_000}]));
    e.app.run_script(&s.id, RunOptions { profile_ids: vec![id.clone()], ..Default::default() }, RunBy::Assistant).unwrap();
    // O endereço aparece antes de a página terminar de abrir, e fechar ali é outro erro: o do passo 1.
    wait("o roteiro chegar na pausa", || e.app.runs()[0].profiles[0].step == "2").await;
    let began = Instant::now();
    e.app.close_many(std::slice::from_ref(&id)).await;
    let run = finished(&e.app).await;
    assert!(began.elapsed() < Duration::from_secs(20), "{:?}", began.elapsed());
    assert_eq!((run.profiles[0].status.as_str(), run.profiles[0].message.as_str()), ("error", "o navegador foi fechado no meio do roteiro"));
    assert!(run.assistant && !run.scheduled);

    // A pessoa o fecha e abre de novo antes de o roteiro perceber: o que ela abriu fica aberto.
    let options = RunOptions { profile_ids: vec![id.clone()], close_after: true, ..Default::default() };
    e.app.run_script(&s.id, options, RunBy::Api).unwrap();
    while e.app.session(&id).is_none_or(|s| s.pages().iter().all(|p| !p.url.contains("127.0.0.1"))) { tokio::time::sleep(Duration::from_millis(100)).await; }
    e.app.close_many(std::slice::from_ref(&id)).await;
    let mine = e.app.open(&id, OpenWith::default()).await.unwrap();
    assert_eq!(finished(&e.app).await.profiles[0].status, "error");
    assert!(e.app.session(&id).is_some_and(|now| Arc::ptr_eq(&now, &mine)) && !mine.cdp.is_closed());
    // Pedido por outro programa, o roteiro guarda as escolhas que a pessoa fez na tela.
    assert!(!e.app.store.script(&s.id).unwrap().options.close_after);

    // Sair do app no meio encerra o roteiro e grava como ele terminou.
    e.app.run_script(&s.id, RunOptions { profile_ids: vec![id.clone()], ..Default::default() }, RunBy::Person).unwrap();
    wait("o roteiro chegar na pausa", || e.app.runs()[0].profiles[0].step.starts_with('2')).await;
    let began = Instant::now();
    e.app.shut_down().await;
    let last = e.app.runs().remove(0);
    assert!(last.finished_at.is_some() && last.cancelled && last.profiles[0].status == "cancelled", "{last:?}");
    assert!(began.elapsed() < Duration::from_secs(20), "{:?}", began.elapsed());
}
