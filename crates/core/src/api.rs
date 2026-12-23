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
    let mut router = Router::new();
    if s.api_enabled {
        router = router.merge(guard(rest(), &s.api_token)?);
    }
    if s.mcp_enabled {
        // Quem não é POST recebe 405, como o protocolo pede para servidores sem canal próprio.
        router = router.merge(guard(Router::new().route("/mcp", post(mcp::handle)), &s.mcp_token)?);
    }
    let router = router.with_state(app);
    Ok(tokio::spawn(async move {
        let _ = axum::serve(listener, router).await;
    }))
}

fn guard(router: Router<Arc<App>>, token: &str) -> Result<Router<Arc<App>>> {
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
        .route("/proxies/{id}", delete(|State(app): Shared, Path(id): Path<String>| async move { erase(&app, |a| a.delete_proxy(&id)) }))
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
        .route("/runs/{id}/cancel", post(|State(app): Shared, Path(id): Path<String>| async move {
            app.runs().iter().find(|r| r.id == id).context(t!("execução não encontrada"))?;
            app.cancel_run(&id);
            ok()
        }))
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
