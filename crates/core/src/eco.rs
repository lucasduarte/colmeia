//! Modo eco: limita os quadros por segundo das páginas e pede ao Windows que rode o navegador nos
//! núcleos econômicos. Vídeos e animações que o navegador desenha sozinho seguem no ritmo deles.

use crate::{cdp::{Cdp, Reply}, model::new_id};
use anyhow::Result;
use serde_json::{json, Value};
use std::{
    collections::HashSet,
    sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}},
    time::Duration,
};
use windows::Win32::{
    Foundation::CloseHandle,
    System::Threading::{
        GetPriorityClass, OpenProcess, ProcessPowerThrottling, SetPriorityClass, SetProcessInformation, IDLE_PRIORITY_CLASS, NORMAL_PRIORITY_CLASS,
        PROCESS_POWER_THROTTLING_CURRENT_VERSION, PROCESS_POWER_THROTTLING_EXECUTION_SPEED, PROCESS_POWER_THROTTLING_STATE,
        PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SET_INFORMATION,
    },
};

pub const MAX_FPS: u32 = 240;

/// Onde o limite vale: uma aba, um iframe de outro site ou um worker.
pub struct Spot {
    pub session: String,
    /// Sessão de quem o criou; vazia numa aba.
    pub parent: String,
    worker: bool,
    limit: u32,
    /// O limite já valeu aqui alguma vez.
    used: bool,
    /// O que o navegador roda no começo de cada página, para tirar depois.
    script: Option<Value>,
}

pub struct Eco {
    key: String,
    pub spots: tokio::sync::Mutex<Vec<Spot>>,
    /// Abas que mudaram de endereço desde a última conferência, pela sessão.
    moved: Mutex<HashSet<String>>,
    used: AtomicBool,
    /// Com o eco automático ligado, toda página já nasce pronta para receber um limite: muitos jogos guardam a função de
    /// desenhar ao começar, e depois disso seria tarde.
    ready: AtomicBool,
}

impl Default for Eco {
    fn default() -> Self {
        Self { key: format!("{}{}", new_id(), new_id()), spots: Default::default(), moved: Default::default(), used: Default::default(), ready: Default::default() }
    }
}

impl Eco {
    fn source(&self, limit: u32) -> String {
        include_str!("eco.js").replace("__KEY__", &json!(self.key).to_string()).replace("__LIMIT__", &limit.to_string()).replace("__READY__", if self.ready.load(Relaxed) { "true" } else { "false" })
    }

    /// Devolve se mudou.
    pub fn get_ready(&self, on: bool) -> bool {
        self.ready.swap(on, Relaxed) != on
    }

    fn send(&self, cdp: &Cdp, session: &str, worker: bool, limit: u32) -> Result<Reply> {
        self.used.store(true, Relaxed);
        let source = self.source(limit);
        if worker {
            return cdp.send("Runtime.evaluate", json!({"expression": source}), Some(session));
        }
        cdp.send("Page.addScriptToEvaluateOnNewDocument", json!({"source": source, "runImmediately": true}), Some(session))
    }

    /// Prepara um alvo ainda pausado: o jogo pega a função de desenhar assim que a página começa.
    pub fn begin(&self, cdp: &Cdp, session: &str, worker: bool, limit: u32) -> Option<Reply> {
        if limit == 0 && !self.ready.load(Relaxed) {
            return None;
        }
        if !worker {
            cdp.send("Page.enable", json!({}), Some(session)).ok()?;
        }
        self.send(cdp, session, worker, limit).ok()
    }

    pub async fn track(&self, session: &str, parent: &str, worker: bool, limit: u32, begun: Option<Reply>) {
        let script = match begun {
            Some(r) => r.wait(Duration::from_secs(20)).await.ok().map(|r| r["identifier"].clone()),
            None => None,
        };
        let limit = if script.is_some() { limit } else { 0 };
        self.spots.lock().await.push(Spot { session: session.into(), parent: parent.into(), worker, limit, used: script.is_some(), script });
    }

    /// A aba foi a outro endereço. O navegador pode ter devolvido uma página que guardou na memória, com o limite que valia
    /// quando ela saiu.
    pub fn moved(&self, page: &str) {
        if self.used() {
            self.moved.lock().unwrap().insert(page.into());
        }
    }

    /// O limite já valeu em algum lugar.
    pub fn used(&self) -> bool {
        self.used.load(Relaxed)
    }

