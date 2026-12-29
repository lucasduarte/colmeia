//! Banco SQLite. Cada item é um documento JSON; senhas ficam cifradas pela DPAPI.

use crate::{ensure, import::same, k, lang::{self, Lang}, model::*, place, secret, t};
use anyhow::{Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Mutex, RwLock},
};

/// O que um perfil gastou num site num dia.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TrafficRow {
    pub day: String,
    pub profile: String,
    pub site: String,
    pub up: i64,
    pub down: i64,
}

/// Os status de um app novo, com o nome na língua do dia.
pub const STATUSES: [(&str, &str); 4] = [(k!("Ativo"), "#4b9b5a"), (k!("Aquecendo"), "#e0a526"), (k!("Em espera"), "#7b8794"), (k!("Bloqueado"), "#c2476b")];

/// O status com o nome na língua de agora, se for um dos de fábrica e estiver em outra.
fn translated(s: Status) -> Option<Status> {
    let (own, _) = STATUSES.iter().find(|(own, color)| s.color == *color && lang::spellings(own).any(|n| n == s.name))?;
    let name = lang::say(own);
    (s.name != name).then_some(Status { name, ..s })
}

/// Põe na língua de agora os que não tomariam o nome de outro, e diz quais.
pub fn translate(all: &mut [Status]) -> Vec<usize> {
    (0..all.len()).filter(|&i| {
        let Some(new) = translated(all[i].clone()) else { return false };
        let free = all.iter().enumerate().all(|(j, s)| j == i || !same(&s.name, &new.name));
        if free {
            all[i] = new;
        }
        free
    }).collect()
}

/// O status com este nome. Os de fábrica atendem pelo nome em qualquer língua: a planilha ou o programa pode ser de antes da troca.
pub fn status_named<'a>(all: &'a [Status], name: &str) -> Option<&'a Status> {
    all.iter().find(|s| same(&s.name, name)).or_else(|| {
        let (own, color) = STATUSES.iter().find(|(own, _)| lang::spellings(own).any(|n| same(n, name)))?;
        all.iter().find(|s| s.color == *color && lang::spellings(own).any(|n| n == s.name))
    })
}

