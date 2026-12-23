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
        let (wire, events) = tokio::time::timeout(LIMIT * 2, Wire::connect(url)).await.with_context(silent)??;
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
        let mut ask = json!({"expression": expression, "returnByValue": true, "awaitPromise": true, "userGesture": true});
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
                let Ok(mut v) = serde_json::from_str::<Value>(&text) else { continue };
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
