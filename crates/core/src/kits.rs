//! Conjuntos: perfis que abrem juntos, cada janela no lugar em que foi salva.

use crate::{app::{App, OpenWith, Outcome}, layout, model::*, ensure, t};
use anyhow::{Context, Result};
use serde_json::json;
use std::{collections::HashMap, sync::Arc};

impl App {
    /// Salva os perfis e o lugar das janelas abertas. Num conjunto que já existe, quem está fechado mantém o lugar que tinha.
    pub fn save_kit(&self, id: Option<&str>, name: &str, profiles: &[String]) -> Result<Kit> {
        let name = name.trim();
        ensure!(!name.is_empty(), "dê um nome ao conjunto");
        ensure!(!profiles.is_empty(), "escolha ao menos um perfil");
        let all = self.store.kits()?;
        let old = id.map(|id| all.iter().find(|k| k.id == id).cloned().context(t!("o conjunto não existe mais"))).transpose()?;
        ensure!(!all.iter().any(|k| Some(k.id.as_str()) != id && k.name.to_lowercase() == name.to_lowercase()), "já existe um conjunto chamado {name}");
        let mut seats: Vec<Seat> = vec![];
        for p in profiles {
            ensure!(self.store.profile(p)?.deleted_at.is_none(), "um perfil da lixeira não pode entrar num conjunto");
            if seats.iter().any(|s| s.profile_id == *p) {
                continue;
            }
            let window = self.session(p).filter(|s| !s.headless && !self.plays(p)).and_then(|s| self.window_anyway(&s));
            let docked = self.place_before_games(p).map(|(r, maximized)| Seat { profile_id: p.clone(), spot: Some(r), maximized });
            let placed = || window.and_then(|w| Some(Seat { profile_id: p.clone(), spot: Some(layout::resting_rect(w)?), maximized: layout::is_maximized(w) }));
            let before = || old.as_ref()?.seats.iter().find(|s| s.profile_id == *p).cloned();
            seats.push(docked.or_else(placed).or_else(before).unwrap_or(Seat { profile_id: p.clone(), ..Default::default() }));
        }
        // Quem está na lixeira não aparece na tela: continua no conjunto, para voltar com ele se for restaurado.
        let away = |s: &&Seat| self.store.profile(&s.profile_id).is_ok_and(|p| p.deleted_at.is_some());
        seats.extend(old.iter().flat_map(|k| &k.seats).filter(away).cloned());
        let kit = Kit { id: old.map_or_else(new_id, |k| k.id), name: name.into(), seats };
        self.store.save_kit(&kit)?;
        self.emit("kits", json!({}));
        Ok(kit)
    }

    pub fn delete_kit(&self, id: &str) -> Result<()> {
        self.store.delete_kit(id)?;
        self.emit("kits", json!({}));
        Ok(())
    }

    /// Abre os que faltam e põe todas as janelas no lugar. `only` limita aos que ficaram esperando uma resposta.
    pub async fn open_kit(self: &Arc<Self>, id: &str, only: &[String], with: OpenWith) -> Result<Vec<Outcome>> {
        let kit = self.store.kits()?.into_iter().find(|k| k.id == id).context(t!("o conjunto não existe mais"))?;
        let monitors = layout::monitors();
        let here = |r: &layout::Rect| monitors.iter().map(|m| m.work.overlap(r)).any(|(w, h)| w >= 120 && h >= 60);
        let mut seats: HashMap<String, Seat> = HashMap::new();
        let mut ids = vec![];
        for s in kit.seats.into_iter().filter(|s| only.is_empty() || only.contains(&s.profile_id)) {
            if self.store.profile(&s.profile_id).is_ok_and(|p| p.deleted_at.is_none()) {
                ids.push(s.profile_id.clone());
                // O monitor em que a janela ficava pode não estar ligado.
                seats.insert(s.profile_id.clone(), Seat { spot: s.spot.filter(here), ..s });
            }
        }
        ensure!(!ids.is_empty(), "os perfis deste conjunto não existem mais");
        self.hide_profiles(&ids, false).await;
        for id in &ids {
            self.undock_unseen(id).await;
        }
        let closed: Vec<String> = ids.iter().filter(|id| self.session(id).is_none()).cloned().collect();
        let mut out: Vec<Outcome> = ids.iter().filter(|id| !closed.contains(id)).map(|id| Outcome { profile_id: id.clone(), ok: true, ..Default::default() }).collect();
        out.extend(self.open_at(&closed, |id| seats.get(id)?.spot, with).await);
        let placed: Vec<_> = ids.iter().filter(|id| !self.plays(id)).filter_map(|id| self.session(id)).collect();
        futures_util::future::join_all(placed.iter().map(|s| s.leave_fullscreen())).await;
        // Do último para o primeiro, que fica por cima.
        for id in ids.iter().rev().filter(|id| !self.plays(id)) {
            let (Some(w), Some(seat)) = (self.session(id).and_then(|s| s.window()), seats.get(id)) else { continue };
            if let Some(r) = seat.spot {
                layout::place(w, r)?;
            }
            if seat.maximized {
                layout::maximize(w);
            }
            layout::focus(w);
        }
        Ok(out)
    }
}
