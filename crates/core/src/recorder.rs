//! Gravador: a pessoa usa a janela normalmente e o app escreve os passos do roteiro.

use crate::{
    app::App,
    cdp,
    model::*,
    reach::{pick, FIND},
    session::{PageEvent, Session, RECORD_BINDING},
    sync::Typed, ensure, lang, t, vars,
};
use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::{collections::HashMap, sync::{Arc, Mutex}, time::{Duration, Instant}};
use tokio::sync::broadcast;

const WORLD: &str = "colmeia-gravador";
const MAX_STEPS: usize = 1000;

pub struct Recorder {
    session: Arc<Session>,
    task: tokio::task::JoinHandle<()>,
    scripts: Scripts,
    draft: Arc<Mutex<Draft>>,
}

/// O que foi instalado em cada sessão, para ser retirado no fim.
type Scripts = Arc<Mutex<Vec<(String, Value)>>>;

#[derive(Default)]
struct Draft {
    steps: Vec<Step>,
    /// O que não pôde ser gravado.
    notes: Vec<String>,
    /// Abas por onde a pessoa passou; a atual é a última. Os roteiros seguem a mesma ordem.
    trail: Vec<Tab>,
    username: String,
    password: String,
    /// Quando o último passo que pode abrir uma aba entrou na gravação.
    acted: Option<Instant>,
    /// Links que a pessoa abriu em outra aba e que ainda não apareceram.
    links: Vec<Instant>,
    /// A aba aberta por último sem que se soubesse o endereço.
    blank: Option<String>,
    /// A aba em que a gravação começou e as que têm um passo de abrir, e as que os sites abriram por causa de um passo. Só o que os
    /// avisos contam mexe nelas: a lista da janela já pode estar adiante deles.
    own: Vec<String>,
    popups: Vec<String>,
    /// Quando a última aba fechou e quantos passos havia antes da primeira da fila: podem ser todas de uma janela fechando.
    closing: Option<(Instant, usize)>,
}

struct Tab {
    target: String,
    by_page: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Recording {
    pub profile_id: String,
    pub steps: Vec<Step>,
    pub notes: Vec<String>,
    /// A janela ainda está aberta.
    pub live: bool,
}

impl Recorder {
    pub async fn start(session: Arc<Session>, account: Account, app: broadcast::Sender<AppEvent>) -> Result<Self> {
        let (events, began) = (session.events.subscribe(), Instant::now());
        let scripts = Scripts::default();
        for sid in session.input_sessions() {
            let done = watch(&session, &sid, &scripts).await;
            // Um quadro pode fechar nesse meio-tempo; a página, não.
            if session.pages().iter().any(|p| p.session_id == sid) {
                done.context(t!("não foi possível acompanhar a janela"))?;
            }
        }
        let page = session.active_page().await?;
        let mut draft = Draft { username: account.username, password: account.password, own: vec![page.target_id.clone()], trail: vec![Tab { target: page.target_id, by_page: false }], ..Default::default() };
        if page.url.starts_with("http") {
            draft.add(Action::Goto { url: literal_url(&page.url) });
        }
        let draft = Arc::new(Mutex::new(draft));
        let task = tokio::spawn(follow(session.clone(), began, draft.clone(), scripts.clone(), events, app));
        Ok(Self { session, task, scripts, draft })
    }

    pub fn status(&self) -> Recording {
        let d = self.draft.lock().unwrap();
        Recording { profile_id: self.session.profile_id.clone(), steps: d.steps.clone(), notes: d.notes.clone(), live: !self.session.cdp.is_closed() }
    }

