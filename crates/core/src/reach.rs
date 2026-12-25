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
pub(crate) const WORLD: &str = "colmeia-roteiro";
/// No Firefox um mundo à parte tem nome, e não número: qualquer número pede o nosso.
const APART: i64 = 1;
/// O que tem o cursor, por dentro dos componentes. Pelo protótipo: uma imagem chamada "activeElement" tomaria o lugar do que se pergunta.
const FOCUSED: &str = "let e = Reflect.get(Document.prototype, 'activeElement', document); while (e?.shadowRoot?.activeElement) e = e.shadowRoot.activeElement;";
/// O que recebe um clique em `x` e `y`.
const STRUCK: &str = "let e = Document.prototype.elementFromPoint.call(document, x, y); for (let n = e; n?.shadowRoot;) { n = n.shadowRoot.elementFromPoint(x, y); if (!n || n === e) break; e = n; }";
/// Elementos com outro documento dentro.
const HOST: &str = "/^(i?frame|object|embed|fencedframe)$/i.test(e?.localName ?? '')";
/// Quadro dentro de quadro. Mais fundo que isso só uma página que inclui a si mesma.
const MAX_DEPTH: usize = 8;

/// O `body` com `e`, o elemento que tem o cursor neste documento.
pub fn at_cursor(body: &str) -> String {
    format!("(() => {{ {FOCUSED} {body} }})()")
}

/// O `body` com `e`, o elemento que recebe um clique ali.
pub fn at_point(x: f64, y: f64, body: &str) -> String {
    format!("((x, y) => {{ {STRUCK} {body} }})({x}, {y})")
}

/// Onde começa o documento de um quadro `e`; a escala dele, que muda num quadro encolhido por estilo; se ele é do mesmo site da página; e
/// se só foi encolhido ou movido, porque num quadro virado ou torto esta conta não acha o ponto certo. Menos de um pixel de diferença é
/// arredondamento, e não escala: `offsetWidth` é sempre inteiro.
const CORNER: &str = r"(() => {
    const r = e.getBoundingClientRect(), s = getComputedStyle(e), k = Math.abs(r.width - e.offsetWidth) < 1 ? 1 : r.width / e.offsetWidth || 1;
    let straight = true;
    for (let n = e; n && straight; n = n.assignedSlot ?? n.parentNode ?? n.host) {
      if (n.nodeType !== 1) continue;
      const { transform, rotate = 'none', scale = 'none', offsetPath = 'none' } = getComputedStyle(n), m = /^matrix\(([^,]+), 0, 0, ([^,]+),/.exec(transform);
      straight = (transform === 'none' || (m && m[1] > 0 && Math.abs(m[1] - m[2]) < 1e-3)) && rotate === 'none' && /^(none|[\d.]+)$/.test(scale) && offsetPath === 'none';
    }
    return [r.x + k * (e.clientLeft + parseFloat(s.paddingLeft)), r.y + k * (e.clientTop + parseFloat(s.paddingTop)), k, !!e.contentDocument, straight];
  })()";

/// O canto e a escala de um documento, nas coordenadas de outro.
#[derive(Debug, Clone, Copy)]
struct Map {
    x: f64,
    y: f64,
    scale: f64,
}

impl Map {
    const SAME: Self = Self { x: 0.0, y: 0.0, scale: 1.0 };

    fn out(&self, x: f64, y: f64) -> (f64, f64) {
        (self.x + x * self.scale, self.y + y * self.scale)
    }

    fn within(&self, x: f64, y: f64) -> (f64, f64) {
        ((x - self.x) / self.scale, (y - self.y) / self.scale)
    }

    /// Passa para o documento de um quadro, medido por `CORNER`.
    fn shift(&mut self, corner: &Value) {
        let n = |i: usize| corner[i].as_f64();
        (self.x, self.y) = self.out(n(0).unwrap_or(0.0), n(1).unwrap_or(0.0));
        self.scale *= n(2).filter(|k| *k > 0.0).unwrap_or(1.0);
    }
}

/// O documento em que a busca termina.
#[derive(Debug, Clone)]
pub struct Place {
    /// Sessão que avalia os scripts e recebe as teclas.
    pub sid: String,
    /// No Chromium, um quadro do mesmo site divide a sessão com a página e só se distingue por isto.
    context: Option<i64>,
    /// O que falta procurar, já dentro deste documento.
    pub selector: String,
    /// Sessão que recebe o mouse, e onde o documento fica nas coordenadas dela.
    pub mouse: String,
    map: Map,
    /// Onde ele fica na página inteira.
    page: Map,
    framed: bool,
}

impl Place {
    /// Fica dentro de um quadro.
    pub fn framed(&self) -> bool {
        self.framed
    }

    /// Um ponto deste documento, para o mouse.
    pub fn out(&self, x: f64, y: f64) -> (f64, f64) {
        self.map.out(x, y)
    }

    /// Um ponto do mouse, para este documento.
    pub fn within(&self, x: f64, y: f64) -> (f64, f64) {
        self.map.within(x, y)
    }

    /// Um ponto do mouse, para a página inteira.
    pub fn on_page(&self, x: f64, y: f64) -> (f64, f64) {
        let (x, y) = self.map.within(x, y);
        self.page.out(x, y)
    }
}

