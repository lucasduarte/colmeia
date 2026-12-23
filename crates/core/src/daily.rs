//! O dia a dia dos perfis abertos: lembretes, links de outros programas, digitação, economia e consumo.

use crate::{
    app::{outcome, App, OpenWith, Outcome},
    automation::drawn,
    blocklist::{self, Blocklist},
    desk::{self, Shortcut},
    games, layout,
    model::*,
    session::{FocusBy, Session},
    sites,
    sync::{type_slowly, TextMode},
    traffic::Meter, ensure, t,
};
use anyhow::{Context, Result};
use chrono::{Local, NaiveDateTime, TimeDelta};
use serde_json::{json, Value};
use std::{
    path::Path,
    sync::{atomic::Ordering::Relaxed, mpsc, Arc, RwLock},
    time::Duration,
};

/// Pausa média entre as teclas ao colar digitando.
const PASTE_DELAY_MS: u64 = 60;
const MAX_PASTE: usize = 5_000;
const KEEP_TRAFFIC_DAYS: i64 = 365;

const REMINDER_FORMAT: &str = "%Y-%m-%dT%H:%M";

pub fn reminder_time(r: &Reminder) -> Result<NaiveDateTime> {
    NaiveDateTime::parse_from_str(&r.at, REMINDER_FORMAT).context(t!("data do lembrete inválida"))
}

fn is_due(r: &Reminder, now: NaiveDateTime) -> bool {
    let again = r.again_at.as_ref().map(|t| NaiveDateTime::parse_from_str(t, REMINDER_FORMAT));
    !r.notified && again.map_or_else(|| reminder_time(r), |t| Ok(t?)).is_ok_and(|t| t <= now)
}

/// Um texto para cada janela.
pub fn share_text(text: &str, mode: TextMode, count: usize) -> Result<Vec<String>> {
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if mode != TextMode::Same {
        ensure!(!lines.is_empty(), "escreva um texto por linha");
    }
    let random = |below: usize| crate::vars::random(below as u64) as usize;
    Ok(match mode {
        TextMode::Same => vec![text.to_string(); count],
        TextMode::Lines => {
            let n = lines.len();
            ensure!(n >= count || n != 1, "há {count} janelas e só 1 linha de texto");
            ensure!(n >= count, "há {count} janelas e só {n} linhas de texto");
            lines[..count].iter().map(|l| l.to_string()).collect()
        }
        TextMode::Random => (0..count).map(|_| lines[random(lines.len())].to_string()).collect(),
        TextMode::Number => {
            let range = text.split_once('-').and_then(|(a, b)| Some((a.trim().parse::<u64>().ok()?, b.trim().parse::<u64>().ok()?)));
            let (a, b) = range.filter(|(a, b)| a <= b).context(t!("escreva o intervalo como 1-100"))?;
            (0..count).map(|_| (a + crate::vars::random((b - a).saturating_add(1))).to_string()).collect()
        }
    })
}

/// Digita onde estiver o cursor da aba que está na frente.
pub async fn type_at_focus(s: &Session, text: &str, delay_ms: u64) -> Result<()> {
    let page = s.active_page().await?;
    s.emulate_focus(FocusBy::Typing, &page.session_id, true)?;
    drawn(s, &page.session_id).await;
    let done = type_slowly(s, &page.session_id, text, delay_ms).await;
    s.emulate_focus(FocusBy::Typing, &page.session_id, false)?;
    done
}

impl App {
    // Lembretes --------------------------------------------------------------

    /// Avisa cada lembrete vencido uma vez só. Ele continua pendente até ser concluído.
    pub fn fire_reminders(&self, now: NaiveDateTime) -> Result<()> {
        for p in self.store.profiles()? {
            if !p.reminder.as_ref().is_some_and(|r| is_due(r, now)) {
                continue;
            }
            let text = self.store.edit_profile(&p.id, |p| {
                Ok(p.reminder.as_mut().map(|r| {
                    r.notified = true;
                    r.text.clone()
                }))
            })?;
            self.emit("reminder", json!({"profileId": p.id, "name": p.name, "text": text}));
            self.emit("profiles", json!({}));
        }
        Ok(())
    }

