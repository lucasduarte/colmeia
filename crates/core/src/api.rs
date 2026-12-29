//! API HTTP em 127.0.0.1 para controlar os perfis por Puppeteer, Playwright, Selenium ou scripts.
//! O servidor MCP, para assistentes de IA, atende na mesma porta com um token só dele.

use crate::{
    app::{App, OpenWith},
    automation::RunBy,
    cookies,
    layout::Arrange,
    mcp,
    model::*,
    records::{public_profile, public_proxy},
    store::status_named, ensure, t,
};
use anyhow::{Context, Result};
use axum::{
    extract::{Path, Query, Request, State},
    http::{header, HeaderMap, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::sync::Arc;

type Shared = State<Arc<App>>;

struct ApiError(anyhow::Error);
impl<E: Into<anyhow::Error>> From<E> for ApiError {
    fn from(e: E) -> Self {
        Self(e.into())
    }
}
impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (StatusCode::BAD_REQUEST, Json(json!({"error": crate::plain::reason(&self.0)}))).into_response()
    }
}
type Reply = Result<Json<Value>, ApiError>;

fn ok() -> Reply {
    Ok(Json(json!({"ok": true})))
}

pub async fn serve(app: Arc<App>, s: Settings) -> Result<tokio::task::JoinHandle<()>> {
    let port = s.api_port;
    let listener = tokio::net::TcpListener::bind(("127.0.0.1", port)).await.with_context(|| t!("a porta {port} está em uso ou reservada pelo Windows; escolha outra para a API"))?;
    let router = router(app, &s)?;
    Ok(tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    }))
}

/// O que está ligado nos ajustes, cada parte com o token dela.
fn router(app: Arc<App>, s: &Settings) -> Result<Router> {
    let mut all = Router::new();
    if s.api_enabled {
        all = all.merge(guard(rest(), &s.api_token)?);
    }
    if s.mcp_enabled {
        // Quem não é POST recebe 405, como o protocolo pede para servidores sem canal próprio.
        all = all.merge(guard(Router::new().route("/mcp", post(mcp::handle)), &s.mcp_token)?);
    }
    Ok(all.with_state(app))
}

pub(crate) fn guard<S: Clone + Send + Sync + 'static>(router: Router<S>, token: &str) -> Result<Router<S>> {
    ensure!(token.len() >= 32, "token da API ausente");
    let expected = Sha256::digest(format!("Bearer {token}"));
    Ok(router.route_layer(middleware::from_fn(move |req: Request, next: Next| async move {
        // Um site aberto num navegador qualquer do computador também alcança 127.0.0.1.
        if !local_origin(req.headers()) {
            return (StatusCode::FORBIDDEN, Json(json!({"error": t!("origem recusada")}))).into_response();
        }
        // Compara resumos, não textos: o tempo de resposta não revela nada do token.
        let given = req.headers().get(header::AUTHORIZATION).map(|v| Sha256::digest(v.as_bytes()));
        if given == Some(expected) {
            next.run(req).await
        } else {
            (StatusCode::UNAUTHORIZED, Json(json!({"error": t!("envie o cabeçalho Authorization: Bearer <token>")}))).into_response()
        }
    })))
}

fn local_origin(h: &HeaderMap) -> bool {
    let Some(origin) = h.get(header::ORIGIN) else { return true };
    let host = origin.to_str().ok().and_then(|o| url::Url::parse(o).ok()).and_then(|u| u.host_str().map(String::from));
    host.is_some_and(|h| ["127.0.0.1", "localhost", "[::1]"].contains(&h.as_str()))
}

