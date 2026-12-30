//! Cliente do Chrome DevTools Protocol por WebSocket, com sessões multiplexadas. O Firefox fala outro
//! protocolo, mas atende por aqui também: `bidi` traduz os comandos.

use crate::{ahead, bidi::Bidi, bail, t};
use anyhow::{anyhow, Context, Result};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::Duration,
};
use tokio::sync::{mpsc, oneshot};
use tokio_tungstenite::tungstenite::{protocol::WebSocketConfig, Message};

pub const LIMIT: Duration = Duration::from_secs(20);

/// Quem espera resposta, com a sessão a que o pedido foi.
type Waiting = HashMap<u64, (Option<String>, oneshot::Sender<Result<Value>>)>;
type Pending = Arc<Mutex<Option<Waiting>>>;

pub enum Cdp {
    Chromium(Wire),
    Firefox(Arc<Bidi>),
}

/// Uma conexão que numera os pedidos e entrega cada resposta a quem pediu.
pub struct Wire {
    tx: mpsc::UnboundedSender<Message>,
    /// `None` depois que a conexão cai.
    pending: Pending,
    next: AtomicU64,
}

#[derive(Debug, Clone)]
pub struct CdpEvent {
    pub method: String,
    pub params: Value,
    pub session: Option<String>,
}

impl Cdp {
    /// O canal de eventos fecha quando o navegador encerra.
    pub async fn connect(url: &str) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<CdpEvent>)> {
        let (wire, events) = tokio::time::timeout(LIMIT * 2, Wire::connect(url)).await.map_err(|_| anyhow!(silent()))??;
        Ok((Arc::new(Self::Chromium(wire)), events))
    }

    /// `name` é o do perfil, que aparece no título das janelas.
    pub async fn connect_firefox(url: &str, name: &str, limit: Duration) -> Result<(Arc<Self>, mpsc::UnboundedReceiver<CdpEvent>)> {
        let (bidi, events) = Bidi::connect(url, name, limit).await?;
        Ok((Arc::new(Self::Firefox(bidi)), events))
    }

    pub fn is_closed(&self) -> bool {
        match self {
            Self::Chromium(w) => w.is_closed(),
            Self::Firefox(b) => b.is_closed(),
        }
    }

    pub fn is_firefox(&self) -> bool {
        matches!(self, Self::Firefox(_))
    }

    /// No Firefox, as abas da usada por último para a mais antiga. O Chromium só conta isso por HTTP.
    pub fn firefox_tabs(&self) -> Option<Vec<String>> {
        match self {
            Self::Chromium(_) => None,
            Self::Firefox(b) => Some(b.order()),
        }
    }

    pub async fn call(&self, method: &str, params: Value, session: Option<&str>) -> Result<Value> {
        self.send(method, params, session)?.wait(LIMIT).await
    }

    /// Envia já e devolve a espera: comandos seguidos chegam ao navegador na ordem de envio.
    pub fn send(&self, method: &str, params: Value, session: Option<&str>) -> Result<Reply> {
        match self {
            Self::Chromium(w) => w.send(method, params, session),
            Self::Firefox(b) => b.send(method, params, session),
        }
    }

    /// Avalia uma expressão na página, aguarda promessas e devolve o valor.
    pub async fn eval(&self, session: &str, expression: &str) -> Result<Value> {
        self.eval_in(session, None, expression).await
    }

    /// `context` é o de um quadro, que no Chromium pode dividir a sessão com a página.
    pub async fn eval_in(&self, session: &str, context: Option<i64>, expression: &str) -> Result<Value> {
        self.evaluate(session, context, json!({"expression": expression, "returnByValue": true, "awaitPromise": true, "userGesture": true})).await
    }

    /// Só olha, numa página em que não se confia. Não espera promessas: um `then` que ela pusesse em todos os objetos responderia no
    /// lugar do resultado. E não conta como gesto da pessoa, que a deixaria abrir janelas.
    pub async fn peek_in(&self, session: &str, context: Option<i64>, expression: &str) -> Result<Value> {
        self.evaluate(session, context, json!({"expression": expression, "returnByValue": true})).await
    }

    async fn evaluate(&self, session: &str, context: Option<i64>, mut ask: Value) -> Result<Value> {
        if let Some(c) = context {
            ask["contextId"] = json!(c);
        }
        let r = self.send("Runtime.evaluate", ask, Some(session))?.wait(Duration::from_secs(60)).await?;
        if let Some(e) = r.get("exceptionDetails") {
            bail!("{}", e["exception"]["description"].as_str().or(e["text"].as_str()).map_or_else(|| t!("erro na página"), String::from));
        }
        Ok(r["result"]["value"].clone())
    }
}

