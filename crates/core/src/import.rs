//! Cria perfis em massa a partir de uma planilha ou de um texto com blocos `chave=valor`.

use crate::{app::App, cookies, engines, lang::{self, Lang}, model::*, proxy, session::{check_url, normalize_url}, sheet, store::status_named, vars, bail, ensure, t};
use anyhow::{Context, Result};
use serde::Serialize;
use serde_json::{json, Value};
use std::{collections::HashMap, path::Path};

const MAX: usize = 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Field {
    Name,
    Group,
    Status,
    Tags,
    Notes,
    Proxy,
    Cookies,
    Site,
    Urls,
    Engine,
    User,
    Password,
    Totp,
}

/// Aceita os títulos nas línguas do app, sem acentos e com `_` no lugar dos espaços, e os que outros gerenciadores exportam.
/// Em português, "Estado" costuma ser o do endereço, e uma coluna "E-mail" pode vir antes da do usuário.
fn field(column: &str, lang: Lang) -> Option<Field> {
    Some(match vars::key(column).replace([' ', '\'', '’'], "_").as_str() {
        "estado" | "e-mail" if lang == Lang::Pt => return None,
        "nome" | "perfil" | "name" | "profile" | "profile_name" | "title" | "nombre" | "nom" | "profil" | "nom_du_profil" | "profilname"
        | "название" | "имя" | "профиль" | "имя_профиля" | "название_профиля" | "名称" | "名字" | "配置文件" | "配置文件名称" | "环境名称" => Field::Name,
        "grupo" | "group" | "group_name" | "pasta" | "folder" | "carpeta" | "groupe" | "dossier" | "gruppe" | "ordner"
        | "группа" | "папка" | "分组" | "分组名称" | "群组" | "文件夹" => Field::Group,
        "status" | "situacao" | "estado" | "statut" | "etat" | "статус" | "состояние" | "状态" => Field::Status,
        "etiquetas" | "etiqueta" | "tags" | "tag" | "etiquettes" | "etiquette" | "schlagworter" | "schlagwort" | "метки" | "метка" | "теги" | "тег" | "标签" => Field::Tags,
        "notas" | "nota" | "observacoes" | "observacao" | "obs" | "notes" | "note" | "remark" | "observaciones" | "remarques" | "remarque"
        | "notizen" | "notiz" | "bemerkungen" | "bemerkung" | "заметки" | "заметка" | "примечания" | "примечание" | "备注" | "笔记" => Field::Notes,
        "proxy" | "прокси" | "代理" => Field::Proxy,
        "cookies" | "cookie" | "куки" => Field::Cookies,
        "site" | "dominio" | "domain" | "domain_name" | "platform" | "sitio" | "sitio_web" | "domaine" | "site_web" | "website" | "webseite"
        | "сайт" | "домен" | "网站" | "站点" | "域名" | "平台" => Field::Site,
        "paginas" | "pagina" | "url" | "urls" | "start_url" | "start_urls" | "tab_urls" | "pages" | "page" | "seiten" | "seite" | "startseiten"
        | "страницы" | "страница" | "页面" | "网页" | "网址" | "起始页面" => Field::Urls,
        "motor" | "navegador" | "browser" | "engine" | "moteur" | "navigateur" | "движок" | "браузер" | "内核" | "浏览器" => Field::Engine,
        "usuario" | "conta" | "login" | "email" | "e_mail" | "e-mail" | "user" | "username" | "account" | "cuenta" | "correo" | "identifiant" | "utilisateur"
        | "nom_d_utilisateur" | "compte" | "benutzername" | "benutzer" | "konto" | "логин" | "пользователь" | "имя_пользователя" | "аккаунт" | "почта"
        | "用户名" | "用户" | "账号" | "账户" | "邮箱" => Field::User,
        "senha" | "password" | "pass" | "contrasena" | "clave" | "mot_de_passe" | "mdp" | "passwort" | "kennwort" | "пароль" | "密码" => Field::Password,
        "2fa" | "chave2fa" | "chave_2fa" | "key2fa" | "2fa_key" | "totp" | "fakey" | "otp" | "clave2fa" | "clave_2fa" | "cle2fa" | "cle_2fa" | "2fa_schlussel" | "2fa-schlussel"
        | "ключ_2fa" | "2fa密钥" | "2fa_密钥" => Field::Totp,
        _ => return None,
    })
}

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Preview {
    pub count: usize,
    pub used: Vec<String>,
    /// Colunas que ninguém vai usar: melhor avisar antes de criar.
    pub ignored: Vec<String>,
    pub sample: Vec<Value>,
    pub new_groups: Vec<String>,
    pub new_statuses: Vec<String>,
    /// Problema e linha; nada é criado enquanto houver algum.
    pub problems: Vec<String>,
}

