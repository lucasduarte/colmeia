//! Traduz os comandos do Chromium para o WebDriver BiDi, que o Firefox fala. Assim o sincronizador, os
//! roteiros e o gravador servem aos dois. Aqui a aba, a sessão dela e o quadro principal têm o mesmo código.

use crate::{cdp::{CdpEvent, Reply, Wire}, bail, ensure, t};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};

const AGENT: &str = include_str!("firefox.js");
/// Canal por onde a janela do navegador fala com o app. Os das páginas trazem o nome e a aba.
const AGENT_CHANNEL: &str = "colmeia";
const EVENTS: [&str; 11] = [
    "browsingContext.contextCreated",
    "browsingContext.contextDestroyed",
    "browsingContext.navigationStarted",
    "browsingContext.navigationCommitted",
    "browsingContext.navigationFailed",
    "browsingContext.downloadWillBegin",
    "browsingContext.fragmentNavigated",
    "browsingContext.historyUpdated",
    "browsingContext.load",
    "browsingContext.userPromptOpened",
    "script.message",
];
const LIMIT: Duration = Duration::from_secs(20);
/// Quanto esperar por ele ao abrir. Com o processador todo ocupado e doze abrindo juntos, um Firefox saudável levou 20 segundos.
pub const START: Duration = Duration::from_secs(40);
/// Na segunda vez, o mais provável é que o computador é que seja lento.
pub const START_AGAIN: Duration = Duration::from_secs(90);
/// Quanto um endereço espera a vez dele, se o anterior da mesma aba ainda não respondeu.
const TURN: Duration = Duration::from_secs(5);
/// Um aviso aberto na página segura a resposta do clique que o abriu.
const INPUT_LIMIT: Duration = Duration::from_secs(5);
/// Apaga o que está selecionado onde o cursor estiver. Sem seleção, o comando apagaria a letra ao lado. Campos de e-mail e de
/// número não dizem o que está selecionado, e neles vale o que a pessoa fez na principal.
const ERASE: &str = "(() => { let e = document.activeElement; for (let n; (n = e?.contentDocument?.activeElement ?? e?.shadowRoot?.activeElement);) e = n; const d = e?.ownerDocument ?? document; \
    const some = /^(INPUT|TEXTAREA)$/.test(e?.tagName) ? e.selectionStart === null || e.selectionStart !== e.selectionEnd : !d.getSelection().isCollapsed; \
    if (some) d.execCommand('delete'); })()";
const MODIFIERS: [(i64, &str); 4] = [(1, "\u{e00a}"), (2, "\u{e009}"), (4, "\u{e03d}"), (8, "\u{e008}")];

/// Raras vezes, o Firefox aceita o controle e trava antes de criar a janela. Ele não atende mais, nem numa conexão nova.
#[derive(Debug)]
pub struct Stuck;

impl std::fmt::Display for Stuck {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&t!("o Firefox travou ao abrir"))
    }
}

impl std::error::Error for Stuck {}

pub struct Bidi {
    wire: Wire,
    pid: u64,
    profile: String,
    state: Mutex<State>,
    /// Uma fila por aba: teclas e cliques chegam na ordem, e o que vem depois deles espera.
    lanes: Mutex<HashMap<String, mpsc::UnboundedSender<Job>>>,
    /// `None` depois que o navegador fecha.
    out: Mutex<Option<mpsc::UnboundedSender<CdpEvent>>>,
}

#[derive(Default)]
struct State {
    tabs: Vec<Tab>,
    /// Janelas do navegador que já têm o agente.
    windows: Vec<String>,
    /// Abas, da usada por último para a mais antiga.
    order: Vec<String>,
    /// Abas em que a pessoa acabou de pedir um endereço.
    asked: HashSet<String>,
    /// Canais pedidos para a próxima instalação de script: aba, mundo e nome.
    bindings: Vec<(String, String, String)>,
    /// Alt, Ctrl, Meta e Shift que ficaram apertados em cada aba.
    held: HashMap<String, i64>,
}

#[derive(Default)]
struct Tab {
    id: String,
    url: String,
    title: String,
    /// Navegação em curso.
    loading: Option<String>,
    /// Endereço que a pessoa pediu e ainda está abrindo.
    going: Option<String>,
    /// Endereço que a pessoa pediu para chegar à página atual. `None` se ela veio de um link.
    typed: Option<String>,
    /// Endereço que está abrindo numa aba em branco, ou que não abriu. Vazio se era um arquivo para baixar.
    wanted: Option<String>,
    /// Está numa janela privativa.
    private: bool,
}

struct Job {
    method: String,
    params: Value,
    reply: oneshot::Sender<Result<Value>>,
}