impl Wire {
    /// Sem limite próprio: quem chama sabe quanto esperar.
    pub async fn connect(url: &str) -> Result<(Self, mpsc::UnboundedReceiver<CdpEvent>)> {
        // Quem abre a conexão é quem a acompanha: o que chegar por ela passa na frente.
        ahead::spawn(Self::open(url.to_string())).await?
    }

    async fn open(url: String) -> Result<(Self, mpsc::UnboundedReceiver<CdpEvent>)> {
        let config = WebSocketConfig::default().max_message_size(None).max_frame_size(None);
        let (ws, _) = tokio_tungstenite::connect_async_with_config(url, Some(config), true).await?;
        let (mut sink, mut stream) = ws.split();
        let (tx, mut rx) = mpsc::unbounded_channel::<Message>();
        let (etx, erx) = mpsc::unbounded_channel();
        let pending: Pending = Arc::new(Mutex::new(Some(HashMap::new())));
        tokio::spawn(async move {
            while let Some(m) = rx.recv().await {
                if sink.send(m).await.is_err() {
                    break;
                }
            }
        });
        let map = pending.clone();
        tokio::spawn(async move {
            while let Some(Ok(msg)) = stream.next().await {
                let Message::Text(text) = msg else { continue };
                let Ok(mut v) = read(&text) else { continue };
                if let Some(id) = v["id"].as_u64() {
                    let waiter = map.lock().unwrap().as_mut().and_then(|m| m.remove(&id));
                    if let Some((_, w)) = waiter {
                        // O Firefox põe a mensagem ao lado do código do erro; o Chromium, dentro dele.
                        let error = v["error"]["message"].as_str().or_else(|| v["error"].as_str().map(|code| v["message"].as_str().unwrap_or(code)));
                        let _ = w.send(match error {
                            Some(e) => Err(anyhow!("{e}")),
                            None => Ok(v["result"].take()),
                        });
                    }
                } else if let Some(method) = v["method"].as_str() {
                    // O que a aba não respondeu até fechar não terá mais resposta.
                    if method == "Target.detachedFromTarget" {
                        let gone = v["params"]["sessionId"].as_str();
                        let lost = map.lock().unwrap().as_mut().map(|m| m.extract_if(|_, (s, _)| s.is_some() && s.as_deref() == gone).collect::<Vec<_>>());
                        lost.into_iter().flatten().for_each(|(_, (_, w))| drop(w.send(Err(anyhow!(self::gone())))));
                    }
                    let _ = etx.send(CdpEvent {
                        method: method.to_string(),
                        session: v["sessionId"].as_str().map(String::from),
                        params: v["params"].take(),
                    });
                }
            }
            // Descarta quem ainda espera resposta: cada um recebe "navegador fechado".
            map.lock().unwrap().take();
        });
        Ok((Self { tx, pending, next: AtomicU64::new(1) }, erx))
    }

    pub fn is_closed(&self) -> bool {
        self.pending.lock().unwrap().is_none()
    }

    pub fn send(&self, method: &str, params: Value, session: Option<&str>) -> Result<Reply> {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = oneshot::channel();
        match self.pending.lock().unwrap().as_mut() {
            Some(m) => m.insert(id, (session.map(String::from), tx)),
            None => bail!("o navegador foi fechado"),
        };
        let mut msg = json!({"id": id, "method": method, "params": params});
        if let Some(s) = session {
            msg["sessionId"] = json!(s);
        }
        self.tx.send(Message::text(msg.to_string())).map_err(|_| anyhow!(t!("o navegador foi fechado")))?;
        Ok(Reply::new(rx, method))
    }
}

