//! Modo jogos: a janela verdadeira do navegador, sem abas nem barras, encaixada num pedaço da janela do app.
//!
//! No Chromium ela entra em tela cheia, o que some com as barras, e então ganha o tamanho do pedaço. O que ainda sobrar em
//! volta da página, como um aviso do navegador, é recortado. A janela pertence à do app: anda, sobe e minimiza com ela.

use crate::{app::App, bail, ensure, layout::{self, Rect}, session::{FocusBy, Session}, t};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{sync::Arc, time::Duration};
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::{ClientToScreen, CreateRectRgn, GetWindowRgnBox, SetWindowRgn},
    UI::{HiDpi::GetDpiForWindow, WindowsAndMessaging::*},
};

/// Longe de qualquer monitor: a página continua rodando, e ninguém a vê.
const AWAY: i32 = -30_000;

/// Um pedaço do app, em pixels da tela, contado do canto da área útil da janela dele. Sem largura, o jogo segue rodando fora da vista.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Tile {
    pub profile_id: String,
    pub target_id: String,
    #[serde(flatten)]
    pub spot: Rect,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Placed {
    pub target_id: String,
    /// Muda quando a aba precisou de uma janela própria.
    pub now: String,
    pub error: String,
}

/// O que a tela do app mostra de cada jogo.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Playing {
    pub profile_id: String,
    pub target_id: String,
    /// Um link do jogo abriu outra aba na mesma janela, e ela está por cima.
    pub covered: bool,
}

/// Quanto da janela fica em volta da página.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
struct Inset {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
}

#[derive(Clone)]
struct Docked {
    session: Arc<Session>,
    target: String,
    sid: String,
    hwnd: isize,
    /// A mesma janela, para o navegador. Continua valendo se a aba do jogo fechar e houver outras nela.
    window: Value,
    spot: Rect,
    /// O jogo está na lista, mas não na divisão escolhida.
    away: bool,
    inset: Inset,
    /// Como a janela era, para devolver.
    style: isize,
    before: Rect,
    /// O lugar dela na medida dos conjuntos.
    rest: Option<Rect>,
    maximized: bool,
    /// O último lugar pedido e onde a janela estava: ela pode recusar um tamanho pequeno demais.
    asked: Option<(Rect, Rect)>,
    /// Abas que já existiam: uma nova na mesma janela cobre o jogo.
    known: Vec<String>,
    covered: bool,
}

#[derive(Default)]
pub struct Games {
    /// Janela do app.
    host: isize,
    shown: bool,
    /// A página Jogos está aberta no app, mesmo com um diálogo na frente dela.
    here: bool,
    /// O app está escondido na bandeja.
    hidden: bool,
    docked: Vec<Docked>,
}

impl Games {
    fn place(&mut self) {
        // As janelas não podem trocar de lugar com o app minimizado, quando a área dele fica fora da tela.
        // SAFETY: só pergunta o estado da janela.
        if unsafe { IsIconic(HWND(self.host as _)) }.as_bool() {
            return;
        }
        let mut at = POINT::default();
        let visible = self.shown && !self.hidden;
        // SAFETY: `at` vive durante a chamada; uma janela que sumiu só a faz falhar.
        let _ = unsafe { ClientToScreen(HWND(self.host as _), &mut at) };
        for d in &mut self.docked {
            let r = d.wanted(if visible && !d.away { (at.x, at.y) } else { (AWAY, 0) });
            let cut = Rect { x: d.inset.left, y: d.inset.top, w: d.spot.w, h: d.spot.h };
            let h = HWND(d.hwnd as _);
            // SAFETY: idem. A região passa a ser do Windows. Sem esperar: um navegador travado não pode segurar o app.
            unsafe {
                // O próprio navegador refaz o recorte quando a janela muda de estado.
                let (mut now, wanted) = (RECT::default(), RECT { left: cut.x, top: cut.y, right: cut.x + cut.w, bottom: cut.y + cut.h });
                if GetWindowRgnBox(h, &mut now).0 == 0 || now != wanted {
                    SetWindowRgn(h, Some(CreateRectRgn(wanted.left, wanted.top, wanted.right, wanted.bottom)), true);
                }
                let Some(now) = layout::frame(d.hwnd) else { continue };
                // Um pedido anterior, ainda a caminho, levaria para outro lugar a janela que por ora está no certo.
                let coming = d.asked.is_some_and(|(to, _)| to != r);
                if now == r && !coming {
                    // Chegou: se o navegador a tirar daqui, o mesmo pedido volta a valer.
                    d.asked = None;
                } else if d.asked != Some((r, now)) {
                    d.asked = Some((r, now));
                    let _ = SetWindowPos(h, None, r.x, r.y, r.w, r.h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER | SWP_ASYNCWINDOWPOS);
                }
            }
        }
    }
}

