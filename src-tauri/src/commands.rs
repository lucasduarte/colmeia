//! Ponte fina entre a interface e o núcleo.

use colmeia_core::{app::{App, OpenWith, Outcome, Photo}, automation::{Run, RunBy}, backup::{BackupInfo, RestoreInfo, RestoreMode}, console, cookies, engines, extensions, fingerprint, firefox, games::{Placed, Tile}, import, lang::{self, Lang}, layout, links, model::*, place::Moved, recorder::Recording, session, sheet, sync::TextMode, t};
use serde_json::{json, Value};
use std::{path::Path, sync::Arc};
use tauri::{ipc::Invoke, State, WebviewWindow, Wry};
use tauri_plugin_opener::OpenerExt;

type Core<'a> = State<'a, Arc<App>>;
type Res<T> = Result<T, String>;

fn text(e: impl Into<anyhow::Error>) -> String {
    colmeia_core::plain::reason(&e.into())
}

/// A tela pergunta antes de montar qualquer texto.
#[tauri::command]
fn language() -> Lang {
    lang::current()
}
#[tauri::command]
fn load(app: Core) -> Res<Value> {
    let s = &app.store;
    let load = || -> anyhow::Result<Value> {
        // O motor leve não é uma escolha de perfil: a tela o mostra à parte.
        let (light, engines): (Vec<_>, Vec<_>) = engines::list(s)?.into_iter().partition(|e| e.kind == EngineKind::Light);
        Ok(json!({
            "profiles": s.all_profiles()?, "groups": s.groups()?, "statuses": s.statuses()?, "proxies": s.proxies()?, "extensions": s.extensions()?,
            "scripts": s.scripts()?, "schedules": s.schedules()?, "kits": s.kits()?, "engines": engines, "light": light.last(), "missingEngines": engines::missing(s)?.into_iter().map(|e| e.id).collect::<Vec<_>>(), "settings": s.settings()?, "dataDir": s.dir(), "profilesDir": s.profiles_dir(), "apiUp": app.is_api_up(), "profilesReady": s.ready().is_ok(), "ownProfilesDir": s.profiles_dir() == s.own_profiles_dir(),
        }))
    };
    load().map_err(text)
}

#[tauri::command]
async fn sessions(app: Core<'_>) -> Res<Value> {
    Ok(json!({
        "running": app.running(), "opening": app.opening(), "closing": app.closing(), "sync": app.sync_status().await,
        "alivePaused": app.alive_paused(), "links": app.links(), "games": app.games(), "solo": app.solo(), "hidden": app.is_hidden(), "tray": app.is_in_tray(),
    }))
}

#[tauri::command]
fn create_profiles(app: Core, template: Profile, count: usize) -> Res<Vec<Profile>> {
    app.create_profiles(template, count).map_err(text)
}
#[tauri::command]
fn recolor(app: Core, ids: Vec<String>) -> Res<()> {
    app.recolor(&ids).map_err(text)
}
/// As imagens de vários de uma vez: id, número do avatar e cor de cada um.
#[tauri::command]
fn avatars(who: Vec<(String, u32, String)>) -> Vec<String> {
    who.iter().map(|(id, avatar, color)| colmeia_core::avatar::image(id, *avatar, color)).collect()
}
#[tauri::command]
fn new_avatar(app: Core) -> Res<u32> {
    app.new_avatar().map_err(text)
}
#[tauri::command]
fn save_profile(app: Core, profile: Profile) -> Res<()> {
    app.save_profile(profile).map_err(text)
}
#[tauri::command]
fn renewed_fingerprint(fingerprint: Fingerprint) -> Fingerprint {
    fingerprint::renewed(&fingerprint)
}
#[tauri::command]
fn renew_identities(app: Core, ids: Vec<String>) -> Res<()> {
    app.renew_identities(&ids).map_err(text)
}
#[tauri::command]
fn patch_profiles(app: Core, ids: Vec<String>, patch: serde_json::Map<String, Value>) -> Res<()> {
    app.patch_profiles(&ids, &patch).map_err(text)
}
#[tauri::command]
fn assign_proxies(app: Core, ids: Vec<String>, proxy_ids: Vec<String>) -> Res<()> {
    app.assign_proxies(&ids, &proxy_ids).map_err(text)
}
#[tauri::command]
fn reorder(app: Core, ids: Vec<String>) -> Res<()> {
    app.reorder(&ids).map_err(text)
}
#[tauri::command]
fn trash(app: Core, ids: Vec<String>, deleted: bool) -> Res<()> {
    app.trash(&ids, deleted).map_err(text)
}
// Apagar um perfil grande demora: fora da linha da tela, para ela não congelar.
#[tauri::command(async)]
fn purge(app: Core, ids: Vec<String>) -> Res<()> {
    app.purge(&ids).map_err(text)
}
#[tauri::command]
async fn export_cookies(app: Core<'_>, id: String, netscape: bool) -> Res<String> {
    let found = app.export_cookies(&id).await.map_err(text)?;
    if netscape { Ok(cookies::to_netscape(&found)) } else { serde_json::to_string_pretty(&found).map_err(text) }
}
#[tauri::command]
async fn import_cookies(app: Core<'_>, id: String, content: String, site: String) -> Res<usize> {
    app.import_cookies(&id, &content, &site).await.map_err(text)
}