    pub fn remove(&self, index: usize) {
        let mut d = self.draft.lock().unwrap();
        if index < d.steps.len() {
            d.steps.remove(index);
        }
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.task.abort();
        for (sid, id) in &*self.scripts.lock().unwrap() {
            let _ = self.session.cdp.send("Page.removeScriptToEvaluateOnNewDocument", json!({"identifier": id}), Some(sid));
        }
        for sid in self.session.input_sessions() {
            let _ = self.session.cdp.send("Runtime.removeBinding", json!({"name": RECORD_BINDING}), Some(&sid));
            let _ = self.session.cdp.send("Runtime.disable", json!({}), Some(&sid));
        }
    }
}

async fn watch(s: &Session, sid: &str, scripts: &Scripts) -> Result<()> {
    let source = format!("({})({FIND}, {})", include_str!("record.js"), pick());
    s.cdp.call("Runtime.enable", json!({}), Some(sid)).await?;
    s.cdp.call("Runtime.addBinding", json!({"name": RECORD_BINDING, "executionContextName": WORLD}), Some(sid)).await?;
    let r = s.cdp.call("Page.addScriptToEvaluateOnNewDocument", json!({"source": source, "worldName": WORLD, "runImmediately": true}), Some(sid)).await?;
    scripts.lock().unwrap().push((sid.into(), r["identifier"].clone()));
    Ok(())
}

async fn follow(s: Arc<Session>, began: Instant, draft: Arc<Mutex<Draft>>, scripts: Scripts, mut events: broadcast::Receiver<PageEvent>, app: broadcast::Sender<AppEvent>) {
    // Um clique pode fechar o próprio quadro antes de dar tempo de descrevê-lo de novo.
    let mut frames: HashMap<(String, Vec<u64>), String> = HashMap::new();
    let mut typed = Typed::default();
    loop {
        let next = tokio::select! {
            biased;
            e = events.recv() => e,
            () = s.gone() => {
                let mut d = draft.lock().unwrap();
                if let Some((_, before)) = d.closing.filter(|(at, _)| at.elapsed() < Duration::from_secs(10)) {
                    d.steps.truncate(before);
                }
                drop(d);
                let _ = app.send(AppEvent { kind: "recording".into(), payload: json!({}) });
                return;
            }
        };
        let ev = match next {
            Ok(e) => e,
            Err(broadcast::error::RecvError::Lagged(_)) => continue,
            Err(_) => return,
        };
        let number = |target: &str| s.pages().iter().position(|p| p.target_id == target).map(|i| i + 1);
        match ev {
            PageEvent::Record { session, payload } => {
                let Some((_, page)) = s.page_of(&session) else { continue };
                let Ok(mut v) = cdp::read(&payload) else { continue };
                // A aba que vem a seguir foi pedida pela pessoa, e não pelo último passo.
                if v["t"] == "link" {
                    draft.lock().unwrap().links.push(Instant::now());
                    continue;
                }
                let path: Vec<u64> = v["f"].as_array().into_iter().flatten().filter_map(Value::as_u64).collect();
                let mut lost = false;
                if !path.is_empty() {
                    let key = (page.session_id.clone(), path);
                    if let Ok(name) = s.name_frame(&key.0, &key.1).await {
                        frames.insert(key.clone(), name);
                    }
                    match frames.get(&key) {
                        Some(name) => v["s"] = json!(format!("{name}{}", v["s"].as_str().unwrap_or(""))),
                        None => lost = true,
                    }
                }
                let mut d = draft.lock().unwrap();
                d.at(&page.target_id, number(&page.target_id));
                if lost {
                    d.note(t!("alguns cliques foram num quadro que não pôde ser identificado e ficaram de fora"));
                } else {
                    d.event(&v);
                }
            }
            PageEvent::Frame { session } => {
                let _ = watch(&s, &session, &scripts).await;
                continue;
            }
            PageEvent::Url { target } => {
                let Some(page) = s.pages().into_iter().find(|p| p.target_id == target) else { continue };
                let new = typed.new_url(&s, &page).await;
                let mut d = draft.lock().unwrap();
                if let Some(url) = new {
                    d.at(&target, number(&target));
                    d.go(url);
                } else if d.blank.as_ref() == Some(&target) && page.url.starts_with("http") {
                    d.fill(&page.url);
                }
            }
            PageEvent::Created { target, by_page, born } => {
                // Uma que já fechou não deixa passo nenhum, nem o de fechar.
                let Some(p) = s.pages().into_iter().find(|p| p.target_id == target) else { continue };
                let _ = watch(&s, &p.session_id, &scripts).await;
                // As que o perfil ainda abria quando a gravação começou não são da pessoa, e a em que ela começou já está contada.
                if born < began || draft.lock().unwrap().own.contains(&target) {
                    continue;
                }
                // A que a página abriu sem nenhum passo gravado por trás, como num clique do botão do meio, precisa de um passo próprio.
                let by_page = {
                    let mut d = draft.lock().unwrap();
                    !d.take_link() && by_page && d.acted.is_some_and(|t| t.elapsed() < Duration::from_secs(8))
                };
                let url = if by_page { String::new() } else { landed(&s, &target).await };
                let mut d = draft.lock().unwrap();
                d.closing = None;
                if by_page {
                    d.popups.push(target.clone());
                } else {
                    d.blank = url.is_empty().then(|| target.clone());
                    d.add(Action::OpenTab { url: literal_url(&url) });
                    d.own.push(target.clone());
                }
                d.trail.push(Tab { target, by_page });
            }
            PageEvent::Closed { target: gone, left, .. } => {
                let empty = left == 0 || s.pages().is_empty();
                let mut d = draft.lock().unwrap();
                let before = d.closing.filter(|(at, _)| at.elapsed() < Duration::from_secs(1)).map_or(d.steps.len(), |(_, n)| n);
                d.closing = Some((Instant::now(), before));
                // Fechar a janela derruba as abas uma a uma, e nenhuma delas foi fechada pela pessoa.
                if empty {
                    d.steps.truncate(before);
                    drop(d);
                    let _ = app.send(AppEvent { kind: "recording".into(), payload: json!({}) });
                    continue;
                }
                if !d.closed(&gone, number) {
                    continue;
                }
            }
            _ => continue,
        }
        let _ = app.send(AppEvent { kind: "recording".into(), payload: json!({}) });
    }
}

/// Onde parou uma aba que nenhum passo gravado explica. A de Ctrl+T já nasce na página inicial.
async fn landed(s: &Session, target: &str) -> String {
    for _ in 0..60 {
        match s.pages().into_iter().find(|p| p.target_id == target) {
            Some(p) if p.url.starts_with("http") => return p.url,
            Some(p) if p.url.is_empty() || p.url == "about:blank" => tokio::time::sleep(Duration::from_millis(50)).await,
            _ => break,
        }
    }
    // Um site lento ainda não respondeu, mas o endereço já é conhecido.
    let _ = s.refresh_pages().await;
    let page = s.pages().into_iter().find(|p| p.target_id == target);
    page.and_then(|p| [Some(p.url), p.wanted].into_iter().flatten().find(|u| u.starts_with("http"))).unwrap_or_default()
}

impl Draft {
    fn add(&mut self, a: Action) {
        if self.steps.len() < MAX_STEPS {
            self.steps.push(a.into());
        } else {
            self.note(t!("a gravação chegou ao limite de passos"));
        }
    }