impl Docked {
    /// A aba do jogo fechou.
    fn lost(&self) -> bool {
        !self.session.pages().iter().any(|p| p.target_id == self.target)
    }

    fn wanted(&self, (x, y): (i32, i32)) -> Rect {
        let i = self.inset;
        Rect { x: x + self.spot.x - i.left, y: y + self.spot.y - i.top, w: self.spot.w + i.left + i.right, h: self.spot.h + i.top + i.bottom }
    }

    /// Mede o que está em volta da página.
    async fn measure(&self) -> Result<Inset> {
        let frame = layout::frame(self.hwnd).context(t!("a janela fechou"))?;
        let s = &self.session;
        if s.cdp.is_firefox() {
            let r = s.cdp.call("Colmeia.page", json!({}), Some(&self.sid)).await?;
            let n = |k: &str| r[k].as_f64().unwrap_or(0.0).round() as i32;
            let (left, top, right, bottom) = layout::borders(self.hwnd);
            // O tamanho que a página informa não serve: logo depois de a janela mudar, ele ainda é o antigo.
            return Ok(Inset { left: left + n("x"), top: top + n("y"), right, bottom });
        }
        let seen = s.cdp.eval(&self.sid, "innerHeight*devicePixelRatio").await?;
        let page = seen.as_f64().context(t!("a página não respondeu"))?.round() as i32;
        // Um pixel é arredondamento da escala da tela.
        let top = frame.h - page;
        Ok(Inset { top: if (2..frame.h).contains(&top) { top } else { 0 }, ..Default::default() })
    }

    async fn state(&self, wanted: &str) -> Result<()> {
        if self.session.cdp.is_firefox() {
            return Ok(());
        }
        let w = self.session.cdp.call("Browser.getWindowBounds", json!({"windowId": self.window}), None).await?;
        let now = &w["bounds"]["windowState"];
        // De uma tela cheia ou maximizada, o navegador só vai para outro estado passando pelo normal.
        let steps = if now == wanted { &[][..] } else if now == "normal" || wanted == "normal" { &[wanted][..] } else { &["normal", wanted][..] };
        for s in steps {
            self.session.cdp.call("Browser.setWindowBounds", json!({"windowId": self.window, "bounds": {"windowState": s}}), None).await?;
        }
        Ok(())
    }

    /// Sem o estilo de janela solta, o Chromium devolveria a tela cheia ao monitor inteiro a cada mudança de tamanho.
    fn loose(&self) {
        if !self.session.cdp.is_firefox() {
            // SAFETY: uma janela que sumiu só faz as chamadas falharem.
            unsafe {
                let h = HWND(self.hwnd as _);
                SetWindowLongPtrW(h, GWL_STYLE, GetWindowLongPtrW(h, GWL_STYLE) | WS_POPUP.0 as i32 as isize);
            }
        }
    }

    async fn enter(&self, host: isize) -> Result<()> {
        // SAFETY: uma janela que sumiu só faz as chamadas falharem.
        unsafe { SetWindowLongPtrW(HWND(self.hwnd as _), GWLP_HWNDPARENT, host) };
        self.confine(true).await?;
        self.state("fullscreen").await?;
        self.loose();
        self.session.emulate_focus(FocusBy::Game, &self.sid, true)
    }

    /// No Firefox, um jogo que pede a tela inteira tomaria o monitor e recusaria voltar ao lugar.
    async fn confine(&self, on: bool) -> Result<()> {
        if self.session.cdp.is_firefox() {
            self.session.cdp.call("Colmeia.confine", json!({"on": on}), Some(&self.sid)).await?;
        }
        Ok(())
    }