#[tauri::command]
fn save_group(app: Core, group: Group) -> Res<Group> {
    app.save_group(group).map_err(text)
}
#[tauri::command]
fn delete_group(app: Core, id: String) -> Res<()> {
    app.delete_group(&id).map_err(text)
}
#[tauri::command]
fn save_status(app: Core, status: Status) -> Res<Status> {
    app.save_status(status).map_err(text)
}
#[tauri::command]
fn delete_status(app: Core, id: String) -> Res<()> {
    app.delete_status(&id).map_err(text)
}
/// Conclui o lembrete ou, com `hours`, avisa de novo mais tarde.
#[tauri::command]
fn finish_reminder(app: Core, id: String, hours: Option<u32>) -> Res<()> {
    app.answer_reminder(&id, hours).map_err(text)
}
#[tauri::command]
async fn set_password(app: Core<'_>, id: String, current: Option<String>, new: Option<String>) -> Res<()> {
    app.set_password(&id, current, new).await.map_err(text)
}

#[tauri::command]
fn totp(secret: String) -> Res<String> {
    colmeia_core::vars::totp(&secret, std::time::UNIX_EPOCH.elapsed().map_err(text)?.as_secs()).map_err(text)
}

#[tauri::command]
fn preview_import(app: Core, path: String, template: Profile) -> Res<import::Preview> {
    app.preview_import(Path::new(&path), &template).map_err(text)
}
#[tauri::command]
async fn import_profiles(app: Core<'_>, path: String, template: Profile) -> Res<usize> {
    app.import_profiles(Path::new(&path), &template).await.map(|p| p.len()).map_err(text)
}
#[tauri::command]
fn save_import_model(path: String) -> Res<()> {
    import::write_model(Path::new(&path)).map_err(text)
}

#[tauri::command]
fn import_proxies(app: Core, lines: String) -> Res<Vec<Proxy>> {
    app.import_proxies(&lines).map_err(text)
}
#[tauri::command]
fn import_wireguard(app: Core, paths: Vec<std::path::PathBuf>) -> Res<Vec<Proxy>> {
    app.import_wireguard(&paths).map_err(text)
}
#[tauri::command]
fn save_proxy(app: Core, proxy: Proxy) -> Res<()> {
    app.save_proxy(proxy).map_err(text)
}
#[tauri::command]
fn delete_proxy(app: Core, id: String) -> Res<()> {
    app.delete_proxy(&id).map_err(text)
}
#[tauri::command]
async fn check_proxy(app: Core<'_>, id: String) -> Res<Proxy> {
    let p = app.store.proxy(&id).map_err(text)?;
    app.check_proxy(p).await.map_err(text)
}
#[tauri::command]
async fn change_ip(app: Core<'_>, id: String) -> Res<Proxy> {
    app.change_ip(&id).await.map_err(text)
}