    /// Conclui o lembrete: some, ou passa para a próxima data se ele se repete.
    pub fn finish_reminder(&self, id: &str, now: NaiveDateTime) -> Result<()> {
        self.store.edit_profile(id, |p| {
            p.reminder = p.reminder.take().filter(|r| r.every_days > 0).and_then(|r| {
                let mut at = reminder_time(&r).ok()?;
                while at <= now {
                    at = at.checked_add_signed(TimeDelta::days(r.every_days.into()))?;
                }
                Some(Reminder { at: at.format(REMINDER_FORMAT).to_string(), notified: false, again_at: None, ..r })
            });
            Ok(())
        })?;
        self.emit("profiles", json!({}));
        Ok(())
    }

    /// Conclui ou, com `hours`, avisa de novo mais tarde.
    pub fn answer_reminder(&self, id: &str, hours: Option<u32>) -> Result<()> {
        let now = Local::now().naive_local();
        let Some(h) = hours else { return self.finish_reminder(id, now) };
        self.store.edit_profile(id, |p| {
            let r = p.reminder.as_mut().context(t!("o lembrete já foi concluído"))?;
            (r.again_at, r.notified) = (Some((now + TimeDelta::hours(h.into())).format(REMINDER_FORMAT).to_string()), false);
            Ok(())
        })?;
        self.emit("profiles", json!({}));
        Ok(())
    }

    // Links de outros programas ----------------------------------------------

    /// Abre no perfil da regra do site ou, sem regra, espera a pessoa escolher.
    /// Quando a regra não valeu, devolve por quê.
    pub async fn receive_link(self: &Arc<Self>, url: &str) -> Result<Option<String>> {
        // A mesma leitura que o navegador fará: a regra precisa olhar para o site que vai abrir.
        let url = url::Url::parse(url).ok().filter(|u| ["http", "https"].contains(&u.scheme())).context(t!("só links http e https são aceitos"))?;
        let url = url.as_str();
        let rules = self.store.settings()?.link_rules;
        // A regra mais específica vence: `loja.com/painel` antes de `loja.com`.
        let rule = rules.iter().filter(|r| sites::matches(&r.site, url)).max_by_key(|r| sites::clean(&r.site).len());
        let mut why = None;
        if let Some(r) = rule {
            match self.open_link(&r.profile_id, url, OpenWith::default()).await {
                Ok(()) => return Ok(None),
                Err(e) => {
                    let text = crate::lang::chain(&e);
                    self.emit("notice", json!({"ok": false, "text": text}));
                    why = Some(text);
                }
            }
        }
        self.links.lock().unwrap().push(url.to_string());
        self.emit("sessions", json!({}));
        Ok(why)
    }

    pub fn links(&self) -> Vec<String> {
        self.links.lock().unwrap().clone()
    }

    /// A pessoa escolheu o perfil. `always` guarda a escolha para o site. O link sai da lista já na escolha, para um segundo
    /// clique não o levar também a outro perfil, e volta se este não abrir.
    pub async fn answer_link(self: &Arc<Self>, id: &str, url: &str, always: bool, with: OpenWith) -> Result<Outcome> {
        if !self.take_link(url) {
            return Ok(Outcome { profile_id: id.into(), ok: true, ..Default::default() });
        }
        let opened = self.open_link(id, url, with).await;
        if opened.is_err() {
            self.links.lock().unwrap().insert(0, url.to_string());
            self.emit("sessions", json!({}));
        } else if always {
            let site = sites::host(url);
            self.store.edit_settings(|s| {
                s.link_rules.retain(|r| sites::clean(&r.site) != site);
                s.link_rules.push(LinkRule { site, profile_id: id.into() });
                Ok(())
            })?;
            self.emit("settings", json!({}));
        }
        Ok(outcome(id.into(), opened))
    }

    pub fn dismiss_link(&self, url: &str) {
        self.take_link(url);
    }

    /// Tira o link da lista. Devolve se ele ainda estava lá.
    fn take_link(&self, url: &str) -> bool {
        let mut links = self.links.lock().unwrap();
        let before = links.len();
        links.retain(|l| l != url);
        let taken = links.len() < before;
        drop(links);
        if taken {
            self.emit("sessions", json!({}));
        }
        taken
    }

