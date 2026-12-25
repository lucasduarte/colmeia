//! O fuso trocado vale para o processo inteiro do navegador, mas pertence a quem o pediu primeiro ali: uma aba ou um quadro. Quando
//! o dono sai, o navegador desfaz a troca, e quem divide o processo com ele passaria a ver o fuso do computador. Depois que a saída
//! começa, o navegador segura os pedidos feitos ao dono. Por isso a posse não fica com a aba em uso, que é a que a pessoa fecha ou
//! leva a outro site, e o app a passa adiante antes de fechar ou mudar uma aba.

use crate::{ahead, cdp::Cdp, sites};
use serde_json::{json, Value};
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use tokio::sync::{watch, Notify};

const COMMAND: &str = "Emulation.setTimezoneOverride";
/// Passar a posse deixa o fuso do computador à vista por até 0,2 ms: nunca numa página nova, que é quando os sites o leem.
const CALM: Duration = Duration::from_secs(1);

struct Place {
    session: String,
    target: String,
    kind: Kind,
    /// Vazio enquanto não é um site.
    site: String,
    /// Abas que se enxergam pela janela que as abriu ficam no mesmo processo; as outras, cada uma no seu.
    family: String,
    /// Sessão e alvo da aba onde está. Numa aba, os dela mesma.
    root: String,
    top: String,
    /// Desde quando está neste endereço.
    since: Instant,
    /// Quando começou a ir para outro.
    going: Option<Instant>,
}

impl Place {
    /// O navegador segura o que se pede a ela e só entrega à página nova. Um download também começa assim, mas nunca chega.
    fn is_going(&self) -> bool {
        self.going.is_some_and(|at| at.elapsed() < Duration::from_secs(10))
    }
}

/// Da que dura mais para a que dura menos. Um worker acaba a qualquer momento e atende em outra thread: nunca recebe a posse.
#[derive(Clone, Copy, PartialEq, PartialOrd, Eq, Ord)]
enum Kind {
    Page,
    Frame,
    Worker,
}

/// Quem ficou com a posse. Vale enquanto os dois continuam onde estavam.
struct Heir {
    session: String,
    since: Instant,
    given: Instant,
    /// Quem podia estar no processo na hora. Se outro aparecer, o dono de verdade pode não ser este.
    among: Vec<String>,
}

impl Heir {
    fn holds(&self, one: &Place, places: &[Place]) -> bool {
        self.given >= one.since && places.iter().any(|p| p.session == self.session && p.since == self.since)
    }
}

pub struct Zone {
    cdp: Arc<Cdp>,
    name: Option<String>,
    places: Mutex<Vec<Place>>,
    /// Os alvos das abas, da usada por último para a mais antiga.
    order: Mutex<Vec<String>>,
    heirs: Mutex<HashMap<String, Heir>>,
    /// Quem está pedindo o fuso sem parar.
    asking: Mutex<HashSet<String>>,
    lost: Notify,
}

impl Zone {
    pub fn new(cdp: Arc<Cdp>, name: Option<String>) -> Arc<Self> {
        // No Firefox o fuso é do navegador inteiro e já vem de quando ele abre.
        let name = name.filter(|_| !cdp.is_firefox());
        Arc::new(Self { cdp, name, places: Default::default(), order: Default::default(), heirs: Default::default(), asking: Default::default(), lost: Default::default() })
    }

    /// Alguma coisa nova apareceu no navegador. `info` é a descrição que ele dá dela.
    pub fn arrived(&self, session: &str, parent: &str, info: &Value) {
        if self.name.is_none() {
            return;
        }
        let mut places = self.places.lock().unwrap();
        let target = info["targetId"].as_str().unwrap_or_default();
        let opener = info["openerId"].as_str().filter(|_| info["canAccessOpener"] == true).and_then(|o| places.iter().find(|p| p.target == o));
        let (root, top) = places.iter().find(|p| p.session == parent).map_or((session, target), |p| (&p.root, &p.top));
        // Uma janela vazia aberta por uma página fica no processo dela.
        let site = Some(site(&info["url"])).filter(|s| !s.is_empty()).or_else(|| opener.map(|o| o.site.clone())).unwrap_or_default();
        let place = Place {
            session: session.into(),
            target: target.into(),
            kind: match info["type"].as_str() {
                Some("page") => Kind::Page,
                Some("iframe") => Kind::Frame,
                _ => Kind::Worker,
            },
            site,
            family: opener.map_or(target, |o| &o.family).into(),
            root: root.into(),
            top: top.into(),
            since: Instant::now(),
            going: None,
        };
        places.push(place);
    }