    /// Devolve a janela ao que era. Se o navegador vai fechar em seguida, ela não chega a aparecer.
    async fn leave(self, closing: bool) {
        // SAFETY: idem.
        unsafe {
            let h = HWND(self.hwnd as _);
            if !IsWindow(Some(h)).as_bool() {
                return;
            }
            SetWindowRgn(h, Some(CreateRectRgn(0, 0, 0, 0)), true);
            SetWindowLongPtrW(h, GWLP_HWNDPARENT, 0);
            SetWindowLongPtrW(h, GWL_STYLE, self.style);
        }
        let _ = self.session.emulate_focus(FocusBy::Game, &self.sid, false);
        let calm = async {
            let _ = self.confine(false).await;
            let _ = self.state("normal").await;
        };
        let stuck = tokio::time::timeout(Duration::from_secs(3), calm).await.is_err();
        if stuck && !self.session.cdp.is_firefox() {
            // Sai da tela cheia quando voltar a responder.
            let _ = self.session.cdp.send("Browser.setWindowBounds", json!({"windowId": self.window, "bounds": {"windowState": "normal"}}), None);
        }
        let b = self.before;
        // SAFETY: idem. Um navegador travado não pode segurar o app.
        unsafe {
            let h = HWND(self.hwnd as _);
            let _ = SetWindowPos(h, None, b.x, b.y, b.w, b.h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED | if stuck { SWP_ASYNCWINDOWPOS } else { Default::default() });
            if self.maximized {
                let _ = if stuck { ShowWindowAsync(h, SW_SHOWMAXIMIZED) } else { ShowWindow(h, SW_SHOWMAXIMIZED) };
            }
            if !closing {
                SetWindowRgn(h, None, true);
            }
        }
    }

    /// Outra aba, aberta depois, está na mesma janela.
    async fn is_covered(&self) -> bool {
        let new: Vec<_> = self.session.pages().into_iter().filter(|p| !self.known.contains(&p.target_id)).collect();
        if new.is_empty() {
            return false;
        }
        let Ok(here) = window_id(&self.session, &self.target, &self.sid).await else { return false };
        for p in new {
            if window_id(&self.session, &p.target_id, &p.session_id).await.is_ok_and(|w| w == here) {
                return true;
            }
        }
        false
    }
}

/// Identifica a janela da aba para o próprio navegador.
pub(crate) async fn window_id(s: &Session, target: &str, sid: &str) -> Result<Value> {
    if s.cdp.is_firefox() {
        return s.cdp.call("Colmeia.window", json!({}), Some(sid)).await;
    }
    Ok(s.cdp.call("Browser.getWindowForTarget", json!({"targetId": target}), None).await?["windowId"].take())
}

/// A janela do Windows em que a aba está.
pub(crate) async fn window_of(s: &Session, target: &str, sid: &str) -> Result<isize> {
    if s.cdp.is_firefox() {
        let handle = s.cdp.call("Colmeia.window", json!({}), Some(sid)).await?;
        return isize::from_str_radix(handle.as_str().unwrap_or("").trim_start_matches("0x"), 16).context(t!("a janela da aba não foi encontrada"));
    }
    let all = layout::windows_of(s.pid);
    if let [one] = all[..] {
        return Ok(one);
    }
    let b = s.cdp.call("Browser.getWindowForTarget", json!({"targetId": target}), None).await?["bounds"].take();
    let n = |k: &str| b[k].as_f64().unwrap_or(0.0);
    // O navegador conta em pixels sem escala.
    let far = |h: &isize| {
        // SAFETY: uma janela que sumiu devolve zero.
        let scale = f64::from(unsafe { GetDpiForWindow(HWND(*h as _)) }.max(96)) / 96.0;
        let r = layout::frame(*h).unwrap_or(Rect { x: 0, y: 0, w: 0, h: 0 });
        ([(r.x, "left"), (r.y, "top"), (r.w, "width"), (r.h, "height")].iter().map(|(v, k)| (f64::from(*v) / scale - n(k)).abs()).sum::<f64>()) as i64
    };
    all.into_iter().min_by_key(far).context(t!("a janela da aba não foi encontrada"))
}

