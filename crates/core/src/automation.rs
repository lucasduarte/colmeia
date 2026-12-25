//! Roteiros: passos, condições e repetições executados numa janela.

use crate::{
    ai, cdp, lang,
    model::*,
    reach::Place,
    session::{normalize_url, FocusBy, Page, Session},
    sheet::{self, Output},
    store::Store,
    sync::type_slowly,
    vars::{self, Vars}, bail, ensure, t,
};
use anyhow::{Context, Result};
use base64::{engine::general_purpose::STANDARD as B64, Engine as _};
use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

/// Quem mandou executar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunBy {
    Person,
    Schedule,
    Assistant,
    /// Outro programa, pela API. As escolhas da tela ficam como a pessoa deixou.
    Api,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Run {
    pub id: String,
    pub script_name: String,
    /// Iniciada por um agendamento.
    pub scheduled: bool,
    /// Pedida por um assistente de IA.
    pub assistant: bool,
    pub started_at: String,
    pub finished_at: Option<String>,
    pub cancelled: bool,
    pub results_dir: String,
    /// Falha ao gravar as planilhas de resultado.
    pub problem: String,
    pub profiles: Vec<RunProfile>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RunProfile {
    pub profile_id: String,
    pub name: String,
    /// "waiting", "running", "done", "error", "cancelled" ou "skipped", o que ficou sem linha da planilha.
    pub status: String,
    /// Passo atual, como "3.2".
    pub step: String,
    /// Linhas da planilha de entrada: a atual (a partir de 1) e quantas são deste perfil.
    pub row: usize,
    pub rows: usize,
    /// Linhas gravadas em planilhas de resultado.
    pub saved: usize,
    pub message: String,
    /// Falhas que não interromperam o roteiro.
    pub log: Vec<String>,
    /// O que a IA fez, na ordem.
    pub did: Vec<String>,
    pub data: Value,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Flow {
    Next,
    Break,
    Continue,
    Stop,
}

pub enum Report {
    Step(String),
    Data(String, Value),
    Saved,
    Ignored(String),
    /// Uma ação da IA, como a pessoa a lê depois.
    Did(String),
}

pub struct Runner<'a> {
    pub session: Arc<Session>,
    pub store: &'a Store,
    pub vars: Vars,
    pub dir: &'a Path,
    pub output: &'a Output,
    /// Começo do nome dos arquivos deste perfil.
    pub label: String,
    pub report: &'a (dyn Fn(Report) + Send + Sync),
    pub tabs: Mutex<Tabs>,
    /// Os textos valem como estão: `{{nome}}` não é uma variável.
    pub literal: bool,
}

/// As abas por onde o roteiro passou. Ele segue na sua mesmo que a pessoa olhe outra.
#[derive(Default)]
pub struct Tabs {
    /// A atual é a última que ainda existe.
    trail: Vec<String>,
    known: Vec<String>,
    /// A em que o roteiro começou e as que ele mesmo abriu.
    own: Vec<String>,
    /// As outras que já estavam abertas quando ele usou a primeira.
    before: Vec<String>,
    /// Abas e quadros em que o roteiro ligou o foco emulado.
    focused: Vec<String>,
    /// Onde foi o último clique ou digitação, a aba e o quadro: as teclas soltas vão para lá.
    keys: Option<(String, String)>,
    /// Passo atual, como "3.2".
    step: String,
    /// A IA trabalha só nas abas do roteiro: sem nenhuma delas, o passo acaba, em vez de ir para uma que a pessoa esteja usando.
    pub(crate) bound: bool,
}

impl Tabs {
    /// Se o roteiro já teve uma aba, ficar sem nenhuma não é começar pela que está na frente.
    pub(crate) fn bind(&mut self) {
        self.bound = !self.known.is_empty();
    }

    /// Começa numa aba escolhida, em vez da que está na frente.
    pub fn at(target: String) -> Self {
        Self { trail: vec![target], ..Default::default() }
    }

    /// A aba do roteiro entre as que estão abertas agora. `None` se nenhuma das dele sobrou.
    fn follow(&mut self, pages: &[Page]) -> Option<Page> {
        let known = std::mem::replace(&mut self.known, pages.iter().map(|p| p.target_id.clone()).collect());
        // Só as que a própria aba do roteiro abriu: a pessoa pode estar usando as outras.
        for p in pages.iter().filter(|p| !known.is_empty() && !known.contains(&p.target_id)) {
            if p.opener.is_some() && p.opener.as_ref() == self.trail.last() {
                self.trail.push(p.target_id.clone());
            }
        }
        self.trail.retain(|id| pages.iter().any(|p| p.target_id == *id));
        let current = self.trail.last().and_then(|id| pages.iter().find(|p| p.target_id == *id).cloned());
        if let Some(p) = &current {
            self.count_from(&p.target_id, pages);
        }
        current
    }

    /// A conta das abas do roteiro começa na primeira que ele usa.
    fn count_from(&mut self, current: &str, pages: &[Page]) {
        if self.own.is_empty() {
            self.own.push(current.into());
            self.before = pages.iter().map(|p| p.target_id.clone()).filter(|id| id != current).collect();
        }
    }

    /// Volta à conta de quem chamou. As que o roteiro chamado deixou abertas passam a ser dele; sem ter usado nenhuma antes, segue com a do chamado.
    fn count_back(&mut self, (own, before): (Vec<String>, Vec<String>)) {
        if own.is_empty() {
            return;
        }
        let opened = std::mem::replace(&mut self.own, own).into_iter().skip(1);
        self.own.extend(opened);
        self.before = before;
    }

    /// A aba pedida num passo, em minúsculas. O número com `#` é entre as do roteiro que ainda existem: assim ele não depende das
    /// que a pessoa tem abertas, nem das que os sites abriram, que têm a própria conta.
    fn named(&self, pages: &[Page], wanted: &str) -> Option<usize> {
        let digits = |n: &str| n.bytes().all(|b| b.is_ascii_digit()).then(|| n.parse::<usize>().ok()?.checked_sub(1)).flatten();
        let place = |id: &String| pages.iter().position(|p| p.target_id == *id);
        if let Some(n) = wanted.strip_prefix("#p").and_then(digits) {
            // As do próprio perfil podem entrar na lista só depois de o roteiro começar, e ninguém as abriu.
            let popup = |p: &Page| p.opener.is_some() && !self.own.contains(&p.target_id) && !self.before.contains(&p.target_id);
            pages.iter().enumerate().filter(|(_, p)| popup(p)).nth(n).map(|(i, _)| i)
        } else if let Some(n) = wanted.strip_prefix('#').and_then(digits) {
            self.own.iter().filter_map(place).nth(n)
        } else if let Ok(n) = wanted.parse::<usize>() {
            n.checked_sub(1).filter(|i| *i < pages.len())
        } else {
            pages.iter().position(|p| p.title.to_lowercase().contains(wanted) || p.url.to_lowercase().contains(wanted))
        }
    }
}

impl Drop for Runner<'_> {
    fn drop(&mut self) {
        for sid in self.tabs.lock().unwrap().focused.drain(..) {
            let _ = self.session.emulate_focus(FocusBy::Script, &sid, false);
        }
    }
}