    /// Uma página começou a ir para outro endereço.
    pub fn starting(&self, session: &str, frame: &Value) {
        if let Some(p) = self.places.lock().unwrap().iter_mut().find(|p| p.session == session && *frame == p.target.as_str()) {
            p.going = Some(Instant::now());
        }
    }

    /// Uma página chegou a outro endereço, e pode ter trocado de processo.
    pub fn moved(self: &Arc<Self>, session: &str, frame: &Value) {
        let before = self.places.lock().unwrap().iter().find(|p| p.session == session && frame["id"] == p.target.as_str()).map(|p| p.site.clone());
        if let Some(before) = before {
            let site = Some(site(&frame["url"])).filter(|s| !s.is_empty()).unwrap_or_else(|| site(&frame["securityOrigin"]));
            // No mesmo site ela continua no processo, e a posse com quem estava.
            if site != before {
                self.insist(session);
            }
            if let Some(p) = self.places.lock().unwrap().iter_mut().find(|p| p.session == session) {
                p.site = site;
                (p.since, p.going) = (Instant::now(), None);
            }
        }
        self.lost.notify_one();
    }

    /// Saiu sem avisar: a pessoa fechou a aba.
    pub fn gone(self: &Arc<Self>, session: &str) {
        self.insist(session);
        self.places.lock().unwrap().retain(|p| p.session != session);
        self.heirs.lock().unwrap().retain(|one, h| one != session && h.session != session);
        self.lost.notify_one();
    }

    /// Abas diferentes podem estar dividindo um processo.
    pub fn is_shared(&self) -> bool {
        let places = self.places.lock().unwrap();
        let mut by_site: HashMap<&str, Vec<&Place>> = HashMap::new();
        places.iter().filter(|p| p.kind != Kind::Worker && !p.site.is_empty()).for_each(|p| by_site.entry(&p.site).or_default().push(p));
        by_site.values().any(|same| same.iter().any(|one| same.iter().any(|other| may_share(one, other))))
    }

    /// As abas foram usadas nesta ordem. A da frente não pode ser a dona do fuso de mais ninguém.
    pub fn used(&self, order: Vec<String>) {
        let places = self.places.lock().unwrap();
        let front = order.first().and_then(|t| places.iter().find(|p| p.target == *t)).map(|p| p.session.clone());
        *self.order.lock().unwrap() = order;
        if let Some(front) = front {
            self.hand_over(&places, &front, false);
        }
    }

    /// O fuso de uma aba que vai sair, e dos quadros dentro dela, passa a quem pode estar no mesmo processo.
    pub fn pass(&self, page: &str) {
        let mut places = self.places.lock().unwrap();
        self.hand_over(&places, page, true);
        // Ela ainda atende por um tempo: a próxima a sair não pode lhe devolver a posse.
        places.iter_mut().filter(|p| p.root == page).for_each(|p| p.going = Some(Instant::now()));
    }

