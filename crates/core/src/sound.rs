//! Som por perfil e por aba, e só um tocando. Quem silencia é o próprio navegador, como no menu da aba: a página não percebe.
//!
//! No Chromium só uma extensão pode pedir isso. A do app entra quando há algo a silenciar e sai quando nada mais está mudo.

use crate::{app::App, session::{PageEvent, Session}, bail, ensure, t};
use anyhow::{Context, Result};
use serde_json::json;
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::{atomic::{AtomicBool, Ordering::Relaxed}, Arc, Mutex},
    time::{Duration, Instant},
};

fn manifest() -> String {
    json!({"manifest_version": 3, "name": t!("Som da Colmeia"), "description": t!("O app usa para silenciar abas. Sai sozinha quando o som volta."), "version": "1.0", "permissions": ["debugger"]}).to_string()
}
/// A página da extensão que faz os pedidos. Fica fora da janela: ninguém a vê.
pub(crate) const PAGE: &str = "/som-da-colmeia.html";

/// Recebe as abas a silenciar e as que voltam a ter som. Devolve as que atenderam.
const MUTE: &str = "(async(on,off)=>{const all=await chrome.debugger.getTargets(),done=[];for(const [list,muted] of [[on,true],[off,false]])for(const id of list){const tab=all.find(t=>t.id===id)?.tabId;if(tab!=null)try{await chrome.tabs.update(tab,{muted});done.push(id)}catch{}}return done})";

/// Fixa as abas, na ordem.
const PIN: &str = "(async ids=>{const all=await chrome.debugger.getTargets();for(const id of ids)await chrome.tabs.update(all.find(t=>t.id===id).tabId,{pinned:true})})";

/// O que vale para todos os navegadores.
#[derive(Default)]
pub struct Everyone {
    /// Só esta aba toca.
    solo: Mutex<Option<String>>,
    /// Tudo escondido pelo atalho.
    pub(crate) hidden: AtomicBool,
}

struct Helper {
    id: String,
    sid: String,
}

pub(crate) struct Sound {
    /// O motor abriu sem som nenhum, e continua assim.
    silent: bool,
    everyone: Arc<Everyone>,
    profile: AtomicBool,
    /// A escolha feita em cada aba, que vale mais que a do perfil.
    tabs: Mutex<HashMap<String, bool>>,
    /// As que estão mudas agora.
    quiet: Mutex<HashSet<String>>,
    helper: tokio::sync::Mutex<Option<Helper>>,
    /// A sessão da extensão, para saber quando ela some sem o app pedir.
    helper_sid: Mutex<String>,
}

impl Sound {
    pub fn new(everyone: Arc<Everyone>, muted: bool, silent: bool) -> Self {
        Self { silent, everyone, profile: muted.into(), tabs: Default::default(), quiet: Default::default(), helper: Default::default(), helper_sid: Default::default() }
    }

    pub(crate) fn all_hidden(&self) -> bool {
        self.everyone.hidden.load(Relaxed)
    }

    fn wants_quiet(&self, target: &str) -> bool {
        self.all_hidden()
            || match &*self.everyone.solo.lock().unwrap() {
                Some(only) => only != target,
                None => self.tabs.lock().unwrap().get(target).copied().unwrap_or(self.profile.load(Relaxed)),
            }
    }

    pub fn is_quiet(&self, target: &str) -> bool {
        self.silent || self.quiet.lock().unwrap().contains(target)
    }
}

/// A pasta da extensão. Fora da pasta do perfil, para o endereço dela ser sempre o mesmo.
fn helper_dir(data: &Path) -> Result<std::path::PathBuf> {
    let dir = data.join("som");
    if std::fs::read_to_string(dir.join("manifest.json")).ok() != Some(manifest()) {
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join(&PAGE[1..]), "<!doctype html>")?;
        std::fs::write(dir.join("manifest.json"), manifest())?;
    }
    Ok(dir)
}

impl Session {
    pub(crate) fn set_mute(self: &Arc<Self>, muted: bool) {
        if self.sound.profile.swap(muted, Relaxed) != muted {
            self.sound_changed();
        }
    }

    /// Aplica sem fazer ninguém esperar.
    pub(crate) fn sound_changed(self: &Arc<Self>) {
        let s = self.clone();
        tokio::spawn(async move {
            if let Err(e) = s.apply_sound().await {
                tracing::warn!("som de {}: {e:#}", s.profile_id);
            }
            // As telas mostram quem está sem som.
            let _ = s.events.send(PageEvent::Title);
        });
    }

