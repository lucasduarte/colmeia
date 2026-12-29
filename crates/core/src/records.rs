//! Grupos, status e proxies, e a versão dos registros que pode sair do app sem senhas.

use crate::{app::App, import, model::*, proxy, sheet, ensure, t};
use anyhow::{Context, Result};
use serde_json::{json, Value};
use std::path::PathBuf;

/// Perfil como a API e o MCP mostram: sem senha da conta, sem chave de dois fatores e sem a trava.
pub fn public_profile(p: &Profile) -> Value {
    let mut v = json!(p);
    v["account"] = json!({"username": p.account.username, "hasPassword": !p.account.password.is_empty(), "hasTotp": !p.account.totp.is_empty()});
    v["locked"] = json!(p.lock.is_some());
    if let Some(o) = v.as_object_mut() {
        o.remove("lock");
    }
    v
}

pub fn public_proxy(p: &Proxy) -> Value {
    let mut v = json!(p);
    if let Some(o) = v.as_object_mut() {
        // O link de troca costuma levar a chave da conta no fornecedor.
        o.retain(|k, _| !["password", "changeUrl"].contains(&k.as_str()));
        o.insert("canChangeIp".into(), json!(!p.change_url.is_empty()));
    }
    v
}

/// Dois grupos ou status de mesmo nome não se distinguem na tela, e a importação só acharia o primeiro.
fn free_name<'a>(group: bool, id: &str, name: &str, mut all: impl Iterator<Item = (&'a str, &'a str)> + Clone) -> Result<()> {
    ensure!(!name.is_empty() || !group, "o grupo precisa de um nome");
    ensure!(!name.is_empty(), "o status precisa de um nome");
    let kept = all.clone().any(|(i, n)| i == id && n == name);
    let taken = !kept && all.any(|(i, n)| i != id && import::same(n, name));
    ensure!(!taken || !group, "já existe um grupo chamado {name}");
    ensure!(!taken, "já existe um status chamado {name}");
    Ok(())
}

impl App {
    pub fn save_group(&self, mut g: Group) -> Result<Group> {
        g.name = g.name.trim().to_string();
        let all = self.store.groups()?;
        free_name(true, &g.id, &g.name, all.iter().map(|x| (x.id.as_str(), x.name.as_str())))?;
        if g.id.is_empty() {
            g.id = new_id();
        }
        self.store.save_group(&g)?;
        self.emit("profiles", json!({}));
        Ok(g)
    }

    pub fn delete_group(&self, id: &str) -> Result<()> {
        self.store.delete_group(id)?;
        self.emit("profiles", json!({}));
        Ok(())
    }

    pub fn save_status(&self, mut s: Status) -> Result<Status> {
        s.name = s.name.trim().to_string();
        let all = self.store.statuses()?;
        free_name(false, &s.id, &s.name, all.iter().map(|x| (x.id.as_str(), x.name.as_str())))?;
        if s.id.is_empty() {
            s.id = new_id();
            s.position = all.iter().map(|x| x.position).max().unwrap_or(0) + 1;
        }
        self.store.save_status(&s)?;
        self.emit("profiles", json!({}));
        Ok(s)
    }

    pub fn delete_status(&self, id: &str) -> Result<()> {
        self.store.delete_status(id)?;
        self.emit("profiles", json!({}));
        Ok(())
    }

    /// Um proxy por linha. Um erro em qualquer uma não grava nenhuma.
    /// Uma lista com um proxy por linha, ou uma configuração WireGuard inteira.
    pub fn import_proxies(&self, lines: &str) -> Result<Vec<Proxy>> {
        let mut parsed = vec![];
        if lines.to_lowercase().contains("[interface]") {
            parsed.push(proxy::from_wireguard(lines, "")?);
        } else {
            for (i, line) in lines.lines().enumerate().filter(|(_, l)| !l.trim().is_empty()) {
                parsed.push(proxy::parse_line(line).with_context(|| t!("linha {} da lista", i + 1))?);
            }
        }
        self.add_proxies(parsed)
    }

    /// Arquivos `.conf` do WireGuard; o nome do arquivo vira o nome do proxy.
    pub fn import_wireguard(&self, paths: &[PathBuf]) -> Result<Vec<Proxy>> {
        let read = |path: &PathBuf| {
            let name = path.file_stem().unwrap_or_default().to_string_lossy();
            proxy::from_wireguard(&sheet::read_text(path)?, &name).with_context(|| name.into_owned())
        };
        self.add_proxies(paths.iter().map(read).collect::<Result<_>>()?)
    }

    /// Um proxy que já está na lista não ganha uma cópia: volta o que já existe.
    fn add_proxies(&self, list: Vec<Proxy>) -> Result<Vec<Proxy>> {
        let known = self.store.proxies()?;
        let (mut out, mut new) = (vec![], Vec::<Proxy>::new());
        for p in list {
            let same = |x: &&Proxy| x.same_exit(&p) && (p.change_url.is_empty() || x.change_url == p.change_url);
            if new.iter().any(|x| same(&x)) {
                continue;
            }
            match known.iter().find(same) {
                Some(x) if out.iter().any(|o: &Proxy| o.id == x.id) => {}
                Some(x) => out.push(x.clone()),
                None => {
                    out.push(p.clone());
                    new.push(p);
                }
            }
        }
        self.store.save_proxies(&new)?;
        self.emit("proxies", json!({}));
        Ok(out)
    }