    /// Deixa cada lugar com o limite que `wanted` pede; ele devolve também a sessão da aba.
    pub async fn apply(&self, cdp: &Cdp, wanted: impl Fn(&Spot) -> (u32, String)) {
        let mut spots = self.spots.lock().await;
        let moved = std::mem::take(&mut *self.moved.lock().unwrap());
        // Ao mesmo tempo: uma página travada não segura as outras.
        futures_util::future::join_all(spots.iter_mut().map(|spot| {
            let (limit, page) = wanted(spot);
            let again = spot.used && moved.contains(&page);
            async move {
                let wanted = limit > 0 || self.ready.load(Relaxed);
                if limit == spot.limit && !again && spot.script.is_some() == wanted {
                    return;
                }
                let new = match self.send(cdp, &spot.session, spot.worker, limit) {
                    Ok(r) => r.wait(Duration::from_secs(2)).await,
                    Err(e) => Err(e),
                };
                let new = match new {
                    Ok(r) => r["identifier"].clone(),
                    // A aba fechou ou travou; se ainda existir, a próxima conferência tenta de novo.
                    Err(e) => return tracing::debug!("eco: {e:#}"),
                };
                let forget = |id: Value| if !id.is_null() { let _ = cdp.send("Page.removeScriptToEvaluateOnNewDocument", json!({"identifier": id}), Some(&spot.session)); };
                if let Some(old) = spot.script.take() {
                    forget(old);
                }
                if wanted { spot.script = Some(new) } else { forget(new) }
                (spot.limit, spot.used) = (limit, true);
            }
        }))
        .await;
    }
}

/// O navegador dá às abas de fundo a menor prioridade do Windows. Com o computador ocupado, uma aba mantida ativa quase pararia.
pub fn wake(pids: &[u32]) {
    for pid in pids {
        // SAFETY: o handle é nosso e fechado uma única vez.
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_INFORMATION, false, *pid) {
                if GetPriorityClass(h) == IDLE_PRIORITY_CLASS.0 {
                    let _ = SetPriorityClass(h, NORMAL_PRIORITY_CLASS);
                }
                let _ = CloseHandle(h);
            }
        }
    }
}

/// O mesmo que o modo de eficiência do Windows, sem baixar a prioridade: o som não pode falhar.
pub fn save_power(pids: &[u32], on: bool) {
    let bit = if on { PROCESS_POWER_THROTTLING_EXECUTION_SPEED } else { 0 };
    // Sem o bit de controle, a escolha volta a ser do Windows.
    let state = PROCESS_POWER_THROTTLING_STATE { Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION, ControlMask: bit, StateMask: bit };
    for pid in pids {
        // SAFETY: `state` vive durante a chamada, e o handle é nosso e fechado uma única vez.
        unsafe {
            if let Ok(h) = OpenProcess(PROCESS_SET_INFORMATION, false, *pid) {
                let _ = SetProcessInformation(h, ProcessPowerThrottling, &state as *const _ as _, size_of_val(&state) as u32);
                let _ = CloseHandle(h);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cdp::fake;
    use std::time::Instant;

    /// O limite era dado por posto antes da resposta, e uma aba travada ficava com o de antes para sempre. Uma por vez, ela segurava as
    /// outras.
    #[tokio::test]
    async fn aba_travada_nao_segura_as_outras_e_recebe_o_limite_depois() {
        let (mut browser, cdp, _events) = fake::open(|_| None).await;
        let (eco, mut scripts, mut next) = (Eco::default(), HashSet::new(), 0);
        eco.track("a", "", false, 0, None).await;
        eco.track("b", "", false, 0, None).await;
        for (limit, stuck, wanted) in [(30, "a", "a b"), (30, "", "a"), (30, "", ""), (10, "a", "a b"), (10, "", "a"), (10, "", "nova"), (0, "", "a b nova"), (0, "", "")] {
            if wanted == "nova" {
                eco.track("nova", "", false, 0, None).await;
            }
            let wanted: Vec<&str> = wanted.split_whitespace().collect();
            let answers = async {
                // Só responde com todos os pedidos na mão. Um depois do outro, o segundo só sairia quando o primeiro desistisse, em 2 s.
                let (started, mut asked) = (Instant::now(), vec![]);
                for _ in &wanted {
                    asked.push(browser.next().await);
                }
                assert!(started.elapsed() < Duration::from_secs(2), "uma aba esperou pela outra");
                asked.sort_by_key(|a| a["sessionId"].to_string());
                assert_eq!(asked.iter().map(|a| a["sessionId"].as_str().unwrap()).collect::<Vec<_>>(), wanted, "limite {limit}");
                for ask in asked {
                    assert_eq!(ask["params"]["source"], eco.source(limit));
                    if ask["sessionId"] == stuck {
                        // Aqui ela recusa na hora, para o teste não esperar os 2 s.
                        browser.refuse(&ask, "travada");
                    } else {
                        next += 1;
                        scripts.insert(next.to_string());
                        browser.answer(&ask, json!({"identifier": next.to_string()}));
                    }
                }
            };
            tokio::join!(eco.apply(&cdp, |_| (limit, String::new())), answers);
            for ask in browser.so_far(&cdp).await {
                assert_eq!(ask["method"], "Page.removeScriptToEvaluateOnNewDocument", "ninguém mais recebe o limite {limit}: {ask}");
                assert!(scripts.remove(ask["params"]["identifier"].as_str().unwrap()), "{ask}");
            }
            let on = eco.spots.lock().await.iter().filter(|s| s.script.is_some()).count();
            assert_eq!(scripts.len(), on, "o script de antes ficou, com o limite {limit}");
        }
        assert!(scripts.is_empty(), "sem limite, a página volta ao que era");
    }
}