pub struct Store {
    conn: Mutex<Connection>,
    dir: PathBuf,
    /// Pasta dos dados dos perfis, que pode estar em outro disco.
    profiles: RwLock<PathBuf>,
    /// Pasta dos perfis locais, que cada um tem a sua.
    apart: RwLock<HashMap<String, PathBuf>>,
    /// Uma mudança por vez, para nenhuma gravar por cima de outra.
    edit: Mutex<()>,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        for sub in ["profiles", "extensions", "engines", "backups", "results"] {
            std::fs::create_dir_all(dir.join(sub))?;
        }
        let conn = Connection::open(dir.join("colmeia.db")).context(t!("abrir o banco de dados"))?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        // Uma senha de perfil ou uma mudança de pasta confirmada não pode sumir numa queda de energia: o que vem depois
        // apaga os dados de antes.
        conn.pragma_update(None, "synchronous", "FULL")?;
        conn.execute_batch(
            "CREATE TABLE IF NOT EXISTS docs(
                kind TEXT NOT NULL, id TEXT NOT NULL, position INTEGER NOT NULL DEFAULT 0,
                data TEXT NOT NULL, PRIMARY KEY(kind, id));
             CREATE TABLE IF NOT EXISTS traffic(
                day TEXT NOT NULL, profile TEXT NOT NULL, site TEXT NOT NULL,
                up INTEGER NOT NULL, down INTEGER NOT NULL, PRIMARY KEY(day, profile, site)) WITHOUT ROWID;",
        )?;
        let version: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        let store = Self { conn: Mutex::new(conn), dir: dir.to_path_buf(), profiles: RwLock::new(dir.join("profiles")), apart: Default::default(), edit: Mutex::new(()) };
        let chosen = store.settings()?.profiles_dir;
        if !chosen.is_empty() {
            *store.profiles.write().unwrap() = chosen.into();
        }
        store.find_apart()?;
        if version == 1 {
            // De antes de o app ter línguas. Só desta vez: depois, um nome em outra língua é escolha da pessoa.
            store.translate_statuses()?;
        }
        if version == 0 {
            for (i, (name, color)) in STATUSES.iter().enumerate() {
                store.save_status(&Status { id: new_id(), name: lang::say(name), color: (*color).into(), position: i as i64 })?;
            }
        }
        if version < 2 {
            store.conn.lock().unwrap().pragma_update(None, "user_version", 2)?;
        }
        Ok(store)
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn profile_dir(&self, id: &str) -> PathBuf {
        self.apart.read().unwrap().get(id).cloned().unwrap_or_else(|| self.profiles.read().unwrap().join(id))
    }

    fn find_apart(&self) -> Result<()> {
        let all = self.all_profiles()?.into_iter().filter_map(|p| Some((p.id, p.local?.place.into()))).collect();
        *self.apart.write().unwrap() = all;
        Ok(())
    }

    pub fn profiles_dir(&self) -> PathBuf {
        self.profiles.read().unwrap().clone()
    }

    /// A que vale enquanto ninguém escolhe outra.
    pub fn own_profiles_dir(&self) -> PathBuf {
        self.dir.join("profiles")
    }

    pub(crate) fn set_profiles_dir(&self, dir: &Path) -> Result<()> {
        let own = dir == self.own_profiles_dir();
        self.edit_settings(|s| {
            s.profiles_dir = if own { String::new() } else { dir.to_string_lossy().into_owned() };
            Ok(())
        })?;
        *self.profiles.write().unwrap() = dir.to_path_buf();
        Ok(())
    }

    /// Falha se o disco escolhido para os perfis não está conectado.
    pub fn ready(&self) -> Result<()> {
        let dir = self.profiles_dir();
        let ok = dir == self.own_profiles_dir() || place::has_mark(&dir);
        ensure!(ok, "a pasta dos perfis não está acessível: {}. Conecte o disco e tente de novo, ou escolha outra em API e ajustes", dir.display());
        Ok(())
    }

    /// Uma restauração parou no meio e ainda não foi desfeita: o que está no lugar dos perfis pode não ser deles.
    pub fn unfinished(&self) -> bool {
        self.dir.join(crate::backup::UNDO).exists()
    }

    /// Falha se os dados dos perfis não podem ser usados agora.
    pub fn usable(&self) -> Result<()> {
        self.ready()?;
        ensure!(!self.unfinished(), "uma restauração parou no meio e precisa ser desfeita antes: saia da Colmeia pelo ícone ao lado do relógio e abra de novo");
        ensure!(!place::unfinished(self), "a mudança da pasta dos perfis parou no meio e precisa terminar antes: saia da Colmeia pelo ícone ao lado do relógio e abra de novo");
        Ok(())
    }

    /// O mesmo, para um perfil: os locais têm pasta própria, e nenhuma restauração mexe neles.
    pub fn ready_for(&self, id: &str) -> Result<()> {
        match self.apart.read().unwrap().get(id) {
            Some(dir) => ensure!(dir.is_dir(), "a cópia deste perfil local não está acessível: {}. Conecte o disco e tente de novo", dir.display()),
            None => self.usable()?,
        }
        Ok(())
    }

    pub fn extension_dir(&self, id: &str) -> PathBuf {
        self.dir.join("extensions").join(id)
    }

    fn list<T: DeserializeOwned>(&self, kind: &str) -> Result<Vec<T>> {
        let conn = self.conn.lock().unwrap();
        let mut q = conn.prepare_cached("SELECT data FROM docs WHERE kind=?1 ORDER BY position, rowid")?;
        let rows = q.query_map([kind], |r| r.get::<_, String>(0))?;
        rows.map(|r| Ok(serde_json::from_str(&r?)?)).collect()
    }

    fn get<T: DeserializeOwned>(&self, kind: &str, id: &str) -> Result<Option<T>> {
        let conn = self.conn.lock().unwrap();
        let text: Option<String> = conn
            .query_row("SELECT data FROM docs WHERE kind=?1 AND id=?2", [kind, id], |r| r.get(0))
            .optional()?;
        Ok(text.map(|t| serde_json::from_str(&t)).transpose()?)
    }

    fn put<T: Serialize>(&self, kind: &str, id: &str, position: i64, item: &T) -> Result<()> {
        self.put_all(kind, [(id, position, item)])
    }

    /// Grava todos, ou nenhum se um falhar. O disco é esperado uma vez só, e não uma por item.
    fn put_all<'a, T: Serialize + 'a>(&self, kind: &str, items: impl IntoIterator<Item = (&'a str, i64, &'a T)>) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        // Pode acontecer dentro de `all_or_nothing`.
        let tx = conn.savepoint()?;
        for (id, position, item) in items {
            tx.execute(
                "INSERT INTO docs(kind,id,position,data) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(kind,id) DO UPDATE SET position=?3, data=?4",
                params![kind, id, position, serde_json::to_string(item)?],
            )?;
        }
        Ok(tx.commit()?)
    }

    fn delete(&self, kind: &str, id: &str) -> Result<()> {
        self.delete_all(kind, &[id])
    }

    fn delete_all(&self, kind: &str, ids: &[impl AsRef<str>]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        // Pode acontecer dentro de `all_or_nothing`.
        let tx = conn.savepoint()?;
        for id in ids {
            tx.execute("DELETE FROM docs WHERE kind=?1 AND id=?2", [kind, id.as_ref()])?;
        }
        Ok(tx.commit()?)
    }

    /// Nada foi criado aqui ainda: o app acabou de ser instalado.
    pub fn is_blank(&self) -> Result<bool> {
        let n: i64 = self.conn.lock().unwrap().query_row("SELECT count(*) FROM docs WHERE kind NOT IN ('status','settings','engine','restored')", [], |r| r.get(0))?;
        Ok(n == 0)
    }

    /// Apaga todos os documentos e o consumo. Usado só pela restauração, depois de guardar uma cópia do banco.
    pub fn clear(&self) -> Result<()> {
        self.conn.lock().unwrap().execute_batch("DELETE FROM docs; DELETE FROM traffic;")?;
        self.apart.write().unwrap().clear();
        Ok(())
    }

    /// Grava tudo o que `f` mudar no banco, ou nada se ela falhar.
    pub fn all_or_nothing<R>(&self, f: impl FnOnce() -> Result<R>) -> Result<R> {
        let run = |sql| self.conn.lock().unwrap().execute_batch(sql);
        run("BEGIN IMMEDIATE")?;
        let done = f().and_then(|r| Ok(run("COMMIT").map(|()| r)?));
        if done.is_err() {
            let _ = run("ROLLBACK");
            let _ = self.find_apart();
        }
        done
    }

    /// A última restauração que o banco confirmou.
    pub(crate) fn mark_restored(&self, id: &str) -> Result<()> {
        self.put("restored", "last", 0, &id)
    }

    pub(crate) fn was_restored(&self, id: &str) -> Result<bool> {
        Ok(self.get::<String>("restored", "last")?.as_deref() == Some(id))
    }

    pub fn copy_db_to(&self, path: &Path) -> Result<()> {
        self.conn.lock().unwrap().execute("VACUUM INTO ?1", [path.to_string_lossy()])?;
        Ok(())
    }

    // Perfis -----------------------------------------------------------------

    /// Todos os perfis, inclusive os da lixeira.
    pub fn all_profiles(&self) -> Result<Vec<Profile>> {
        let mut all: Vec<Profile> = self.list("profile")?;
        all.iter_mut().for_each(open_account);
        Ok(all)
    }
    pub fn profiles(&self) -> Result<Vec<Profile>> {
        Ok(self.all_profiles()?.into_iter().filter(|p| p.deleted_at.is_none()).collect())
    }
    pub fn profile(&self, id: &str) -> Result<Profile> {
        let mut p: Profile = self.get("profile", id)?.context(t!("perfil não encontrado"))?;
        open_account(&mut p);
        Ok(p)
    }
    /// O nome, a cor e o número do avatar, sem abrir a senha da conta: é perguntado o tempo todo.
    pub(crate) fn face(&self, id: &str) -> Option<(String, String, u32)> {
        let p: Profile = self.get("profile", id).ok()??;
        Some((p.name, p.color, crate::avatar::seed_of(p.avatar, &p.id)))
    }
    pub fn save_profile(&self, p: &Profile) -> Result<()> {
        self.save_profiles(std::slice::from_ref(p))
    }
    /// Todos, ou nenhum.
    pub fn save_profiles(&self, all: &[Profile]) -> Result<()> {
        let mut all = all.to_vec();
        for p in &mut all {
            for secret in [&mut p.account.password, &mut p.account.totp] {
                *secret = secret::protect_str(secret)?;
            }
        }
        self.put_all("profile", all.iter().map(|p| (p.id.as_str(), p.position, p)))?;
        for p in &all {
            if let Some(l) = &p.local {
                self.apart.write().unwrap().insert(p.id.clone(), l.place.clone().into());
            }
        }
        Ok(())
    }
    /// Lê, muda e grava. `f` não pode chamar outra função `edit_*` ou `delete_*`.
    pub fn edit_profile<R>(&self, id: &str, f: impl FnOnce(&mut Profile) -> Result<R>) -> Result<R> {
        let _one = self.edit.lock().unwrap();
        let mut p = self.profile(id)?;
        let r = f(&mut p)?;
        self.save_profile(&p)?;
        Ok(r)
    }
    /// Muda os perfis em que `f` devolve `true`: todos, ou nenhum.
    pub fn edit_profiles(&self, f: impl Fn(&mut Profile) -> bool) -> Result<()> {
        let _one = self.edit.lock().unwrap();
        let mut all = self.all_profiles()?;
        all.retain_mut(f);
        self.save_profiles(&all)
    }
    /// Passa estes perfis por `f`, nesta ordem, e grava os em que ela devolve `true`: todos, ou nenhum se um deles não
    /// existir ou `f` falhar. Devolve os gravados. `f` não pode chamar outra função `edit_*` ou `delete_*`.
    pub fn edit_these(&self, ids: &[String], mut f: impl FnMut(&mut Profile) -> Result<bool>) -> Result<Vec<Profile>> {
        let _one = self.edit.lock().unwrap();
        let mut all: HashMap<String, Profile> = self.all_profiles()?.into_iter().map(|p| (p.id.clone(), p)).collect();
        let mut changed = vec![];
        for id in ids {
            if f(all.get_mut(id).context(t!("perfil não encontrado"))?)? {
                changed.push(id);
            }
        }
        let changed: Vec<Profile> = changed.into_iter().filter_map(|id| all.remove(id)).collect();
        self.save_profiles(&changed)?;
        Ok(changed)
    }
    pub fn delete_profile(&self, id: &str) -> Result<()> {
        let _one = self.edit.lock().unwrap();
        self.conn.lock().unwrap().execute("DELETE FROM traffic WHERE profile=?1", [id])?;
        self.delete("profile", id)?;
        self.apart.write().unwrap().remove(id);
        for mut k in self.kits()?.into_iter().filter(|k| k.seats.iter().any(|s| s.profile_id == id)) {
            k.seats.retain(|s| s.profile_id != id);
            if k.seats.is_empty() { self.delete_kit(&k.id)? } else { self.save_kit(&k)? }
        }
        Ok(())
    }

    // Consumo ----------------------------------------------------------------

    pub fn add_traffic(&self, day: &str, profile: &str, sites: &[(String, u64, u64)]) -> Result<()> {
        let mut conn = self.conn.lock().unwrap();
        // Pode acontecer dentro de `all_or_nothing`.
        let tx = conn.savepoint()?;
        for (site, up, down) in sites {
            tx.execute(
                "INSERT INTO traffic VALUES(?1,?2,?3,?4,?5) ON CONFLICT DO UPDATE SET up=up+?4, down=down+?5",
                params![day, profile, site, *up as i64, *down as i64],
            )?;
        }
        Ok(tx.commit()?)
    }

    /// Do dia `since` em diante, por perfil e site, e o total de cada dia.
    pub fn traffic(&self, since: &str) -> Result<Usage> {
        let conn = self.conn.lock().unwrap();
        let row = |r: &rusqlite::Row| Ok(Traffic { key: r.get(0)?, site: r.get(1)?, up: r.get::<_, i64>(2)? as u64, down: r.get::<_, i64>(3)? as u64 });
        let mut sites = conn.prepare_cached("SELECT profile, site, SUM(up), SUM(down) FROM traffic WHERE day>=?1 GROUP BY 1,2 ORDER BY SUM(up)+SUM(down) DESC")?;
        let mut days = conn.prepare_cached("SELECT day, '', SUM(up), SUM(down) FROM traffic WHERE day>=?1 GROUP BY 1 ORDER BY 1")?;
        let sites = sites.query_map([since], row)?.collect::<Result<_, _>>()?;
        let days = days.query_map([since], row)?.collect::<Result<_, _>>()?;
        Ok(Usage { sites, days })
    }

    /// Tudo o que há guardado, para o backup.
    pub fn traffic_rows(&self) -> Result<Vec<TrafficRow>> {
        let conn = self.conn.lock().unwrap();
        let mut q = conn.prepare("SELECT day, profile, site, up, down FROM traffic ORDER BY 1,2,3")?;
        let rows = q.query_map([], |r| Ok(TrafficRow { day: r.get(0)?, profile: r.get(1)?, site: r.get(2)?, up: r.get(3)?, down: r.get(4)? }))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
    pub fn put_traffic(&self, rows: &[TrafficRow]) -> Result<()> {
        let conn = self.conn.lock().unwrap();
        let mut q = conn.prepare("INSERT OR REPLACE INTO traffic VALUES(?1,?2,?3,?4,?5)")?;
        rows.iter().try_for_each(|r| q.execute(params![r.day, r.profile, r.site, r.up, r.down]).map(drop))?;
        Ok(())
    }

    pub fn forget_traffic(&self, before: &str) -> Result<()> {
        self.conn.lock().unwrap().execute("DELETE FROM traffic WHERE day<?1", [before])?;
        Ok(())
    }

    // Grupos -----------------------------------------------------------------

    pub fn groups(&self) -> Result<Vec<Group>> {
        self.list("group")
    }
    pub fn save_group(&self, g: &Group) -> Result<()> {
        self.put("group", &g.id, g.position, g)
    }
    pub fn delete_group(&self, id: &str) -> Result<()> {
        self.edit_profiles(|p| p.group_id.take_if(|g| g == id).is_some())?;
        self.delete("group", id)
    }

    // Status -----------------------------------------------------------------

    pub fn statuses(&self) -> Result<Vec<Status>> {
        self.list("status")
    }
    pub fn save_status(&self, s: &Status) -> Result<()> {
        self.put("status", &s.id, s.position, s)
    }
    /// Os que vieram com o app e ninguém mudou seguem a língua dele, menos quando outro já usa o nome novo.
    pub fn translate_statuses(&self) -> Result<()> {
        let mut all = self.statuses()?;
        translate(&mut all).into_iter().try_for_each(|i| self.save_status(&all[i]))
    }
    pub fn delete_status(&self, id: &str) -> Result<()> {
        self.edit_profiles(|p| p.status_id.take_if(|s| s == id).is_some())?;
        self.delete("status", id)
    }

    // Proxies ----------------------------------------------------------------

    pub fn proxies(&self) -> Result<Vec<Proxy>> {
        let mut all: Vec<Proxy> = self.list("proxy")?;
        for p in &mut all {
            // Senha ilegível (banco copiado de outro PC) vira vazia em vez de travar a lista inteira.
            p.password = secret::unprotect_str(&p.password).unwrap_or_default();
            p.change_url = secret::unprotect_str(&p.change_url).unwrap_or_default();
        }
        Ok(all)
    }
    pub fn proxy(&self, id: &str) -> Result<Proxy> {
        self.find_proxy(id)?.context(t!("o proxy deste perfil não existe mais"))
    }
    pub fn find_proxy(&self, id: &str) -> Result<Option<Proxy>> {
        let Some(mut p) = self.get::<Proxy>("proxy", id)? else { return Ok(None) };
        p.password = secret::unprotect_str(&p.password)?;
        p.change_url = secret::unprotect_str(&p.change_url)?;
        Ok(Some(p))
    }
    pub fn save_proxy(&self, p: &Proxy) -> Result<()> {
        self.save_proxies(std::slice::from_ref(p))
    }
    /// Todos, ou nenhum.
    pub fn save_proxies(&self, all: &[Proxy]) -> Result<()> {
        let mut all = all.to_vec();
        for p in &mut all {
            p.password = secret::protect_str(&p.password)?;
            p.change_url = secret::protect_str(&p.change_url)?;
        }
        self.put_all("proxy", all.iter().map(|p| (p.id.as_str(), 0, p)))
    }
    /// Lê, muda e grava. `f` não pode chamar outra função `edit_*` ou `delete_*`.
    pub fn edit_proxy<R>(&self, id: &str, f: impl FnOnce(&mut Proxy) -> Result<R>) -> Result<R> {
        let _one = self.edit.lock().unwrap();
        // Pela lista, que tolera uma senha ilegível: é editando que a pessoa a conserta.
        let mut p = self.proxies()?.into_iter().find(|p| p.id == id).context(t!("o proxy não existe mais"))?;
        let r = f(&mut p)?;
        self.save_proxy(&p)?;
        Ok(r)
    }
    /// Todos, ou nenhum. Recusa apagar um proxy em uso: o perfil passaria a navegar com o IP real sem aviso.
    pub fn delete_proxies(&self, ids: &[impl AsRef<str>]) -> Result<()> {
        let _one = self.edit.lock().unwrap();
        let users: Vec<String> = self
            .all_profiles()?
            .into_iter()
            .filter(|p| p.proxy_id.as_deref().is_some_and(|used| ids.iter().any(|id| id.as_ref() == used)))
            .map(|p| p.name)
            .collect();
        ensure!(users.is_empty(), "proxy em uso por: {}", lang::list(users));
        self.delete_all("proxy", ids)
    }

    // Extensões, roteiros, motores e configurações ---------------------------

    pub fn extensions(&self) -> Result<Vec<Extension>> {
        self.list("extension")
    }
    pub fn extension(&self, id: &str) -> Result<Extension> {
        self.get("extension", id)?.context(t!("extensão não encontrada"))
    }
    pub fn save_extension(&self, e: &Extension) -> Result<()> {
        self.put("extension", &e.id, 0, e)
    }
    pub fn delete_extension(&self, id: &str) -> Result<()> {
        self.delete("extension", id)
    }

    pub fn scripts(&self) -> Result<Vec<Script>> {
        self.list("script")
    }
    pub fn script(&self, id: &str) -> Result<Script> {
        self.get("script", id)?.context(t!("roteiro não encontrado"))
    }
    pub fn save_script(&self, s: &Script) -> Result<()> {
        self.put("script", &s.id, 0, s)
    }
    pub fn delete_script(&self, id: &str) -> Result<()> {
        for s in self.schedules()?.iter().filter(|s| s.script_id == id) {
            self.delete_schedule(&s.id)?;
        }
        self.delete("script", id)
    }

    pub fn schedules(&self) -> Result<Vec<Schedule>> {
        self.list("schedule")
    }
    pub fn save_schedule(&self, s: &Schedule) -> Result<()> {
        self.put("schedule", &s.id, 0, s)
    }
    pub fn delete_schedule(&self, id: &str) -> Result<()> {
        self.delete("schedule", id)
    }

    pub fn kits(&self) -> Result<Vec<Kit>> {
        self.list("kit")
    }
    pub fn save_kit(&self, k: &Kit) -> Result<()> {
        self.put("kit", &k.id, 0, k)
    }
    pub fn delete_kit(&self, id: &str) -> Result<()> {
        self.delete("kit", id)
    }

    pub fn added_engines(&self) -> Result<Vec<Engine>> {
        self.list("engine")
    }
    pub fn save_engine(&self, e: &Engine) -> Result<()> {
        self.put("engine", &e.id, 0, e)
    }
    pub fn delete_engine(&self, id: &str) -> Result<()> {
        self.delete("engine", id)
    }

    /// A língua escolhida nos dados de `dir`, lida antes de abri-los: abrir já pode ter algo a dizer.
    pub fn language(dir: &Path) -> Lang {
        let read = || -> Option<Lang> {
            let conn = Connection::open_with_flags(dir.join("colmeia.db"), OpenFlags::SQLITE_OPEN_READ_ONLY).ok()?;
            let text: String = conn.query_row("SELECT data FROM docs WHERE kind='settings' AND id='main'", [], |r| r.get(0)).ok()?;
            // Só ela: outro ajuste que não dê para ler não pode trocar a língua do aviso sobre isso.
            let all: serde_json::Value = serde_json::from_str(&text).ok()?;
            Lang::deserialize(&all["language"]).ok()
        };
        read().unwrap_or_default()
    }

    pub fn settings(&self) -> Result<Settings> {
        let mut s: Settings = self.get("settings", "main")?.unwrap_or_default();
        s.api_token = secret::unprotect_str(&s.api_token).unwrap_or_default();
        s.backup_password = secret::unprotect_str(&s.backup_password).unwrap_or_default();
        s.mcp_token = secret::unprotect_str(&s.mcp_token).unwrap_or_default();
        if s.backup_dir.is_empty() {
            s.backup_dir = self.dir.join("backups").to_string_lossy().into_owned();
        }
        Ok(s)
    }
    pub fn save_settings(&self, s: &Settings) -> Result<()> {
        let mut s = s.clone();
        s.api_token = secret::protect_str(&s.api_token)?;
        s.backup_password = secret::protect_str(&s.backup_password)?;
        s.mcp_token = secret::protect_str(&s.mcp_token)?;
        self.put("settings", "main", 0, &s)
    }
    /// Lê, muda e grava. `f` não pode chamar outra função `edit_*` ou `delete_*`.
    pub fn edit_settings<R>(&self, f: impl FnOnce(&mut Settings) -> Result<R>) -> Result<R> {
        let _one = self.edit.lock().unwrap();
        let mut s = self.settings()?;
        let r = f(&mut s)?;
        self.save_settings(&s)?;
        Ok(r)
    }
}