fn rest() -> Router<Arc<App>> {
    Router::new()
        .route("/status", get(|| async { Json(json!({"ok": true, "version": env!("CARGO_PKG_VERSION")})) }))
        .route("/profiles", get(list).post(create))
        .route("/profiles/open", post(open_many))
        .route("/profiles/close", post(close_many))
        .route("/profiles/{id}", get(one).patch(patch).delete(trash))
        .route("/profiles/{id}/open", post(open))
        .route("/profiles/{id}/close", post(close))
        .route("/profiles/{id}/cookies", get(read_cookies).post(write_cookies))
        .route("/profiles/{id}/navigate", post(navigate))
        .route("/groups", get(|State(app): Shared| async move { answer(app.store.groups()) }).post(|State(app): Shared, Json(g): Json<Group>| async move { answer(app.save_group(g)) }))
        .route("/groups/{id}", delete(|State(app): Shared, Path(id): Path<String>| async move { erase(&app, |a| a.delete_group(&id)) }))
        .route("/statuses", get(|State(app): Shared| async move { answer(app.store.statuses()) }).post(|State(app): Shared, Json(s): Json<Status>| async move { answer(app.save_status(s)) }))
        .route("/statuses/{id}", delete(|State(app): Shared, Path(id): Path<String>| async move { erase(&app, |a| a.delete_status(&id)) }))
        .route("/proxies", get(proxies).post(add_proxies))
        .route("/proxies/{id}", delete(|State(app): Shared, Path(id): Path<String>| async move { erase(&app, |a| a.delete_proxies(&[id])) }))
        .route("/proxies/{id}/check", post(check_proxy))
        .route("/proxies/{id}/change-ip", post(|State(app): Shared, Path(id): Path<String>| async move { answer(app.change_ip(&id).await.map(|p| p.last_check)) }))
        .route("/running", get(|State(app): Shared| async move { Json(json!(app.running())) }))
        .route("/windows/arrange", post(arrange))
        .route("/windows/hide", post(hide))
        .route("/sync", get(|State(app): Shared| async move { Json(json!(app.sync_status().await)) }).post(sync).delete(|State(app): Shared| async move { app.stop_sync().await; ok() }))
        .route("/sync/pause", post(|State(app): Shared| async move { Json(json!({"paused": app.pause_sync(None).await})) }))
        .route("/scripts", get(|State(app): Shared| async move { answer(app.store.scripts()) }))
        .route("/scripts/{id}/run", post(run))
        .route("/runs", get(|State(app): Shared| async move { Json(json!(app.runs())) }))
        .route("/runs/{id}", get(|State(app): Shared, Path(id): Path<String>| async move { answer(app.runs().into_iter().find(|r| r.id == id).context(t!("execução não encontrada"))) }))
        .route("/runs/{id}/cancel", post(cancel))
        .route("/usage", get(usage))
}

fn answer<T: serde::Serialize>(r: Result<T>) -> Reply {
    Ok(Json(json!(r?)))
}

/// Apagar pela API depende de uma permissão à parte nas configurações.
fn may_delete(app: &App) -> Result<()> {
    ensure!(app.store.settings()?.remote_delete, "apagar pela API está desligado em API e ajustes");
    Ok(())
}

fn erase(app: &App, what: impl FnOnce(&App) -> Result<()>) -> Reply {
    may_delete(app)?;
    what(app)?;
    ok()
}

// Perfis ---------------------------------------------------------------------

/// Filtros opcionais. Grupo e status aceitam o nome ou o id.
#[derive(Debug, Deserialize, Default)]
#[cfg_attr(test, derive(serde::Serialize))]
#[serde(default)]
pub struct Filters {
    pub query: String,
    pub group: String,
    pub status: String,
    pub tag: String,
    pub open: Option<bool>,
}

pub fn find_profiles(app: &App, f: &Filters) -> Result<Vec<Profile>> {
    let (groups, statuses) = (app.store.groups()?, app.store.statuses()?);
    let low = |s: &str| s.trim().to_lowercase();
    let group = groups.iter().find(|g| g.id == f.group || low(&g.name) == low(&f.group)).map(|g| &g.id);
    let status = statuses.iter().find(|s| s.id == f.status).or_else(|| status_named(&statuses, &f.status)).map(|s| &s.id);
    ensure!(f.group.is_empty() || group.is_some(), "grupo não encontrado: {}", f.group);
    ensure!(f.status.is_empty() || status.is_some(), "status não encontrado: {}", f.status);
    let mut all = app.store.profiles()?;
    all.retain(|p| {
        (group.is_none() || p.group_id.as_ref() == group)
            && (status.is_none() || p.status_id.as_ref() == status)
            && (f.tag.is_empty() || p.tags.iter().any(|t| low(t) == low(&f.tag)))
            && (f.query.is_empty() || low(&format!("{} {}", p.name, p.notes)).contains(&low(&f.query)))
            && f.open.is_none_or(|open| app.session(&p.id).is_some() == open)
    });
    Ok(all)
}