struct Plan {
    row: usize,
    profile: Profile,
    group: String,
    status: String,
    proxy: Option<Proxy>,
    cookies: Vec<Value>,
}

/// Blocos separados por linha em branco, com `chave=valor` em cada linha.
fn read_blocks(text: &str) -> Result<sheet::Sheet> {
    let mut out = sheet::Sheet::default();
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut open = false;
    for (i, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() {
            open = false;
            continue;
        }
        let (key, value) = line.split_once('=').with_context(|| t!("linha {}: escreva como chave=valor", i + 1))?;
        if !std::mem::replace(&mut open, true) {
            out.rows.push(sheet::Row { number: i + 1, cells: vec![] });
        }
        let next = at.len();
        let column = *at.entry(vars::key(key)).or_insert_with(|| {
            out.columns.push(key.trim().to_string());
            next
        });
        let row = out.rows.last_mut().context(t!("bloco vazio"))?;
        row.cells.resize(row.cells.len().max(column + 1), String::new());
        row.cells[column] = value.trim().to_string();
    }
    ensure!(!out.rows.is_empty(), "o arquivo está vazio");
    let width = out.columns.len();
    out.rows.iter_mut().for_each(|r| r.cells.resize(width, String::new()));
    Ok(out)
}

fn read(path: &Path) -> Result<sheet::Sheet> {
    let s = sheet::read(path)?;
    let text = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("txt"));
    // Em .txt a planilha vem com uma linha por texto; as linhas em branco sumiram, então relê.
    if text { read_blocks(&sheet::read_text(path)?) } else { Ok(s) }
}

impl App {
    fn plan_import(&self, path: &Path, template: &Profile) -> Result<(Preview, Vec<Plan>)> {
        let sheet = read(path)?;
        ensure!(sheet.rows.len() <= MAX, "no máximo {MAX} perfis por arquivo");
        let mut preview = Preview { count: sheet.rows.len(), ..Default::default() };
        let mut at: HashMap<Field, usize> = HashMap::new();
        for (i, c) in sheet.columns.iter().enumerate() {
            match field(c, lang::current()) {
                Some(f) if !at.contains_key(&f) => {
                    at.insert(f, i);
                    preview.used.push(c.clone());
                }
                _ => preview.ignored.push(c.clone()),
            }
        }
        ensure!(!at.is_empty(), "nenhuma coluna reconhecida; use títulos como nome, grupo, proxy e cookies");
        let (groups, statuses, engines) = (self.store.groups()?, self.store.statuses()?, engines::list(&self.store)?);
        let mut plans = vec![];
        for row in &sheet.rows {
            let get = |f: Field| at.get(&f).and_then(|i| row.cells.get(*i)).map(|c| c.trim()).unwrap_or("");
            let made = (|| -> Result<Plan> {
                let mut p = Profile { name: get(Field::Name).to_string(), ..template.clone() };
                let list = |f: Field| get(f).split([',', ';', '|', '\n', '，', '、', '；']).map(|t| t.trim().to_string()).filter(|t| !t.is_empty()).collect::<Vec<_>>();
                if !get(Field::Tags).is_empty() {
                    p.tags = list(Field::Tags);
                }
                if !get(Field::Notes).is_empty() {
                    p.notes = get(Field::Notes).into();
                }
                if !get(Field::Urls).is_empty() {
                    p.start_urls = get(Field::Urls).split_whitespace().flat_map(|t| t.split([';', '|'])).map(normalize_url).filter(|u| !u.is_empty()).collect();
                    p.start_urls.iter().try_for_each(|u| check_url(u)).context(t!("páginas"))?;
                }
                for (f, slot) in [(Field::User, &mut p.account.username), (Field::Password, &mut p.account.password), (Field::Totp, &mut p.account.totp)] {
                    if !get(f).is_empty() {
                        *slot = get(f).into();
                    }
                }
                if !p.account.totp.is_empty() {
                    vars::totp(&p.account.totp, 0).context(t!("chave 2FA inválida"))?;
                }
                let engine = get(Field::Engine);
                if !engine.is_empty() {
                    let found = engines.iter().find(|e| e.name.eq_ignore_ascii_case(engine) || json!(e.kind).as_str().is_some_and(|k| k.eq_ignore_ascii_case(engine)));
                    p.engine_id = Some(found.with_context(|| t!("motor não instalado: {engine}"))?.id.clone());
                }
                let proxy = match get(Field::Proxy) {
                    "" => None,
                    line => Some(proxy::parse_line(line).context(t!("proxy"))?),
                };
                let cookies = match get(Field::Cookies) {
                    "" => vec![],
                    text => cookies::parse(text, get(Field::Site)).context(t!("cookies"))?,
                };
                Ok(Plan { row: row.number, profile: p, group: get(Field::Group).into(), status: get(Field::Status).into(), proxy, cookies })
            })();
            match made {
                Ok(p) => plans.push(p),
                Err(e) => preview.problems.push(t!("linha {}: {e:#}", row.number)),
            }
        }
        let missing = |wanted: &dyn Fn(&Plan) -> &str, have: Vec<&str>| {
            let mut new: Vec<String> = vec![];
            for name in plans.iter().map(wanted).filter(|n| !n.is_empty()) {
                if !have.iter().any(|h| same(h, name)) && !new.iter().any(|h| same(h, name)) {
                    new.push(name.to_string());
                }
            }
            new
        };
        preview.new_groups = missing(&|p| &p.group, groups.iter().map(|g| g.name.as_str()).collect());
        preview.new_statuses = missing(&|p| &p.status, statuses.iter().map(|s| s.name.as_str()).collect());
        // Um status de fábrica escrito em outra língua é o mesmo.
        preview.new_statuses.retain(|n| status_named(&statuses, n).is_none());
        preview.sample = plans
            .iter()
            .take(5)
            .map(|p| json!({
                "name": p.profile.name, "group": p.group, "status": p.status, "tags": p.profile.tags, "proxy": p.proxy.as_ref().map(|x| &x.name),
                "cookies": p.cookies.len(), "username": p.profile.account.username, "hasPassword": !p.profile.account.password.is_empty(),
            }))
            .collect();
        Ok((preview, plans))
    }