    pub async fn open_link(self: &Arc<Self>, id: &str, url: &str, with: OpenWith) -> Result<()> {
        let unseen = || t!("o perfil está aberto sem janela; feche-o ou espere o roteiro terminar");
        ensure!(self.session(id).is_none_or(|s| !s.headless), unseen());
        self.bring_back(&[id.into()]).await?;
        let s = self.open(id, with).await?;
        // Um roteiro pode ter pedido a abertura primeiro.
        ensure!(!s.headless, unseen());
        if !self.plays(id) {
            s.open_tab(url, json!({})).await?;
            if let Some(w) = s.window() {
                layout::focus(w);
            }
            return Ok(());
        }
        // A janela do jogo está dentro do app: na mesma, a página cobriria o jogo ou ficaria fora da tela.
        let firefox = s.cdp.is_firefox();
        let target = s.open_tab(url, if firefox { json!({"background": true}) } else { json!({"newWindow": true}) }).await?;
        let sid = s.pages().into_iter().find(|p| p.target_id == target).context(t!("a aba já foi fechada"))?.session_id;
        if firefox {
            games::detach(&s, &target, &sid).await?;
        }
        layout::focus(games::window_of(&s, &target, &sid).await?);
        // Com outra janela dele na frente, o Chromium estica a do jogo, que está em tela cheia, até cobrir o monitor.
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(50)).await;
            self.follow_games();
        }
        Ok(())
    }

    // Digitação e atalhos ----------------------------------------------------

    /// Digita o texto copiado, tecla por tecla, para sites que recusam colar.
    pub async fn paste_typing(&self, id: &str) -> Result<()> {
        let text = tokio::task::spawn_blocking(desk::clipboard_text).await??;
        ensure!(text.chars().count() <= MAX_PASTE, "o texto copiado passa de {MAX_PASTE} caracteres");
        let s = self.session(id).context(t!("o perfil não está aberto"))?;
        type_at_focus(&s, &text, PASTE_DELAY_MS).await
    }

    /// Os atalhos valem com um navegador nosso na frente ou, se houver algum aberto, com o próprio app.
    pub fn start_hotkeys(self: &Arc<Self>) {
        let (tx, rx) = mpsc::channel();
        let _ = tx.send(self.store.settings().map(|s| s.hotkeys).unwrap_or_default());
        *self.hotkeys.lock().unwrap() = Some(tx);
        let (app, runtime) = (Arc::downgrade(self), tokio::runtime::Handle::current());
        let (seen, warn) = (app.clone(), app.clone());
        let ours = move |pid: u32| {
            seen.upgrade().map_or((false, false), |a| {
                let running = a.running.lock().unwrap();
                (!running.is_empty() && (pid == std::process::id() || running.values().any(|s| s.pid == pid)), a.is_hidden() || running.values().any(|s| !s.headless))
            })
        };
        let busy = move |text: &str| {
            if let Some(app) = warn.upgrade() {
                app.emit("notice", json!({"ok": false, "text": t!("O atalho {text} já é usado por outro programa e não funciona aqui; escolha outro em API e ajustes")}));
            }
        };
        desk::listen(rx, ours, move |shortcut| {
            let Some(app) = app.upgrade() else { return };
            runtime.spawn(async move {
                if let Err(e) = app.shortcut(shortcut).await {
                    app.emit("notice", json!({"ok": false, "text": crate::lang::chain(&e)}));
                }
            });
        }, busy);
    }

    async fn shortcut(&self, shortcut: Shortcut) -> Result<()> {
        match shortcut {
            Shortcut::Paste => {
                let pid = desk::foreground_pid();
                let id = self.running.lock().unwrap().values().find(|s| s.pid == pid).map(|s| s.profile_id.clone());
                match id {
                    Some(id) => self.paste_typing(&id).await?,
                    None => return Ok(()),
                }
            }
            Shortcut::PauseSync => {
                if let Some(paused) = self.pause_sync(None).await {
                    self.emit("notice", json!({"ok": true, "text": if paused { t!("Sincronizador em pausa") } else { t!("Sincronizador ligado de novo") }}));
                }
            }
            Shortcut::Hide => self.hide_all(!self.is_hidden()).await?,
            Shortcut::Arrange => {
                let open: Vec<String> = self.store.profiles()?.into_iter().map(|p| p.id).filter(|id| self.session(id).is_some()).collect();
                self.arrange(&open, &layout::Arrange { gap: self.store.settings()?.window_gap, ..Default::default() }).await?;
            }
        }
        Ok(())
    }

    // Economia ---------------------------------------------------------------

    /// Suspende o modo ativo na bateria ou com pouca memória, e o devolve quando a folga volta.
    pub fn save_energy(&self) {
        let Ok(s) = self.store.settings() else { return };
        let was = *self.alive_paused.lock().unwrap();
        let now = pause_reason(&s, desk::on_battery(), desk::free_memory_mb(), was);
        if now == was {
            return;
        }
        *self.alive_paused.lock().unwrap() = now;
        let open: Vec<_> = self.running.lock().unwrap().values().cloned().collect();
        for s in open {
            if let Ok(p) = self.store.profile(&s.profile_id) {
                s.keep_alive(self.alive_for(&p));
            }
        }
        self.emit("sessions", json!({}));
    }

    /// Eco automático: põe para descansar os navegadores que não estão na frente e acorda o que voltou. `front` é o
    /// processo da janela em uso. Quem trabalha sozinho, num roteiro ou no sincronizador, conta como em uso.
    pub async fn rest_behind(&self, front: u32, after: Duration) {
        let limit = self.auto_eco.load(Relaxed);
        let synced = self.sync_status().await.map(|s| [vec![s.master], s.followers].concat()).unwrap_or_default();
        let playing = self.playing(front);
        let open: Vec<_> = self.running.lock().unwrap().values().cloned().collect();
        let mut changed = false;
        for s in open {
            let in_use = s.pid == front || s.is_automated() || synced.contains(&s.profile_id) || playing.contains(&s.profile_id);
            changed |= s.rest(limit, in_use, after);
        }
        if changed {
            self.emit("sessions", json!({}));
        }
    }

    pub async fn eco_loop(self: Arc<Self>) {
        let mut was_on = false;
        loop {
            tokio::time::sleep(Duration::from_millis(200)).await;
            let on = self.auto_eco.load(Relaxed) > 0;
            // Uma última volta depois de desligar acorda todos.
            if on || was_on {
                self.rest_behind(desk::foreground_pid(), Duration::from_millis(1500)).await;
            }
            was_on = on;
        }
    }

    pub fn alive_paused(&self) -> Option<&'static str> {
        *self.alive_paused.lock().unwrap()
    }

    // Consumo e bloqueio -----------------------------------------------------

    pub(crate) fn meter(&self, id: &str) -> Arc<Meter> {
        self.meters.lock().unwrap().entry(id.to_string()).or_default().clone()
    }

    pub fn flush_traffic(&self) {
        let day = Local::now().format("%Y-%m-%d").to_string();
        let meters: Vec<_> = self.meters.lock().unwrap().iter().map(|(id, m)| (id.clone(), m.clone())).collect();
        for (id, m) in meters {
            let seen = m.take();
            if let Err(e) = self.store.add_traffic(&day, &id, &seen) {
                tracing::warn!("consumo: {e:#}");
            }
        }
    }

    /// Consumo dos últimos `days` dias, contando hoje.
    pub fn usage(&self, days: u32) -> Result<Usage> {
        self.flush_traffic();
        let day = |back: i64| (Local::now() - TimeDelta::days(back)).format("%Y-%m-%d").to_string();
        self.store.forget_traffic(&day(KEEP_TRAFFIC_DAYS))?;
        self.store.traffic(&day(i64::from(days.max(1)) - 1))
    }

    pub(crate) fn blocklist(&self) -> Arc<RwLock<Option<Arc<Blocklist>>>> {
        if self.block.read().unwrap().is_none() {
            self.reload_blocklist();
            if self.block.read().unwrap().is_none() {
                self.emit("notice", json!({"ok": false, "text": t!("Nada está sendo bloqueado: a lista de anúncios ainda não foi baixada. Baixe em API e ajustes.")}));
            }
        }
        self.block.clone()
    }

    pub(crate) fn reload_blocklist(&self) {
        let list = self.store.settings().ok().and_then(|s| blocklist::load(self.store.dir(), &s));
        *self.block.write().unwrap() = list.map(Arc::new);
    }

    /// Baixa a lista escolhida, ou importa um arquivo. Devolve quantos domínios ela tem.
    pub async fn update_blocklist(&self, file: Option<&Path>) -> Result<usize> {
        let count = match file {
            Some(f) => blocklist::import(self.store.dir(), f)?,
            None => blocklist::download(self.store.dir(), self.store.settings()?.block_level).await?,
        };
        self.reload_blocklist();
        self.emit("settings", json!({}));
        Ok(count)
    }

    /// Quantos domínios há na lista em uso e há quantas horas ela foi baixada.
    pub fn blocklist_info(&self) -> Result<Value> {
        let level = self.store.settings()?.block_level;
        let Some(age) = blocklist::age(self.store.dir(), level) else { return Ok(Value::Null) };
        if self.block.read().unwrap().is_none() {
            self.reload_blocklist();
        }
        let count = self.block.read().unwrap().as_ref().map_or(0, |b| b.len());
        Ok(json!({"count": count, "hours": age.as_secs() / 3600}))
    }

    /// Renova uma lista já baixada quando ela passa de três dias. O app pode ficar semanas aberto.
    pub async fn blocklist_loop(self: Arc<Self>) {
        loop {
            let level = self.store.settings().map(|s| s.block_level).unwrap_or(BlockLevel::Custom);
            let old = blocklist::age(self.store.dir(), level).is_some_and(|a| a > Duration::from_secs(3 * 86_400));
            if old && level != BlockLevel::Custom {
                if let Err(e) = self.update_blocklist(None).await {
                    tracing::warn!("lista de bloqueio: {e:#}");
                }
            }
            tokio::time::sleep(Duration::from_secs(4 * 3600)).await;
        }
    }

    // Aviso a outros programas -----------------------------------------------

    /// Chama o endereço configurado, sem atrasar a abertura.
    pub(crate) fn call_hook(&self, event: &str, p: &Profile, s: Option<&Arc<Session>>) {
        let Some(url) = self.store.settings().ok().map(|s| s.hook_url).filter(|u| !u.is_empty()) else { return };
        let group = p.group_id.as_ref().and_then(|g| self.store.groups().ok()?.into_iter().find(|x| x.id == *g)).map(|g| g.name);
        let body = json!({"event": event, "profileId": p.id, "name": p.name, "group": group, "tags": p.tags, "debugPort": s.map(|s| s.port), "ws": s.map(|s| &s.ws_url)});
        let events = self.events.clone();
        tokio::spawn(async move {
            let sent = async {
                let http = reqwest::Client::builder().no_proxy().timeout(Duration::from_secs(10)).build()?;
                http.post(&url).json(&body).send().await?.error_for_status()?;
                anyhow::Ok(())
            };
            if let Err(e) = sent.await {
                let text = t!("O endereço chamado ao abrir perfis falhou: {e:#}");
                let _ = events.send(AppEvent { kind: "notice".into(), payload: json!({"ok": false, "text": crate::plain::plain(&text)}) });
            }
        });
    }
}