    /// Com `places` preso até o fim: outro pedido no meio devolveria a posse a quem está saindo.
    fn hand_over(&self, places: &[Place], page: &str, now: bool) {
        let Some(name) = &self.name else { return };
        let (order, mut heirs) = (self.order.lock().unwrap(), self.heirs.lock().unwrap());
        for one in places.iter().filter(|p| p.root == page && p.kind != Kind::Worker && !p.is_going()) {
            let mut others: Vec<&Place> = places.iter().filter(|p| may_share(one, p) && !p.is_going()).collect();
            if !now && heirs.get(&one.session).is_some_and(|h| h.holds(one, places) && others.iter().all(|o| h.among.contains(&o.session))) {
                continue;
            }
            // O primeiro a pedir fica com a posse: o que mais dura e, entre iguais, o da aba parada há mais tempo.
            others.sort_by_cached_key(|o| (o.kind, Reverse(order.iter().position(|t| *t == o.top).unwrap_or(usize::MAX))));
            let Some(heir) = others.first() else { continue };
            if !now && (one.since.elapsed() < CALM || heir.since.elapsed() < CALM) {
                continue;
            }
            self.asking.lock().unwrap().remove(&one.session);
            // Os pedidos chegam em ordem ao processo: larga, o outro pega, e quem está saindo continua a ver o mesmo fuso.
            self.ask(one, "");
            others.iter().for_each(|o| self.ask(o, name));
            self.ask(one, name);
            heirs.retain(|_, h| h.session != one.session);
            heirs.insert(one.session.clone(), Heir { session: heir.session.clone(), since: heir.since, given: Instant::now(), among: others.iter().map(|o| o.session.clone()).collect() });
        }
    }

    /// O navegador recusa o pedido enquanto o dono não larga o processo, e não avisa a hora: pede de novo a cada recusa.
    fn insist(self: &Arc<Self>, session: &str) {
        let Some(name) = self.name.clone() else { return };
        let others: Vec<String> = {
            let places = self.places.lock().unwrap();
            // Um quadro de anúncio se renova o tempo todo: para ele bastam os pedidos de `hold`.
            let Some(one) = places.iter().find(|p| p.session == session && p.kind == Kind::Page) else { return };
            if self.heirs.lock().unwrap().get(session).is_some_and(|h| h.holds(one, &places)) {
                return;
            }
            places.iter().filter(|p| may_share(one, p)).take(8).map(|p| p.session.clone()).collect()
        };
        for other in others {
            if !self.asking.lock().unwrap().insert(other.clone()) {
                continue;
            }
            let (me, name, end) = (self.clone(), name.clone(), Instant::now() + Duration::from_millis(40));
            ahead::spawn(async move {
                while Instant::now() < end {
                    let sent = {
                        let _whole = me.places.lock().unwrap();
                        if !me.asking.lock().unwrap().contains(&other) {
                            break;
                        }
                        me.cdp.send(COMMAND, json!({"timezoneId": name}), Some(&other))
                    };
                    let Ok(reply) = sent else { break };
                    match reply.wait(Duration::from_secs(1)).await {
                        Err(e) if format!("{e:#}").contains("already in effect") => {}
                        _ => break,
                    }
                }
                me.asking.lock().unwrap().remove(&other);
            });
        }
    }

    /// Pede de novo por todos sempre que algo sai ou muda de lugar. Vale para quem divide um processo sem o app saber.
    pub async fn hold(self: Arc<Self>, mut exited: watch::Receiver<bool>) {
        // Mais de uma vez: a aba pode demorar a largar o processo.
        const WAITS: [u64; 6] = [1, 10, 30, 80, 200, 600];
        let Some(name) = &self.name else { return };
        let mut round = WAITS.len();
        loop {
            tokio::select! {
                _ = self.lost.notified() => round = 0,
                _ = tokio::time::sleep(Duration::from_millis(WAITS[round.min(5)])), if round < WAITS.len() => {
                    round += 1;
                    self.places.lock().unwrap().iter().for_each(|p| self.ask(p, name));
                }
                _ = exited.wait_for(|x| *x) => return,
            }
        }
    }

    fn ask(&self, place: &Place, name: &str) {
        let _ = self.cdp.send(COMMAND, json!({"timezoneId": name}), Some(&place.session));
    }
}

/// `other` pode estar no mesmo processo que `one` e continua nele quando a aba de `one` sai.
fn may_share(one: &Place, other: &Place) -> bool {
    let pages = one.kind == Kind::Page && other.kind == Kind::Page;
    let worker = one.kind == Kind::Worker || other.kind == Kind::Worker;
    !worker && !one.site.is_empty() && one.site == other.site && one.root != other.root && (!pages || one.family == other.family)
}