    fn note(&mut self, text: String) {
        if !self.notes.contains(&text) {
            self.notes.push(text);
        }
    }

    /// A ação veio de outra aba: a pessoa trocou.
    fn at(&mut self, target: &str, number: Option<usize>) {
        if self.trail.last().is_some_and(|t| t.target == target) {
            return;
        }
        let by_page = self.trail.iter().find(|t| t.target == target).is_some_and(|t| t.by_page);
        self.trail.retain(|t| t.target != target);
        self.trail.push(Tab { target: target.into(), by_page });
        if let Some(target) = self.name(target, number) {
            self.add(Action::SwitchTab { target });
        }
    }

    /// A aba que apareceu é a de um link que a pessoa mandou abrir em outra. Depois de um passo mais novo que ele, é desse passo.
    fn take_link(&mut self) -> bool {
        let acted = self.acted;
        self.links.retain(|t| t.elapsed() < Duration::from_secs(10));
        self.links.pop_if(|t| acted.is_none_or(|a| a < *t)).is_some()
    }

    /// Como o roteiro chama a aba. O número entre as que ele abriu vale mesmo que a janela em que se repete tenha outras; uma que já
    /// estava aberta só tem o lugar na janela.
    fn name(&self, target: &str, number: Option<usize>) -> Option<String> {
        let place = |all: &[String]| all.iter().position(|t| t == target).map(|i| i + 1);
        place(&self.own).map(|n| format!("#{n}")).or_else(|| place(&self.popups).map(|n| format!("#p{n}"))).or_else(|| number.map(|n| n.to_string()))
    }