/// No Firefox, passa a aba para uma janela só dela, sem recarregar a página.
pub(crate) async fn detach(s: &Session, target: &str, sid: &str) -> Result<()> {
    let at = window_id(s, target, sid).await?;
    s.cdp.call("Colmeia.detach", json!({}), Some(sid)).await?;
    // A aba só passa para a janela nova um instante depois; no meio da troca, ela pode nem ser encontrada.
    for _ in 0..60 {
        if window_id(s, target, sid).await.is_ok_and(|now| now != at) {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    bail!("a janela não abriu")
}

/// Se a aba divide a janela com outra que já está em jogo, ela precisa de uma própria. No Chromium, isso recarrega a página.
async fn own_window(s: &Arc<Session>, target: &str, taken: &[String]) -> Result<String> {
    let page = |t: &str| s.pages().into_iter().find(|p| p.target_id == t);
    let here = page(target).context(t!("a aba já foi fechada"))?;
    let mine: Vec<String> = taken.iter().filter(|t| page(t).is_some()).cloned().collect();
    if mine.is_empty() {
        return Ok(target.into());
    }
    let at = window_id(s, target, &here.session_id).await?;
    let mut shared = false;
    for t in mine {
        shared |= window_id(s, &t, &page(&t).context(t!("a aba já foi fechada"))?.session_id).await? == at;
    }
    if !shared {
        return Ok(target.into());
    }
    if s.cdp.is_firefox() {
        detach(s, target, &here.session_id).await?;
        return Ok(target.into());
    }
    let new = s.open_tab(&here.url, json!({"newWindow": true})).await.context(t!("a janela não abriu"))?;
    s.close_tab(&here).await?;
    Ok(new)
}

impl App {
    /// Encaixa na janela `host` as abas pedidas, solta as que saíram da lista e põe cada uma no seu lugar.
    /// Com `shown` falso elas continuam rodando, fora da vista. `here` diz se a pessoa está na página Jogos.
    pub async fn show_games(self: &Arc<Self>, host: isize, tiles: &[Tile], shown: bool, here: bool) -> Vec<Placed> {
        let _one = self.docking.lock().await;
        let gone: Vec<Docked> = {
            let mut g = self.games.lock().unwrap();
            (g.host, g.shown, g.here) = (host, shown, here);
            let (keep, gone) = std::mem::take(&mut g.docked).into_iter().partition(|d| !d.lost() && tiles.iter().any(|t| t.target_id == d.target));
            g.docked = keep;
            for t in tiles {
                if let Some(d) = g.docked.iter_mut().find(|d| d.target == t.target_id) {
                    d.away = t.spot.w <= 0 || t.spot.h <= 0;
                    if !d.away {
                        d.spot = t.spot;
                    }
                }
            }
            g.place();
            gone
        };
        let mut changed = !gone.is_empty();
        for d in gone {
            d.leave(false).await;
        }
        self.confine_games().await;
        let mut out = vec![];
        for t in tiles {
            {
                let g = self.games.lock().unwrap();
                // Com o app na bandeja, quem foi devolvido ao Windows só volta quando ele aparecer.
                if g.hidden || g.docked.iter().any(|d| d.target == t.target_id) {
                    continue;
                }
            }
            // Fechou com o pedido a caminho.
            if self.session(&t.profile_id).is_some_and(|s| !s.pages().iter().any(|p| p.target_id == t.target_id)) {
                continue;
            }
            changed = true;
            let done = self.dock(host, t).await;
            out.push(Placed { target_id: t.target_id.clone(), now: done.as_ref().map_or_else(|_| t.target_id.clone(), Clone::clone), error: done.err().map(|e| crate::lang::chain(&e)).unwrap_or_default() });
        }
        if changed {
            self.emit("sessions", json!({}));
        }
        out
    }

    async fn dock(self: &Arc<Self>, host: isize, t: &Tile) -> Result<String> {
        let session = self.session(&t.profile_id).context(t!("o perfil não está aberto"))?;
        ensure!(!session.headless, "o perfil está aberto sem janela");
        self.bring_back(std::slice::from_ref(&t.profile_id)).await?;
        let taken: Vec<String> = self.game_tabs();
        let target = own_window(&session, &t.target_id, &taken).await?;
        let sid = session.pages().into_iter().find(|p| p.target_id == target).context(t!("a aba já foi fechada"))?.session_id;
        session.cdp.call("Target.activateTarget", json!({"targetId": target}), None).await?;
        let hwnd = window_of(&session, &target, &sid).await?;
        let (window, rest) = (window_id(&session, &target, &sid).await?, layout::resting_rect(hwnd));
        // Invisível enquanto muda: a tela cheia não pode piscar no monitor.
        // SAFETY: uma janela que sumiu só faz as chamadas falharem.
        let (style, maximized) = unsafe {
            let h = HWND(hwnd as _);
            SetWindowRgn(h, Some(CreateRectRgn(0, 0, 0, 0)), true);
            if IsIconic(h).as_bool() {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
            let maximized = IsZoomed(h).as_bool();
            if maximized && session.cdp.is_firefox() {
                let _ = ShowWindow(h, SW_RESTORE);
            }
            (GetWindowLongPtrW(h, GWL_STYLE), maximized)
        };
        let before = if maximized { layout::normal_frame(hwnd) } else { layout::frame(hwnd) }.context(t!("a janela fechou"))?;
        let away = t.spot.w <= 0 || t.spot.h <= 0;
        let known = session.pages().into_iter().map(|p| p.target_id).collect();
        let spot = if away { Rect { x: 0, y: 0, w: 800, h: 600 } } else { t.spot };
        let mut d = Docked { session, target: target.clone(), sid, hwnd, window, spot, away, inset: Inset::default(), style, before, rest, maximized, asked: None, known, covered: false };
        if let Err(e) = d.enter(host).await {
            d.leave(false).await;
            return Err(e);
        }
        // Já no lugar e ainda invisível, mede o que sobra em volta da página.
        let w = d.wanted((AWAY, 0));
        // SAFETY: idem.
        unsafe { let _ = SetWindowPos(HWND(hwnd as _), None, w.x, w.y, w.w, w.h, SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED); }
        tokio::time::sleep(Duration::from_millis(250)).await;
        d.inset = d.measure().await.unwrap_or_default();
        let mut g = self.games.lock().unwrap();
        g.docked.push(d);
        g.place();
        Ok(target)
    }

    /// Abas que estão no modo jogos.
    pub fn game_tabs(&self) -> Vec<String> {
        self.games.lock().unwrap().docked.iter().map(|d| d.target.clone()).collect()
    }

    pub fn games(&self) -> Vec<Playing> {
        self.games.lock().unwrap().docked.iter().map(|d| Playing { profile_id: d.session.profile_id.clone(), target_id: d.target.clone(), covered: d.covered }).collect()
    }

    /// Duas abas do mesmo perfil dividem o ajuste: a que saiu pode tê-lo desligado para a que ficou.
    async fn confine_games(&self) {
        let all = self.games.lock().unwrap().docked.clone();
        for d in all {
            let _ = d.confine(true).await;
        }
    }

    /// Volta ao jogo quando outra aba se abriu por cima dele.
    pub async fn uncover_game(&self, target: &str) -> Result<()> {
        let session = {
            let mut g = self.games.lock().unwrap();
            let d = g.docked.iter_mut().find(|d| d.target == target).context(t!("o jogo não está mais na tela"))?;
            d.known = d.session.pages().into_iter().map(|p| p.target_id).collect();
            d.covered = false;
            d.session.clone()
        };
        session.cdp.call("Target.activateTarget", json!({"targetId": target}), None).await?;
        self.emit("sessions", json!({}));
        Ok(())
    }

    /// Antes de fechar um perfil: o navegador guarda o tamanho da janela para a próxima abertura.
    pub(crate) async fn release_games(&self, ids: &[String]) {
        let gone: Vec<Docked> = {
            let mut g = self.games.lock().unwrap();
            let (gone, keep) = std::mem::take(&mut g.docked).into_iter().partition(|d| ids.contains(&d.session.profile_id));
            g.docked = keep;
            gone
        };
        for d in gone {
            d.leave(true).await;
        }
    }

    /// Quem pede para ver o perfil precisa da janela dele no Windows. Se a pessoa não está na página Jogos, ela volta para lá, e a
    /// página a encaixa de novo depois.
    pub(crate) async fn undock_unseen(&self, id: &str) {
        let _one = self.docking.lock().await;
        let gone: Vec<Docked> = {
            let mut g = self.games.lock().unwrap();
            if g.here && !g.hidden {
                return;
            }
            let (gone, keep) = std::mem::take(&mut g.docked).into_iter().partition(|d| d.session.profile_id == id);
            g.docked = keep;
            gone
        };
        if gone.is_empty() {
            return;
        }
        for d in gone {
            d.leave(false).await;
        }
        self.confine_games().await;
        self.emit("sessions", json!({}));
    }

    /// Onde a janela do perfil estava, e se maximizada, antes de entrar no app.
    pub(crate) fn place_before_games(&self, id: &str) -> Option<(Rect, bool)> {
        self.games.lock().unwrap().docked.iter().find(|d| d.session.profile_id == id).and_then(|d| Some((d.rest?, d.maximized)))
    }

    pub(crate) fn docked_windows(&self) -> Vec<isize> {
        self.games.lock().unwrap().docked.iter().map(|d| d.hwnd).collect()
    }

    pub(crate) fn plays(&self, id: &str) -> bool {
        self.games.lock().unwrap().docked.iter().any(|d| d.session.profile_id == id)
    }

    /// Os navegadores que estão à vista no modo jogos, se a pessoa está no app ou num deles.
    pub(crate) fn playing(&self, front: u32) -> Vec<String> {
        let g = self.games.lock().unwrap();
        let ours = front == std::process::id() || g.docked.iter().any(|d| d.session.pid == front);
        if g.shown && !g.hidden && ours { g.docked.iter().filter(|d| !d.away).map(|d| d.session.profile_id.clone()).collect() } else { vec![] }
    }

    /// A janela do app andou ou mudou de tamanho.
    pub fn follow_games(&self) {
        let mut g = self.games.lock().unwrap();
        if !g.docked.is_empty() {
            g.place();
        }
    }

    /// O app foi para a bandeja ou voltou dela: as janelas dos jogos não somem sozinhas junto.
    pub fn hide_games(&self, hidden: bool) {
        let mut g = self.games.lock().unwrap();
        g.hidden = hidden;
        g.place();
        drop(g);
        self.emit("sessions", json!({}));
    }

    pub fn is_in_tray(&self) -> bool {
        self.games.lock().unwrap().hidden
    }

    /// Confere os encaixes: um jogo pode pedir a tela inteira, e a pessoa pode sair da tela cheia com F11.
    pub async fn check_games(self: &Arc<Self>, measure: bool) {
        let dead = {
            let mut g = self.games.lock().unwrap();
            let before = g.docked.len();
            // SAFETY: só pergunta se a janela existe.
            g.docked.retain(|d| unsafe { IsWindow(Some(HWND(d.hwnd as _))) }.as_bool());
            g.place();
            g.docked.len() != before
        };
        if dead {
            self.emit("sessions", json!({}));
        }
        if !measure {
            return;
        }
        let Ok(_one) = self.docking.try_lock() else { return };
        // A aba do jogo fechou e a janela dela segue viva com as outras: ela volta ao Windows.
        let lost: Vec<Docked> = {
            let mut g = self.games.lock().unwrap();
            let (lost, keep) = std::mem::take(&mut g.docked).into_iter().partition(Docked::lost);
            g.docked = keep;
            lost
        };
        if !lost.is_empty() {
            for d in lost {
                let closing = d.session.pages().is_empty();
                d.leave(closing).await;
            }
            self.confine_games().await;
            self.emit("sessions", json!({}));
        }
        let all = self.games.lock().unwrap().docked.clone();
        for d in all {
            let fixed = async {
                d.state("fullscreen").await?;
                d.loose();
                Ok::<_, anyhow::Error>((d.measure().await?, d.is_covered().await))
            };
            // Uma página travada fica como está.
            let Ok(Ok((inset, covered))) = tokio::time::timeout(Duration::from_secs(2), fixed).await else { continue };
            let mut g = self.games.lock().unwrap();
            let mut news = false;
            if let Some(x) = g.docked.iter_mut().find(|x| x.target == d.target) {
                x.inset = inset;
                news = std::mem::replace(&mut x.covered, covered) != covered;
            }
            g.place();
            drop(g);
            if news {
                self.emit("sessions", json!({}));
            }
        }
    }

    /// Janelas que se abriram com tudo escondido, e a aba que tocava sozinha e fechou.
    pub async fn check_all(&self) {
        self.hide_windows();
        self.check_solo().await;
    }

    /// O que precisa ser conferido enquanto o app roda: jogos, janelas escondidas e a aba que toca sozinha.
    pub async fn games_loop(self: Arc<Self>) {
        for n in 0u64.. {
            tokio::time::sleep(Duration::from_millis(300)).await;
            self.check_all().await;
            if !self.games.lock().unwrap().docked.is_empty() {
                self.check_games(n % 2 == 0).await;
            }
        }
    }
}
