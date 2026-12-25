//! Janelas fora da vista: somem da tela e da barra de tarefas, e só o app as traz de volta. Todas de uma vez, e aí
//! também sem som, ou perfil por perfil.

use crate::{app::{App, OpenWith}, layout, model::now, session::{Job, Session}};
use anyhow::Result;
use serde_json::json;
use std::{sync::{atomic::Ordering::Relaxed, Arc}, time::Duration};

pub(crate) struct Concealed {
    /// O navegador.
    pid: u32,
    window: isize,
    /// De quem a janela é: uma de escolher arquivo pode ser de outro processo.
    process: u32,
    /// Do próprio navegador, e não uma que ele abriu por cima.
    main: bool,
    minimized: bool,
}

impl Concealed {
    fn exists(&self) -> bool {
        layout::process_of(self.window) == self.process
    }
}

fn conceal(all: &mut Vec<Concealed>, pid: u32, windows: Vec<isize>, docked: &[isize]) {
    let mut windows: Vec<_> = windows.into_iter().filter(|w| !docked.contains(w)).map(|w| (w, true)).collect();
    // O Windows só some com elas junto quando a dona é minimizada.
    let owners: Vec<isize> = windows.iter().map(|w| w.0).chain(all.iter().filter(|c| c.pid == pid).map(|c| c.window)).collect();
    windows.extend(layout::owned_by(&owners).into_iter().map(|w| (w, false)));
    for (window, main) in windows {
        let (process, minimized) = (layout::process_of(window), layout::conceal(window));
        if !all.iter().any(|c| c.window == window) {
            all.push(Concealed { pid, window, process, main, minimized });
        }
    }
}

impl App {
    pub fn is_hidden(&self) -> bool {
        self.everyone.hidden.load(Relaxed)
    }

    /// Some com as janelas de todos os perfis e corta o som, ou devolve tudo como estava: quem já tinha sido escondido
    /// sozinho continua escondido. O evento avisa a janela do app.
    pub async fn hide_all(&self, hidden: bool) -> Result<()> {
        if self.everyone.hidden.swap(hidden, Relaxed) == hidden {
            return Ok(());
        }
        self.apply_hidden().await;
        self.emit("hidden", json!({"hidden": hidden, "at": now()}));
        self.apply_all_sound().await
    }

    /// Esconde ou traz de volta só estes perfis, até fecharem. O som continua. Os do modo jogos já estão dentro do app.
    pub async fn hide_profiles(&self, ids: &[String], hidden: bool) {
        let mut changed = false;
        for s in ids.iter().filter(|id| !hidden || !self.plays(id)).filter_map(|id| self.session(id)).filter(|s| !s.headless) {
            changed |= s.hidden.swap(hidden, Relaxed) != hidden;
        }
        if changed {
            self.apply_hidden().await;
            self.emit("sessions", json!({}));
        }
    }

    /// Para o que só faz sentido com a janela à vista.
    pub async fn bring_back(&self, ids: &[String]) -> Result<()> {
        self.hide_profiles(ids, false).await;
        self.hide_all(false).await
    }

    /// Antes de abrir: sem janela ou no motor leve não há o que mostrar, e o que está escondido continua assim.
    pub async fn reveal_for(&self, ids: &[String], with: &OpenWith) -> Result<()> {
        if with.headless || with.light { Ok(()) } else { self.bring_back(ids).await }
    }

    async fn apply_hidden(&self) {
        self.hide_windows();
        let back: Vec<Concealed> = {
            let mut all = self.concealed.lock().unwrap();
            let open = self.open_sessions();
            // Quem ainda não está na lista está abrindo, e só se esconde com todos.
            let stays = |c: &Concealed| open.iter().find(|s| s.pid == c.pid).map_or_else(|| self.is_hidden(), |s| s.is_concealed());
            let (keep, back) = std::mem::take(&mut *all).into_iter().filter(Concealed::exists).partition(stays);
            *all = keep;
            back
        };
        for c in &back {
            layout::reveal(c.window, c.minimized);
        }
        // Quem pediu costuma querer pôr a janela na frente em seguida.
        for _ in 0..50 {
            if back.iter().all(|c| layout::is_visible(c.window) || !c.exists()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    /// Também as que se abrirem enquanto isso. As do modo jogos somem com a janela do app.
    pub(crate) fn hide_windows(&self) {
        let mut all = self.concealed.lock().unwrap();
        let (open, docked) = (self.open_sessions(), self.docked_windows());
        all.retain(Concealed::exists);
        for s in open.iter().filter(|s| !s.headless && s.is_concealed()) {
            conceal(&mut all, s.pid, layout::windows_of(s.pid), &docked);
        }
    }

    /// Um navegador que ainda está abrindo, com tudo escondido: a janela dele aparece bem antes de ele responder, e o
    /// Firefox a abre em outro processo, que não é o que iniciamos.
    pub(crate) fn hide_starting(&self, processes: Option<Arc<Job>>) {
        let Some(processes) = processes.filter(|_| self.is_hidden()) else { return };
        for window in layout::starting_windows_of(&processes.pids()) {
            conceal(&mut self.concealed.lock().unwrap(), layout::process_of(window), vec![window], &[]);
        }
    }

    /// A janela de um perfil, mesmo escondida.
    pub(crate) fn window_anyway(&self, s: &Session) -> Option<isize> {
        s.window().or_else(|| self.concealed.lock().unwrap().iter().find(|c| c.pid == s.pid && c.main && c.exists()).map(|c| c.window))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(std::path::PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[tokio::test]
    async fn minimizar_nao_devolve_o_que_estava_escondido() {
        let dir = Temp(std::env::temp_dir().join(format!("colmeia-{}", crate::model::new_id())));
        let app = App::new(&dir.0).unwrap();
        app.hide_all(true).await.unwrap();
        app.windows(&[], "minimize").await.unwrap();
        assert!(app.is_hidden(), "minimizar devolveu as janelas e o som");
        app.windows(&[], "focus").await.unwrap();
        assert!(!app.is_hidden(), "mostrar deixou tudo escondido");
    }

    /// Abrir assim punha na tela, e com som, tudo o que a pessoa tinha escondido.
    #[tokio::test]
    async fn abrir_sem_janela_nao_mostra_o_que_esta_escondido() {
        let dir = Temp(std::env::temp_dir().join(format!("colmeia-{}", crate::model::new_id())));
        let app = App::new(&dir.0).unwrap();
        app.hide_all(true).await.unwrap();
        for (headless, light) in [(true, false), (false, true), (true, true)] {
            app.reveal_for(&["p1".into()], &OpenWith { headless, light, ..Default::default() }).await.unwrap();
            assert!(app.is_hidden(), "sem janela: {headless}; motor leve: {light}");
        }
        app.reveal_for(&["p1".into()], &OpenWith::default()).await.unwrap();
        assert!(!app.is_hidden(), "a janela que a pessoa abriu ficaria escondida");
    }
}