/// Senha ilegível (banco copiado de outro PC) vira vazia em vez de travar a lista inteira.
fn open_account(p: &mut Profile) {
    for secret in [&mut p.account.password, &mut p.account.totp] {
        *secret = secret::unprotect_str(secret).unwrap_or_default();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::Temp;

    #[test]
    fn os_status_de_fabrica_seguem_a_lingua() {
        let named = |name: &str, color: &str| translated(Status { name: name.into(), color: color.into(), ..Default::default() }).map(|s| s.name);
        assert_eq!((named("Active", "#4b9b5a"), named("On hold", "#7b8794")), (Some("Ativo".into()), Some("Em espera".into())));
        // O que a pessoa mudou é dela.
        assert_eq!([named("Ativo", "#4b9b5a"), named("Active", "#123456"), named("Meu", "#4b9b5a"), named("Active", "#7b8794")], [None, None, None, None]);
    }

    #[test]
    fn um_status_de_antes_das_linguas_e_traduzido_uma_vez() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let names = |s: &Store| s.statuses().unwrap().into_iter().map(|s| s.name).collect::<Vec<_>>();
        let store = Store::open(&dir).unwrap();
        for (mut s, name) in store.statuses().unwrap().into_iter().zip(["Active", "Warming up", "On hold", "Blocked"]) {
            s.name = name.into();
            store.save_status(&s).unwrap();
        }
        // O nome já em uso por um da pessoa fica com ela.
        store.save_status(&Status { id: new_id(), name: "bloqueado".into(), color: "#8a93a5".into(), position: 9 }).unwrap();
        store.conn.lock().unwrap().pragma_update(None, "user_version", 1).unwrap();
        drop(store);
        let store = Store::open(&dir).unwrap();
        assert_eq!(names(&store), ["Ativo", "Aquecendo", "Em espera", "Blocked", "bloqueado"]);
        let all = store.statuses().unwrap();
        let found = |n: &str| status_named(&all, n).map(|s| s.name.as_str());
        assert_eq!([found("active"), found("Actif"), found("BLOQUEADO"), found("Blocked"), found("outro"), found("")], [Some("Ativo"), Some("Ativo"), Some("bloqueado"), Some("Blocked"), None, None]);

        let mut mine = all[0].clone();
        mine.name = "Active".into();
        store.save_status(&mine).unwrap();
        drop(store);
        let store = Store::open(&dir).unwrap();
        assert_eq!(names(&store)[0], "Active", "a pessoa escolheu este nome");
    }

    #[test]
    fn a_lingua_e_lida_mesmo_com_outro_ajuste_ilegivel() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        assert_eq!(Store::language(&dir), Lang::En, "sem banco ainda");
        let store = Store::open(&dir).unwrap();
        assert_eq!(Store::language(&dir), Lang::En, "sem escolha");
        for (text, wanted) in [(r#"{"language":"pt"}"#, Lang::Pt), (r#"{"language":"fr","windowGap":"torto"}"#, Lang::Fr), (r#"{"windowGap":1}"#, Lang::En)] {
            store.conn.lock().unwrap().execute("INSERT OR REPLACE INTO docs(kind,id,data) VALUES('settings','main',?1)", [text]).unwrap();
            assert_eq!(Store::language(&dir), wanted, "{text}");
        }
    }

    /// Uma queda de luz desfazia a senha ou o perfil que a tela já tinha dado por salvo.
    #[test]
    fn o_banco_grava_no_disco_a_cada_mudanca() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        for when in ["novo", "de antes"] {
            let store = Store::open(&dir).unwrap();
            let conn = store.conn.lock().unwrap();
            let full: i64 = conn.pragma_query_value(None, "synchronous", |r| r.get(0)).unwrap();
            let mode: String = conn.pragma_query_value(None, "journal_mode", |r| r.get(0)).unwrap();
            assert_eq!((full, mode.as_str()), (2, "wal"), "{when}");
        }
    }

    #[test]
    fn nenhum_segredo_fica_legivel_no_banco() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let store = Store::open(&dir).unwrap();
        let account = |n: &str| Account { username: format!("usuario-{n}"), password: format!("SENHA-{n}"), totp: format!("CHAVE2FA-{n}") };
        let proxy = |n: &str| Proxy { id: n.into(), username: format!("usuario-do-proxy-{n}"), password: format!("PROXY-{n}"), change_url: format!("http://x/TROCA-{n}"), ..Default::default() };
        let settings = |s: &mut Settings, n: &str| (s.api_token, s.mcp_token, s.backup_password) = (format!("API-{n}"), format!("MCP-{n}"), format!("BACKUP-{n}"));
        // Por todos os caminhos que gravam.
        store.save_profile(&Profile { id: "um".into(), account: account("um"), ..Default::default() }).unwrap();
        store.save_profiles(&["editado", "todos", "estes"].map(|n| Profile { id: n.into(), account: account("antes"), ..Default::default() })).unwrap();
        store.edit_profile("editado", |p| { p.account = account("editado"); Ok(()) }).unwrap();
        store.edit_profiles(|p| { let mine = p.id == "todos"; if mine { p.account = account("todos") } mine }).unwrap();
        store.edit_these(&["estes".into()], |p| { p.account = account("estes"); Ok(true) }).unwrap();
        store.save_proxy(&proxy("px1")).unwrap();
        store.save_proxies(&[proxy("px2"), proxy("px3")]).unwrap();
        store.edit_proxy("px3", |p| { *p = Proxy { id: "px3".into(), ..proxy("trocado") }; Ok(()) }).unwrap();
        let mut first = Settings::default();
        settings(&mut first, "salvo");
        store.save_settings(&first).unwrap();
        store.edit_settings(|s| { settings(s, "mudado"); Ok(()) }).unwrap();

        let raw = ["colmeia.db", "colmeia.db-wal"].map(|f| std::fs::read(dir.join(f)).unwrap()).concat();
        let seen = |text: &str| raw.windows(text.len()).any(|w| w == text.as_bytes());
        assert!(["usuario-um", "usuario-estes", "usuario-do-proxy-px1"].iter().all(|t| seen(t)), "a busca não olhou o arquivo certo");
        let leaked: Vec<&str> = ["SENHA-", "CHAVE2FA-", "PROXY-", "TROCA-", "API-", "MCP-", "BACKUP-"].into_iter().filter(|t| seen(t)).collect();
        assert!(leaked.is_empty(), "em texto puro no banco: {leaked:?}");

        drop(store);
        let store = Store::open(&dir).unwrap();
        for id in ["um", "editado", "todos", "estes"] {
            assert_eq!(store.profile(id).unwrap().account, account(id));
        }
        assert_eq!(["px1", "px2", "px3"].map(|id| store.proxy(id).unwrap()), [proxy("px1"), proxy("px2"), Proxy { id: "px3".into(), ..proxy("trocado") }]);
        let mut wanted = Settings::default();
        settings(&mut wanted, "mudado");
        let got = store.settings().unwrap();
        assert_eq!((got.api_token, got.mcp_token, got.backup_password), (wanted.api_token, wanted.mcp_token, wanted.backup_password));
    }

    /// Restaurado da lixeira sem o proxy, o perfil abriria com o IP real.
    #[test]
    fn proxy_em_uso_nao_se_apaga_nem_com_o_perfil_na_lixeira() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let store = Store::open(&dir).unwrap();
        store.save_proxy(&Proxy { id: "px".into(), ..Default::default() }).unwrap();
        for (id, deleted_at) in [("Ana", None), ("Bia", Some(now()))] {
            store.save_profile(&Profile { id: id.into(), name: id.into(), proxy_id: Some("px".into()), deleted_at, ..Default::default() }).unwrap();
        }
        let free = |id: &str| store.edit_profile(id, |p| { p.proxy_id = None; Ok(()) }).unwrap();
        let refused = || store.delete_proxies(&["px"]).unwrap_err().to_string();
        assert!(refused().ends_with(": Ana, Bia"), "{}", refused());
        free("Ana");
        assert!(refused().ends_with(": Bia") && store.proxy("px").is_ok(), "{}", refused());
        free("Bia");
        store.delete_proxies(&["px"]).unwrap();
        assert!(store.proxies().unwrap().is_empty());
    }

    #[test]
    fn varios_proxies_saem_juntos_ou_nenhum_sai() {
        let temp = Temp::new();
        let store = Store::open(&temp.0).unwrap();
        store.save_proxies(&["a", "b", "c", "d"].map(|id| Proxy { id: id.into(), ..Default::default() })).unwrap();
        for (id, proxy) in [("Ana", "b"), ("Bia", "c")] {
            store.save_profile(&Profile { id: id.into(), name: id.into(), proxy_id: Some(proxy.into()), ..Default::default() }).unwrap();
        }
        let left = || store.proxies().unwrap().into_iter().map(|p| p.id).collect::<std::collections::BTreeSet<_>>().into_iter().collect::<String>();
        // Só quem usa um dos pedidos aparece na recusa.
        let refused = store.delete_proxies(&["a", "b", "d"]).unwrap_err().to_string();
        assert!(refused.ends_with(": Ana") && left() == "abcd", "{refused} {}", left());
        // Um que já saiu por outro caminho, como a API, não atrapalha os outros.
        store.delete_proxies(&["a", "saiu", "d"]).unwrap();
        assert_eq!(left(), "bc");
        store.delete_proxies(&[] as &[&str]).unwrap();
        assert_eq!(left(), "bc");
    }

    #[test]
    fn o_consumo_se_soma_e_sai_com_o_perfil_apagado() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let store = Store::open(&dir).unwrap();
        for id in ["a", "b"] {
            store.save_profile(&Profile { id: id.into(), ..Default::default() }).unwrap();
        }
        let add = |day: &str, id: &str, site: &str, up, down| store.add_traffic(day, id, &[(site.into(), up, down)]).unwrap();
        let read = |since: &str| {
            let list = |all: Vec<Traffic>| all.into_iter().map(|t| (t.key, t.site, t.up, t.down)).collect::<Vec<_>>();
            store.traffic(since).map(|u| (list(u.sites), list(u.days))).unwrap()
        };
        let row = |key: &str, site: &str, up, down| (key.to_string(), site.to_string(), up, down);
        add("2026-12-20", "a", "menor.com", 10, 90);
        add("2026-12-20", "a", "menor.com", 1, 9);
        add("2026-12-19", "b", "velho.com", 5, 5);
        add("2026-12-21", "b", "maior.com", 700, 1);
        add("2026-12-21", "a", "do-meio.com", 0, 300);
        // Do maior para o menor, contando o que subiu e o que desceu. A ordem era a dos nomes.
        assert_eq!(read("2026-12-20"), (
            vec![row("b", "maior.com", 700, 1), row("a", "do-meio.com", 0, 300), row("a", "menor.com", 11, 99)],
            vec![row("2026-12-20", "", 11, 99), row("2026-12-21", "", 700, 301)],
        ));
        assert_eq!(read("2026-12-01").1.iter().map(|d| d.0.as_str()).collect::<Vec<_>>(), ["2026-12-19", "2026-12-20", "2026-12-21"]);

        let failed: Result<()> = store.all_or_nothing(|| {
            add("2026-12-20", "a", "menor.com", 1000, 1000);
            anyhow::bail!("disco cheio")
        });
        assert!(failed.is_err() && read("2026-12-20").0.contains(&row("a", "menor.com", 11, 99)));

        let kit = |id: &str, seats: &[&str]| Kit { id: id.into(), seats: seats.iter().map(|p| Seat { profile_id: p.to_string(), ..Default::default() }).collect(), ..Default::default() };
        store.save_kit(&kit("dos dois", &["a", "b"])).unwrap();
        store.save_kit(&kit("só dele", &["a"])).unwrap();
        store.delete_profile("a").unwrap();
        assert!(read("2026-12-01").0.iter().all(|t| t.0 == "b") && store.kits().unwrap() == [kit("dos dois", &["b"])]);
    }
}