/// Por que o modo ativo deve ficar suspenso agora, se deve.
fn pause_reason(s: &Settings, on_battery: bool, free_mb: u64, was: Option<&str>) -> Option<&'static str> {
    // Para voltar, pede um quarto a mais do que o limite: sem isso, ligaria e desligaria sem parar.
    let limit = u64::from(s.alive_min_free_mb) * if was == Some("memória") { 5 } else { 4 } / 4;
    if s.alive_saves_battery && on_battery {
        Some("bateria")
    } else if limit > 0 && free_mb < limit {
        Some("memória")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn economia_na_bateria_e_com_pouca_memoria() {
        let s = Settings { alive_saves_battery: true, alive_min_free_mb: 1000, ..Default::default() };
        assert_eq!(pause_reason(&s, true, 9000, None), Some("bateria"));
        assert_eq!(pause_reason(&s, false, 9000, Some("bateria")), None, "volta na tomada");
        assert_eq!(pause_reason(&s, false, 900, None), Some("memória"));
        assert_eq!(pause_reason(&s, false, 1100, Some("memória")), Some("memória"), "ainda sem folga");
        assert_eq!(pause_reason(&s, false, 1300, Some("memória")), None);
        assert_eq!(pause_reason(&Settings { alive_saves_battery: false, alive_min_free_mb: 0, ..s }, true, 1, None), None, "desligado");
    }

    #[test]
    fn um_texto_por_janela() {
        assert_eq!(share_text("oi\n", TextMode::Same, 2).unwrap(), ["oi\n", "oi\n"]);
        assert_eq!(share_text("a\n\n b \nc", TextMode::Lines, 2).unwrap(), ["a", "b"]);
        assert!(share_text("a", TextMode::Lines, 2).unwrap_err().to_string().contains("só 1 linha de"));
        assert!(share_text("a\nb", TextMode::Random, 50).unwrap().iter().all(|t| t == "a" || t == "b"));
        assert!(share_text("5-7", TextMode::Number, 50).unwrap().iter().all(|t| (5..=7).contains(&t.parse::<u64>().unwrap())));
        assert!(share_text("7-5", TextMode::Number, 1).is_err() && share_text(" ", TextMode::Random, 1).is_err());
    }

    #[tokio::test]
    async fn lembretes_e_links() {
        let dir = std::env::temp_dir().join(format!("colmeia-{}", new_id()));
        let app = App::new(&dir).unwrap();
        let at = |t: &str| NaiveDateTime::parse_from_str(t, "%Y-%m-%d %H:%M").unwrap();
        let reminder = Reminder { at: "2026-12-20T09:00".into(), text: "renovar".into(), every_days: 7, ..Default::default() };
        let p = app.create_profiles(Profile { name: "P".into(), reminder: Some(reminder), ..Default::default() }, 1).unwrap().remove(0);
        let mut events = app.subscribe();
        for now in ["2026-12-20 08:59", "2026-12-20 09:00", "2026-12-20 09:01"] {
            app.fire_reminders(at(now)).unwrap();
        }
        let mut told = 0;
        while let Ok(e) = events.try_recv() {
            told += usize::from(e.kind == "reminder");
        }
        assert_eq!(told, 1, "cada lembrete avisa uma vez só");
        app.answer_reminder(&p.id, Some(1)).unwrap();
        let later = app.store.profile(&p.id).unwrap().reminder.unwrap();
        assert!(!is_due(&later, at("2026-12-20 09:30")) && later.at == "2026-12-20T09:00");
        app.finish_reminder(&p.id, at("2026-12-28 10:00")).unwrap();
        let next = app.store.profile(&p.id).unwrap().reminder.unwrap();
        assert_eq!((next.at.as_str(), next.notified), ("2027-01-03T09:00", false), "atrasado, pula para a próxima data que ainda não passou");

        for bad in ["file:///c:/x", "javascript:alert(1)", "loja.com", "--flag"] {
            assert!(app.receive_link(bad).await.is_err(), "{bad}");
        }
        app.receive_link("https://loja.com/a").await.unwrap();
        assert_eq!(app.links(), ["https://loja.com/a"]);
        app.dismiss_link("https://loja.com/a");
        assert!(app.links().is_empty());
        drop(app);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// O proxy aceita a conexão e não responde: o primeiro perfil fica abrindo até ele cair.
    #[tokio::test]
    async fn um_link_vai_para_um_perfil_so_e_volta_se_ele_nao_abrir() {
        let dir = std::env::temp_dir().join(format!("colmeia-{}", new_id()));
        let app = App::new(&dir).unwrap();
        let fake = dir.join("x.exe");
        std::fs::write(&fake, b"").unwrap();
        app.store.save_engine(&Engine { id: "x".into(), name: "X".into(), kind: EngineKind::Chromium, path: fake.to_string_lossy().into_owned(), version: "1".into(), origin: "custom".into() }).unwrap();
        let mute = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = mute.local_addr().unwrap().port();
        let held = tokio::spawn(async move {
            let mut all = vec![];
            while let Ok(c) = mute.accept().await {
                all.push(c);
            }
        });
        app.store.save_proxy(&Proxy { id: "px".into(), host: "127.0.0.1".into(), port, ..Default::default() }).unwrap();
        let made = app.create_profiles(Profile { name: "P".into(), engine_id: Some("x".into()), proxy_id: Some("px".into()), ..Default::default() }, 2).unwrap();
        let [a, b] = [0, 1].map(|i| made[i].id.clone());
        let url = "https://loja.com/a";
        app.receive_link(url).await.unwrap();

        let (other, id) = (app.clone(), a.clone());
        let first = tokio::spawn(async move { other.answer_link(&id, url, true, OpenWith::default()).await.unwrap() });
        while !app.opening().contains(&a) {
            assert!(!first.is_finished(), "não chegou a abrir");
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        assert!(app.links().is_empty(), "o diálogo continuaria na tela");
        let mut events = app.subscribe();
        let second = app.answer_link(&b, url, false, OpenWith::default()).await.unwrap();
        assert!(second.ok && second.profile_id == b && events.try_recv().is_err(), "o segundo clique abriu outro perfil");

        held.abort();
        let first = first.await.unwrap();
        assert!(!first.ok && first.error.contains("o proxy") && !first.locked, "{}", first.error);
        assert_eq!(app.links(), [url], "o link se perdeu");
        assert!(app.store.settings().unwrap().link_rules.is_empty(), "a escolha só fica guardada se o perfil abriu");

        // Falta a senha: a tela pergunta, e o link espera a resposta.
        let data = app.store.profile_dir(&b).join("data-chromium");
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("Local State"), "{}").unwrap();
        app.set_password(&b, None, Some("mel1".into())).await.unwrap();
        let asked = app.answer_link(&b, url, false, OpenWith::default()).await.unwrap();
        assert!(asked.locked && !asked.ok);
        assert_eq!(app.links(), [url]);
        drop(app);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