impl Session {
    /// Segue o seletor pelos quadros. Um quadro que ainda não existe deixa a busca no de fora, sem erro.
    pub async fn reach(&self, sid: &str, selector: &str) -> Result<Place> {
        let mut at = Place { sid: sid.into(), context: None, selector: selector.into(), mouse: sid.into(), map: Map::SAME, page: Map::SAME, framed: false };
        for _ in 0..MAX_DEPTH {
            if !at.selector.contains(">>") {
                return Ok(at);
            }
            let found = self.look(&at, &format!("const e = all[0]; return all.rest === undefined ? null : [all.rest, {CORNER}];")).await?;
            let Some(rest) = found[0].as_str() else { return Ok(at) };
            let (node, outer) = (self.object(&at).await?, at.mouse.clone());
            self.enter(&mut at, &node).await?;
            at.selector = rest.into();
            at.map.shift(&found[1]);
            at.page.shift(&found[1]);
            // No Firefox cada quadro recebe o mouse com as próprias coordenadas, mas ele não conta a escala. Aí quem recebe é o de fora, o
            // que não serve a um quadro de outro site, que fica em outro processo.
            if self.cdp.is_firefox() {
                if at.map.scale == 1.0 || found[1][3] != true {
                    at.map = Map::SAME;
                } else {
                    at.mouse = outer;
                }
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
            at.context = Some(self.world(&at.sid, frame).await?);
        }
        Ok(())
    }

    async fn world(&self, sid: &str, frame: &str) -> Result<i64> {
        let r = self.cdp.call("Page.createIsolatedWorld", json!({"frameId": frame, "worldName": WORLD}), Some(sid)).await?;
        r["executionContextId"].as_i64().context(t!("o quadro ainda não abriu"))
    }

    /// O mesmo documento visto de um mundo à parte: o código da página não o alcança nem troca o que ele lê.
    async fn apart(&self, at: &Place) -> Result<Place> {
        let mut at = at.clone();
        if self.cdp.is_firefox() {
            at.context = Some(APART);
        } else if at.context.is_none() {
            let own = self.root_frame(&at.sid);
            at.context = Some(match self.world(&at.sid, own.as_deref().unwrap_or_default()).await {
                Ok(c) => c,
                // Uma página aberta de antemão pelo navegador troca o quadro da aba.
                Err(_) => {
                    let tree = self.cdp.call("Page.getFrameTree", json!({}), Some(&at.sid)).await?;
                    self.world(&at.sid, tree["frameTree"]["frame"]["id"].as_str().unwrap_or_default()).await?
                }
            });
        }
        Ok(at)
    }

    /// A sessão do quadro em que está o cursor, ou a da própria aba.
    pub async fn typing_in(&self, sid: &str) -> Result<String> {
        Ok(self.typing_at(sid).await?.pop().context(t!("elemento não encontrado"))?.sid)
    }

    /// Os documentos por onde se chega ao cursor, do de fora para o de dentro. Quem confia só no último pode ser levado a outro por um do caminho.
    pub async fn typing_at(&self, sid: &str) -> Result<Vec<Place>> {
        let mut path = vec![self.apart(&self.reach(sid, "").await?).await?];
        while path.len() <= MAX_DEPTH {
            let mut at = path[path.len() - 1].clone();
            let Some(object) = self.refer(&at, &at_cursor(&format!("return {HOST} ? e : null;"))).await? else { break };
            self.enter(&mut at, &object).await?;
            path.push(self.apart(&at).await?);
        }
        Ok(path)
    }

    /// Os documentos por onde passa um clique em `x` e `y`, nas coordenadas da sessão `sid`, e o ponto dele em cada um.
    pub async fn struck(&self, sid: &str, x: f64, y: f64) -> Result<Vec<(Place, f64, f64)>> {
        let mut path = vec![(self.apart(&self.reach(sid, "").await?).await?, x, y)];
        while path.len() <= MAX_DEPTH {
            let (mut at, x, y) = path[path.len() - 1].clone();
            let Some(object) = self.refer(&at, &at_point(x, y, &format!("return {HOST} ? e : null;"))).await? else { break };
            let corner = self.peek_at(&at, &at_point(x, y, &format!("return e && {CORNER};"))).await?;
            anyhow::ensure!(corner[4] == true, "the frame is rotated or mirrored");
            let mut map = Map::SAME;
            map.shift(&corner);
            let (x, y) = map.within(x, y);
            self.enter(&mut at, &object).await?;
            path.push((self.apart(&at).await?, x, y));
        }
        Ok(path)
    }

    /// O elemento esconde um quadro num componente fechado, que nem este mundo vê: o cursor e o clique parecem dele e são do quadro.
    pub async fn hides_frame(&self, at: &Place, object: &str) -> Result<bool> {
        fn framed(node: &Value) -> bool {
            let all = |k: &str| node[k].as_array().is_some_and(|l| l.iter().any(framed));
            node["nodeName"].as_str().is_some_and(|n| ["IFRAME", "FRAME", "OBJECT", "EMBED"].contains(&n.to_uppercase().as_str())) || all("children") || all("shadowRoots")
        }
        let ask = async |depth: i64| self.cdp.call("DOM.describeNode", json!({"objectId": object, "depth": depth, "pierce": depth < 0}), Some(&at.sid)).await;
        let closed = |r: &Value| r["node"]["shadowRoots"].as_array().is_some_and(|l| l.iter().any(|s| s["shadowRootType"] == "closed"));
        // Só com um componente fechado vale a pena pedir tudo o que há dentro.
        Ok(closed(&ask(0).await?) && framed(&json!({"shadowRoots": ask(-1).await?["node"]["shadowRoots"]})))
    }

    /// Só olha, de um mundo à parte. É como se lê o que uma página não pode forjar.
    pub async fn peek_at(&self, at: &Place, js: &str) -> Result<Value> {
        let at = self.apart(at).await?;
        self.cdp.peek_in(&at.sid, at.context, js).await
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

    pub async fn refer(&self, at: &Place, js: &str) -> Result<Option<String>> {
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