async fn list(State(app): Shared, Query(f): Query<Filters>) -> Reply {
    Ok(Json(find_profiles(&app, &f)?.iter().map(public_profile).collect()))
}

async fn one(State(app): Shared, Path(id): Path<String>) -> Reply {
    Ok(Json(public_profile(&app.store.profile(&id)?)))
}

#[derive(Deserialize)]
struct Create {
    #[serde(default)]
    profile: Profile,
    #[serde(default = "single")]
    count: usize,
}
fn single() -> usize {
    1
}

async fn create(State(app): Shared, Json(b): Json<Create>) -> Reply {
    Ok(Json(app.create_profiles(b.profile, b.count)?.iter().map(public_profile).collect()))
}

async fn patch(State(app): Shared, Path(id): Path<String>, Json(mut b): Json<Map<String, Value>>) -> Reply {
    // A leitura mostra estes dois no lugar da senha e da chave de 2FA, e eles podem voltar junto.
    if let Some(account) = b.get_mut("account").and_then(Value::as_object_mut) {
        account.retain(|k, _| !["hasPassword", "hasTotp"].contains(&k.as_str()));
    }
    // Com esta opção, fechar o perfil apaga os dados ou ele inteiro, sem passar pela lixeira.
    if b.get("cleanup").is_some_and(|c| c != "keep") {
        may_delete(&app)?;
    }
    app.patch_profiles(std::slice::from_ref(&id), &b)?;
    Ok(Json(public_profile(&app.store.profile(&id)?)))
}