#[tauri::command]
#[allow(clippy::too_many_arguments)]
async fn open_profiles(
    app: Core<'_>, ids: Vec<String>, arrange: Option<layout::Arrange>, accept_country: bool, headless: bool, light: bool, password: Option<String>, kit: Option<String>,
) -> Res<Vec<Outcome>> {
    let with = OpenWith { accept_country, headless, light, password, bounds: None };
    if !headless && !light {
        app.bring_back(&ids).await.map_err(text)?;
    }
    match kit {
        Some(kit) => app.open_kit(&kit, &ids, with).await,
        None => app.open_many(&ids, arrange, with).await,
    }
    .map_err(text)
}
#[tauri::command]
fn save_kit(app: Core, id: Option<String>, name: String, profiles: Vec<String>) -> Res<Kit> {
    app.save_kit(id.as_deref(), &name, &profiles).map_err(text)
}
#[tauri::command]
fn delete_kit(app: Core, id: String) -> Res<()> {
    app.delete_kit(&id).map_err(text)
}
#[tauri::command]
async fn mute_profiles(app: Core<'_>, ids: Vec<String>, muted: bool) -> Res<()> {
    app.mute_profiles(&ids, muted).await.map_err(text)
}
#[tauri::command]
async fn mute_tab(app: Core<'_>, id: String, target: String, muted: bool) -> Res<()> {
    app.mute_tab(&id, &target, muted).await.map_err(text)
}
#[tauri::command]
async fn solo_tab(app: Core<'_>, target: Option<String>) -> Res<()> {
    app.solo_tab(target.as_deref()).await.map_err(text)
}
/// Os assistentes de console, e o que cadastrar em qualquer outro para ele chegar ao app.
#[tauri::command]
fn assistants(app: Core) -> Res<Value> {
    let program = console::program().map_err(text)?;
    Ok(json!({"list": console::assistants(), "server": console::server(&program, app.store.dir(), &colmeia_core::usual_data_dir())}))
}
#[tauri::command]
async fn open_assistant(app: Core<'_>, id: String, request: String) -> Res<()> {
    app.change_settings(&json!({"mcpEnabled": true})).await.map_err(text)?;
    app.ensure_api().await.map_err(text)?;
    console::open(app.store.dir(), &id, &request).map_err(text)
}
#[tauri::command]
fn assistant_site(handle: tauri::AppHandle, id: String) -> Res<()> {
    let site = console::assistants().into_iter().find(|a| a.id == id).ok_or_else(|| t!("assistente desconhecido"))?.site;
    handle.opener().open_url(site, None::<&str>).map_err(text)
}
#[tauri::command]
async fn hide_all(app: Core<'_>, hidden: bool) -> Res<()> {
    app.hide_all(hidden).await.map_err(text)
}
#[tauri::command]
async fn hide_profiles(app: Core<'_>, ids: Vec<String>, hidden: bool) -> Res<()> {
    app.hide_profiles(&ids, hidden).await;
    Ok(())
}
#[tauri::command]
async fn close_profiles(app: Core<'_>, ids: Vec<String>) -> Res<()> {
    app.give_up(&ids).await;
    Ok(())
}
#[tauri::command]
async fn close_everything(app: Core<'_>) -> Res<()> {
    app.give_up_all().await;
    Ok(())
}
#[tauri::command]
async fn arrange(app: Core<'_>, ids: Vec<String>, options: layout::Arrange) -> Res<usize> {
    app.hide_all(false).await.map_err(text)?;
    app.arrange(&ids, &options).await.map_err(text)
}
/// Nada é capturado enquanto a pessoa não pode ver a tela do app.
#[tauri::command]
async fn photos(app: Core<'_>, window: WebviewWindow, targets: Option<Vec<String>>, width: u32) -> Res<Vec<Photo>> {
    let hidden = window.is_minimized().map_err(text)? || !window.is_visible().map_err(text)?;
    Ok(if hidden { vec![] } else { app.photos(targets.as_deref(), width.clamp(240, 1920)).await })
}
#[tauri::command]
async fn eco_tab(app: Core<'_>, id: String, target: String, limit: Option<u32>) -> Res<()> {
    app.eco_tab(&id, &target, limit).await.map_err(text)
}
#[tauri::command]
async fn show_page(app: Core<'_>, id: String, target: String) -> Res<()> {
    app.hide_all(false).await.map_err(text)?;
    app.show_page(&id, &target).await.map_err(text)
}
#[tauri::command]
async fn windows_action(app: Core<'_>, ids: Vec<String>, action: String) -> Res<()> {
    app.windows(&ids, &action).await.map_err(text)
}
#[tauri::command]
async fn navigate(app: Core<'_>, ids: Vec<String>, url: String, new_tab: bool) -> Res<()> {
    app.navigate(&ids, &url, new_tab).await.map_err(text)
}
#[tauri::command]
fn monitors() -> Vec<layout::Monitor> {
    layout::monitors()
}
#[tauri::command]
async fn start_sync(app: Core<'_>, master: String, followers: Vec<String>) -> Res<()> {
    app.hide_all(false).await.map_err(text)?;
    app.start_sync(&master, &followers).await.map_err(text)
}
#[tauri::command]
async fn stop_sync(app: Core<'_>) -> Res<()> {
    app.stop_sync().await;
    Ok(())
}
#[tauri::command]
async fn pause_sync(app: Core<'_>, paused: bool) -> Res<()> {
    app.pause_sync(Some(paused)).await;
    Ok(())
}
#[tauri::command]
async fn sync_member(app: Core<'_>, id: String, on: bool) -> Res<()> {
    app.sync_member(&id, on).await.map_err(text)
}
#[tauri::command]
async fn match_tabs(app: Core<'_>) -> Res<()> {
    app.match_tabs().await.map_err(text)
}
#[tauri::command]
async fn close_other_tabs(app: Core<'_>, ids: Vec<String>) -> Res<usize> {
    app.close_other_tabs(&ids).await.map_err(text)
}
#[tauri::command]
async fn type_in(app: Core<'_>, ids: Vec<String>, value: String, mode: TextMode, delay_ms: u64) -> Res<()> {
    app.type_in(&ids, &value, mode, delay_ms.min(2_000)).await.map_err(text)
}