    pub fn save_proxy(&self, mut p: Proxy) -> Result<()> {
        p.change_url = proxy::check_link(&p.change_url)?;
        if p.kind == ProxyKind::Wireguard {
            let read = proxy::from_wireguard(&p.password, &p.name)?;
            (p.name, p.host, p.port, p.password, p.username) = (read.name, read.host, read.port, read.password, String::new());
        }
        if p.id.is_empty() {
            p.id = new_id();
        }
        if self.store.proxies()?.iter().any(|x| x.id == p.id) {
            self.store.edit_proxy(&p.id.clone(), |old| {
                // O teste é do app e pode ter mudado com a tela aberta. Se o endereço ou a senha mudaram, ele não vale mais.
                p.last_check = old.last_check.take().filter(|_| old.same_exit(&p));
                *old = p;
                Ok(())
            })?;
        } else {
            self.store.save_proxy(&p)?;
        }
        self.emit("proxies", json!({}));
        Ok(())
    }

    pub fn delete_proxies(&self, ids: &[impl AsRef<str>]) -> Result<()> {
        self.store.delete_proxies(ids)?;
        self.emit("proxies", json!({}));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::Temp;

    /// A lista exata dos campos: um segredo novo no modelo não pode sair por aqui sem ninguém notar.
    #[test]
    fn a_api_nao_entrega_senhas_nem_chaves() {
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<std::collections::BTreeSet<_>>();
        let set = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<std::collections::BTreeSet<_>>();
        let secret = |n: u8| format!("segredo-{n}");
        let p = Profile {
            account: Account { username: "ana".into(), password: secret(1), totp: secret(2) }, lock: Some(Lock { salt: secret(3), key: secret(4) }), ..Default::default()
        };
        let http = Proxy { username: "bia".into(), password: secret(5), change_url: format!("http://x/{}", secret(6)), ..Default::default() };
        let tunnel = Proxy { kind: ProxyKind::Wireguard, password: format!("[Interface]\nPrivateKey = {}", secret(7)), ..Default::default() };
        let (open, plain) = (public_profile(&p), public_profile(&Profile::default()));
        let proxies = [public_proxy(&http), public_proxy(&tunnel)];
        for v in proxies.iter().chain([&open, &plain]) {
            assert!(!v.to_string().contains("segredo") && v.get("lock").is_none(), "{v}");
        }
        assert_eq!((&open["account"], &open["locked"]), (&json!({"username": "ana", "hasPassword": true, "hasTotp": true}), &json!(true)));
        assert_eq!((&plain["account"], &plain["locked"]), (&json!({"username": "", "hasPassword": false, "hasTotp": false}), &json!(false)));
        assert_eq!(proxies.each_ref().map(|v| v["canChangeIp"].clone()), [json!(true), json!(false)]);
        for v in &proxies {
            assert_eq!(keys(v), set(&["id", "name", "kind", "host", "port", "username", "lastCheck", "canChangeIp"]));
        }
    }

    /// Com o país do endereço de antes, o perfil abriria com o fuso e o idioma errados.
    #[test]
    fn o_teste_do_proxy_so_vale_para_o_mesmo_endereco() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let app = App::new(&dir).unwrap();
        let checked = |country: &str| Some(ProxyCheck { ok: true, country_code: country.into(), ..Default::default() });
        let base = Proxy { id: "px".into(), name: "Casa".into(), host: "h".into(), port: 1, username: "u".into(), password: "s".into(), ..Default::default() };
        // A tela e a API mandam o proxy inteiro, com um teste velho, nenhum ou um inventado.
        let country = |change: &dyn Fn(&mut Proxy)| {
            app.store.save_proxy(&Proxy { last_check: checked("BR"), ..base.clone() }).unwrap();
            let mut p = base.clone();
            change(&mut p);
            app.save_proxy(p).unwrap();
            app.store.proxy("px").unwrap().last_check.map(|c| c.country_code)
        };
        let br = Some("BR".to_string());
        assert_eq!([country(&|p| p.name = "Outro nome".into()), country(&|p| p.last_check = checked("US"))], [br.clone(), br]);
        let changes: [&dyn Fn(&mut Proxy); 5] = [&|p| p.host = "h2".into(), &|p| p.port = 2, &|p| p.username = "u2".into(), &|p| p.password = "s2".into(), &|p| p.kind = ProxyKind::Socks5];
        assert_eq!(changes.map(country), [const { None }; 5]);
        app.save_proxy(Proxy { id: "novo".into(), ..base.clone() }).unwrap();
        assert!(app.store.proxy("novo").is_ok() && app.store.proxies().unwrap().len() == 2);
    }
}