    /// Deixa cada aba como as escolhas pedem.
    pub async fn apply_sound(&self) -> Result<()> {
        if self.sound.silent {
            return Ok(());
        }
        let mut helper = self.sound.helper.lock().await;
        for retry in 0..4 {
            let pages = self.pages();
            self.sound.quiet.lock().unwrap().retain(|t| pages.iter().any(|p| p.target_id == *t));
            let (on, off): (Vec<_>, Vec<_>) = pages.iter().filter(|p| self.sound.wants_quiet(&p.target_id) != self.sound.is_quiet(&p.target_id)).partition(|p| self.sound.wants_quiet(&p.target_id));
            if on.is_empty() && off.is_empty() {
                break;
            }
            // Uma aba que acabou de nascer pode ainda não ter chegado à janela.
            if retry > 0 {
                tokio::time::sleep(Duration::from_millis(150)).await;
            }
            let mut done: Vec<String> = vec![];
            if self.cdp.is_firefox() {
                for (list, muted) in [(&on, true), (&off, false)] {
                    for p in list {
                        if self.cdp.call("Colmeia.mute", json!({"on": muted}), Some(&p.session_id)).await.is_ok() {
                            done.push(p.target_id.clone());
                        }
                    }
                }
            } else {
                if helper.is_none() {
                    *helper = Some(self.load_helper().await?);
                }
                let ids = |list: &[&crate::session::Page]| json!(list.iter().map(|p| &p.target_id).collect::<Vec<_>>());
                let (sid, ask) = (helper.as_ref().context(t!("som"))?.sid.clone(), format!("{MUTE}({},{})", ids(&on), ids(&off)));
                match tokio::time::timeout(Duration::from_secs(5), self.cdp.eval(&sid, &ask)).await {
                    Ok(Ok(r)) => done = serde_json::from_value(r)?,
                    // A extensão parou, ou a pessoa a tirou: a próxima volta põe outra.
                    _ => {
                        if let Some(h) = helper.take() {
                            let _ = self.unload_helper(&h).await;
                        }
                        self.sound.quiet.lock().unwrap().clear();
                    }
                }
            }
            let mut quiet = self.sound.quiet.lock().unwrap();
            for t in done {
                if on.iter().any(|p| p.target_id == t) { quiet.insert(t); } else { quiet.remove(&t); }
            }
        }
        if self.sound.quiet.lock().unwrap().is_empty() {
            if let Some(h) = helper.take() {
                let _ = self.unload_helper(&h).await;
            }
        }
        Ok(())
    }

    /// Fixar uma aba também é coisa que só uma extensão pode pedir.
    pub(crate) async fn pin(&self, targets: &[String]) -> Result<()> {
        let mut helper = self.sound.helper.lock().await;
        if helper.is_none() {
            *helper = Some(self.load_helper().await?);
        }
        let done = self.cdp.eval(&helper.as_ref().context(t!("fixar"))?.sid, &format!("{PIN}({})", json!(targets))).await;
        if self.sound.quiet.lock().unwrap().is_empty() {
            if let Some(h) = helper.take() {
                let _ = self.unload_helper(&h).await;
            }
        }
        done.map(drop)
    }

    /// O navegador devolve o som de tudo quando a extensão sai, como ao recarregar as extensões logo depois de abrir.
    pub(crate) fn helper_gone(self: &Arc<Self>, sid: &str) {
        if *self.sound.helper_sid.lock().unwrap() != sid {
            return;
        }
        let (s, sid) = (self.clone(), sid.to_string());
        tokio::spawn(async move {
            {
                let mut helper = s.sound.helper.lock().await;
                if helper.as_ref().is_none_or(|h| h.sid != sid) {
                    return;
                }
                *helper = None;
                s.sound.quiet.lock().unwrap().clear();
            }
            s.sound_changed();
        });
    }

    async fn load_helper(&self) -> Result<Helper> {
        let dir = helper_dir(&self.data_dir)?;
        let end = Instant::now() + Duration::from_secs(6);
        loop {
            let id = self.cdp.call("Extensions.loadUnpacked", json!({"path": dir}), None).await.context(t!("o navegador não deixou mudar o som"))?["id"].as_str().context(t!("som"))?.to_string();
            // Logo depois de abrir, o navegador ainda arruma as extensões e pode desligar a que acabou de entrar.
            if let Some(sid) = self.wake_helper(&id).await? {
                *self.sound.helper_sid.lock().unwrap() = sid.clone();
                return Ok(Helper { id, sid });
            }
            if Instant::now() > end {
                let _ = self.cdp.call("Extensions.uninstall", json!({"id": id}), None).await;
                bail!("o navegador não deixou mudar o som");
            }
        }
    }