impl Bidi {
    pub async fn connect(url: &str, profile: &str, limit: Duration) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<CdpEvent>)> {
        // Sem isto o Firefox responderia sozinho aos avisos das páginas.
        let wanted = json!({"capabilities": {"alwaysMatch": {"unhandledPromptBehavior": {"default": "ignore"}}}});
        let begin = async {
            let (wire, events) = Wire::connect(url).await?;
            let r = wire.send("session.new", wanted, None)?.wait(limit * 2).await?;
            anyhow::Ok((wire, events, r))
        };
        let (wire, mut events, r) = tokio::time::timeout(limit, begin).await.map_err(|_| Stuck)??;
        let pid = r["capabilities"]["moz:processID"].as_u64().context(t!("o navegador não informou o processo dele"))?;
        let (tx, rx) = mpsc::unbounded_channel();
        let bidi = Arc::new(Self { wire, pid, profile: profile.into(), state: Default::default(), lanes: Default::default(), out: Mutex::new(Some(tx)) });
        let b = bidi.clone();
        tokio::spawn(async move {
            while let Some(ev) = events.recv().await {
                b.on_event(ev);
            }
            b.lanes.lock().unwrap().clear();
            b.out.lock().unwrap().take();
        });
        Ok((bidi, rx))
    }

    pub fn is_closed(&self) -> bool {
        self.wire.is_closed()
    }

    pub fn order(&self) -> Vec<String> {
        self.state.lock().unwrap().order.clone()
    }

    pub fn send(self: &Arc<Self>, method: &str, params: Value, session: Option<&str>) -> Result<Reply> {
        ensure!(!self.is_closed(), "o navegador foi fechado");
        let (tx, rx) = oneshot::channel();
        let job = Job { method: method.into(), params, reply: tx };
        match session {
            // Responder a um aviso não pode esperar o clique que o abriu.
            Some(sid) if method != "Page.handleJavaScriptDialog" => self.lane(sid, job),
            _ => self.start(session.unwrap_or_default().to_string(), job),
        }
        Ok(Reply::new(rx, method))
    }

    fn start(self: &Arc<Self>, sid: String, job: Job) {
        let b = self.clone();
        tokio::spawn(async move {
            let _ = job.reply.send(b.translate(&job.method, job.params, &sid).await);
        });
    }

    fn lane(self: &Arc<Self>, sid: &str, job: Job) {
        let mut lanes = self.lanes.lock().unwrap();
        let queue = lanes.entry(sid.to_string()).or_insert_with(|| {
            let (tx, mut rx) = mpsc::unbounded_channel::<Job>();
            let (b, sid) = (self.clone(), sid.to_string());
            tokio::spawn(async move {
                let mut before: Option<oneshot::Receiver<()>> = None;
                while let Some(job) = rx.recv().await {
                    if job.method.starts_with("Input.") || job.method == "Emulation.setFocusEmulationEnabled" {
                        let _ = job.reply.send(b.translate(&job.method, job.params, &sid).await);
                    } else if job.method == "Page.navigate" {
                        // Dois endereços pedidos juntos na mesma aba se atropelam: o Firefox pode abrir o primeiro e responder que
                        // abriu o segundo. É o que acontecia quando o perfil voltava na aba em que parou e o roteiro já pedia outra.
                        let (done, next) = oneshot::channel();
                        let (b, sid, turn) = (b.clone(), sid.clone(), before.replace(next));
                        tokio::spawn(async move {
                            if let Some(turn) = turn {
                                let _ = tokio::time::timeout(TURN, turn).await;
                            }
                            let _ = job.reply.send(b.translate(&job.method, job.params, &sid).await);
                            drop(done);
                        });
                    } else {
                        b.start(sid.clone(), job);
                    }
                }
            });
            tx
        });
        let _ = queue.send(job);
    }

    async fn ask(&self, method: &str, params: Value) -> Result<Value> {
        self.wire.send(method, params, None)?.wait(LIMIT).await
    }

    async fn translate(self: &Arc<Self>, method: &str, p: Value, sid: &str) -> Result<Value> {
        let text = |k: &str| p[k].as_str().unwrap_or("").to_string();
        Ok(match method {
            // Abas
            "Target.setAutoAttach" if sid.is_empty() => {
                // As abas que já existem chegam como se fossem novas.
                self.ask("session.subscribe", json!({"events": EVENTS})).await?;
                self.watch_windows().await?;
                json!({})
            }
            "Target.getTargets" => {
                self.watch_windows().await?;
                let s = self.state.lock().unwrap();
                json!({"targetInfos": s.tabs.iter().map(Tab::info).collect::<Vec<_>>()})
            }
            "Target.createTarget" => {
                let url = p["url"].as_str().filter(|u| !u.is_empty()).unwrap_or("about:blank");
                json!({"targetId": self.window(&format!("open({}, {})", json!(url), p["background"] == true)).await?})
            }
            "Target.closeTarget" => self.ask("browsingContext.close", json!({"context": p["targetId"]})).await?,
            "Target.activateTarget" => self.window(&format!("show({})", p["targetId"])).await?,
            "Colmeia.window" => self.window(&format!("handle({})", json!(sid))).await?,
            "Colmeia.mute" => self.window(&format!("mute({}, {})", json!(sid), p["on"])).await?,
            "Colmeia.confine" => self.window(&format!("confine({})", p["on"])).await?,
            "Colmeia.page" => self.window(&format!("page({})", json!(sid))).await?,
            "Colmeia.detach" => self.window(&format!("detach({})", json!(sid))).await?,
            "Page.bringToFront" => self.window(&format!("front({})", json!(sid))).await?,

            // Páginas
            "Page.navigate" => {
                // Como no Chromium, o endereço que o app manda abrir vale como digitado: o gravador e o sincronizador o anotam.
                self.state.lock().unwrap().asked.insert(sid.into());
                match self.ask("browsingContext.navigate", json!({"context": sid, "url": p["url"]})).await {
                    Ok(_) => json!({"frameId": sid}),
                    Err(e) if self.is_closed() => return Err(e),
                    Err(e) => {
                        self.state.lock().unwrap().asked.remove(sid);
                        let text = e.root_cause().to_string();
                        let text = text.strip_prefix("Error: ").unwrap_or(&text);
                        json!({"frameId": sid, "errorText": if text == "NS_BINDING_ABORTED" { "net::ERR_ABORTED" } else { text }})
                    }
                }
            }
            "Page.reload" => {
                self.wire.send("browsingContext.reload", json!({"context": sid}), None)?;
                json!({})
            }
            "Colmeia.walk" => self.ask("browsingContext.traverseHistory", json!({"context": sid, "delta": p["delta"]})).await?,
            "Page.getNavigationHistory" => {
                let s = self.state.lock().unwrap();
                let typed = s.tabs.iter().find(|t| t.id == sid).and_then(|t| t.typed.clone());
                json!({"currentIndex": 0, "entries": [{"transitionType": if typed.is_some() { "typed" } else { "link" }, "userTypedURL": typed}]})
            }
            "Page.getLayoutMetrics" => {
                let r = self.ask("script.evaluate", json!({"expression": "[innerWidth, innerHeight]", "target": {"context": sid}, "awaitPromise": false})).await?;
                let size = plain(&r["result"]);
                json!({"cssLayoutViewport": {"clientWidth": size[0], "clientHeight": size[1]}})
            }
            "Page.captureScreenshot" => self.shoot(sid, &p).await?,
            "Page.startScreencast" => {
                // Uma foto basta: quem pede só usa a primeira, e a aba mantida ativa não depende disto.
                let r = self.shoot(sid, &p).await?;
                self.emit("Page.screencastFrame", json!({"data": r["data"]}), Some(sid));
                json!({})
            }
            "Page.handleJavaScriptDialog" => match self.ask("browsingContext.handleUserPrompt", json!({"context": sid, "accept": p["accept"]})).await {
                Ok(r) => r,
                Err(_) => self.window(&format!("answer({}, {})", json!(sid), p["accept"] == true)).await?,
            },
            "Page.addScriptToEvaluateOnNewDocument" => self.add_script(sid, &text("source"), &text("worldName"), p["runImmediately"] == true).await?,
            "Page.removeScriptToEvaluateOnNewDocument" => self.ask("script.removePreloadScript", json!({"script": p["identifier"]})).await?,

            // Scripts
            "Runtime.evaluate" => self.evaluate(sid, &p).await?,
            "Runtime.addBinding" => {
                let mut s = self.state.lock().unwrap();
                let (name, world) = (text("name"), text("executionContextName"));
                s.bindings.retain(|(t, _, n)| t != sid || *n != name);
                s.bindings.push((sid.into(), world, name));
                json!({})
            }
            "Runtime.removeBinding" => {
                let name = text("name");
                let world = {
                    let mut s = self.state.lock().unwrap();
                    let found = s.bindings.iter().position(|(t, _, n)| t == sid && *n == name);
                    found.map(|i| s.bindings.remove(i).1)
                };
                if let Some(world) = world {
                    self.run_in_frames(sid, &world, &format!("() => {{ delete globalThis.{name}; }}"), json!([])).await?;
                }
                json!({})
            }
            // Com `depth`, o que se quer saber é o que há dentro, inclusive num componente fechado.
            "DOM.describeNode" if !p["depth"].is_null() => {
                let deep = json!({"maxDomDepth": p["depth"].as_u64(), "includeShadowTree": "all"});
                let ask = json!({"functionDeclaration": "(e) => e", "target": {"context": sid, "sandbox": crate::reach::WORLD}, "awaitPromise": false, "arguments": [{"sharedId": p["objectId"]}], "serializationOptions": deep});
                json!({"node": described(&self.ask("script.callFunction", ask).await?["result"])})
            }
            "DOM.describeNode" => {
                let ask = json!({"functionDeclaration": "(e) => e.contentWindow", "target": {"context": sid, "sandbox": crate::reach::WORLD}, "awaitPromise": false, "arguments": [{"sharedId": p["objectId"]}]});
                let r = self.ask("script.callFunction", ask).await?;
                json!({"node": {"frameId": r["result"]["value"]["context"]}})
            }
            "DOM.setFileInputFiles" => self.ask("input.setFiles", json!({"context": sid, "element": {"sharedId": p["objectId"]}, "files": p["files"]})).await?,

            // Teclado e mouse
            "Input.dispatchMouseEvent" => self.act(sid, mouse(&p), Some(p["modifiers"].as_i64().unwrap_or(0))).await?,
            "Input.dispatchKeyEvent" => self.key(sid, &p).await?,
            "Input.insertText" => {
                for c in text("text").chars() {
                    // Enter enviaria o formulário; isto só quebra a linha, onde o campo aceita. Os de uso privado são teclas neste protocolo, e um deles é o Enter.
                    if c == '\n' || ('\u{e000}'..='\u{f8ff}').contains(&c) {
                        self.evaluate(sid, &json!({"expression": format!("document.execCommand('insertText', false, {})", json!(c)), "returnByValue": true})).await?;
                    } else {
                        self.act(sid, keys(&[("keyDown", &c.to_string()), ("keyUp", &c.to_string())]), Some(0)).await?;
                    }
                }
                json!({})
            }
            "Emulation.setFocusEmulationEnabled" => self.window(&format!("awake({}, {})", json!(sid), p["enabled"] == true)).await?,

            // Navegador
            "Storage.getCookies" => {
                let all = self.window("cookies()").await?;
                json!({"cookies": serde_json::from_str::<Value>(all.as_str().unwrap_or("[]"))?})
            }
            "Storage.clearCookies" => self.window("clearCookies()").await?,
            "Storage.setCookies" => self.window(&format!("setCookies({})", p["cookies"])).await?,
            "Extensions.loadUnpacked" => {
                let r = self.ask("webExtension.install", json!({"extensionData": {"type": "path", "path": p["path"]}})).await?;
                json!({"id": r["extension"]})
            }
            "Browser.setDownloadBehavior" => {
                self.ask("browser.setDownloadBehavior", json!({"downloadBehavior": {"type": "allowed", "destinationFolder": p["downloadPath"]}})).await?
            }
            "Browser.close" => self.ask("browser.close", json!({})).await?,
            "SystemInfo.getProcessInfo" => json!({"processInfo": [{"type": "browser", "id": self.pid}]}),

            // O que estes ligam já vale desde a abertura.
            "Target.setAutoAttach" | "Target.setDiscoverTargets" | "Page.enable" | "Page.stopScreencast" | "Runtime.enable" | "Runtime.disable"
            | "Runtime.runIfWaitingForDebugger" => json!({}),
            other => bail!("o Firefox não tem equivalente para {other}"),
        })
    }

    /// Executa um dos comandos do agente em qualquer janela aberta do navegador.
    async fn window(&self, call: &str) -> Result<Value> {
        for retry in [false, true] {
            let Some(top) = self.state.lock().unwrap().windows.first().cloned() else {
                self.watch_windows().await?;
                ensure!(!retry && !self.state.lock().unwrap().windows.is_empty(), "o navegador está sem janelas");
                continue;
            };
            match self.ask("script.evaluate", json!({"expression": format!("colmeia.{call}"), "target": {"context": top}, "awaitPromise": true})).await {
                Ok(r) if r["type"] == "exception" => bail!("{}", agent_error(r["exceptionDetails"]["text"].as_str().unwrap_or_default())),
                Ok(r) => return Ok(plain(&r["result"])),
                // A janela pode ter fechado; as outras servem do mesmo jeito.
                Err(e) if retry || self.is_closed() => return Err(e),
                Err(_) => self.state.lock().unwrap().windows.retain(|w| *w != top),
            }
        }
        bail!("o navegador está sem janelas")
    }

    /// Põe o agente nas janelas que ainda não o têm.
    async fn watch_windows(&self) -> Result<()> {
        let r = self.ask("browsingContext.getTree", json!({"moz:scope": "chrome", "maxDepth": 0})).await?;
        let open: Vec<String> = r["contexts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|c| c["url"] == "chrome://browser/content/browser.xhtml")
            .filter_map(|c| c["context"].as_str().map(String::from))
            .collect();
        let new: Vec<String> = {
            let mut s = self.state.lock().unwrap();
            s.windows.retain(|w| open.contains(w));
            let new: Vec<String> = open.into_iter().filter(|w| !s.windows.contains(w)).collect();
            s.windows.extend(new.iter().cloned());
            new
        };
        for w in new {
            let args = json!([channel(AGENT_CHANNEL), {"type": "string", "value": self.profile}]);
            let r = self.ask("script.callFunction", json!({"functionDeclaration": AGENT, "target": {"context": w}, "awaitPromise": true, "arguments": args})).await;
            if !r.as_ref().is_ok_and(|r| r["type"] != "exception") {
                self.state.lock().unwrap().windows.retain(|x| *x != w); // tenta de novo na próxima vez
                bail!("acompanhar a janela: {}", r?["exceptionDetails"]["text"]);
            }
        }
        Ok(())
    }

    async fn shoot(&self, sid: &str, p: &Value) -> Result<Value> {
        let mut format = json!({"type": format!("image/{}", p["format"].as_str().unwrap_or("png"))});
        if let Some(q) = p["quality"].as_f64() {
            format["quality"] = json!(q / 100.0);
        }
        let mut ask = json!({"context": sid, "format": format});
        if !p["maxWidth"].is_null() {
            ask["imageSize"] = json!({"maxWidth": p["maxWidth"], "maxHeight": p["maxHeight"]});
        }
        self.ask("browsingContext.captureScreenshot", ask).await
    }

    async fn evaluate(&self, sid: &str, p: &Value) -> Result<Value> {
        let by_value = p["returnByValue"] == true;
        let mut target = json!({"context": sid});
        // Um mundo à parte, que o código da página não alcança.
        if !p["contextId"].is_null() {
            target["sandbox"] = json!(crate::reach::WORLD);
        }
        let ask = json!({
            "expression": p["expression"], "target": target, "awaitPromise": p["awaitPromise"] == true,
            "userActivation": p["userGesture"] == true, "resultOwnership": if by_value { "none" } else { "root" },
        });
        // Quem pediu tem o próprio limite; este só evita guardar a espera para sempre.
        let r = self.wire.send("script.evaluate", ask, None)?.wait(Duration::from_secs(120)).await?;
        if r["type"] == "exception" {
            return Ok(json!({"exceptionDetails": {"text": r["exceptionDetails"]["text"]}}));
        }
        let v = &r["result"];
        Ok(if by_value { json!({"result": {"value": plain(v)}}) } else { json!({"result": {"objectId": v["sharedId"]}}) })
    }

    async fn add_script(&self, sid: &str, source: &str, world: &str, now: bool) -> Result<Value> {
        let binding = self.state.lock().unwrap().bindings.iter().find(|(t, w, _)| t == sid && w == world).map(|(_, _, n)| n.clone());
        let (function, args) = match &binding {
            Some(name) => (format!("(send) => {{ globalThis.{name} = send;\n{source}\n}}"), json!([channel(&format!("{name} {sid}"))])),
            None => (format!("() => {{\n{source}\n}}"), json!([])),
        };
        let mut ask = json!({"functionDeclaration": function, "contexts": [sid], "arguments": args});
        if !world.is_empty() {
            ask["sandbox"] = json!(world);
        }
        let r = self.ask("script.addPreloadScript", ask).await?;
        if now {
            self.run_in_frames(sid, world, &function, args).await?;
        }
        Ok(json!({"identifier": r["script"]}))
    }

    /// Roda na página atual e nos iframes dela.
    async fn run_in_frames(&self, sid: &str, world: &str, function: &str, args: Value) -> Result<()> {
        fn all(c: &Value, out: &mut Vec<Value>) {
            out.push(c["context"].clone());
            c["children"].as_array().into_iter().flatten().for_each(|c| all(c, out));
        }
        let tree = self.ask("browsingContext.getTree", json!({"root": sid})).await?;
        let mut frames = vec![];
        all(&tree["contexts"][0], &mut frames);
        let runs = frames.into_iter().map(|frame| {
            let mut target = json!({"context": frame});
            if !world.is_empty() {
                target["sandbox"] = json!(world);
            }
            self.ask("script.callFunction", json!({"functionDeclaration": function, "target": target, "awaitPromise": false, "arguments": args}))
        });
        // Um quadro que sumiu nesse meio-tempo não impede os outros.
        let done = futures_util::future::join_all(runs).await;
        done.into_iter().next().context(t!("a aba já fechou"))?.map(drop)
    }

    /// `modifiers`: as teclas de comando que valem para a ação. `None` deixa como estiver.
    async fn act(&self, sid: &str, mut actions: Value, modifiers: Option<i64>) -> Result<Value> {
        let held = self.state.lock().unwrap().held.get(sid).copied().unwrap_or(0);
        // Quem soltou a tecla em outra janela não avisa esta, e ela ficaria apertada para sempre.
        let left: Vec<_> = MODIFIERS.iter().filter(|(bit, _)| modifiers.is_some_and(|m| held & bit & !m != 0)).map(|(_, k)| ("keyUp", *k)).collect();
        if !left.is_empty() {
            self.wire.send("input.performActions", json!({"context": sid, "actions": keys(&left)}), None)?.wait(INPUT_LIMIT).await?;
            if let Some(h) = self.state.lock().unwrap().held.get_mut(sid) {
                *h &= modifiers.unwrap_or(*h);
            }
        }
        let missing: Vec<&str> = MODIFIERS.iter().filter(|(bit, _)| modifiers.unwrap_or(0) & bit & !held != 0).map(|(_, k)| *k).collect();
        if !missing.is_empty() {
            // Cada lista avança junto com as outras, um passo por vez: as teclas apertam antes e soltam depois.
            let list = actions.as_array_mut().context(t!("ação sem lista"))?;
            let own = |kind: &str| missing.iter().map(|k| json!({"type": kind, "value": k})).collect::<Vec<_>>();
            let pause = |n: usize| vec![json!({"type": "pause"}); n];
            let steps = list[0]["actions"].as_array().cloned().unwrap_or_default();
            if list[0]["type"] == "key" {
                list[0]["actions"] = Value::Array([own("keyDown"), steps, own("keyUp")].concat());
            } else {
                let keys = [own("keyDown"), pause(steps.len()), own("keyUp")].concat();
                list[0]["actions"] = Value::Array([pause(missing.len()), steps].concat());
                list.push(json!({"type": "key", "id": "teclado", "actions": keys}));
            }
        }
        self.wire.send("input.performActions", json!({"context": sid, "actions": actions}), None)?.wait(INPUT_LIMIT).await
    }

    async fn key(&self, sid: &str, p: &Value) -> Result<Value> {
        if p["commands"].as_array().is_some_and(|c| c.iter().any(|c| c == "delete")) {
            // Apertar Ctrl+X trocaria a área de transferência, que é uma para o computador todo.
            return self.evaluate(sid, &json!({"expression": ERASE, "returnByValue": true})).await;
        }
        let (key, code) = (p["key"].as_str().unwrap_or(""), p["code"].as_str().unwrap_or(""));
        // Teclas de mídia e afins não existem no protocolo.
        let Some(value) = key_value(key, code) else { return Ok(json!({})) };
        let down = p["type"] != "keyUp";
        let own = match key { "Alt" => 1, "Control" => 2, "Meta" => 4, "Shift" => 8, _ => 0 };
        // Texto não sai com Alt, Ctrl ou Meta: um deles preso aqui é de uma soltura que se perdeu, como num Alt+Tab.
        let held = self.state.lock().unwrap().held.get(sid).copied().unwrap_or(0);
        let modifiers = p["modifiers"].as_i64().or_else(|| p["text"].is_string().then_some(held & 8)).filter(|_| own == 0 && down);
        let r = self.act(sid, keys(&[(if down { "keyDown" } else { "keyUp" }, &value)]), modifiers).await?;
        if own != 0 {
            let mut s = self.state.lock().unwrap();
            let held = s.held.entry(sid.into()).or_default();
            *held = if down { *held | own } else { *held & !own };
        }
        Ok(r)
    }

    fn emit(&self, method: &str, params: Value, session: Option<&str>) {
        if let Some(tx) = &*self.out.lock().unwrap() {
            let _ = tx.send(CdpEvent { method: method.into(), params, session: session.map(String::from) });
        }
    }

    fn on_event(self: &Arc<Self>, ev: CdpEvent) {
        let p = &ev.params;
        let text = |k: &str| p[k].as_str().unwrap_or("").to_string();
        let id = text("context");
        if ev.method == "script.message" {
            let data = p["data"]["value"].as_str().unwrap_or("");
            return match text("channel").split_once(' ') {
                Some((name, tab)) => self.emit("Runtime.bindingCalled", json!({"name": name, "payload": data}), Some(tab)),
                None => self.on_window(&serde_json::from_str(data).unwrap_or_default()),
            };
        }
        if ev.method == "browsingContext.contextCreated" {
            // Só abas: iframes têm quem os contém.
            if !p["parent"].is_null() {
                return;
            }
            let tab = Tab { id: id.clone(), url: text("url"), ..Default::default() };
            let mut info = tab.info();
            info["openerId"] = p["originalOpener"].clone();
            {
                let mut s = self.state.lock().unwrap();
                if s.tabs.iter().any(|t| t.id == id) {
                    return;
                }
                s.tabs.push(tab);
                s.order.push(id.clone());
            }
            self.emit("Target.attachedToTarget", json!({"sessionId": id, "targetInfo": info}), None);
            let b = self.clone();
            // Ela pode ter vindo numa janela nova.
            tokio::spawn(async move { b.watch_windows().await });
            return;
        }
        if ev.method == "browsingContext.contextDestroyed" {
            self.lanes.lock().unwrap().remove(&id); // quadros também têm a sua
        }
        let mut s = self.state.lock().unwrap();
        let asked = ev.method == "browsingContext.navigationStarted" || ev.method == "browsingContext.fragmentNavigated";
        let asked = asked && s.asked.remove(&id);
        let Some(i) = s.tabs.iter().position(|t| t.id == id) else { return };
        let tab = &mut s.tabs[i];
        match ev.method.as_str() {
            "browsingContext.contextDestroyed" => {
                s.tabs.remove(i);
                s.order.retain(|t| *t != id);
                s.held.remove(&id);
                s.bindings.retain(|(t, _, _)| *t != id);
                drop(s);
                self.emit("Target.detachedFromTarget", json!({"sessionId": id}), None);
            }
            "browsingContext.navigationStarted" => {
                tab.loading = Some(text("navigation"));
                tab.going = asked.then(|| text("url"));
                tab.wanted = Some(text("url")).filter(|_| tab.url == "about:blank");
                let info = tab.info();
                drop(s);
                self.emit("Target.targetInfoChanged", json!({"targetInfo": info}), None);
                self.emit("Page.frameStartedLoading", json!({"frameId": id}), Some(&id));
            }
            "browsingContext.navigationCommitted" | "browsingContext.fragmentNavigated" | "browsingContext.historyUpdated" => {
                tab.url = text("url");
                tab.wanted = None;
                tab.typed = if asked { Some(text("url")) } else { tab.going.take() };
                let info = tab.info();
                drop(s);
                self.emit("Target.targetInfoChanged", json!({"targetInfo": info}), None);
            }
            "browsingContext.downloadWillBegin" => {
                // A aba fica vazia, e não é para baixar de novo a cada abertura.
                tab.wanted = tab.wanted.take().map(|_| String::new());
                let info = tab.info();
                drop(s);
                self.emit("Target.targetInfoChanged", json!({"targetInfo": info}), None);
            }
            "browsingContext.load" | "browsingContext.navigationFailed" => {
                // A que foi trocada por outra também termina, mas a aba continua carregando.
                if tab.loading.as_ref().is_some_and(|n| p["navigation"] == n.as_str()) {
                    tab.loading = None;
                    drop(s);
                    self.emit("Page.frameStoppedLoading", json!({"frameId": id}), Some(&id));
                }
            }
            "browsingContext.userPromptOpened" => {
                drop(s);
                self.emit("Page.javascriptDialogOpening", json!({"type": p["type"], "message": p["message"]}), Some(&id));
            }
            _ => {}
        }
    }

    /// Recado do agente.
    fn on_window(&self, m: &Value) {
        let Some(id) = m["id"].as_str() else { return };
        let mut s = self.state.lock().unwrap();
        match m["t"].as_str().unwrap_or("") {
            "front" => {
                s.order.retain(|t| t != id);
                s.order.insert(0, id.into());
            }
            "asked" => drop(s.asked.insert(id.into())),
            "title" => {
                let Some(tab) = s.tabs.iter_mut().find(|t| t.id == id) else { return };
                tab.title = m["title"].as_str().unwrap_or("").into();
                tab.private = m["private"] == true;
                let info = tab.info();
                drop(s);
                self.emit("Target.targetInfoChanged", json!({"targetInfo": info}), None);
            }
            "url" => {
                let Some(tab) = s.tabs.iter_mut().find(|t| t.id == id) else { return };
                let url = m["url"].as_str().unwrap_or("");
                if url.is_empty() || tab.url == url {
                    return;
                }
                tab.url = url.into();
                tab.wanted = None;
                tab.typed = tab.going.take();
                let info = tab.info();
                drop(s);
                self.emit("Target.targetInfoChanged", json!({"targetInfo": info}), None);
            }
            "dialog" => {
                drop(s);
                self.emit("Page.javascriptDialogOpening", json!({"type": m["type"], "message": m["message"]}), Some(id));
            }
            "idle" => {
                let Some(tab) = s.tabs.iter_mut().find(|t| t.id == id) else { return };
                if tab.loading.take().is_some() {
                    drop(s);
                    self.emit("Page.frameStoppedLoading", json!({"frameId": id}), Some(id));
                }
            }
            _ => {}
        }
    }
}