    /// Devolve se a aba que fechou virou um passo.
    fn closed(&mut self, gone: &str, number: impl Fn(&str) -> Option<usize>) -> bool {
        let name = self.name(gone, None);
        self.own.retain(|t| t != gone);
        self.popups.retain(|t| t != gone);
        // Só a deste aviso: outra que também já fechou tem o próprio, e o passo dela.
        let Some(i) = self.trail.iter().position(|t| t.target == gone) else { return false };
        let current = i + 1 == self.trail.len();
        let by_page = self.trail.remove(i).by_page;
        let back = self.trail.last().and_then(|t| Some((self.name(&t.target, number(&t.target))?, t.by_page)));
        // Só as do roteiro se fecham: a que o site abriu costuma se fechar sozinha, e mandar fechar de novo erraria a aba; as que já
        // estavam abertas são de quem gravou, e as de quem repete são outras.
        match (current, name.filter(|_| !by_page), back) {
            (true, Some(_), _) => self.add(Action::CloseTab { target: String::new() }),
            (true, None, Some((target, _))) => self.add(Action::SwitchTab { target }),
            (false, Some(target), back) => {
                // Ao repetir, a aba do site pode ainda não ter aberto, e fechar antes a que a abre a impediria de abrir.
                if let Some((front, true)) = back {
                    self.add(Action::SwitchTab { target: front });
                }
                self.add(Action::CloseTab { target });
            }
            _ => return false,
        }
        true
    }

    /// A aba que tinha sido gravada em branco chegou a um endereço.
    fn fill(&mut self, url: &str) {
        self.blank = None;
        let empty = self.steps.iter_mut().rev().find_map(|s| match &mut s.action {
            Action::OpenTab { url } if url.is_empty() => Some(url),
            _ => None,
        });
        if let Some(at) = empty {
            *at = literal_url(url);
        }
    }

    fn go(&mut self, url: String) {
        let url = literal_url(&url);
        (self.blank, self.closing) = (None, None);
        match self.steps.last_mut().map(|s| &mut s.action) {
            Some(Action::OpenTab { url: at }) if at.is_empty() || *at == url => *at = url,
            // O endereço completado pelo navegador chega em mais de um aviso.
            Some(Action::Goto { url: same }) if *same == url => {}
            _ => self.add(Action::Goto { url }),
        }
    }

