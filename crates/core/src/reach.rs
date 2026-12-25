//! Alcança o que um seletor aponta, na página ou dentro de quadros (`iframe`), inclusive de outros sites.

use crate::{session::Session, bail, lang, t};
use anyhow::{Context, Result};
use serde_json::{json, Value};

/// O localizador: transforma um seletor na lista de elementos.
pub const FIND: &str = include_str!("automation.js");
const ACT: &str = include_str!("act.js");
/// Descreve elementos por seletores, para o gravador e os assistentes.
const PICK: &str = include_str!("pick.js");

/// O que escolhe um seletor para um elemento. Pelo texto, ele sai com o prefixo da língua; os dois valem em qualquer uma.
pub fn pick() -> String {
    pick_in(lang::current())
}

fn pick_in(lang: lang::Lang) -> String {
    if lang == lang::Lang::Pt { PICK.into() } else { PICK.replace("`texto=", "`text=") }
}
const WORLD: &str = "colmeia-roteiro";
/// Quadro dentro de quadro. Mais fundo que isso só uma página que inclui a si mesma.
const MAX_DEPTH: usize = 8;

/// O documento em que a busca termina.
#[derive(Debug, Clone)]
pub struct Place {
    /// Sessão que avalia os scripts e recebe as teclas.
    pub sid: String,
    /// No Chromium, um quadro do mesmo site divide a sessão com a página e só se distingue por isto.
    context: Option<i64>,
    /// O que falta procurar, já dentro deste documento.
    pub selector: String,
    /// Sessão que recebe o mouse, e o canto do documento nas coordenadas dela.
    pub mouse: String,
    pub x: f64,
    pub y: f64,
    framed: bool,
}

impl Place {
    /// Fica dentro de um quadro.
    pub fn framed(&self) -> bool {
        self.framed
    }
}

impl Session {
    /// Segue o seletor pelos quadros. Um quadro que ainda não existe deixa a busca no de fora, sem erro.
    pub async fn reach(&self, sid: &str, selector: &str) -> Result<Place> {
        let mut at = Place { sid: sid.into(), context: None, selector: selector.into(), mouse: sid.into(), x: 0.0, y: 0.0, framed: false };
        for _ in 0..MAX_DEPTH {
            if !at.selector.contains(">>") {
                return Ok(at);
            }
            let probe = "const e = all[0]; if (all.rest === undefined) return null; const r = e.getBoundingClientRect(), s = getComputedStyle(e); \
                         return [all.rest, r.x + e.clientLeft + parseFloat(s.paddingLeft), r.y + e.clientTop + parseFloat(s.paddingTop)]";
            let found = self.look(&at, probe).await?;
            let Some(rest) = found[0].as_str() else { return Ok(at) };
            let node = self.object(&at).await?;
            self.enter(&mut at, &node).await?;
            at.selector = rest.into();
            // No Firefox cada quadro recebe o mouse com as próprias coordenadas.
            if !self.cdp.is_firefox() {
                at.x += found[1].as_f64().unwrap_or(0.0);
                at.y += found[2].as_f64().unwrap_or(0.0);
            }
        }
        bail!("há quadros demais, um dentro do outro")
    }

    /// Passa para o documento de dentro do quadro.
    async fn enter(&self, at: &mut Place, object: &str) -> Result<()> {
        let node = self.cdp.call("DOM.describeNode", json!({"objectId": object}), Some(&at.sid)).await?;
        let frame = node["node"]["frameId"].as_str().context(t!("o quadro ainda não abriu"))?;
        at.framed = true;
        if self.cdp.is_firefox() {
            (at.sid, at.mouse) = (frame.into(), frame.into());
        } else if let Some(own) = self.frame_session(frame) {
            (at.sid, at.context) = (own, None);
        } else {
            let r = self.cdp.call("Page.createIsolatedWorld", json!({"frameId": frame, "worldName": WORLD}), Some(&at.sid)).await?;
            at.context = r["executionContextId"].as_i64();
        }
        Ok(())
    }

    /// A sessão do quadro em que está o cursor, ou a da própria aba.
    pub async fn typing_in(&self, sid: &str) -> Result<String> {
        let mut at = self.reach(sid, "").await?;
        for _ in 0..MAX_DEPTH {
            let js = "(() => { let e = document.activeElement; while (e?.shadowRoot?.activeElement) e = e.shadowRoot.activeElement; return /^I?FRAME$/.test(e?.tagName) ? e : null })()";
            let Some(object) = self.refer(&at, js).await? else { break };
            self.enter(&mut at, &object).await?;
        }
        Ok(at.sid)
    }

    pub async fn eval_at(&self, at: &Place, js: &str) -> Result<Value> {
        self.cdp.eval_in(&at.sid, at.context, js).await
    }

    /// Roda `body` com `all`, a lista de elementos do seletor.
    pub async fn look(&self, at: &Place, body: &str) -> Result<Value> {
        self.eval_at(at, &format!("((all) => {{ {body} }})(({FIND})({}))", json!(at.selector))).await
    }

    /// Uma das ações de `act.js`, como `aim()`.
    pub async fn act(&self, at: &Place, action: &str) -> Result<Value> {
        self.look(at, &format!("return ({ACT})(all).{action}")).await
    }

    /// Referência ao primeiro elemento, para os comandos que não aceitam seletor.
    pub async fn object(&self, at: &Place) -> Result<String> {
        self.refer(at, &format!("({FIND})({})[0]", json!(at.selector))).await?.context(t!("elemento não encontrado"))
    }

    async fn refer(&self, at: &Place, js: &str) -> Result<Option<String>> {
        let mut ask = json!({"expression": js});
        if let Some(c) = at.context {
            ask["contextId"] = json!(c);
        }
        let r = self.cdp.call("Runtime.evaluate", ask, Some(&at.sid)).await?;
        Ok(r["result"]["objectId"].as_str().map(String::from))
    }

    /// O seletor de um quadro, a partir da posição dele em cada nível: `[1, 0]` é o primeiro quadro
    /// dentro do segundo da página.
    pub async fn name_frame(&self, sid: &str, path: &[u64]) -> Result<String> {
        let mut name = String::new();
        for i in path {
            let at = self.reach(sid, &format!("{name}html")).await?;
            let js = format!(
                "((find, i) => {{ const e = [...document.querySelectorAll('iframe,frame')].find((e) => e.contentWindow === window[i]); \
                 return e ? ({pick})(find).selector(e) : null }})({FIND}, {i})",
                pick = pick(),
            );
            name += self.eval_at(&at, &js).await?.as_str().context(t!("o quadro já fechou"))?;
            name += " >> ";
        }
        Ok(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Com o app em outra língua, o seletor saía em português. O prefixo é o texto entre a aspa e o igual, seja qual for a aspa: assim
    /// também se vê uma troca que não achou o que trocar.
    #[test]
    fn o_seletor_pelo_texto_sai_na_lingua_do_app() {
        let prefix = regex::Regex::new("[`'\"](texto|text)=").unwrap();
        // O localizador lê os dois em qualquer língua.
        assert!(FIND.contains("/^(texto|text)=/"));
        for lang in lang::ALL {
            let (script, wanted) = (pick_in(lang), if lang == lang::Lang::Pt { "texto" } else { "text" });
            let written: Vec<_> = prefix.captures_iter(&script).map(|c| c[1].to_string()).collect();
            assert!(!written.is_empty() && written.iter().all(|w| w == wanted), "{lang:?}: {written:?}");
        }
    }
}