impl Tab {
    fn info(&self) -> Value {
        json!({"type": "page", "targetId": self.id, "url": self.url, "title": self.title, "wantedUrl": self.wanted, "private": self.private})
    }
}

fn channel(name: &str) -> Value {
    json!({"type": "channel", "value": {"channel": name}})
}

fn mouse(p: &Value) -> Value {
    let round = |k: &str| p[k].as_f64().unwrap_or(0.0).round() as i64;
    let (x, y) = (round("x"), round("y"));
    if p["type"] == "mouseWheel" {
        return json!([{"type": "wheel", "id": "roda", "actions": [{"type": "scroll", "x": x, "y": y, "deltaX": round("deltaX"), "deltaY": round("deltaY")}]}]);
    }
    let mut steps = vec![json!({"type": "pointerMove", "x": x, "y": y})];
    let button = match p["button"].as_str() { Some("middle") => 1, Some("right") => 2, _ => 0 };
    match p["type"].as_str() {
        Some("mousePressed") => steps.push(json!({"type": "pointerDown", "button": button})),
        Some("mouseReleased") => steps.push(json!({"type": "pointerUp", "button": button})),
        _ => {}
    }
    json!([{"type": "pointer", "id": "mouse", "parameters": {"pointerType": "mouse"}, "actions": steps}])
}