#[tauri::command]
async fn start_recording(app: Core<'_>, id: String) -> Res<()> {
    app.start_recording(&id).await.map_err(text)
}
#[tauri::command]
async fn recording(app: Core<'_>) -> Res<Option<Recording>> {
    Ok(app.recording().await)
}
#[tauri::command]
async fn remove_recorded(app: Core<'_>, index: usize) -> Res<()> {
    app.remove_recorded(index).await;
    Ok(())
}
#[tauri::command]
async fn stop_recording(app: Core<'_>) -> Res<Option<Recording>> {
    Ok(app.stop_recording().await)
}

/// Abre no perfil escolhido um link que veio de outro programa. `always` cria a regra do site. O país novo e a senha são
/// perguntados como ao abrir o perfil pela lista.
#[tauri::command]
async fn open_link(app: Core<'_>, id: String, url: String, always: bool, accept_country: bool, password: Option<String>) -> Res<Outcome> {
    app.answer_link(&id, &url, always, OpenWith { accept_country, password, ..Default::default() }).await.map_err(text)
}
#[tauri::command]
fn dismiss_link(app: Core, url: String) {
    app.dismiss_link(&url);
}

#[tauri::command]
async fn usage(app: Core<'_>, days: u32) -> Res<Usage> {
    app.usage(days).map_err(text)
}
#[tauri::command]
async fn blocklist_info(app: Core<'_>) -> Res<Value> {
    app.blocklist_info().map_err(text)
}
#[tauri::command]
async fn update_blocklist(app: Core<'_>, file: Option<String>) -> Res<usize> {
    app.update_blocklist(file.as_deref().map(Path::new)).await.map_err(text)
}

#[tauri::command]
async fn add_extension(app: Core<'_>, source: String) -> Res<Extension> {
    let path = Path::new(&source);
    let ext = if path.is_absolute() && path.exists() {
        extensions::install_from_path(&app.store, path)
    } else {
        extensions::install_from_store(&app.store, &source, &engine_version(&app)).await
    };
    app.emit("extensions", json!({}));
    ext.map_err(text)
}
/// A loja entrega a versão da extensão compatível com o navegador informado.
fn engine_version(app: &App) -> String {
    engines::list(&app.store).ok().into_iter().flatten().find(|e| !matches!(e.kind, EngineKind::Brave | EngineKind::Firefox)).map(|e| e.version).unwrap_or_default()
}
/// Os perfis em que a extensão fica ligada; `all_profiles` a liga também nos que forem criados depois.
#[tauri::command]
fn save_extension(app: Core, id: String, all_profiles: bool, profiles: Vec<String>) -> Res<()> {
    extensions::choose(&app.store, &id, all_profiles, &profiles).map_err(text)?;
    app.emit("all", json!({}));
    Ok(())
}
#[tauri::command]
fn extension_icon(app: Core, id: String) -> Option<String> {
    extensions::icon(&app.store, &id)
}
#[tauri::command]
fn delete_extension(app: Core, id: String) -> Res<()> {
    extensions::remove(&app.store, &id).map_err(text)?;
    app.emit("extensions", json!({}));
    app.emit("profiles", json!({}));
    Ok(())
}