    fn event(&mut self, v: &Value) {
        let text = |k: &str| v[k].as_str().unwrap_or("").to_string();
        let selector = text("s");
        if selector.contains("{{") {
            // Ao executar, o nome que a página se deu viraria a senha do perfil, e ela a leria.
            return self.note(t!("um elemento com chaves duplas no nome, como uma variável, não pôde ser gravado"));
        }
        let kind = v["t"].as_str().unwrap_or("");
        self.closing = None;
        if kind != "scroll" {
            self.acted = Some(Instant::now());
        }
        match kind {
            "click" => self.add(Action::Click { selector }),
            "select" => {
                let value = match v["hidden"].as_str() {
                    Some(name) => self.hide(name),
                    None => literal(&text("v")),
                };
                self.add(Action::Select { selector, value });
            }
            "press" => self.add(Action::Press { key: text("k") }),
            "scroll" => {
                let (y, screen) = (v["y"].as_f64().unwrap_or(0.0), v["h"].as_f64().unwrap_or(0.0));
                // Quem lê a página rola aos poucos; só uma tela inteira merece passo próprio.
                match self.steps.last_mut().map(|s| &mut s.action) {
                    Some(Action::Scroll { y: before }) if before.signum() == y.signum() && before.abs() < screen => *before += y,
                    _ => self.add(Action::Scroll { y }),
                }
            }
            "upload" => {
                self.note(t!("o navegador não revela a pasta do arquivo enviado: complete o caminho no passo de upload"));
                self.add(Action::Upload { selector, path: literal(&text("v")) });
            }
            "type" => {
                let same = |a: &str| !a.is_empty() && text("v") == a;
                let hidden = v["hidden"].as_str().or(same(&self.password).then_some("senha"));
                let written = match hidden {
                    Some(name) => slot(name),
                    None if same(&self.username) => slot("usuario"),
                    None => literal(&text("v")),
                };
                // Conferida a cada tecla: mostrar a senha depois de digitá-la não pode trazê-la de volta.
                if let Some(name) = hidden {
                    self.hide(name);
                }
                // Cada tecla traz o texto inteiro do campo; só o último interessa.
                if let Some(Action::Type { selector: s, text, .. }) = self.steps.last_mut().map(|s| &mut s.action) {
                    if *s == selector {
                        *text = written;
                        return;
                    }
                }
                if hidden == Some("codigo") {
                    self.add(Action::Totp { secret: slot("chave2fa"), name: vars::local("codigo", lang::current()).into() });
                }
                self.add(Action::Type { selector, text: written, clear: true, delay_ms: 60 });
            }
            _ => {}
        }
    }

    /// Avisa o que não foi gravado e devolve a variável que fica no lugar.
    fn hide(&mut self, name: &str) -> String {
        match name {
            "codigo" => {}
            "senha" => self.note(t!("a senha não foi gravada: o roteiro usa {{{{senha}}}}, da aba Conta de cada perfil")),
            _ => self.note(t!("dados de cartão não são gravados: preencha a variável {{{{{name}}}}} por uma planilha", name = vars::local(name, lang::current()))),
        }
        slot(name)
    }
}

/// A variável entre chaves, com o nome que a tela mostra. A página manda sempre o nome em português.
fn slot(name: &str) -> String {
    format!("{{{{{}}}}}", vars::local(name, lang::current()))
}

/// Chaves duplas digitadas pela pessoa não podem virar variável na hora de executar.
fn literal(text: &str) -> String {
    text.replace("{{", "{ {")
}

/// O mesmo para um endereço, que a própria página pode trocar. Ele continua levando ao mesmo lugar.
fn literal_url(url: &str) -> String {
    url.replace("{{", "%7B%7B")
}

impl App {
    pub async fn start_recording(&self, id: &str) -> Result<()> {
        let s = self.session(id).context(t!("abra o perfil antes de gravar"))?;
        ensure!(!s.headless, "o perfil está aberto sem janela");
        ensure!(self.sync_status().await.is_none_or(|x| x.master != id), "pare o sincronizador antes de gravar nesta janela");
        let account = self.store.profile(id)?.account;
        self.bring_back(&[id.into()]).await?;
        let mut slot = self.recorder.lock().await;
        ensure!(slot.is_none(), "já existe uma gravação em andamento");
        *slot = Some(Recorder::start(s.clone(), account, self.events.clone()).await?);
        drop(slot);
        if let Some(w) = s.window() {
            crate::layout::focus(w);
        }
        self.emit("recording", json!({}));
        Ok(())
    }

    pub async fn recording(&self) -> Option<Recording> {
        self.recorder.lock().await.as_ref().map(Recorder::status)
    }

    pub async fn remove_recorded(&self, index: usize) {
        if let Some(r) = self.recorder.lock().await.as_ref() {
            r.remove(index);
        }
        self.emit("recording", json!({}));
    }