fn keys(steps: &[(&str, &str)]) -> Value {
    json!([{"type": "key", "id": "teclado", "actions": steps.iter().map(|(t, v)| json!({"type": t, "value": v})).collect::<Vec<_>>()}])
}

/// O que dizer de um erro do agente, que fala por códigos.
fn agent_error(text: &str) -> String {
    match text.trim_start_matches("Error: ") {
        "" => t!("erro no navegador"),
        "tab-closed" => t!("a aba já fechou"),
        "no-dialog" => t!("não há aviso aberto"),
        other => other.to_string(),
    }
}

/// O código que o protocolo dá a cada tecla que não escreve nada.
fn key_value(key: &str, code: &str) -> Option<String> {
    let right = code.ends_with("Right");
    let c = match key {
        "Backspace" => 0xe003,
        "Tab" => 0xe004,
        "Clear" => 0xe005,
        "Enter" if code == "NumpadEnter" => 0xe007,
        "Enter" => 0xe006,
        "Shift" => if right { 0xe050 } else { 0xe008 },
        "Control" => if right { 0xe051 } else { 0xe009 },
        "Alt" => if right { 0xe052 } else { 0xe00a },
        "Meta" => if right { 0xe053 } else { 0xe03d },
        "Pause" => 0xe00b,
        "Escape" => 0xe00c,
        "PageUp" => 0xe00e,
        "PageDown" => 0xe00f,
        "End" => 0xe010,
        "Home" => 0xe011,
        "ArrowLeft" => 0xe012,
        "ArrowUp" => 0xe013,
        "ArrowRight" => 0xe014,
        "ArrowDown" => 0xe015,
        "Insert" => 0xe016,
        "Delete" => 0xe017,
        _ if key.chars().count() == 1 => return Some(key.into()),
        _ => match key.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
            Some(n @ 1..=12) => 0xe030 + n,
            _ => return None,
        },
    };
    char::from_u32(c).map(String::from)
}