const WAIT_MS: u64 = 15_000;
const LOOP_VARS: [&str; 5] = ["volta", "iteration", "item", "elemento", "element"];
const MAX_ROUNDS: u64 = 100_000;

/// Em que passo a falha aconteceu. Só o mais interno é anotado.
#[derive(Debug)]
struct At(String);
impl std::fmt::Display for At {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&t!("passo {}", self.0))
    }
}

/// Erro pedido pelo próprio roteiro: "continuar se falhar" não o engole.
#[derive(Debug)]
struct Asked(String);
impl std::fmt::Display for Asked {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for Asked {}

impl Runner<'_> {
    /// `prefix` e `first` numeram os passos como na tela: o segundo passo dentro do 3 é "3.2".
    pub fn run<'s>(&'s mut self, steps: &'s [Step], prefix: String, first: usize, depth: usize) -> BoxFuture<'s, Result<Flow>> {
        Box::pin(async move {
            for (i, step) in steps.iter().enumerate() {
                let place = format!("{prefix}{}", first + i);
                self.tabs.lock().unwrap().step.clone_from(&place);
                (self.report)(Report::Step(place.clone()));
                match self.step(&step.action, &place, depth).await {
                    Ok(Flow::Next) => {}
                    Ok(flow) => return Ok(flow),
                    Err(e) => {
                        let e = if e.is::<At>() { e } else { e.context(At(place)) };
                        if !step.optional || e.is::<Asked>() || self.session.cdp.is_closed() {
                            return Err(e);
                        }
                        (self.report)(Report::Ignored(crate::plain::reason(&e)));
                    }
                }
            }
            Ok(Flow::Next)
        })
    }