async fn trash(State(app): Shared, Path(id): Path<String>) -> Reply {
    erase(&app, |a| a.trash(&[id], true))
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", default)]
struct OpenBody {
    accept_country: bool,
    headless: bool,
    light: bool,
    password: Option<String>,
    /// Só para abrir vários.
    profile_ids: Vec<String>,
    arrange: Option<Arrange>,
}

impl OpenBody {
    fn with(&self) -> OpenWith {
        OpenWith { accept_country: self.accept_country, headless: self.headless, light: self.light, password: self.password.clone(), bounds: None }
    }
}

async fn open(State(app): Shared, Path(id): Path<String>, b: Option<Json<OpenBody>>) -> Reply {
    let s = app.open(&id, b.map(|b| b.with()).unwrap_or_default()).await?;
    Ok(Json(json!({"profileId": id, "ws": s.ws_url, "debugPort": s.port, "pid": s.pid, "headless": s.headless})))
}

async fn open_many(State(app): Shared, Json(b): Json<OpenBody>) -> Reply {
    let with = b.with();
    answer(app.open_many(&b.profile_ids, b.arrange, with).await)
}

async fn close(State(app): Shared, Path(id): Path<String>) -> Reply {
    app.store.profile(&id)?;
    app.give_up(&[id]).await;
    ok()
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Ids {
    profile_ids: Vec<String>,
}

async fn close_many(State(app): Shared, Json(b): Json<Ids>) -> Reply {
    app.give_up(&b.profile_ids).await;
    ok()
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Format {
    format: String,
}

async fn read_cookies(State(app): Shared, Path(id): Path<String>, Query(f): Query<Format>) -> Result<Response, ApiError> {
    let found = app.export_cookies(&id).await?;
    Ok(if f.format == "netscape" { cookies::to_netscape(&found).into_response() } else { Json(found).into_response() })
}

#[derive(Deserialize)]
struct CookiesBody {
    /// Lista em JSON, ou texto em qualquer formato que a tela aceita.
    cookies: Value,
    #[serde(default)]
    site: String,
}

async fn write_cookies(State(app): Shared, Path(id): Path<String>, Json(b): Json<CookiesBody>) -> Reply {
    let text = b.cookies.as_str().map(String::from).unwrap_or_else(|| b.cookies.to_string());
    Ok(Json(json!({"count": app.import_cookies(&id, &text, &b.site).await?})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NavigateBody {
    url: String,
    #[serde(default)]
    new_tab: bool,
}

async fn navigate(State(app): Shared, Path(id): Path<String>, Json(b): Json<NavigateBody>) -> Reply {
    app.session(&id).context(t!("o perfil não está aberto"))?;
    app.navigate(&[id], &b.url, b.new_tab).await?;
    ok()
}

// Proxies --------------------------------------------------------------------

async fn proxies(State(app): Shared) -> Reply {
    Ok(Json(app.store.proxies()?.iter().map(public_proxy).collect()))
}

#[derive(Deserialize)]
struct Lines {
    /// Um proxy por linha, como na tela.
    lines: String,
}

async fn add_proxies(State(app): Shared, Json(b): Json<Lines>) -> Reply {
    Ok(Json(app.import_proxies(&b.lines)?.iter().map(public_proxy).collect()))
}

async fn check_proxy(State(app): Shared, Path(id): Path<String>) -> Reply {
    let p = app.store.proxy(&id)?;
    answer(app.check_proxy(p).await.map(|p| p.last_check))
}

// Janelas e roteiros ---------------------------------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArrangeBody {
    #[serde(default)]
    profile_ids: Vec<String>,
    #[serde(flatten)]
    arrange: Arrange,
}

async fn arrange(State(app): Shared, Json(b): Json<ArrangeBody>) -> Reply {
    let ids = if b.profile_ids.is_empty() { app.running().into_iter().map(|r| r.profile_id).collect() } else { b.profile_ids };
    Ok(Json(json!({"windows": app.arrange(&ids, &b.arrange).await?})))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct HideBody {
    #[serde(default)]
    profile_ids: Vec<String>,
    hidden: bool,
}

/// Sem perfis indicados, vale para todos, e corta o som.
async fn hide(State(app): Shared, Json(b): Json<HideBody>) -> Reply {
    if b.profile_ids.is_empty() {
        app.hide_all(b.hidden).await?;
    } else {
        app.hide_profiles(&b.profile_ids, b.hidden).await;
    }
    ok()
}

#[derive(Deserialize)]
struct SyncBody {
    master: String,
    followers: Vec<String>,
}

async fn sync(State(app): Shared, Json(b): Json<SyncBody>) -> Reply {
    app.start_sync(&b.master, &b.followers).await?;
    ok()
}

async fn run(State(app): Shared, Path(id): Path<String>, Json(b): Json<RunOptions>) -> Reply {
    Ok(Json(json!({"runId": app.run_script(&id, b, RunBy::Api)?})))
}

async fn cancel(State(app): Shared, Path(id): Path<String>) -> Reply {
    app.runs().iter().find(|r| r.id == id).context(t!("execução não encontrada"))?;
    app.cancel_run(&id);
    ok()
}

#[derive(Deserialize)]
struct Days {
    #[serde(default = "month")]
    days: u32,
}
fn month() -> u32 {
    30
}

async fn usage(State(app): Shared, Query(q): Query<Days>) -> Reply {
    answer(app.usage(q.days))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::app::Outcome;
    use std::{collections::BTreeSet, future::Future, path::PathBuf};

    const DOCS: &str = include_str!("../../../docs/api.md");
    const TOKEN: &str = "0123456789abcdef0123456789abcdef";
    const MCP_TOKEN: &str = "fedcba9876543210fedcba9876543210";

    pub(crate) struct Temp(pub PathBuf);
    impl Temp {
        pub(crate) fn new() -> Self {
            Self(std::env::temp_dir().join(format!("colmeia-{}", new_id())))
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    /// Nesta ordem o banco fecha antes de a pasta ser apagada.
    pub(crate) fn app() -> (Temp, Arc<App>) {
        let dir = Temp::new();
        let app = App::new(&dir.0).unwrap();
        (dir, app)
    }
    /// O runtime acaba antes de o teste largar a pasta, e com ele as tarefas que ainda seguram o app.
    pub(crate) fn block<T>(test: impl Future<Output = T>) -> T {
        tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap().block_on(test)
    }

    fn on() -> Settings {
        Settings { api_enabled: true, api_token: TOKEN.into(), mcp_enabled: true, mcp_token: MCP_TOKEN.into(), ..Default::default() }
    }

    /// A API de verdade, numa porta livre.
    struct Served {
        url: String,
        http: reqwest::Client,
    }
    impl Served {
        async fn new(app: &Arc<App>) -> Self {
            let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let (url, all) = (format!("http://{}", l.local_addr().unwrap()), router(app.clone(), &on()).unwrap());
            tokio::spawn(async move { axum::serve(l, all).await });
            Self { url, http: reqwest::Client::builder().no_proxy().build().unwrap() }
        }
        async fn send(&self, method: &str, path: &str, headers: &[(&str, String)], body: &Value) -> (u16, Value) {
            let mut r = self.http.request(method.parse().unwrap(), format!("{}{path}", self.url)).json(body);
            for (k, v) in headers {
                r = r.header(*k, v);
            }
            let r = r.send().await.unwrap();
            (r.status().as_u16(), r.json().await.unwrap_or_default())
        }
        async fn ask(&self, method: &str, path: &str, body: Value) -> (u16, Value) {
            self.send(method, path, &[("Authorization", format!("Bearer {TOKEN}"))], &body).await
        }
    }

    /// As linhas da tabela da documentação: método e caminho, e corpo.
    fn rows() -> impl Iterator<Item = (&'static str, &'static str)> {
        let table = DOCS.lines().skip_while(|l| !l.starts_with("| Method and path")).skip(2).take_while(|l| l.starts_with('|'));
        table.map(|l| l[1..].split_once('|').unwrap()).map(|(call, rest)| (call, rest.split('|').next().unwrap()))
    }
    fn codes(text: &str) -> impl Iterator<Item = &str> {
        text.split('`').skip(1).step_by(2)
    }

    fn documented() -> BTreeSet<(String, String)> {
        let mut out = BTreeSet::new();
        for (call, _) in rows() {
            // Em "`GET`, `POST` on `/a` and `/b`" os métodos se somam; um que venha depois de um caminho recomeça.
            let (mut methods, mut used) = (vec![], false);
            for word in codes(call).flat_map(str::split_whitespace) {
                if word.starts_with('/') {
                    out.extend(methods.iter().map(|m: &&str| (m.to_string(), word.split('?').next().unwrap().to_string())));
                    used = true;
                } else {
                    if std::mem::take(&mut used) {
                        methods.clear();
                    }
                    methods.push(word);
                }
            }
        }
        out
    }

    /// As rotas escritas neste arquivo, uma por linha.
    fn coded() -> BTreeSet<(String, String)> {
        let code = include_str!("api.rs").split("#[cfg(test)]").next().unwrap();
        let method = regex::Regex::new(r"\b(get|post|put|patch|delete)\(").unwrap();
        code.lines().filter_map(|l| l.split_once(".route(\"")?.1.split_once('"')).flat_map(|(path, rest)| method.captures_iter(rest).map(|m| (m[1].to_uppercase(), path.to_string()))).collect()
    }

    #[test]
    fn toda_rota_documentada_existe_e_pede_o_token_certo() {
        let (mut wanted, coded) = (documented(), coded());
        assert!(wanted.len() > 30 && wanted.contains(&("DELETE".into(), "/proxies/{id}".into())) && wanted.contains(&("GET".into(), "/sync".into())), "a tabela não foi lida: {wanted:?}");
        let (_dir, app) = app();
        block(async {
            let api = Served::new(&app).await;
            let bearer = |t: &str| ("Authorization", format!("Bearer {t}"));
            let site = || ("Origin", "https://site.com".to_string());
            for (method, path) in &wanted {
                let (path, body) = (path.replace("{id}", "x"), json!({}));
                for (headers, status) in [(vec![], 401), (vec![bearer(MCP_TOKEN)], 401), (vec![bearer(TOKEN), site()], 403)] {
                    assert_eq!(api.send(method, &path, &headers, &body).await.0, status, "{method} {path} {headers:?}");
                }
                let (status, got) = api.ask(method, &path, body).await;
                assert!(![401, 403, 404, 405].contains(&status), "{method} {path}: {status} {got}");
            }
            // O que não existe é mesmo recusado com os números de cima.
            assert_eq!((api.ask("GET", "/nada", json!({})).await.0, api.ask("DELETE", "/status", json!({})).await.0), (404, 405));
            let ping = json!({"jsonrpc": "2.0", "id": 1, "method": "ping"});
            for (headers, status) in [(vec![], 401), (vec![bearer(TOKEN)], 401), (vec![bearer(MCP_TOKEN), site()], 403), (vec![bearer(MCP_TOKEN)], 200)] {
                assert_eq!(api.send("POST", "/mcp", &headers, &ping).await.0, status, "/mcp {headers:?}");
            }
        });
        wanted.insert(("POST".into(), "/mcp".into()));
        assert!(coded == wanted, "sem documentação ou sem código: {:?}", coded.symmetric_difference(&wanted).collect::<Vec<_>>());

        for (api, mcp) in [("curto", MCP_TOKEN), (TOKEN, "curto"), ("", MCP_TOKEN)] {
            assert!(router(app.clone(), &Settings { api_token: api.into(), mcp_token: mcp.into(), ..on() }).is_err(), "{api:?} e {mcp:?} serviram de token");
        }
        let from = |origin: &str| local_origin(&HeaderMap::from_iter([(header::ORIGIN, origin.parse().unwrap())]));
        assert!(local_origin(&HeaderMap::new()) && ["http://localhost:3000", "http://127.0.0.1", "http://[::1]:8080"].iter().all(|o| from(o)));
        for bad in ["null", "http://localhost.evil.com", "http://127.0.0.1.evil.com", "http://localhost@evil.com", "chrome-extension://abc"] {
            assert!(!from(bad), "{bad}");
        }
    }

    /// Um PATCH que mandava limpar os dados ao fechar apagava tudo, com "Permitir apagar" desligado.
    #[test]
    fn sem_a_permissao_a_api_nao_apaga_nada() {
        let (_dir, app) = app();
        block(async {
            let api = Served::new(&app).await;
            let allow = |yes: bool| { app.store.edit_settings(|s| { s.remote_delete = yes; Ok(()) }).unwrap(); };
            let group = app.save_group(Group { name: "Lojas".into(), ..Default::default() }).unwrap().id;
            let (status, proxy) = (app.store.statuses().unwrap()[0].id.clone(), app.import_proxies("127.0.0.1:1").unwrap()[0].id.clone());
            let account = Account { username: "ana".into(), password: "segredo".into(), totp: "GEZDGNBV".into() };
            let made = Profile { name: "A".into(), group_id: Some(group.clone()), status_id: Some(status.clone()), account: account.clone(), ..Default::default() };
            let id = app.create_profiles(made, 1).unwrap().remove(0).id;
            let profile = format!("/profiles/{id}");
            let others = [format!("/groups/{group}"), format!("/statuses/{status}"), format!("/proxies/{proxy}")];
            let now = || app.store.profile(&id).unwrap();
            let there = || (app.store.groups().unwrap().len(), app.store.statuses().unwrap().len(), app.store.proxies().unwrap().len());

            allow(false);
            let before = (now(), there());
            for path in others.iter().chain([&profile]) {
                let (code, got) = api.ask("DELETE", path, json!({})).await;
                assert!(code == 400 && got["error"].as_str().unwrap().contains("apagar pela API está desligado"), "{path}: {code} {got}");
            }
            for body in [json!({"cleanup": "data"}), json!({"cleanup": "profile"}), json!({"notes": "x", "cleanup": "data"}), json!({"deletedAt": "2026-01-01T00:00:00Z"})] {
                assert_eq!(api.ask("PATCH", &profile, body.clone()).await.0, 400, "{body}");
            }
            assert!((now(), there()) == before, "algo mudou: {:?}", now());
            assert_eq!(api.ask("PATCH", &profile, json!({"cleanup": "keep", "notes": "ok"})).await.0, 200);
            assert_eq!(now().notes, "ok");

            // O que a leitura mostra no lugar da senha pode voltar junto.
            let (_, got) = api.ask("GET", &profile, json!({})).await;
            assert!(got["account"]["hasPassword"] == true && !got.to_string().contains("segredo"), "{got}");
            assert_eq!(api.ask("PATCH", &profile, json!({"account": got["account"]})).await.0, 200);
            assert!(now().account == account, "{:?}", now().account);

            allow(true);
            for wanted in [Cleanup::Data, Cleanup::Profile] {
                assert_eq!((api.ask("PATCH", &profile, json!({"cleanup": wanted})).await.0, now().cleanup), (200, wanted));
            }
            for path in others.iter().chain([&profile]) {
                assert_eq!(api.ask("DELETE", path, json!({})).await.0, 200, "{path}");
            }
            let (groups, statuses, proxies) = before.1;
            assert_eq!(there(), (groups - 1, statuses - 1, proxies - 1));
            assert!(now().deleted_at.is_some(), "o perfil não foi para a lixeira");
        });
    }

    /// Fechar alcançava só os abertos: os que esperavam a vez abriam em seguida.
    #[test]
    fn fechar_pela_api_cancela_a_fila() {
        let dir = Temp::new();
        let run = dir.0.join("results/2026-01-01_09-00-00_r1");
        std::fs::create_dir_all(&run).unwrap();
        std::fs::write(run.join("execucao.json"), r#"{"id": "r1"}"#).unwrap();
        let app = App::new(&dir.0).unwrap();
        block(async {
            app.store.edit_settings(|s| { s.mcp_access = Access::Write; Ok(()) }).unwrap();
            // Com um motor que não existe, quem não for cancelado falha de outro jeito, e nenhum navegador abre.
            let made = app.create_profiles(Profile { name: "F".into(), engine_id: Some("nenhum".into()), ..Default::default() }, 6).unwrap();
            let ids: Vec<String> = made.into_iter().map(|p| p.id).collect();
            let queue = || app.open_many(&ids, None, OpenWith::default());
            let gave_up = |all: Result<Vec<Outcome>>| all.unwrap().iter().map(|o| o.gave_up).collect::<Vec<_>>();
            let only = |n: usize| (0..6).map(|i| i == n).collect::<Vec<_>>();

            let (all, done) = tokio::join!(queue(), close_many(State(app.clone()), Json(Ids { profile_ids: ids.clone() })));
            assert!(done.is_ok() && gave_up(all) == [true; 6], "close_many");
            let (all, done) = tokio::join!(queue(), close(State(app.clone()), Path(ids[5].clone())));
            assert_eq!((done.is_ok(), gave_up(all)), (true, only(5)), "close");
            let call = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": "close_profile", "arguments": {"profileId": ids[4]}}});
            let (all, _) = tokio::join!(queue(), mcp::handle(State(app.clone()), HeaderMap::new(), call.to_string().into()));
            assert_eq!(gave_up(all), only(4), "close_profile");

            assert!(cancel(State(app.clone()), Path("r1".into())).await.is_ok() && app.runs()[0].cancelled);
            let unknown = cancel(State(app.clone()), Path("nada".into())).await;
            assert_eq!(unknown.err().map(|e| e.0.to_string()).as_deref(), Some("execução não encontrada"));
        });
    }

    #[test]
    fn as_opcoes_da_documentacao_chegam_ao_app() {
        /// O corpo de exemplo de uma chamada, como está escrito e como o app o lê.
        fn example<T: serde::de::DeserializeOwned>(call: &str) -> (Value, T) {
            let call = format!("`{call}`");
            let (_, body) = rows().find(|(calls, body)| calls.contains(&call) || body.contains(&call)).unwrap_or_else(|| panic!("{call} sumiu da documentação"));
            let sent = codes(body).find_map(|t| serde_json::from_str(t).ok().filter(Value::is_object)).unwrap_or_else(|| panic!("{call} sem exemplo"));
            (sent.clone(), serde_json::from_value(sent).unwrap_or_else(|e| panic!("{call}: {e}")))
        }
        let read = |v: Value| serde_json::from_value::<OpenBody>(v).unwrap();
        let keys = |v: &Value| v.as_object().unwrap().keys().cloned().collect::<Vec<_>>();

        let (sent, b) = example::<OpenBody>("POST /profiles/{id}/open");
        assert_eq!(keys(&sent), ["acceptCountry", "headless", "light", "password"], "confira aqui a opção nova");
        let b = b.with();
        assert_eq!((b.accept_country, b.headless, b.light, b.password.as_deref()), (true, true, true, Some("…")));
        assert_eq!(format!("{:?}", read(json!({})).with()), format!("{:?}", OpenWith::default()));

        // Os campos do exemplo, com valores que não são os de sempre: um que se perdesse voltaria com o padrão.
        let (mut sent, _) = example::<ArrangeBody>("POST /windows/arrange");
        let body = json!({"mode": "stack", "columns": 3, "gap": 11, "monitors": [1], "profileIds": ["a"]});
        sent["profileIds"] = json!([]);
        assert_eq!(keys(&sent), keys(&body));
        let b: ArrangeBody = serde_json::from_value(body.clone()).unwrap();
        let mut back = json!(b.arrange);
        back["profileIds"] = json!(b.profile_ids);
        assert_eq!(back, body);
        let (_, many) = example::<OpenBody>("POST /profiles/open");
        let arranged = read(json!({"profileIds": ["a", "b"], "arrange": body, "light": true}));
        assert!(many.profile_ids == ["…"] && arranged.profile_ids == ["a", "b"] && arranged.with().light && arranged.arrange.is_some_and(|a| a.columns == 3));

        let (sent, options) = example::<RunOptions>("POST /scripts/{id}/run");
        let (read, usual) = (json!(options), json!(RunOptions::default()));
        for (k, v) in sent.as_object().unwrap() {
            assert!(read[k] == *v && usual[k] != *v, "{k}: {}", read[k]);
        }

        let (_, b) = example::<HideBody>("POST /windows/hide");
        assert!(b.hidden && b.profile_ids == ["…"]);
        // Lido sem reclamar, o primeiro esconderia todos os perfis no lugar de um.
        for wrong in [json!({"profileId": "x", "hidden": true}), json!({"profileIds": ["x"]}), json!({})] {
            assert!(serde_json::from_value::<HideBody>(wrong.clone()).is_err(), "{wrong}");
        }

        let (_, b) = example::<Create>("POST /profiles");
        assert_eq!((b.profile.name.as_str(), b.count), ("Shop", 3));
        assert_eq!(example::<Ids>("POST /profiles/close").1.profile_ids, ["…"]);
        let (_, b) = example::<NavigateBody>("POST /profiles/{id}/navigate");
        assert_eq!((b.url.as_str(), b.new_tab), ("site.com", true));
        let (_, b) = example::<CookiesBody>("POST /profiles/{id}/cookies");
        assert_eq!((b.cookies, b.site.as_str()), (json!("text"), "site.com"));
        assert_eq!(example::<Lines>("POST /proxies").1.lines, "host:port:user:password");
        let (_, b) = example::<SyncBody>("POST /sync");
        assert_eq!((b.master.as_str(), b.followers), ("…", vec!["…".to_string()]));
    }
}