    pub async fn stop_recording(&self) -> Option<Recording> {
        let done = self.recorder.lock().await.take().map(|r| r.status());
        self.emit("recording", json!({}));
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{cdp, session::{fake, Page}};

    #[test]
    fn junta_a_digitacao_e_esconde_a_senha() {
        let mut d = Draft { username: "ana@x.com".into(), password: "segredo1".into(), trail: vec![Tab { target: "a".into(), by_page: false }], ..Default::default() };
        for v in ["o", "oi", "oi {{x}}"] {
            d.event(&json!({"t": "type", "s": "#a", "v": v}));
        }
        d.event(&json!({"t": "type", "s": "#u", "v": "ana@x.com"}));
        d.event(&json!({"t": "type", "s": "#p", "hidden": "senha"}));
        d.event(&json!({"t": "type", "s": "#p", "hidden": "senha"}));
        // O site mostrou a senha e o campo deixou de se declarar como tal.
        d.event(&json!({"t": "type", "s": "#p", "v": "segredo1"}));
        d.event(&json!({"t": "press", "k": "Enter"}));
        for (y, h) in [(300, 700), (500, 700), (200, 700), (-90, 700)] {
            d.event(&json!({"t": "scroll", "y": y, "h": h}));
        }
        d.event(&json!({"t": "select", "s": "#mes", "hidden": "mes_validade"}));
        d.at("b", Some(2));
        d.at("b", Some(2));
        d.add(Action::OpenTab { url: String::new() });
        d.go("https://x.com/".into());
        d.go("https://x.com/".into());
        d.go("https://y.com/".into());
        // A aba de um site lento é gravada em branco e completada quando ele responde.
        d.add(Action::OpenTab { url: String::new() });
        d.event(&json!({"t": "click", "s": "#b"}));
        d.fill("https://z.com/");
        let typed = |s: &str, t: &str| Step::from(Action::Type { selector: s.into(), text: t.into(), clear: true, delay_ms: 60 });
        assert_eq!(d.steps, [
            typed("#a", "oi { {x}}"), typed("#u", "{{usuario}}"), typed("#p", "{{senha}}"), Action::Press { key: "Enter".into() }.into(),
            Action::Scroll { y: 800.0 }.into(), Action::Scroll { y: 200.0 }.into(), Action::Scroll { y: -90.0 }.into(),
            Action::Select { selector: "#mes".into(), value: "{{mes_validade}}".into() }.into(),
            Action::SwitchTab { target: "2".into() }.into(), Action::OpenTab { url: "https://x.com/".into() }.into(),
            Action::Goto { url: "https://y.com/".into() }.into(), Action::OpenTab { url: "https://z.com/".into() }.into(), Action::Click { selector: "#b".into() }.into(),
        ]);
        assert_eq!(d.notes.len(), 2);
    }

    #[test]
    fn fechar_uma_aba_de_tras_diz_qual() {
        let tab = |t: &str, by_page| Tab { target: t.into(), by_page };
        let names = |all: &[&str]| all.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        let start = || Draft {
            own: names(&["a", "b", "c"]), popups: names(&["pop", "pop2"]), trail: vec![tab("a", false), tab("b", false), tab("pop2", true), tab("visitada", false), tab("pop", true), tab("c", false)], ..Default::default()
        };
        let close = |t: &str| Step::from(Action::CloseTab { target: t.into() });
        let go = |t: &str| Step::from(Action::SwitchTab { target: t.into() });
        let number = |t: &str| (t == "visitada").then_some(4);
        let mut d = start();
        assert!(d.closed("b", number), "a de trás");
        assert!(!d.closed("pop2", number), "a que o site abriu atrás se fecha sozinha");
        assert!(!d.closed("antiga", number), "uma por onde a gravação não passou é de quem gravou");
        assert!(!d.closed("visitada", number), "e a que ela só visitou também");
        assert!(d.closed("c", number), "a da frente");
        assert!(d.closed("a", number), "a de trás, com a do site na frente");
        assert!(!d.closed("pop", number), "não sobrou nenhuma do roteiro para onde voltar");
        assert_eq!(d.steps, [close("#2"), close(""), go("#p1"), close("#1")]);
        assert_eq!(serde_json::to_value(&d.steps[1]).unwrap(), json!({"type": "closeTab"}), "a da frente continua gravada como antes");
        assert_eq!(serde_json::from_value::<Step>(json!({"type": "closeTab"})).unwrap(), d.steps[1]);
        // A que sobra muda de número, e a que já estava aberta fica com o lugar na janela.
        let mut d = start();
        for t in ["pop2", "visitada", "c", "a"] { d.at(t, number(t)); }
        d.closed("b", number);
        d.at("c", None);
        assert!(d.closed("c", number));
        d.at("pop", None);
        d.at("visitada", number("visitada"));
        d.at("pop", None);
        assert!(d.closed("pop", number), "volta para a que estava antes dela");
        assert!(d.closed("visitada", number), "a que já estava aberta, na frente, não se fecha ao repetir");
        assert_eq!(d.steps, [go("#p2"), go("4"), go("#3"), go("#1"), close("#2"), go("#2"), close(""), go("#p1"), go("4"), go("#p1"), go("4"), go("#1")]);
    }

    #[test]
    fn a_aba_e_de_quem_a_pediu_por_ultimo() {
        let mut d = Draft::default();
        let now = Instant::now();
        let ago = |s: u64| now.checked_sub(Duration::from_secs(s)).unwrap();
        assert!(!d.take_link());
        (d.acted, d.links) = (Some(ago(3)), vec![ago(2), ago(1)]);
        assert!(d.take_link() && d.take_link() && !d.take_link(), "dois links, duas abas; a seguinte é do clique");
        (d.acted, d.links) = (Some(ago(1)), vec![ago(2)]);
        assert!(!d.take_link(), "o site cancelou o link, e a aba é do clique que veio depois");
        (d.acted, d.links) = (None, vec![ago(11)]);
        assert!(!d.take_link() && d.links.is_empty(), "um link antigo não vale mais");
    }

    #[test]
    fn a_pagina_nao_pede_variaveis() {
        let mut d = Draft { trail: vec![Tab { target: "a".into(), by_page: false }], ..Default::default() };
        for t in ["click", "type", "select", "upload"] {
            d.event(&json!({"t": t, "s": "button[aria-label=\"{{senha}}\"]", "v": "x"}));
        }
        assert!(d.steps.is_empty() && d.notes.len() == 1 && d.notes[0].contains("chaves duplas"), "{:?} {:?}", d.steps, d.notes);
        d.go("https://x.com/?a={{senha}}".into());
        d.go("https://x.com/?a={{senha}}".into());
        assert_eq!(d.steps, [Step::from(Action::Goto { url: "https://x.com/?a=%7B%7Bsenha}}".into() })]);
    }

    /// Passa os avisos ao gravador, com estas abas na janela. `ended`: ela fecha logo depois deles. Devolve os passos.
    async fn follow_all(draft: Draft, began: Instant, pages: Vec<Page>, events: &[PageEvent], ended: bool) -> Vec<Step> {
        let (_browser, cdp, _) = cdp::fake::open(|_| Some(json!({}))).await;
        let (s, exit) = fake::session(cdp, "".as_ref(), pages);
        let (draft, (app, mut told)) = (Arc::new(Mutex::new(draft)), broadcast::channel(16));
        let heard = s.events.subscribe();
        for ev in events {
            let _ = s.events.send(ev.clone());
        }
        let following = follow(s.clone(), began, draft.clone(), Default::default(), heard, app);
        if ended {
            // Os avisos que já estavam na fila vêm antes do fim.
            exit.send(true).unwrap();
            following.await;
        } else {
            let read = async { for _ in events { told.recv().await.unwrap(); } };
            tokio::select! { _ = following => unreachable!("a janela não fechou"), _ = read => {} }
        }
        let steps = draft.lock().unwrap().steps.clone();
        steps
    }

    /// Quem gravava logo depois de abrir o perfil ficava com um passo de abrir para cada aba que ainda estava nascendo.
    #[tokio::test]
    async fn abas_que_ainda_nasciam_nao_viram_passos() {
        let began = Instant::now();
        let page = |id: &str| fake::page(id, &format!("https://{id}.com/"), None);
        let created = |id: &str, by_page, born| PageEvent::Created { target: id.into(), by_page, born };
        let draft = || Draft { own: vec!["primeira".into()], trail: vec![Tab { target: "primeira".into(), by_page: false }], ..Default::default() };
        let (before, after) = (began - Duration::from_millis(1), began + Duration::from_millis(1));
        let events = [created("fixada", false, before), created("anuncio", true, before), created("primeira", false, after), created("da-pessoa", false, after)];
        let pages = ["primeira", "fixada", "anuncio", "da-pessoa"].map(page).to_vec();
        assert_eq!(follow_all(draft(), began, pages, &events, true).await, [Step::from(Action::OpenTab { url: "https://da-pessoa.com/".into() })]);
    }

    /// A página manda o que está no campo a cada tecla. O número não vale na próxima vez: o roteiro gera um novo.
    #[test]
    fn o_codigo_2fa_vira_um_passo_so_e_nunca_o_numero() {
        let mut d = Draft { trail: vec![Tab { target: "a".into(), by_page: false }], ..Default::default() };
        for n in 1..=6 {
            d.event(&json!({"t": "type", "s": "#codigo", "hidden": "codigo", "v": &"123456"[..n]}));
        }
        let name = vars::local("codigo", lang::current());
        assert_eq!(d.steps, [
            Step::from(Action::Totp { secret: format!("{{{{{}}}}}", vars::local("chave2fa", lang::current())), name: name.into() }),
            Action::Type { selector: "#codigo".into(), text: format!("{{{{{name}}}}}"), clear: true, delay_ms: 60 }.into(),
        ]);
        let all = format!("{:?} {:?}", d.steps, d.notes);
        assert!((1..=6).all(|n| !all.contains(&format!("\"{}\"", &"123456"[..n]))) && !all.contains("123"), "{all}");
    }

    /// Fechar a janela derruba as abas uma a uma, e cada uma virava um passo de fechar no fim do roteiro.
    #[tokio::test]
    async fn fechar_a_janela_nao_vira_passos_de_fechar_abas() {
        let click = Step::from(Action::Click { selector: "#a".into() });
        let close = Step::from(Action::CloseTab { target: String::new() });
        let ago = |ms| Some(Instant::now() - Duration::from_millis(ms));
        let draft = |steps: &[&Step], closing: Option<Instant>| {
            let own = ["a", "b", "c"].map(String::from);
            // O fechamento de antes, se houve, foi o do último passo.
            Draft { steps: steps.iter().map(|s| (*s).clone()).collect(), trail: own.clone().map(|target| Tab { target, by_page: false }).into(), own: own.into(), closing: closing.map(|at| (at, steps.len() - 1)), ..Default::default() }
        };
        let closed = |id: &str, left| PageEvent::Closed { target: id.into(), index: left, by_page: false, left };
        let run = async |draft, events: &[PageEvent], ended| follow_all(draft, Instant::now(), vec![fake::page("a", "https://a.com/", None)], events, ended).await;
        let all = [closed("c", 2), closed("b", 1), closed("a", 0)];

        assert_eq!(run(draft(&[&click], None), &all, false).await, [click.clone()]);
        // O navegador saiu antes de avisar da última.
        assert_eq!(run(draft(&[&click], None), &all[..2], false).await, [click.clone(), close.clone(), close.clone()]);
        assert_eq!(run(draft(&[&click], None), &all[..2], true).await, [click.clone()]);
        // A que a pessoa fechou bem antes continua sendo um passo.
        assert_eq!(run(draft(&[&click, &close], ago(5000)), &all[1..], false).await, [click.clone(), close.clone()]);
        assert_eq!(run(draft(&[&click, &close], ago(8000)), &[], true).await, [click.clone()], "a janela demora a fechar");
        assert_eq!(run(draft(&[&click, &close], ago(11_000)), &[], true).await, [click, close]);
    }
}