    async fn step(&mut self, action: &Action, place: &str, depth: usize) -> Result<Flow> {
        let inner = format!("{place}.");
        match action {
            Action::Goto { url } => {
                let url = normalize_url(&self.fill(url).await?);
                self.goto(&self.sid().await?, &url).await?;
            }
            Action::OpenTab { url } => {
                let url = normalize_url(&self.fill(url).await?);
                // A em que o roteiro está entra na conta antes da nova.
                let _ = self.page().await;
                let r = self.session.cdp.call("Target.createTarget", json!({"url": "about:blank"}), None).await?;
                let target = r["targetId"].as_str().context(t!("a aba não abriu"))?.to_string();
                self.tabs.lock().unwrap().own.push(target.clone());
                let sid = self.show_tab(|pages| pages.iter().position(|p| p.target_id == target)).await?;
                if !url.is_empty() {
                    self.goto(&sid, &url).await?;
                }
            }
            Action::SwitchTab { target } => {
                let wanted = self.fill(target).await?.trim().to_lowercase();
                ensure!(!wanted.is_empty(), "informe o número da aba ou parte do título");
                let _ = self.page().await;
                self.show_tab(|pages| self.tabs.lock().unwrap().named(pages, &wanted)).await.with_context(|| t!("aba não encontrada: {wanted}"))?;
            }
            Action::CloseTab { target } => {
                let current = self.page().await?;
                let wanted = self.fill(target).await?.trim().to_lowercase();
                // Uma variável vazia não pode virar a aba atual.
                ensure!(!wanted.is_empty() || target.trim().is_empty(), "informe o número da aba ou parte do título");
                let page = match wanted.as_str() {
                    "" => current.clone(),
                    _ => self.find_tab(|pages| self.tabs.lock().unwrap().named(pages, &wanted)).await.with_context(|| t!("aba não encontrada: {wanted}"))?,
                };
                ensure!(self.session.pages().len() > 1, "é a única aba aberta; fechá-la encerraria o navegador");
                self.session.close_tab(&page).await?;
                for _ in 0..40 {
                    if !self.session.pages().iter().any(|p| p.target_id == page.target_id) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                // Fechar uma de trás não tira o roteiro da dele.
                if page.target_id == current.target_id {
                    let back = self.page().await?.target_id;
                    self.show_tab(|pages| pages.iter().position(|p| p.target_id == back)).await?;
                }
            }
            Action::WaitFor { selector, timeout_ms } => {
                self.wait(&self.fill(selector).await?, "show()", *timeout_ms).await?;
            }
            Action::Wait { min_ms, max_ms } => {
                tokio::time::sleep(Duration::from_millis(min_ms + vars::random(max_ms.saturating_sub(*min_ms) + 1))).await;
            }
            Action::Scroll { y } => {
                let sid = self.sid().await?;
                // Fora da tela a página não anima. O passo termina quando a rolagem para: a seguinte a cortaria no meio.
                self.session.cdp.eval(&sid, &format!("void scrollBy({{top: {y}, behavior: document.hidden ? 'instant' : 'smooth'}})")).await?;
                let (started, mut last) = (Instant::now(), Value::Null);
                while started.elapsed() < Duration::from_secs(3) {
                    tokio::time::sleep(Duration::from_millis(120)).await;
                    let now = self.session.cdp.eval(&sid, "scrollY").await?;
                    if std::mem::replace(&mut last, now.clone()) == now {
                        break;
                    }
                }
            }
            Action::Screenshot => {
                let file = self.screenshot("").await?;
                (self.report)(Report::Data(t!("captura {place}"), json!(file)));
            }

            Action::Click { selector } => {
                let (at, x, y) = self.aim(&self.fill(selector).await?, true).await?;
                self.mouse(&at, &["mouseMoved", "mousePressed", "mouseReleased"], x, y).await?;
                self.settle().await?;
            }
            Action::Hover { selector } => {
                let (at, x, y) = self.aim(&self.fill(selector).await?, false).await?;
                self.mouse(&at, &["mouseMoved"], x, y).await?;
            }
            Action::Type { selector, text, clear, delay_ms } => {
                let (selector, text) = (self.fill(selector).await?, self.fill(text).await?);
                self.type_in(&selector, &text, *clear, *delay_ms, None).await?;
            }
            Action::Select { selector, value } => {
                let (selector, value) = (self.fill(selector).await?, self.fill(value).await?);
                self.wait(&selector, &format!("choose({})", json!(value)), WAIT_MS).await?;
            }
            Action::Press { key } => {
                let sid = self.sid().await?;
                drawn(&self.session, &sid).await;
                let frame = self.keyboard(&sid).await;
                self.in_use(&frame).await?;
                // O quadro do último clique pode ter fechado.
                if let Err(e) = self.press(&frame, key).await {
                    ensure!(frame != sid, e);
                    self.in_use(&sid).await?;
                    self.press(&sid, key).await?;
                }
                self.settle().await?;
            }
            Action::Upload { selector, path } => {
                let (selector, path) = (self.fill(selector).await?, self.fill(path).await?);
                ensure!(Path::new(&path).is_file(), "o arquivo não existe: {path}");
                let at = self.exists(&selector, WAIT_MS).await?;
                let object = self.session.object(&at).await?;
                self.session.cdp.call("DOM.setFileInputFiles", json!({"files": [path], "objectId": object}), Some(&at.sid)).await.context(t!("o elemento não é um campo de arquivo"))?;
            }

            Action::Ask { request, sites, name, assistant, model, max, minutes } => {
                let ask = ai::Ask { request, sites, name, assistant, model, max: *max, minutes: *minutes };
                self.ask(ask, place).await?;
            }

            Action::Extract { selector, name, attribute, pattern, all } => {
                let selector = self.fill(selector).await?;
                let pattern = Some(self.fill(pattern).await?).filter(|p| !p.is_empty()).map(|p| regex::Regex::new(&p).context(t!("expressão regular inválida"))).transpose()?;
                self.forget(name);
                let at = self.exists(&selector, WAIT_MS).await?;
                let found: Vec<String> = serde_json::from_value(self.session.act(&at, &format!("read({})", json!(attribute.trim()))).await?)?;
                let mut found: Vec<String> = match &pattern {
                    None => found,
                    Some(re) => found.iter().filter_map(|t| re.captures(t).map(|c| c.get(1).or(c.get(0)).map_or("", |m| m.as_str()).to_string())).collect(),
                };
                let value = if *all { json!(found) } else if found.is_empty() { json!("") } else { json!(found.swap_remove(0)) };
                self.keep(name, value);
            }
            Action::SetVar { name, value } => {
                let value = self.fill(value).await?;
                self.vars.set(name, value);
            }
            Action::Totp { secret, name } => {
                let secret = self.fill(secret).await?;
                self.forget(name);
                // Um código prestes a vencer seria recusado; espera o próximo.
                let period = vars::totp_period(&secret)?;
                let left = period - chrono::Utc::now().timestamp() as u64 % period;
                if left < 4 {
                    tokio::time::sleep(Duration::from_secs(left)).await;
                }
                self.vars.set(name, vars::totp(&secret, chrono::Utc::now().timestamp() as u64)?);
            }
            Action::SaveRow { file, columns } => {
                let mut cells = vec![];
                for line in columns.lines().filter(|l| !l.trim().is_empty()) {
                    let (column, value) = line.split_once('=').with_context(|| t!("escreva cada coluna como “Nome = valor”: {line}"))?;
                    cells.push((column.trim().to_string(), self.fill(value.trim()).await?));
                }
                ensure!(!cells.is_empty(), "nenhuma coluna para salvar");
                self.output.add(&self.fill(file).await?, cells)?;
                (self.report)(Report::Saved);
            }
            Action::Eval { code, name } => {
                // Em português, `{{name}}` no código pode ser um modelo da própria página.
                let ours = |n: &String| if lang::current() == lang::Lang::Pt { self.vars.own(n).is_some() } else { self.vars.get(n).is_some() };
                if let Some(n) = Vars::names(code).into_iter().find(ours) {
                    bail!("no JavaScript, use vars[{}] no lugar de {{{{{n}}}}}", json!(n));
                }
                // A senha só entra na página se o código pedir, com um nome ou com o outro.
                let mut vars = self.vars.clone();
                for (pt, en) in [("senha", "password"), ("chave2fa", "key2fa")] {
                    if code.contains(pt) {
                        continue;
                    }
                    // Uma coluna "password" da planilha só fica de fora se o código não falar dela.
                    if !code.contains(en) {
                        vars.remove(en);
                    }
                    if !asks(code, en) || self.vars.own(en).is_some() {
                        vars.remove(pt);
                    }
                }
                let named = !name.trim().is_empty();
                if named {
                    self.forget(name);
                }
                let value = self.eval(&format!("(async (vars) => {{ {code}\n}})({})", vars.json())).await?;
                if named {
                    self.keep(name, if value.is_null() { json!("") } else { value });
                } else if !value.is_null() {
                    self.keep(&format!("javascript {place}"), value);
                }
            }

            Action::If { condition, steps, otherwise } => {
                return if self.holds(condition).await? {
                    self.run(steps, inner, 1, depth).await
                } else {
                    self.run(otherwise, inner, steps.len() + 1, depth).await
                };
            }
            Action::Repeat { times, steps } => {
                let text = self.fill(times).await?;
                let times = vars::number(&text, vars::point()).filter(|n| *n >= 0.0).with_context(|| t!("“{text}” não é uma quantidade"))? as u64;
                ensure!(times <= MAX_ROUNDS, "no máximo {MAX_ROUNDS} voltas");
                return self.rounds(steps, &inner, depth, times, None, |_| None).await;
            }
            Action::While { condition, max, steps } => {
                return self.rounds(steps, &inner, depth, u64::from(*max), Some(condition), |_| None).await;
            }
            Action::ForElements { selector, steps } => {
                let selector = self.fill(selector).await?;
                // Dá um tempo para a lista aparecer, mas uma página sem itens não é erro.
                let count = match self.exists(&selector, 5_000).await {
                    Ok(at) => self.session.look(&at, "return all.length").await?.as_u64().unwrap_or(0),
                    Err(e) if self.session.cdp.is_closed() || mute(&e) || e.root_cause().is::<Bad>() => return Err(e),
                    Err(_) => 0,
                };
                return self.rounds(steps, &inner, depth, count, None, |n| Some(("elemento", json!(format!("{selector} >> {n}"))))).await;
            }
            Action::ForItems { list, steps } => {
                let name = list.trim().trim_start_matches("{{").trim_end_matches("}}");
                let items: Vec<Value> = match self.vars.get(name) {
                    Some(Value::Array(a)) => a.clone(),
                    Some(Value::String(s)) => s.lines().map(str::trim).filter(|l| !l.is_empty()).map(|l| json!(l)).collect(),
                    Some(other) => vec![other.clone()],
                    None => bail!("não existe a lista “{name}”; extraia os itens antes, com “Todos” marcado"),
                };
                return self.rounds(steps, &inner, depth, items.len() as u64, None, |n| Some(("item", items[n as usize - 1].clone()))).await;
            }
            Action::Break => return Ok(Flow::Break),
            Action::Continue => return Ok(Flow::Continue),
            Action::RunScript { script_id } => {
                ensure!(depth < 10, "roteiros chamando uns aos outros sem parar");
                let script = self.store.script(script_id)?;
                // Cada roteiro conta as próprias abas.
                let ours = { let mut t = self.tabs.lock().unwrap(); (std::mem::take(&mut t.own), std::mem::take(&mut t.before)) };
                let flow = self.run(&script.steps, inner, 1, depth + 1).await;
                self.tabs.lock().unwrap().count_back(ours);
                let flow = flow.with_context(|| t!("no roteiro “{}”", script.name))?;
                // "Sair da repetição" no roteiro chamado não mexe nas repetições de quem chamou.
                return Ok(if flow == Flow::Stop { Flow::Stop } else { Flow::Next });
            }
            Action::Stop { error, message } => {
                let message = self.fill(message).await?;
                if *error {
                    bail!(Asked(if message.is_empty() { t!("encerrado pelo roteiro") } else { message }));
                }
                if !message.is_empty() {
                    (self.report)(Report::Data(t!("encerrado"), json!(message)));
                }
                return Ok(Flow::Stop);
            }
        }
        Ok(Flow::Next)
    }

    // Repetições -------------------------------------------------------------

    /// Repete os passos. `each` devolve a variável própria de cada volta; `only_while` é testada
    /// antes de cada uma. No fim, com ou sem erro, a repetição de fora volta a ver a própria `{{volta}}`.
    async fn rounds(
        &mut self, steps: &[Step], prefix: &str, depth: usize, times: u64, only_while: Option<&Condition>,
        each: impl Fn(u64) -> Option<(&'static str, Value)> + Send + Sync,
    ) -> Result<Flow> {
        let outer = LOOP_VARS.map(|k| self.vars.own(k).cloned());
        let result = async {
            for n in 1..=times {
                self.vars.renew("volta", n, lang::current());
                if let Some((name, value)) = each(n) {
                    self.vars.renew(name, value, lang::current());
                }
                if let Some(c) = only_while {
                    if !self.holds(c).await? {
                        break;
                    }
                }
                // Uma repetição sem nenhum passo demorado não pode prender o cancelamento.
                tokio::task::yield_now().await;
                match self.run(steps, prefix.to_string(), 1, depth).await? {
                    Flow::Next | Flow::Continue => {}
                    Flow::Break => break,
                    Flow::Stop => return Ok(Flow::Stop),
                }
            }
            Ok(Flow::Next)
        }
        .await;
        for (k, v) in LOOP_VARS.iter().zip(outer) {
            match v {
                Some(v) => self.vars.set(k, v),
                None => self.vars.remove(k),
            }
        }
        result
    }

    async fn holds(&self, c: &Condition) -> Result<bool> {
        // Só conta o que está à vista, como nos passos: muitas páginas escondem o botão em vez de tirá-lo.
        let seen = async |s: &str| anyhow::Ok(self.attempt(&self.fill(s).await?, "any()").await?.is_some_and(|(_, v)| v == true));
        Ok(match c {
            Condition::Exists { selector } => seen(selector).await?,
            Condition::Missing { selector } => !seen(selector).await?,
            Condition::Compare { left, op, right } => vars::compare(&self.fill(left).await?, *op, &self.fill(right).await?)?,
        })
    }

    // Página -----------------------------------------------------------------

    pub(crate) fn keep(&mut self, name: &str, value: Value) {
        self.put(name, value.clone());
        (self.report)(Report::Data(if name.trim().is_empty() { t!("resultado") } else { name.trim().to_string() }, value));
    }

    /// Um dado sem nome fica em `{{resultado}}`.
    fn put(&mut self, name: &str, value: Value) {
        if name.trim().is_empty() { self.vars.renew("resultado", value, lang::current()) } else { self.vars.set(name, value) }
    }

    /// Se o passo falhar, o valor da volta anterior não pode passar pelo desta.
    pub(crate) fn forget(&mut self, name: &str) {
        self.put(name, json!(""));
    }

    async fn sid(&self) -> Result<String> {
        Ok(self.page().await?.session_id)
    }

    /// A aba do roteiro: começa na que está à frente e passa para a que a página abrir.
    pub(crate) async fn page(&self) -> Result<Page> {
        let pages = self.session.pages();
        let current = self.tabs.lock().unwrap().follow(&pages);
        if let Some(p) = current {
            return Ok(p);
        }
        ensure!(!self.tabs.lock().unwrap().bound, "a aba do roteiro foi fechada");
        let p = self.session.active_page().await?;
        let mut t = self.tabs.lock().unwrap();
        t.trail.push(p.target_id.clone());
        t.count_from(&p.target_id, &pages);
        Ok(p)
    }

    async fn eval(&self, js: &str) -> Result<Value> {
        self.session.cdp.eval(&self.sid().await?, js).await
    }

    /// Além das variáveis do roteiro, `{{url}}` e `{{titulo}}` são os da aba na hora do uso.
    pub(crate) async fn fill(&self, text: &str) -> Result<String> {
        if self.literal || !text.contains("{{") {
            return Ok(text.to_string());
        }
        let mut vars = self.vars.clone();
        for name in Vars::names(text) {
            let js = match vars::portuguese(&name) {
                "url" => "location.href",
                "titulo" => "document.title",
                _ => continue,
            };
            if vars.own(&name).is_none() {
                vars.set(&name, self.eval(js).await?);
            }
        }
        vars.fill(text)
    }

    /// Se o clique ou a tecla abriu outra página, espera ela carregar. Sem isso, o passo seguinte
    /// ainda agiria na página antiga.
    pub(crate) async fn settle(&self) -> Result<()> {
        tokio::time::sleep(Duration::from_millis(150)).await;
        let started = Instant::now();
        while self.session.is_loading(&self.page().await?) && started.elapsed() < Duration::from_secs(20) {
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Ok(())
    }

    pub(crate) async fn goto(&self, sid: &str, url: &str) -> Result<()> {
        let mut first = true;
        loop {
            let r = self.session.go(sid, url)?.wait(crate::cdp::LIMIT).await?;
            match r["errorText"].as_str().filter(|e| !e.is_empty()) {
                None => return self.loaded(sid).await,
                // O navegador descarta o pedido se a aba já está carregando este mesmo endereço,
                // como a página inicial de um perfil que acabou de abrir. Ela pode ter terminado nesse
                // meio-tempo. Um download também é "descartado", e repeti-lo baixaria duas vezes.
                Some("net::ERR_ABORTED") if std::mem::take(&mut first) && self.session.pages().iter().any(|p| p.session_id == sid && (p.url == url || self.session.is_loading(p))) => {
                    self.loaded(sid).await?;
                }
                Some(e) => bail!("{url} não abriu: {e}"),
            }
        }
    }

    async fn loaded(&self, sid: &str) -> Result<()> {
        if poll(&self.session, sid, "document.readyState === 'complete'", 45_000).await.is_err() {
            // Um anúncio que nunca termina de carregar não impede o uso da página.
            let usable = self.session.cdp.eval(sid, "document.readyState !== 'loading'").await?;
            ensure!(usable == true, "a página demorou demais para carregar");
        }
        Ok(())
    }

    /// Espera a aba escolhida existir, traz para a frente e devolve a sessão dela.
    async fn find_tab(&self, pick: impl Fn(&[Page]) -> Option<usize>) -> Result<Page> {
        let started = Instant::now();
        loop {
            self.session.refresh_pages().await?;
            let pages = self.session.pages();
            if let Some(i) = pick(&pages) {
                return Ok(pages[i].clone());
            }
            ensure!(started.elapsed() < Duration::from_secs(10), "a aba não apareceu");
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    }

    async fn show_tab(&self, pick: impl Fn(&[Page]) -> Option<usize>) -> Result<String> {
        let page = self.find_tab(pick).await?;
        self.tabs.lock().unwrap().trail.push(page.target_id.clone());
        self.session.cdp.call("Target.activateTarget", json!({"targetId": page.target_id}), None).await?;
        // Janela minimizada não tem aba visível; nesse caso segue assim mesmo.
        let _ = poll(&self.session, &page.session_id, "document.visibilityState === 'visible'", 2_000).await;
        Ok(page.session_id)
    }

    pub async fn screenshot(&self, suffix: &str) -> Result<String> {
        let r = self.session.cdp.call("Page.captureScreenshot", json!({"format": "png"}), Some(&self.sid().await?)).await?;
        let bytes = B64.decode(r["data"].as_str().context(t!("captura vazia"))?)?;
        std::fs::create_dir_all(self.dir)?;
        let file = (1..).map(|n| self.dir.join(format!("{}{suffix}-{n:02}.png", self.label))).find(|f| !f.exists()).expect("sequência infinita");
        std::fs::write(&file, bytes)?;
        Ok(file.to_string_lossy().into_owned())
    }

    /// Tenta uma ação de `act.js` na aba que o roteiro usa agora. `None` se o elemento ou o quadro dele não existem.
    async fn attempt(&self, selector: &str, action: &str) -> Result<Option<(Place, Value)>> {
        ensure!(!selector.trim().is_empty(), "o seletor está vazio");
        let sid = self.sid().await?;
        let done = async {
            let at = self.session.reach(&sid, selector).await?;
            let v = self.session.act(&at, action).await?;
            anyhow::Ok((at, v))
        };
        let done = done.await;
        let done = verdict(self.session.cdp.is_closed(), done).map_err(|e| if e.is::<Bad>() { Bad(selector.into()).into() } else { e })?;
        Ok(done.filter(|(_, v)| *v != Value::Null && *v != Value::Bool(false)))
    }

    /// Repete a ação até ela dar certo. A página pode abrir outra aba no meio.
    async fn wait(&self, selector: &str, action: &str, timeout_ms: u64) -> Result<(Place, Value)> {
        drawn(&self.session, &self.sid().await?).await;
        let started = Instant::now();
        loop {
            let mut why = None;
            let found = match self.attempt(selector, action).await {
                // Quem escolheu um prazo maior continua esperando.
                Err(e) if mute(&e) && started.elapsed() < Duration::from_millis(timeout_ms) => None,
                r => r?,
            };
            if let Some((at, v)) = found {
                if let Some(e) = v["error"].as_str() {
                    bail!("{}{}{selector}", reason(e, &v), lang::colon());
                }
                why = v["wait"].as_str().map(|e| reason(e, &v));
                if why.is_none() {
                    return Ok((at, v));
                }
            }
            ensure!(started.elapsed() < Duration::from_millis(timeout_ms), "{}{}{selector}", why.clone().unwrap_or_else(|| t!("elemento não encontrado")), lang::colon());
            tokio::time::sleep(Duration::from_millis(150)).await;
        }
    }

    /// Escondido também vale: campos de arquivo e dados da página costumam estar.
    async fn exists(&self, selector: &str, timeout_ms: u64) -> Result<Place> {
        self.wait(selector, "exists()", timeout_ms).await.map(|(at, _)| at)
    }

    /// Espera o elemento parar no lugar e devolve onde tocar. Para um clique, ele também precisa estar ativado.
    pub(crate) async fn aim(&self, selector: &str, click: bool) -> Result<(Place, f64, f64)> {
        self.in_use(&self.sid().await?).await?;
        let mut last = (f64::NAN, f64::NAN);
        let mut found: Option<Instant> = None;
        loop {
            let (at, v) = self.wait(selector, "aim()", WAIT_MS).await?;
            let since = found.get_or_insert_with(Instant::now).elapsed();
            let (x, y) = at.out(v["x"].as_f64().unwrap_or(0.0), v["y"].as_f64().unwrap_or(0.0));
            let moved = !((x - last.0).abs() < 1.0 && (y - last.1).abs() < 1.0);
            last = (x, y);
            if click && v["off"] == true {
                ensure!(since < Duration::from_millis(WAIT_MS), "o elemento está desativado: {selector}");
                tokio::time::sleep(Duration::from_millis(150)).await;
                continue;
            }
            // Um aviso que some sozinho ganha um tempo. Depois disso o clique vai assim mesmo: às vezes quem
            // está por cima é o próprio link do elemento.
            let under = v["under"].as_str().filter(|_| click);
            if (moved || under.is_some()) && since < Duration::from_secs(3) {
                tokio::time::sleep(Duration::from_millis(40)).await;
                continue;
            }
            if let Some(name) = under {
                let step = self.tabs.lock().unwrap().step.clone();
                (self.report)(Report::Ignored(format!("{}{}{}", At(step), lang::colon(), t!("{selector} estava embaixo de <{name}>, que recebeu o clique"))));
            }
            if click {
                self.in_use(&at.sid).await?;
            }
            return Ok((at, x, y));
        }
    }

    /// Faz a aba agir como a que está em uso; sem isto os campos não aceitariam teclas numa janela que está atrás.
    /// `frame` é a sessão do quadro que vai receber as teclas, ou a da própria aba.
    /// Quem recebe as teclas: o quadro do último passo que clicou ou digitou, ou o que está com o cursor.
    pub(crate) async fn keyboard(&self, sid: &str) -> String {
        let last = self.tabs.lock().unwrap().keys.clone().filter(|(tab, _)| tab == sid);
        match last {
            Some((_, frame)) => frame,
            None => self.session.typing_in(sid).await.unwrap_or_else(|_| sid.into()),
        }
    }

    pub(crate) async fn in_use(&self, frame: &str) -> Result<()> {
        let tab = self.sid().await?;
        self.tabs.lock().unwrap().keys = Some((tab.clone(), frame.into()));
        // No Firefox basta a aba; no Chromium, um quadro de outro site tem o próprio foco.
        let own = (!self.session.cdp.is_firefox() && frame != tab).then(|| frame.to_string());
        for sid in std::iter::once(tab).chain(own) {
            let mut tabs = self.tabs.lock().unwrap();
            if !tabs.focused.contains(&sid) {
                self.session.emulate_focus(FocusBy::Script, &sid, true)?;
                tabs.focused.push(sid);
            }
        }
        Ok(())
    }

    /// Digita num campo. `guard` confere, antes de cada tecla, onde ela vai cair.
    pub(crate) async fn type_in(&self, selector: &str, text: &str, clear: bool, delay_ms: u64, guard: Option<&ai::Guard<'_>>) -> Result<()> {
        let secret = guard.is_some_and(|g| g.secret);
        // Uma senha não entra em nenhum código da página.
        let given = if secret { "" } else { text };
        let (at, _) = self.wait(selector, "show()", WAIT_MS).await?;
        self.in_use(&at.sid).await?;
        let mut field = selector.to_string();
        for again in [true, false] {
            let clear = clear || !again;
            let (at, ready) = self.wait(&field, &format!("focus({clear}, {}, {})", json!(given), lang::date_format().starts_with("%m")), WAIT_MS).await?;
            let keys = ready == "digitar" || ready == "limpo";
            if keys && !self.keys(&at.sid, text, clear, delay_ms, guard).await? {
                // A página trocou o campo no meio. O que já estava escrito nele não volta.
                anyhow::ensure!(again && ready == "limpo", "The field lost the cursor before the end of the text. Call look to see what is in it.");
                continue;
            }
            if ready != "limpo" || !again && !secret {
                break;
            }
            // O campo novo pode não atender pelo seletor do antigo: aí vale o que está com o cursor.
            let cursor = selector.rsplit_once(" >> ").map_or(":focus".into(), |(area, _)| format!("{area} >> :focus"));
            let mut lost = None;
            if let Some(guard) = guard.filter(|_| secret) {
                lost = guard.short(&at.sid, text).await.then(|| selector.to_string());
                anyhow::ensure!(again || lost.is_none(), "The field did not keep the whole password. Call look.");
            } else {
                for s in [selector.to_string(), cursor] {
                    // A página pode ter mudado com o que foi digitado, e aí não há o que conferir.
                    if let Ok(Some((_, v))) = self.attempt(&s, &format!("typed({})", json!(text))).await {
                        lost = (v == "perdeu").then_some(s);
                        break;
                    }
                }
            }
            match lost {
                Some(s) => field = s,
                None => break,
            }
        }
        Ok(())
    }

    /// `false`: o campo perdeu o cursor no meio, e o resto do texto não foi digitado.
    async fn keys(&self, sid: &str, text: &str, clear: bool, delay_ms: u64, guard: Option<&ai::Guard<'_>>) -> Result<bool> {
        let Some(guard) = guard else {
            if clear {
                self.press(sid, "Delete").await?;
            }
            type_slowly(&self.session, sid, text, delay_ms).await?;
            return Ok(true);
        };
        if clear {
            if !guard.fits(sid).await? {
                return Ok(false);
            }
            self.press(sid, "Delete").await?;
        }
        for c in text.chars() {
            if !guard.fits(sid).await? {
                return Ok(false);
            }
            type_slowly(&self.session, sid, c.encode_utf8(&mut [0; 4]), delay_ms).await?;
        }
        Ok(true)
    }

    pub(crate) async fn mouse(&self, at: &Place, kinds: &[&str], x: f64, y: f64) -> Result<()> {
        for kind in kinds {
            let button = if *kind == "mouseMoved" { "none" } else { "left" };
            let sent = self.session.cdp.call("Input.dispatchMouseEvent", json!({"type": kind, "x": x, "y": y, "button": button, "clickCount": 1}), Some(&at.mouse)).await;
            if *kind != "mouseMoved" && closed_by(&sent) {
                break;
            }
            sent?;
        }
        Ok(())
    }

    pub(crate) async fn press(&self, sid: &str, key: &str) -> Result<()> {
        let code = match key {
            "Enter" => 13, "Tab" => 9, "Escape" => 27, "Backspace" => 8, "Delete" => 46,
            "ArrowLeft" => 37, "ArrowUp" => 38, "ArrowRight" => 39, "ArrowDown" => 40,
            "PageUp" => 33, "PageDown" => 34, "End" => 35, "Home" => 36,
            other => bail!("tecla não suportada: {other}"),
        };
        let mut p = json!({"type": "rawKeyDown", "key": key, "code": key, "windowsVirtualKeyCode": code});
        if key == "Enter" {
            p["type"] = json!("keyDown");
            p["text"] = json!("\r");
        }
        for p in [p, json!({"type": "keyUp", "key": key, "code": key, "windowsVirtualKeyCode": code})] {
            let sent = self.session.cdp.call("Input.dispatchKeyEvent", p, Some(sid)).await;
            if closed_by(&sent) {
                break;
            }
            sent?;
        }
        Ok(())
    }
}

/// O motivo que o `act.js` devolveu em código.
fn reason(code: &str, answer: &Value) -> String {
    let value = answer["value"].as_str().unwrap_or("");
    match code {
        "desativado" => t!("o campo está desativado"),
        "nao-digita" => t!("o elemento não aceita digitação"),
        "so-leitura" => t!("o campo é só de leitura"),
        "nao-serve" => t!("“{value}” não serve para este campo"),
        "nao-e-lista" => t!("não é uma lista de opções comum; use Clicar para abrir e escolher"),
        _ => t!("a opção “{value}” não existe"),
    }
}

/// O código pede a variável? Solto, o nome pode ser de um seletor, como `.password`, ou de um campo da página.
fn asks(code: &str, name: &str) -> bool {
    regex::Regex::new(&format!(r#"\bvars\s*(?:(?:\?\s*)?\.\s*|(?:\?\.\s*)?\[\s*["'`]){name}\b|\{{[^{{}}]*\b{name}\b[^{{}}]*\}}\s*=\s*vars\b"#)).unwrap().is_match(code)
}

/// O clique, ou a tecla, fechou a própria aba: ele valeu, só não teve resposta.
pub(crate) fn closed_by(sent: &Result<Value>) -> bool {
    sent.as_ref().is_err_and(|e| e.root_cause().to_string() == cdp::gone())
}

/// O Chromium descarta teclas e cliques até desenhar a página pela primeira vez. Janela minimizada pode
/// nunca desenhar: depois de carregada há um tempo, ela já aceita a entrada mesmo assim.
pub(crate) async fn drawn(session: &Session, sid: &str) {
    const READY: &str = "((n) => performance.getEntriesByType('paint').length > 0 || !n || (n.loadEventEnd > 0 && performance.now() - n.loadEventEnd > 1500))(performance.getEntriesByType('navigation')[0])";
    // Uma página travada não responde nem para dizer que ainda não desenhou.
    let _ = tokio::time::timeout(Duration::from_secs(3), poll(session, sid, READY, 3_000)).await;
}

async fn poll(s: &Session, sid: &str, expr: &str, timeout_ms: u64) -> Result<Value> {
    let started = Instant::now();
    loop {
        if let Some(v) = check(s, sid, expr).await? {
            return Ok(v);
        }
        ensure!(started.elapsed() < Duration::from_millis(timeout_ms), "tempo esgotado");
        tokio::time::sleep(Duration::from_millis(150)).await;
    }
}

/// `None` enquanto a expressão não vale nada ainda.
async fn check(s: &Session, sid: &str, expr: &str) -> Result<Option<Value>> {
    // Esperar não é um gesto da pessoa: uma página que acaba de abrir não ganha com isso o direito de abrir janelas.
    let done = s.cdp.peek_in(sid, None, expr).await;
    Ok(settled(s.cdp.is_closed(), done)?.filter(|v| *v != Value::Null && *v != Value::Bool(false)))
}

/// O navegador não respondeu no prazo.
pub(crate) fn mute(e: &anyhow::Error) -> bool {
    format!("{e:#}").contains(&cdp::silent())
}

/// Como `settled`, mas quem não respondeu não disse que o elemento não existe: "Se não existir" seguiria pelo caminho errado.
fn verdict<T>(closed: bool, r: Result<T>) -> Result<Option<T>> {
    if r.as_ref().is_err_and(mute) { r.map(Some) } else { settled(closed, r) }
}

/// Durante uma navegação a página ou o quadro somem por um instante: esses erros viram `None`. `closed`: o navegador fechou.
fn settled<T>(closed: bool, r: Result<T>) -> Result<Option<T>> {
    match r {
        Ok(v) => Ok(Some(v)),
        Err(e) if closed => Err(e),
        // Esperar não conserta um seletor mal escrito.
        Err(e) if e.to_string().contains("SyntaxError") => Err(Bad(String::new()).into()),
        Err(_) => Ok(None),
    }
}

#[derive(Debug)]
struct Bad(String);
impl std::fmt::Display for Bad {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.0.is_empty() { f.write_str(&t!("seletor inválido")) } else { f.write_str(&t!("seletor inválido: {}", self.0)) }
    }
}
impl std::error::Error for Bad {}

/// Dois perfis podem ter o mesmo nome; o número evita que um sobrescreva o arquivo do outro.
pub fn file_label(name: &str, index: usize) -> String {
    format!("{index:03}-{}", sheet::file_name(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_numero_da_aba_e_do_roteiro() {
        let page = |id: &str| Page { target_id: id.into(), session_id: id.into(), url: format!("https://{id}.com/#2"), title: format!("Aba {id}"), opener: id.starts_with("pop").then(|| "a".into()), wanted: None, private: false, own_eco: None, eco: 0, resting: false, muted: false };
        let pages = |ids: &str| ids.split(' ').map(page).collect::<Vec<_>>();
        let named = |t: &Tabs, now: &str, wanted: &str| t.named(&pages(now), wanted).map(|i| now.split(' ').nth(i).unwrap().to_string());
        let mut t = Tabs::default();
        t.count_from("a", &pages("antiga a outra popantigo"));
        t.own.extend(["b".to_string(), "c".into()]);
        let now = "antiga a outra popantigo b atrasada pop c pop2";
        for (wanted, want) in [("#1", "a"), ("#2", "b"), ("#3", "c"), ("#p1", "pop"), ("#p2", "pop2"), ("2", "a"), ("5", "b"), ("aba c", "c"), ("outra.com", "outra")] {
            assert_eq!(named(&t, now, wanted).as_deref(), Some(want), "{wanted}");
        }
        for wanted in ["#0", "#4", "#p0", "#p3", "0", "10", "#p", "#"] {
            assert!(named(&t, now, wanted).is_none_or(|_| wanted == "#"), "{wanted}");
        }
        assert_eq!(named(&t, "antiga a outra c", "#2").as_deref(), Some("c"), "a que fechou sai da conta");
        assert_eq!(named(&t, "antiga outra", "#1"), None, "nunca uma da pessoa");
        // Um roteiro chamado conta a partir da aba em que foi chamado, e deixa as dele para quem o chamou.
        let ours = (std::mem::take(&mut t.own), std::mem::take(&mut t.before));
        t.count_from("pop", &pages(now));
        t.own.push("nova".into());
        let now = "antiga a outra b pop c pop2 nova";
        assert_eq!([named(&t, now, "#1"), named(&t, now, "#2"), named(&t, now, "#p1")], [Some("pop".into()), Some("nova".into()), None]);
        t.count_back(ours);
        assert_eq!([named(&t, now, "#3"), named(&t, now, "#4"), named(&t, now, "#p1")], [Some("c".into()), Some("nova".into()), Some("pop".into())]);
        // Chamado antes de quem o chamou usar uma aba: a primeira continua sendo a em que tudo começou.
        let mut t = Tabs::default();
        t.count_from("a", &pages("antiga a"));
        t.own.push("b".into());
        t.count_back((vec![], vec![]));
        assert_eq!([named(&t, "antiga a b", "#1"), named(&t, "antiga a b", "#2")], [Some("a".into()), Some("b".into())]);
    }

    #[test]
    fn cada_codigo_do_act_vira_uma_frase() {
        let act = include_str!("act.js");
        let mut seen = std::collections::HashSet::new();
        for c in regex::Regex::new(r"(?:wait|error): '([^']+)'(, value)?").unwrap().captures_iter(act) {
            let text = reason(&c[1], &json!({"value": "Olinda"}));
            assert_eq!(text.contains("“Olinda”"), c.get(2).is_some(), "{}: {text}", &c[1]);
            assert!(seen.insert(text), "{} não tem frase própria", &c[1]);
        }
        assert_eq!(seen.len(), 6);
        assert_eq!(reason("sem-opcao", &json!({"value": "Olinda"})), "a opção “Olinda” não existe");
    }

    #[test]
    fn um_seletor_nao_pede_a_senha() {
        for code in ["return vars.password", "vars?.password", "vars['password']", "const { username, password } = vars", "const {password} = vars"] {
            assert!(asks(code, "password"), "{code}");
        }
        for code in ["document.querySelector('input[type=password]').value = vars.nome", "$('[type=\"password\"]')", "$('#password')", "$('[autocomplete=current-password]')", "f.type === 'password'", "$('.password').focus()", "return form.password.value", "say('Forgot password')", "{ form.password = 1 }"] {
            assert!(!asks(code, "password"), "{code}");
        }
    }

    /// Com o computador ocupado, "Se não existir" seguia como se o elemento não estivesse lá.
    #[tokio::test]
    async fn navegador_calado_nao_e_elemento_inexistente() {
        let (_open, rx) = tokio::sync::oneshot::channel();
        let quiet = cdp::Reply::new(rx, "Runtime.evaluate").wait(Duration::from_millis(1)).await.map(drop).unwrap_err();
        assert!(mute(&quiet));
        assert!(verdict::<()>(false, Err(quiet)).is_err_and(|e| mute(&e)));
        let said = |text: &str| Err::<u8, _>(anyhow::anyhow!("{text}").context("Runtime.evaluate"));
        // A página estava trocando: a próxima tentativa a encontra.
        assert!(matches!(verdict(false, Err::<u8, _>(anyhow::anyhow!("Cannot find context with specified id"))), Ok(None)));
        assert!(matches!(verdict(false, said("a aba foi fechada")), Ok(None)));
        assert!(verdict(false, Err::<u8, _>(anyhow::anyhow!("SyntaxError: 'a[' is not a valid selector"))).unwrap_err().is::<Bad>(), "tentar de novo não conserta");
        assert!(verdict(true, said("Cannot find context")).is_err(), "o navegador fechou");
        assert!(matches!(verdict(false, Ok(7)), Ok(Some(7))));
    }

    /// Uma aba aberta pela pessoa durante o roteiro virava a dele, e ele clicava nela.
    #[test]
    fn o_roteiro_nao_segue_a_aba_que_a_pessoa_abriu() {
        let page = |id: &str| {
            let (id, opener) = id.split_once('<').map_or((id, None), |(id, by)| (id, Some(by)));
            crate::session::fake::page(id, "https://x.com/", opener)
        };
        let mut t = Tabs::at("a".into());
        let mut now = |ids: &str| t.follow(&ids.split_whitespace().map(page).collect::<Vec<_>>()).map(|p| p.target_id);
        // `x<y`: a aba x foi aberta por y. As que já estavam lá não são dele, seja quem for que as abriu.
        assert_eq!(now("antiga<a a").as_deref(), Some("a"));
        assert_eq!(now("antiga<a a pessoa").as_deref(), Some("a"), "aberta pela pessoa");
        assert_eq!(now("antiga<a a pessoa dela<pessoa").as_deref(), Some("a"), "aberta por uma aba da pessoa");
        assert_eq!(now("antiga<a a pessoa dela<pessoa pop<a").as_deref(), Some("pop"));
        assert_eq!(now("antiga<a a pessoa pop<a outra<a").as_deref(), Some("pop"), "a que ele deixou não o leva mais");
        assert_eq!(now("antiga<a a pessoa pop<a outra<a login<pop").as_deref(), Some("login"));
        assert_eq!(now("antiga<a a pessoa outra<a login<pop").as_deref(), Some("login"));
        assert_eq!(now("antiga<a a pessoa outra<a").as_deref(), Some("a"), "volta à que estava antes");
        assert_eq!(now("antiga<a pessoa outra<a"), None);
    }
}