pub struct Reply {
    rx: oneshot::Receiver<Result<Value>>,
    method: String,
}

/// O fim do prazo, para quem precisa separar uma demora de uma recusa.
pub fn silent() -> String {
    t!("o navegador não respondeu")
}
/// A aba, ou o quadro, fechou antes de responder.
pub fn gone() -> String {
    t!("a aba foi fechada")
}

impl Reply {
    pub fn new(rx: oneshot::Receiver<Result<Value>>, method: &str) -> Self {
        Self { rx, method: method.to_string() }
    }

    pub async fn wait(self, limit: Duration) -> Result<Value> {
        match tokio::time::timeout(limit, self.rx).await {
            Ok(Ok(r)) => r.with_context(|| self.method),
            Ok(Err(_)) => bail!("o navegador foi fechado"),
            Err(_) => bail!("{}{}{}", self.method, crate::lang::colon(), silent()),
        }
    }
}

/// Um navegador de mentira, para os testes: guarda o que lhe pedem e só diz o que o teste mandar.
/// Um texto cortado no meio de um emoji chega com meio caractere, que não existe em Rust: sem isto, a mensagem toda se perderia.
pub(crate) fn read(text: &str) -> serde_json::Result<Value> {
    serde_json::from_str(text).or_else(|e| {
        let code = |at: usize| text.get(at..at + 6).and_then(|x| u32::from_str_radix(x.strip_prefix("\\u")?, 16).ok());
        let (mut whole, mut from, mut at) = (String::new(), 0, 0);
        while let Some(i) = text[at..].find('\\') {
            at += i;
            at += match code(at) {
                Some(0xd800..0xdc00) if matches!(code(at + 6), Some(0xdc00..0xe000)) => 12,
                Some(0xd800..0xe000) => {
                    whole += &text[from..at];
                    whole.push(char::REPLACEMENT_CHARACTER);
                    from = at + 6;
                    6
                }
                _ => 1 + text[at + 1..].chars().next().map_or(0, char::len_utf8),
            };
        }
        if from == 0 { Err(e) } else { serde_json::from_str(&(whole + &text[from..])) }
    })
}

#[cfg(test)]
pub(crate) mod fake {
    use super::*;

    /// Vira meio emoji no que ele manda: um texto de Rust não o aceita.
    pub const HALF: &str = "<meio emoji>";

    pub struct Browser {
        /// Os pedidos, na ordem em que chegaram.
        pub asked: mpsc::UnboundedReceiver<Value>,
        /// O que ele manda. Quando some, a conexão cai.
        said: mpsc::UnboundedSender<Value>,
    }

    /// `answer` dá na hora o resultado de um pedido, ou `{"erro": "o motivo"}`. Com `None`, quem responde é o teste, ou ninguém.
    pub async fn open(mut answer: impl FnMut(&Value) -> Option<Value> + Send + 'static) -> (Browser, Arc<Cdp>, mpsc::UnboundedReceiver<CdpEvent>) {
        let door = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        door.set_nonblocking(true).unwrap();
        let url = format!("ws://{}", door.local_addr().unwrap());
        let ((heard, asked), (said, mut orders)) = (mpsc::unbounded_channel(), mpsc::unbounded_channel::<Value>());
        // Numa thread só dele: como o de verdade, não para quando o app está ocupado.
        std::thread::spawn(move || {
            tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(async {
                let (tcp, _) = tokio::net::TcpListener::from_std(door).unwrap().accept().await.unwrap();
                tcp.set_nodelay(true).unwrap();
                let mut ws = tokio_tungstenite::accept_async(tcp).await.unwrap();
                loop {
                    let reply = tokio::select! {
                        came = ws.next() => match came {
                            Some(Ok(Message::Text(text))) => {
                                let ask: Value = serde_json::from_str(&text).unwrap();
                                let reply = answer(&ask).map(|r| if r["erro"].is_string() { json!({"id": ask["id"], "error": {"message": r["erro"]}}) } else { json!({"id": ask["id"], "result": r}) });
                                let _ = heard.send(ask);
                                reply
                            }
                            Some(Ok(_)) => None,
                            _ => return,
                        },
                        order = orders.recv() => match order {
                            None => return,
                            order => order,
                        },
                    };
                    if let Some(r) = reply {
                        let _ = ws.send(Message::text(r.to_string().replace(HALF, "\\ud83d"))).await;
                    }
                }
            });
        });
        let (cdp, events) = Cdp::connect(&url).await.unwrap();
        (Browser { asked, said }, cdp, events)
    }