    /// Abre a página da extensão, se ela estiver mesmo ligada.
    async fn wake_helper(&self, id: &str) -> Result<Option<String>> {
        let page = self.cdp.call("Target.createTarget", json!({"url": format!("chrome-extension://{id}{PAGE}"), "hidden": true}), None).await?["targetId"].take();
        let sid = self.cdp.call("Target.attachToTarget", json!({"targetId": page, "flatten": true}), None).await?["sessionId"].as_str().context(t!("som"))?.to_string();
        for _ in 0..20 {
            let ready = self.cdp.send("Runtime.evaluate", json!({"expression": "[typeof chrome.tabs?.update, document.readyState].join()", "returnByValue": true}), Some(&sid))?.wait(Duration::from_millis(200)).await;
            match ready.as_ref().ok().and_then(|r| r["result"]["value"].as_str()) {
                Some(r) if r.starts_with("function") => return Ok(Some(sid)),
                _ => tokio::time::sleep(Duration::from_millis(15)).await,
            }
        }
        let _ = self.cdp.call("Target.closeTarget", json!({"targetId": page}), None).await;
        Ok(None)
    }

    async fn unload_helper(&self, h: &Helper) -> Result<()> {
        self.sound.helper_sid.lock().unwrap().clear();
        let _ = self.cdp.send("Target.detachFromTarget", json!({"sessionId": h.sid}), None);
        self.cdp.call("Extensions.uninstall", json!({"id": h.id}), None).await.map(drop)
    }

    /// A extensão não pode ficar na lista da pessoa depois de fechar.
    pub(crate) async fn drop_helper(&self) {
        if let Some(h) = self.sound.helper.lock().await.take() {
            let _ = tokio::time::timeout(Duration::from_secs(2), self.unload_helper(&h)).await;
        }
    }

    /// Se o navegador fechou sem se despedir do app, ela ficou.
    pub(crate) async fn forget_old_helper(&self) {
        // A que este perfil já carregou agora, por abrir mudo, tomou o lugar da velha: a pasta é a mesma.
        let helper = self.sound.helper.lock().await;
        if helper.is_some() {
            return;
        }
        let Ok(all) = self.cdp.call("Extensions.getExtensions", json!({}), None).await else { return };
        for e in all["extensions"].as_array().into_iter().flatten().filter(|e| e["path"].as_str().is_some_and(|p| Path::new(p) == self.data_dir.join("som"))) {
            let _ = self.cdp.call("Extensions.uninstall", json!({"id": e["id"]}), None).await;
        }
    }
}

impl App {
    pub(crate) fn open_sessions(&self) -> Vec<Arc<Session>> {
        self.running.lock().unwrap().values().cloned().collect()
    }

    pub(crate) async fn apply_all_sound(&self) -> Result<()> {
        let all = self.open_sessions();
        let done = futures_util::future::join_all(all.iter().map(|s| s.apply_sound())).await;
        self.emit("sessions", json!({}));
        done.into_iter().collect()
    }

    /// Silencia perfis inteiros ou devolve o som, inclusive das abas que vierem depois. Vale também para as próximas aberturas.
    pub async fn mute_profiles(&self, ids: &[String], muted: bool) -> Result<()> {
        self.end_solo();
        for s in ids.iter().filter_map(|id| self.session(id)) {
            s.sound.tabs.lock().unwrap().clear();
        }
        self.patch_profiles(ids, json!({"mute": muted}).as_object().context(t!("som"))?)?;
        self.apply_all_sound().await
    }

    /// Só uma aba, até ela fechar ou o som do perfil mudar.
    pub async fn mute_tab(&self, id: &str, target: &str, muted: bool) -> Result<()> {
        let s = self.session(id).context(t!("o perfil não está aberto"))?;
        ensure!(s.pages().iter().any(|p| p.target_id == target), "a aba já foi fechada");
        ensure!(muted || !s.sound.silent, "o motor leve não toca som");
        self.end_solo();
        s.sound.tabs.lock().unwrap().insert(target.into(), muted);
        self.apply_all_sound().await
    }

    /// Deixa só uma aba tocando entre todos os perfis; sem ela, cada um volta ao que era.
    pub async fn solo_tab(&self, target: Option<&str>) -> Result<()> {
        ensure!(target.is_none_or(|t| self.open_sessions().iter().any(|s| s.pages().iter().any(|p| p.target_id == t))), "a aba já foi fechada");
        *self.everyone.solo.lock().unwrap() = target.map(String::from);
        self.apply_all_sound().await
    }

    pub fn solo(&self) -> Option<String> {
        self.everyone.solo.lock().unwrap().clone()
    }

    /// Mexer no som de outra aba mantém o que se ouvia: quem estava mudo pelo “só este” continua mudo.
    fn end_solo(&self) {
        let Some(only) = self.everyone.solo.lock().unwrap().take() else { return };
        for s in self.open_sessions() {
            let mut tabs = s.sound.tabs.lock().unwrap();
            for p in s.pages() {
                tabs.insert(p.target_id.clone(), p.target_id != only);
            }
        }
    }

    /// A aba que tocava sozinha fechou: as outras voltam.
    pub(crate) async fn check_solo(&self) {
        let Some(only) = self.solo() else { return };
        if !self.open_sessions().iter().any(|s| s.pages().iter().any(|p| p.target_id == only)) {
            let _ = self.solo_tab(None).await;
        }
    }
}