/// Um elemento, com o que há dentro, no formato do Chromium.
fn described(node: &Value) -> Value {
    let v = &node["value"];
    let within: Vec<Value> = v["children"].as_array().into_iter().flatten().map(described).collect();
    let shadow: Vec<Value> = Some(&v["shadowRoot"]).filter(|s| s.is_object()).map(described).into_iter().collect();
    json!({"nodeName": v["localName"], "shadowRootType": v["mode"], "children": within, "shadowRoots": shadow})
}

/// O protocolo descreve cada valor com o tipo dele; aqui volta a ser o JSON de sempre.
fn plain(v: &Value) -> Value {
    fn walk<'a>(v: &'a Value, seen: &mut HashMap<&'a str, Value>) -> Value {
        let inner = &v["value"];
        // Um objeto repetido só vem inteiro na primeira vez.
        let same = v["internalId"].as_str();
        if let (Some(id), true) = (same, inner.is_null()) {
            return seen.get(id).cloned().unwrap_or(Value::Null);
        }
        let out = match v["type"].as_str().unwrap_or("") {
            "string" | "boolean" | "bigint" | "date" => inner.clone(),
            "number" if inner.is_number() => inner.clone(),
            "number" if inner == "-0" => json!(0),
            "array" | "set" | "nodelist" | "htmlcollection" => inner.as_array().into_iter().flatten().map(|v| walk(v, seen)).collect(),
            "object" | "map" => {
                let mut map = serde_json::Map::new();
                for pair in inner.as_array().into_iter().flatten() {
                    let key = pair[0].as_str().or(pair[0]["value"].as_str()).unwrap_or("").to_string();
                    map.insert(key, walk(&pair[1], seen));
                }
                Value::Object(map)
            }
            "number" | "null" | "undefined" | "" => Value::Null,
            _ => json!({}),
        };
        if let Some(id) = same {
            seen.insert(id, out.clone());
        }
        out
    }
    walk(v, &mut HashMap::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn um_componente_fechado_mostra_o_que_tem() {
        let node = |v: Value| json!({"type": "node", "sharedId": "x", "value": v});
        let frame = node(json!({"nodeType": 1, "localName": "iframe", "children": []}));
        let root = node(json!({"nodeType": 11, "mode": "closed", "children": [node(json!({"nodeType": 1, "localName": "p", "children": [frame]}))]}));
        let d = described(&node(json!({"nodeType": 1, "localName": "x-a", "children": [], "shadowRoot": root})));
        assert_eq!((&d["shadowRoots"][0]["shadowRootType"], &d["shadowRoots"][0]["children"][0]["children"][0]["nodeName"]), (&json!("closed"), &json!("iframe")));
        assert_eq!(described(&node(json!({"localName": "p", "shadowRoot": null})))["shadowRoots"], json!([]));
    }

    #[test]
    fn valores_da_pagina() {
        let v = json!({"type": "object", "value": [
            ["a", {"type": "array", "internalId": "1", "value": [{"type": "number", "value": 1.5}, {"type": "null"}]}],
            ["b", {"type": "array", "internalId": "1"}],
            [{"type": "string", "value": "c"}, {"type": "number", "value": "NaN"}],
            ["d", {"type": "node", "sharedId": "x"}],
        ]});
        assert_eq!(plain(&v), json!({"a": [1.5, null], "b": [1.5, null], "c": null, "d": {}}));
        assert_eq!(plain(&json!({"type": "undefined"})), Value::Null);
    }

    /// Os códigos são os que o agente usa mesmo: um nome trocado só de um lado chegaria cru à tela.
    #[test]
    fn erros_do_agente() {
        for (code, told) in [("tab-closed", "a aba já fechou"), ("no-dialog", "não há aviso aberto")] {
            assert!(AGENT.contains(&format!("Error('{code}')")), "{code}");
            assert_eq!(agent_error(&format!("Error: {code}")), told);
        }
        assert_eq!((agent_error("Error: outro").as_str(), agent_error("").as_str()), ("outro", "erro no navegador"));
    }

    #[test]
    fn teclas() {
        assert_eq!(key_value("a", "KeyA").unwrap(), "a");
        assert_eq!(key_value("F12", "F12").unwrap(), "\u{e03c}");
        assert_eq!((key_value("Enter", "Enter").unwrap(), key_value("Enter", "NumpadEnter").unwrap()), ("\u{e006}".into(), "\u{e007}".into()));
        assert_eq!(key_value("Control", "ControlRight").unwrap(), "\u{e051}");
        assert!(key_value("AudioVolumeUp", "").is_none() && key_value("F13", "F13").is_none() && key_value("Dead", "").is_none());
    }
}