#[tauri::command]
fn point_engine(app: Core, id: String, path: String) -> Res<Engine> {
    let e = engines::point(&app.store, &id, &path).map_err(text)?;
    app.emit("all", json!({}));
    Ok(e)
}
#[tauri::command]
fn add_engine(app: Core, name: String, path: String) -> Res<Engine> {
    let e = engines::add_custom(&app.store, &name, &path).map_err(text)?;
    app.emit("engines", json!({}));
    Ok(e)
}
#[tauri::command]
async fn delete_engine(app: Core<'_>, id: String) -> Res<()> {
    engines::remove(&app.store, &id).await.map_err(text)?;
    app.emit("engines", json!({}));
    Ok(())
}
#[tauri::command]
async fn downloadable_engines() -> Res<Vec<(String, String)>> {
    engines::downloadable().await.map_err(text)
}
#[tauri::command]
async fn download_engine(app: Core<'_>, version: String, url: String) -> Res<Engine> {
    let e = engines::download(&app.store, &version, &url, app.percent(&version)).await.map_err(text)?;
    app.emit("engines", json!({}));
    Ok(e)
}
#[tauri::command]
fn firefox_offer() -> firefox::Offer {
    firefox::OFFER
}
#[tauri::command]
async fn download_firefox(app: Core<'_>) -> Res<Engine> {
    let e = firefox::download(&app.store, app.percent(firefox::OFFER.version)).await.map_err(text)?;
    app.emit("engines", json!({}));
    Ok(e)
}
#[tauri::command]
async fn download_light(app: Core<'_>) -> Res<Engine> {
    let (version, url) = engines::light_version().await.map_err(text)?;
    if engines::light(&app.store).is_ok_and(|e| e.version == version) {
        return Err(t!("o motor leve já está na versão mais nova, a {version}"));
    }
    let e = engines::download_light(&app.store, &version, &url, app.percent("leve")).await.map_err(text)?;
    app.emit("engines", json!({}));
    Ok(e)
}
#[tauri::command]
async fn fetch_engine(app: Core<'_>, id: String) -> Res<Engine> {
    app.fetch_engine(&id).await.map_err(text)
}

#[tauri::command]
fn save_script(app: Core, script: Script) -> Res<Script> {
    app.save_script(script).map_err(text)
}
#[tauri::command]
fn delete_script(app: Core, id: String) -> Res<()> {
    app.delete_script(&id).map_err(text)
}
#[tauri::command]
async fn run_script(app: Core<'_>, id: String, options: RunOptions) -> Res<String> {
    app.run_script(&id, options, RunBy::Person).map_err(text)
}
/// Mostra na tela o que o roteiro vai receber: colunas, quantidade de linhas e as primeiras.
#[tauri::command]
async fn read_sheet(path: String) -> Res<Value> {
    let s = tauri::async_runtime::spawn_blocking(move || sheet::read(Path::new(&path))).await.map_err(text)?.map_err(text)?;
    Ok(json!({"columns": s.columns, "count": s.rows.len(), "sample": &s.rows[..s.rows.len().min(3)]}))
}
#[tauri::command]
fn save_schedule(app: Core, schedule: Schedule) -> Res<Schedule> {
    app.save_schedule(schedule).map_err(text)
}
#[tauri::command]
fn delete_schedule(app: Core, id: String) -> Res<()> {
    app.delete_schedule(&id).map_err(text)
}
#[tauri::command]
fn cancel_run(app: Core, id: String) {
    app.cancel_run(&id);
}
#[tauri::command]
fn runs(app: Core) -> Vec<Run> {
    app.runs()
}

#[tauri::command]
async fn backup(app: Core<'_>, dest: Option<String>, password: Option<String>, only: Option<Vec<String>>) -> Res<BackupInfo> {
    app.backup(dest.map(Into::into), password, only, false).await.map_err(text)
}
#[tauri::command]
async fn restore(app: Core<'_>, file: String, password: Option<String>, mode: RestoreMode) -> Res<RestoreInfo> {
    let info = app.restore(file.into(), password, mode).await.map_err(text)?;
    let app = (*app).clone();
    tauri::async_runtime::spawn(async move { app.fetch_missing_engines().await });
    Ok(info)
}
#[tauri::command]
async fn move_profiles(app: Core<'_>, dir: Option<String>, without: bool) -> Res<Moved> {
    app.move_profiles(dir.map(Into::into), without).await.map_err(text)
}
/// `tiles` são os pedaços da janela, em pixels da tela.
#[tauri::command]
async fn show_games(window: tauri::WebviewWindow, app: Core<'_>, tiles: Vec<Tile>, shown: bool, here: bool) -> Res<Vec<Placed>> {
    let host = window.hwnd().map_err(|e| e.to_string())?.0 as isize;
    Ok(app.show_games(host, &tiles, shown, here).await)
}
#[tauri::command]
async fn uncover_game(app: Core<'_>, target: String) -> Res<()> {
    app.uncover_game(&target).await.map_err(text)
}
#[tauri::command]
async fn save_settings(app: Core<'_>, patch: Value) -> Res<Settings> {
    app.change_settings(&patch).await.map_err(text)
}