    pub fn preview_import(&self, path: &Path, template: &Profile) -> Result<Preview> {
        Ok(self.plan_import(path, template)?.0)
    }

    /// Cria tudo ou nada: com qualquer linha errada, nenhum perfil nasce.
    pub async fn import_profiles(&self, path: &Path, template: &Profile) -> Result<Vec<Profile>> {
        let (preview, plans) = self.plan_import(path, template)?;
        if !preview.problems.is_empty() {
            bail!("corrija a planilha antes: {}", preview.problems.join(lang::semicolon()));
        }
        let _guard = self.data.try_read().with_context(crate::app::moving)?;
        // Antes de criar qualquer coisa: com o disco desligado, só uma parte da planilha entraria.
        if plans.iter().any(|p| !p.cookies.is_empty()) {
            self.store.usable()?;
        }
        let mut groups = self.store.groups()?;
        for name in preview.new_groups {
            groups.push(self.save_group(Group { name, ..Default::default() })?);
        }
        let mut statuses = self.store.statuses()?;
        for name in preview.new_statuses {
            statuses.push(self.save_status(Status { name, color: "#8a93a5".into(), ..Default::default() })?);
        }
        let mut proxies = self.store.proxies()?;
        let mut made = vec![];
        for mut plan in plans {
            let p = &mut plan.profile;
            if let Some(g) = groups.iter().find(|g| same(&g.name, &plan.group)) {
                p.group_id = Some(g.id.clone());
            }
            if let Some(s) = status_named(&statuses, &plan.status) {
                p.status_id = Some(s.id.clone());
            }
            if let Some(new) = plan.proxy {
                // Vários perfis com o mesmo proxy, ou um já cadastrado, não criam cópias.
                let known = proxies.iter().find(|x| x.same_exit(&new)).map(|x| x.id.clone());
                p.proxy_id = Some(match known {
                    Some(id) => id,
                    None => {
                        self.store.save_proxy(&new)?;
                        proxies.push(new);
                        proxies.last().context(t!("proxy"))?.id.clone()
                    }
                });
            }
            let mut new = self.create_profiles(plan.profile, 1).with_context(|| t!("linha {}", plan.row))?.remove(0);
            if !plan.cookies.is_empty() {
                cookies::write(&self.store.profile_dir(&new.id).join("cookies.bin"), &plan.cookies)?;
                new.restore_cookies = true;
                self.store.save_profile(&new)?;
            }
            made.push(new);
        }
        self.emit("proxies", json!({}));
        self.emit("profiles", json!({}));
        Ok(made)
    }
}