    impl Browser {
        /// O próximo pedido.
        pub async fn next(&mut self) -> Value {
            tokio::time::timeout(Duration::from_secs(5), self.asked.recv()).await.expect("ninguém pediu nada ao navegador").unwrap()
        }

        /// Tudo o que foi pedido até agora.
        pub async fn so_far(&mut self, cdp: &Cdp) -> Vec<Value> {
            const MARK: &str = "Teste.fim";
            drop(cdp.send(MARK, json!({}), None).unwrap());
            let mut all = vec![];
            loop {
                match self.next().await {
                    ask if ask["method"] == MARK => return all,
                    ask => all.push(ask),
                }
            }
        }

        pub fn say(&self, what: Value) {
            self.said.send(what).unwrap();
        }

        pub fn answer(&self, ask: &Value, result: Value) {
            self.say(json!({"id": ask["id"], "result": result}));
        }

        pub fn refuse(&self, ask: &Value, why: &str) {
            self.say(json!({"id": ask["id"], "error": {"code": -32000, "message": why}}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::automation::{closed_by, mute};
    use std::time::Instant;

    const SOON: Duration = Duration::from_secs(5);

    /// Um rótulo comprido era cortado no meio de um emoji, e quem pediu a lista da página ficava sem resposta.
    #[tokio::test]
    async fn meio_emoji_nao_perde_a_resposta() {
        let (_browser, cdp, _events) = fake::open(|_| Some(json!(format!("abelha {}", fake::HALF)))).await;
        assert_eq!(cdp.send("Runtime.evaluate", json!({}), None).unwrap().wait(SOON).await.unwrap(), "abelha \u{fffd}");
        for (sent, want) in [(r#""\ud83d\udc1d \udc1d""#, "🐝 \u{fffd}"), (r#""\ud83d\ud83d\udc1d""#, "\u{fffd}🐝"), (r#""é\\ud83d \ud83d\n""#, "é\\ud83d \u{fffd}\n")] {
            assert_eq!(read(sent).unwrap(), want, "{sent}");
        }
        for wrong in [r#""\ud83d"#, r#""a\"#, "{", r#""\u12"#, r#""\ué12345""#] {
            assert!(read(wrong).is_err(), "{wrong}");
        }
    }

    /// O fim de uma aba já soltou os pedidos de todas, e também os que não eram de aba nenhuma.
    #[tokio::test]
    async fn a_aba_que_fechou_solta_so_quem_esperava_por_ela() {
        let (mut browser, cdp, _events) = fake::open(|_| None).await;
        let ask = |session| cdp.send("Runtime.evaluate", json!({}), session).unwrap();
        let (a, b, whole) = (ask(Some("a")), ask(Some("b")), ask(None));
        let asked = [browser.next().await, browser.next().await, browser.next().await];
        // Sem dizer de quem, o aviso não é de ninguém.
        browser.say(json!({"method": "Target.detachedFromTarget", "params": {}}));
        browser.say(json!({"method": "Target.detachedFromTarget", "params": {"sessionId": "a"}}));
        browser.answer(&asked[2], json!("do navegador"));
        browser.answer(&asked[1], json!("de b"));
        assert_eq!(whole.wait(SOON).await.unwrap(), "do navegador");
        assert_eq!(b.wait(SOON).await.unwrap(), "de b");
        let a = a.wait(SOON).await;
        assert!(closed_by(&a) && !a.as_ref().is_err_and(mute), "{a:?}");

        // Calado não é fechado, nem uma recusa.
        let quiet = ask(Some("b")).wait(Duration::from_millis(1)).await;
        assert!(quiet.as_ref().is_err_and(mute) && !closed_by(&quiet), "{quiet:?}");
        browser.next().await;
        let wrong = ask(Some("b"));
        let last = browser.next().await;
        browser.refuse(&last, "Cannot find context");
        let wrong = wrong.wait(SOON).await;
        assert!(!wrong.as_ref().is_err_and(mute) && !closed_by(&wrong) && wrong.unwrap_err().root_cause().to_string() == "Cannot find context");

        // O navegador inteiro caiu.
        let (b, whole) = (ask(Some("b")), ask(None));
        drop(browser);
        for left in [b, whole] {
            let r = left.wait(SOON).await;
            assert!(r.is_err() && !r.as_ref().is_err_and(mute) && !closed_by(&r), "{r:?}");
        }
        assert!(cdp.is_closed() && cdp.send("Runtime.evaluate", json!({}), None).is_err());
    }

    /// Com o app ocupado, a aba nova esperava por ele, e o site a via antes da identidade.
    #[tokio::test]
    async fn os_avisos_do_navegador_chegam_com_o_app_ocupado() {
        let (mut browser, cdp, mut events) = fake::open(|_| None).await;
        // Daqui em diante nada espera com `await`: a única thread do teste fica presa, como a do app.
        fn stuck<T>(mut look: impl FnMut() -> Option<T>) -> Option<T> {
            let started = Instant::now();
            while started.elapsed() < SOON {
                if let Some(found) = look() {
                    return Some(found);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            None
        }
        let born = json!({"method": "Target.attachedToTarget", "params": {"sessionId": "nova"}});
        browser.say(born.clone());
        let came = stuck(|| events.try_recv().ok()).expect("o aviso esperou o app");
        assert_eq!((came.method.as_str(), &came.params["sessionId"]), ("Target.attachedToTarget", &json!("nova")));
        ahead::spawn(async move {
            while let Some(ev) = events.recv().await {
                let _ = cdp.send("Runtime.runIfWaitingForDebugger", json!({}), ev.params["sessionId"].as_str());
            }
        });
        browser.say(born);
        let done = stuck(|| browser.asked.try_recv().ok()).expect("a resposta esperou o app");
        assert_eq!((&done["method"], &done["sessionId"]), (&json!("Runtime.runIfWaitingForDebugger"), &json!("nova")));
    }

    /// O fim do prazo chegava à tela como "deadline has elapsed": o erro do `timeout` nunca pode seguir adiante.
    #[test]
    fn tempo_esgotado_nao_aparece_em_ingles() {
        let re = |r: &str| regex::Regex::new(r).unwrap();
        let (tests, call) = (re(r"#\[cfg\(test\)\]\s+(?:#\[.*\]\s+)*(?:pub(?:\(crate\))? )?mod "), re(r"(?:^|[^.\w])timeout\("));
        let token = re(r#"(?s)\br"[^"]*"|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])'|//[^\n]*|[(\[{)\]}]"#);
        let passes_on = re(r"^\s*\.await\s*(?:\?|\.(?:with_)?context\()");
        let mut seen = 0;
        for file in std::fs::read_dir(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap().map(|f| f.unwrap().path()).filter(|f| f.extension().is_some_and(|e| e == "rs")) {
            let code = std::fs::read_to_string(&file).unwrap();
            let code = tests.split(&code).next().unwrap();
            for c in call.find_iter(code) {
                let (rest, mut depth) = (&code[c.end()..], 1);
                let end = token.find_iter(rest).find(|t| {
                    depth += match t.as_str() { "(" | "[" | "{" => 1, ")" | "]" | "}" => -1, _ => 0 };
                    depth == 0
                });
                let after = &rest[end.unwrap().end()..];
                assert!(!passes_on.is_match(after), "{}:{}", file.display(), code[..c.end()].lines().count());
                seen += usize::from(after.trim_start().starts_with(".await"));
            }
        }
        assert!(seen >= 15, "só {seen} usos lidos");
    }
}