/// Só abre pastas conhecidas do app: a página não escolhe um caminho qualquer.
#[tauri::command]
fn open_folder(handle: tauri::AppHandle, app: Core, which: String) -> Res<()> {
    let path = match which.as_str() {
        "data" => app.store.dir().to_path_buf(),
        "profiles" => app.store.profiles_dir(),
        "backups" => app.store.settings().map_err(text)?.backup_dir.into(),
        w if w.starts_with("downloads:") => {
            let p = app.store.profile(&w["downloads:".len()..]).map_err(text)?;
            if p.lock.is_some() && app.session(&p.id).is_none() {
                return Err(t!("abra o perfil antes: os downloads dele estão cifrados"));
            }
            session::download_dir(&app.store, &p)
        }
        run => app.runs().into_iter().find(|r| r.id == run).ok_or_else(|| t!("pasta desconhecida"))?.results_dir.into(),
    };
    std::fs::create_dir_all(&path).map_err(text)?;
    handle.opener().open_path(path.to_string_lossy(), None::<&str>).map_err(text)
}

fn exe() -> Res<String> {
    Ok(std::env::current_exe().map_err(text)?.to_string_lossy().into_owned())
}
#[tauri::command]
fn browser_status() -> Res<Value> {
    let registered = links::is_registered(&exe()?);
    // Fora da lista, a escolha antiga continua gravada no Windows, mas já não abre nada.
    Ok(json!({"registered": registered, "default": registered && links::is_default()}))
}
/// O disco dos perfis pode ter voltado: se voltou, a tela recarrega. Pode demorar com uma pasta de rede fora do ar.
#[tauri::command(async)]
fn look_for_profiles(app: Core) {
    if app.store.ready().is_ok() {
        app.emit("profiles", json!({}));
    }
}
/// Registra a Colmeia no Windows e abre a página onde a pessoa escolhe o navegador padrão. A marca nos ajustes é o que
/// refaz o registro depois de uma atualização.
#[tauri::command]
fn set_browser(app: Core, on: bool) -> Res<()> {
    let orphaned = !on && links::is_default();
    let done = if on { links::register(&exe()?) } else { links::unregister() };
    done.map_err(text)?;
    app.store.edit_settings(|s| {
        s.browser_registered = on;
        Ok(())
    }).map_err(text)?;
    match (on, orphaned) {
        (true, _) => links::show_settings(links::SETTINGS_PAGE).map_err(text),
        // Os links de outros programas não abririam em lugar nenhum: a pessoa precisa escolher outro.
        (_, true) => links::show_settings("ms-settings:defaultapps").map_err(text),
        _ => Ok(()),
    }
}

pub fn handler() -> impl Fn(Invoke<Wry>) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        language, load, sessions, create_profiles, recolor, avatars, new_avatar, save_profile, renewed_fingerprint, renew_identities, patch_profiles, assign_proxies, reorder, trash, purge, export_cookies,
        import_cookies, save_group, delete_group, save_status, delete_status, finish_reminder, set_password, totp, preview_import, import_profiles,
        save_import_model, pause_sync, sync_member, match_tabs, close_other_tabs, type_in, start_recording, recording, remove_recorded,
        stop_recording, open_link, dismiss_link, usage, blocklist_info, update_blocklist, look_for_profiles, browser_status, set_browser, import_proxies, import_wireguard, save_proxy, delete_proxy, check_proxy, change_ip, open_profiles,
        close_profiles, close_everything, arrange, windows_action, photos, eco_tab, show_page, navigate, monitors, start_sync, stop_sync, add_extension, save_extension, extension_icon,
        delete_extension, add_engine, point_engine, delete_engine, downloadable_engines, download_engine, firefox_offer, download_firefox, download_light, fetch_engine, move_profiles, show_games, uncover_game, save_kit, delete_kit, mute_profiles, mute_tab, solo_tab, hide_all, hide_profiles, assistants, open_assistant, assistant_site, save_script, delete_script,
        run_script, read_sheet, save_schedule, delete_schedule, cancel_run, runs, backup, restore, save_settings, open_folder
    ]
}