pub(crate) fn same(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// Os títulos da planilha de exemplo, os mesmos que a tela de importar lista. Todos precisam estar em `field`.
fn titles(lang: Lang) -> [&'static str; 13] {
    match lang {
        Lang::Pt => ["nome", "grupo", "status", "etiquetas", "proxy", "cookies", "site", "paginas", "motor", "usuario", "senha", "2fa", "notas"],
        Lang::En => ["name", "group", "status", "tags", "proxy", "cookies", "site", "url", "engine", "username", "password", "2fa", "notes"],
        Lang::Es => ["nombre", "grupo", "estado", "etiquetas", "proxy", "cookies", "sitio", "páginas", "motor", "usuario", "contraseña", "2fa", "notas"],
        Lang::Fr => ["nom", "groupe", "statut", "étiquettes", "proxy", "cookies", "site", "pages", "moteur", "identifiant", "mot de passe", "2fa", "notes"],
        Lang::De => ["Name", "Gruppe", "Status", "Schlagwörter", "Proxy", "Cookies", "Website", "Seiten", "Engine", "Benutzername", "Passwort", "2FA", "Notizen"],
        Lang::Ru => ["название", "группа", "статус", "метки", "прокси", "cookie", "сайт", "страницы", "движок", "логин", "пароль", "2fa", "заметки"],
        Lang::Zh => ["名称", "分组", "状态", "标签", "代理", "cookie", "网站", "页面", "内核", "用户名", "密码", "2fa", "备注"],
    }
}

/// Planilha de exemplo, com as colunas aceitas.
pub fn write_model(path: &Path) -> Result<()> {
    let head = titles(lang::current());
    let example = [
        t!("Loja 1"), t!("Lojas"), t!("Ativo"), t!("br, principal"), t!("http://usuario:senha@1.2.3.4:8080"), String::new(), t!("loja.com"), t!("https://loja.com"),
        String::new(), t!("contato@loja.com"), String::new(), String::new(), t!("Apague esta linha"),
    ];
    let mut book = rust_xlsxwriter::Workbook::new();
    let page = book.add_worksheet();
    let bold = rust_xlsxwriter::Format::new().set_bold();
    for (i, (h, e)) in head.iter().zip(example).enumerate() {
        page.write_string_with_format(0, i as u16, *h, &bold)?;
        page.write_string(1, i as u16, e)?;
        page.set_column_width(i as u16, if i == 4 { 38.0 } else { 18.0 })?;
    }
    book.save(path).context(t!("não foi possível gravar a planilha de exemplo; ela está aberta no Excel?"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::tests::Temp;

    #[test]
    fn os_titulos_do_exemplo_sao_aceitos_em_toda_lingua() {
        let all = [
            Field::Name, Field::Group, Field::Status, Field::Tags, Field::Proxy, Field::Cookies, Field::Site, Field::Urls, Field::Engine, Field::User, Field::Password,
            Field::Totp, Field::Notes,
        ];
        for l in lang::ALL {
            assert_eq!(titles(l).map(|t| field(t, l)), all.map(Some), "{l:?}");
        }
        assert_eq!(["E-mail", "Nom d’utilisateur", "MOT DE PASSE", "Chave 2FA", "Cor"].map(|t| field(t, Lang::Fr)), [Some(Field::User), Some(Field::User), Some(Field::Password), Some(Field::Totp), None]);
        assert_eq!(["E-mail", "Estado", "email", "Situação"].map(|t| field(t, Lang::Pt)), [None, None, Some(Field::User), Some(Field::Status)]);
    }

    #[tokio::test]
    async fn planilha_vira_perfis() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let app = App::new(&dir.join("dados")).unwrap();
        let csv = dir.join("p.csv");
        let write = |text: &str| std::fs::write(&csv, text).unwrap();
        write("Nome;Grupo;Status;Tags;Proxy;Cookies;Site;Senha;Conta;Cor\nA;Novo;ativo;x, y;1.2.3.4:80:u:p;sid=1;loja.com;s3;ana;azul\nB;novo;;;http://u:p@1.2.3.4:80;;;;;\n");
        let seen = app.preview_import(&csv, &Profile::default()).unwrap();
        assert_eq!((seen.count, &seen.ignored[..], &seen.new_groups[..]), (2, &["Cor".to_string()][..], &["Novo".to_string()][..]));
        assert!(seen.new_statuses.is_empty() && seen.problems.is_empty() && !json!(seen.sample).to_string().contains("s3"));
        assert!(app.store.profiles().unwrap().is_empty() && app.store.groups().unwrap().is_empty(), "a prévia não grava nada");

        let made = app.import_profiles(&csv, &Profile { mute: true, ..Default::default() }).await.unwrap();
        let a = app.store.profile(&made[0].id).unwrap();
        assert!(a.tags == ["x", "y"] && a.mute && a.restore_cookies && a.account.password == "s3" && a.status_id.is_some());
        assert_eq!((made[0].proxy_id.clone(), made[0].group_id.clone()), (made[1].proxy_id.clone(), made[1].group_id.clone()));
        assert_eq!((app.store.proxies().unwrap().len(), app.store.groups().unwrap().len()), (1, 1), "o proxy repetido não é copiado");
        assert_eq!(app.export_cookies(&a.id).await.unwrap().len(), 1);

        write("名称;标签;代理\nZ;主号，备用、新；旧;1.2.3.4:80:u:p\n");
        assert_eq!(app.preview_import(&csv, &Profile::default()).unwrap().sample[0]["tags"], json!(["主号", "备用", "新", "旧"]));

        write("nome,proxy\nC,1.2.3.4:80\nD,sem-porta\n");
        assert!(app.import_profiles(&csv, &Profile::default()).await.unwrap_err().to_string().contains("linha 3"));
        write("nome,grupo,proxy,paginas\nC,Outro,5.6.7.8:80,loja.com\nD,Outro,,http://\n");
        let seen = app.preview_import(&csv, &Profile::default()).unwrap();
        assert!(seen.problems.len() == 1 && seen.problems[0].contains("linha 3"), "{:?}", seen.problems);
        assert!(app.import_profiles(&csv, &Profile::default()).await.is_err());
        let made = (app.store.profiles().unwrap().len(), app.store.groups().unwrap().len(), app.store.proxies().unwrap().len());
        assert_eq!(made, (2, 1, 1), "uma linha errada não deixa metade criada");
        write("cor,tamanho\n1,2\n");
        assert!(app.preview_import(&csv, &Profile::default()).is_err());

        let txt = dir.join("p.txt");
        std::fs::write(&txt, "name=T1\naccount=bia\n\n\nname=T2\npassword=a=b\nremark=oi\n").unwrap();
        let made = app.import_profiles(&txt, &Profile::default()).await.unwrap();
        assert!(made.len() == 2 && made[0].account.username == "bia" && made[1].account.password == "a=b" && made[1].notes == "oi");

        let model = dir.join("modelo.xlsx");
        write_model(&model).unwrap();
        let seen = app.preview_import(&model, &Profile::default()).unwrap();
        assert!(seen.ignored.is_empty() && seen.problems.is_empty(), "{seen:?}");
    }

    /// Grupos, proxies e os primeiros perfis eram criados antes de a falta do disco aparecer.
    #[tokio::test]
    async fn planilha_com_o_disco_desligado_nao_cria_nada() {
        let temp = Temp::new();
        let dir = temp.0.clone();
        let app = App::new(&dir.join("dados")).unwrap();
        let (csv, disk, away) = (dir.join("p.csv"), dir.join("disco"), dir.join("desligado"));
        std::fs::create_dir_all(&disk).unwrap();
        crate::place::change(&app.store, Some(&disk), false, |_, _| {}).unwrap();
        std::fs::write(&csv, "nome,grupo,proxy,cookies,site\nA,Lojas,1.2.3.4:80,,\nB,Lojas,5.6.7.8:80,sid=1,loja.com\n").unwrap();
        let made = || (app.store.all_profiles().unwrap().len(), app.store.groups().unwrap().len(), app.store.proxies().unwrap().len());
        std::fs::rename(&disk, &away).unwrap();
        let refused = app.import_profiles(&csv, &Profile::default()).await.expect_err("importou sem o disco");
        assert!(refused.to_string().contains("não está acessível"), "{refused:#}");
        assert_eq!(made(), (0, 0, 0));
        std::fs::rename(&away, &disk).unwrap();
        assert_eq!(app.import_profiles(&csv, &Profile::default()).await.unwrap().len(), 2);
        assert_eq!(made(), (2, 1, 2));
    }
}