fn site(url: &Value) -> String {
    let url = url.as_str().unwrap_or_default();
    let url = url.strip_prefix("blob:").unwrap_or(url);
    if url.starts_with("http") { sites::site_of(&sites::host(url)) } else { String::new() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_quem_pode_dividir_o_processo() {
        let place = |session: &str, root: &str, url: &str, kind: Kind, family: &str| Place {
            session: session.into(),
            target: session.into(),
            kind,
            site: site(&json!(url)),
            family: family.into(),
            root: root.into(),
            top: root.into(),
            since: Instant::now(),
            going: None,
        };
        let page = |session: &str, url: &str, family: &str| place(session, session, url, Kind::Page, family);
        let all = [
            page("loja", "https://www.loja.com.br/a", "loja"),
            page("aberta por ela", "https://pagar.loja.com.br/", "loja"),
            page("outra da loja", "https://loja.com.br/b", "outra da loja"),
            place("quadro da loja", "banco", "https://img.loja.com.br/x", Kind::Frame, "quadro da loja"),
            place("worker da loja", "worker da loja", "https://loja.com.br/sw.js", Kind::Worker, "worker da loja"),
            page("vazia", "about:blank", "vazia"),
            page("vazia 2", "about:blank", "vazia"),
            page("banco", "https://banco.com/", "banco"),
        ];
        let near = |name: &str| {
            let one = all.iter().find(|p| p.session == name).unwrap();
            all.iter().filter(|p| may_share(one, p)).map(|p| p.session.as_str()).collect::<Vec<_>>()
        };
        assert_eq!(near("loja"), ["aberta por ela", "quadro da loja"]);
        assert_eq!(near("outra da loja"), ["quadro da loja"]);
        assert_eq!(near("quadro da loja"), ["loja", "aberta por ela", "outra da loja"]);
        assert!(["vazia", "banco", "worker da loja"].iter().all(|one| near(one).is_empty()));
    }

    /// O fuso é de quem o pediu primeiro no processo. Com a aba que sai largando-o por último, as outras mostravam por um instante o do
    /// computador.
    #[tokio::test]
    async fn o_fuso_passa_adiante_antes_de_a_aba_sair() {
        let (mut browser, cdp, _events) = crate::cdp::fake::open(|_| None).await;
        let zone = Zone::new(cdp.clone(), Some("Asia/Tokyo".into()));
        let page = |id: &str, url: &str, opener: Option<&str>| zone.arrived(id, "", &json!({"type": "page", "targetId": id, "url": url, "openerId": opener, "canAccessOpener": opener.is_some()}));
        page("a", "https://loja.com/", None);
        page("b", "https://loja.com/b", Some("a"));
        page("b2", "https://www.loja.com/c", Some("a"));
        page("outra", "https://jornal.com/", None);
        zone.arrived("quadro", "outra", &json!({"type": "iframe", "targetId": "quadro", "url": "https://loja.com/anuncio"}));
        zone.arrived("worker", "", &json!({"type": "service_worker", "targetId": "worker", "url": "https://loja.com/sw.js"}));
        let mut asked = async || browser.so_far(&cdp).await.iter().map(|a| format!("{}={}", a["sessionId"].as_str().unwrap(), a["params"]["timezoneId"].as_str().unwrap())).collect::<Vec<_>>();
        let order = || ["a", "b", "b2", "outra"].map(String::from).to_vec();

        // Uma página acabou de chegar, e é quando os sites leem o fuso.
        zone.used(order());
        assert_eq!(asked().await, Vec::<String>::new());
        zone.places.lock().unwrap().iter_mut().for_each(|p| p.since -= CALM * 2);
        // Larga, os outros pegam, das que duram mais e estão paradas há mais tempo para as que menos, e ela volta a pedir.
        let handed = ["a=", "b2=Asia/Tokyo", "b=Asia/Tokyo", "quadro=Asia/Tokyo", "a=Asia/Tokyo"];
        zone.used(order());
        assert_eq!(asked().await, handed);
        zone.used(order());
        assert_eq!(asked().await, Vec::<String>::new(), "a da frente já não é dona de nada");

        zone.pass("a");
        assert_eq!(asked().await, handed);
        // "a" ainda atende por um tempo: receber de volta o fuso desfaria tudo quando saísse.
        zone.pass("b");
        assert_eq!(asked().await, ["b=", "b2=Asia/Tokyo", "quadro=Asia/Tokyo", "b=Asia/Tokyo"]);
    }
}
