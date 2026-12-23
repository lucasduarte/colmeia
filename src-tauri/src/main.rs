#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod commands;

use colmeia_core::{app::App, farewell, lang, links, store::Store, t};
use tauri::{
    menu::{Menu, MenuItem},
    tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent},
    AppHandle, Emitter, Manager, WindowEvent,
};
use std::{sync::{Arc, Mutex}, time::Duration};
use tauri_plugin_notification::NotificationExt;

/// O que pediram enquanto a Colmeia saía: ela volta com isto assim que terminar.
static AGAIN: Mutex<Option<Vec<String>>> = Mutex::new(None);

/// Pediram a Colmeia de novo, com um link ou só para vê-la.
fn wake(handle: &AppHandle, args: &[String]) {
    if handle.state::<Arc<App>>().is_quitting() {
        AGAIN.lock().unwrap().get_or_insert_default().extend(args.iter().skip(1).cloned());
    } else if !receive(handle, args, false) {
        show(handle);
    }
}

fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.show();
        app.state::<Arc<App>>().hide_games(false);
        let _ = w.unminimize();
        let _ = w.set_focus();
    }
}

fn quit(handle: &AppHandle) {
    if let Some(w) = handle.get_webview_window("main") {
        let _ = w.hide();
    }
    leave(handle);
}

/// Fecha os navegadores sem prender a janela, sai, e avisa pelo canal quando já pode acabar.
fn leave(handle: &AppHandle) -> std::sync::mpsc::Receiver<()> {
    let handle = handle.clone();
    let (done, ended) = std::sync::mpsc::channel();
    tauri::async_runtime::spawn(async move {
        let app = handle.state::<Arc<App>>().inner().clone();
        // Sair no meio deixaria à vista os dados de um perfil com senha até a próxima abertura.
        let _ = tokio::time::timeout(Duration::from_secs(300), app.shut_down()).await;
        let _ = done.send(());
        handle.exit(0);
    });
    ended
}

/// Quem pôs a Colmeia entre os navegadores do Windows continua com ela lá depois de atualizar. Quem a pôs antes de o app
/// guardar isso passa a ter a marca agora.
fn keep_browser(app: &App) -> anyhow::Result<()> {
    let wanted = app.store.settings()?.browser_registered;
    let now = links::repair(wanted, &std::env::current_exe()?.to_string_lossy())?;
    if now != wanted {
        app.store.edit_settings(|s| {
            s.browser_registered = now;
            Ok(())
        })?;
    }
    Ok(())
}

/// Links de outros programas chegam como argumento quando a Colmeia é o navegador padrão. A janela
/// só aparece se nenhuma regra disser em qual perfil abrir.
fn receive(handle: &AppHandle, args: &[String], starting: bool) -> bool {
    let urls: Vec<String> = args.iter().skip(1).filter(|a| a.starts_with("http://") || a.starts_with("https://")).cloned().collect();
    if urls.is_empty() {
        return false;
    }
    let handle = handle.clone();
    tauri::async_runtime::spawn(async move {
        let app = handle.state::<Arc<App>>().inner().clone();
        let mut problems = vec![];
        for url in urls {
            problems.extend(app.receive_link(&url).await.unwrap_or_else(|e| {
                let text = colmeia_core::lang::chain(&e);
                app.emit("notice", serde_json::json!({"ok": false, "text": text}));
                Some(text)
            }));
        }
        if !app.links().is_empty() {
            show(&handle);
        }
        if starting && !problems.is_empty() {
            // Na abertura, a tela ainda não ouvia. O que ela já mostra não se repete.
            tokio::time::sleep(Duration::from_secs(3)).await;
            problems.into_iter().for_each(|text| app.emit("notice", serde_json::json!({"ok": false, "text": text})));
        }
    });
    true
}

/// Na primeira vez, a pessoa pode achar que o app encerrou.
fn tell_once(handle: &AppHandle) {
    let first = handle.state::<Arc<App>>().store.edit_settings(|s| Ok(!std::mem::replace(&mut s.tray_told, true)));
    if first.unwrap_or(false) {
        let _ = handle.notification().builder().title(t!("A Colmeia continua aberta")).body(t!("Ela está ao lado do relógio. Clique no ícone para voltar, ou com o botão direito para sair.")).show();
    }
}

fn to_tray(app: &App) -> bool {
    app.store.settings().is_ok_and(|s| s.close_to_tray)
}

fn menu(handle: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let open = MenuItem::with_id(handle, "open", t!("Abrir a Colmeia"), true, None::<&str>)?;
    let exit = MenuItem::with_id(handle, "quit", t!("Sair"), true, None::<&str>)?;
    Menu::with_items(handle, &[&open, &exit])
}

fn tray(handle: &AppHandle, visible: bool) -> tauri::Result<()> {
    let mut icon = TrayIconBuilder::with_id("main")
        .tooltip("Colmeia")
        .menu(&menu(handle)?)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id.as_ref() {
            "quit" => quit(app),
            _ => wake(app, &[]),
        })
        .on_tray_icon_event(|tray, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e {
                wake(tray.app_handle(), &[]);
            }
        });
    if let Some(image) = handle.default_window_icon() {
        icon = icon.icon(image.clone());
    }
    icon.build(handle)?.set_visible(visible)
}

/// Sem isto, a versão instalada sumiria sem dizer por quê.
fn fail(why: &str) -> ! {
    colmeia_core::layout::alert(why);
    std::process::exit(1)
}

fn main() {
    // Antes de tudo: não conseguir nem montar o app também é dito na língua da pessoa.
    lang::set(Store::language(&colmeia_core::data_dir()));
    tauri::Builder::default()
        // Duas instâncias disputariam os mesmos perfis; a segunda só mostra a primeira.
        .plugin(tauri_plugin_single_instance::init(|handle, args, _| wake(handle, &args)))
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .setup(|tauri_app| {
            let dir = colmeia_core::data_dir();
            let app = App::new(&dir).unwrap_or_else(|e| fail(&t!("Não foi possível abrir os dados em {}: {}", dir.display(), colmeia_core::plain::reason(&e))));
            tauri_app.manage(app.clone());

            tauri::async_runtime::spawn(app.recover());

            let handle = tauri_app.handle().clone();
            tray(&handle, to_tray(&app))?;
            if let Some(w) = handle.get_webview_window("main") {
                let leaving = handle.clone();
                farewell::watch(w.hwnd()?.0 as isize, move || leave(&leaving));
            }
            if let Err(e) = keep_browser(&app) {
                app.news.lock().unwrap().push((false, colmeia_core::lang::chain(&e)));
            }
            receive(&handle, &std::env::args().collect::<Vec<_>>(), true);
            let mut events = app.subscribe();
            let settings = app.clone();
            tauri::async_runtime::spawn(async move {
                use tokio::sync::broadcast::error::RecvError;
                let mut lowered = false;
                loop {
                    match events.recv().await {
                        Ok(e) => {
                            if e.kind == "settings" {
                                if let Some(icon) = handle.tray_by_id("main") {
                                    let _ = icon.set_visible(to_tray(&settings));
                                    // Ela pode ter trocado de língua.
                                    let _ = menu(&handle).and_then(|m| icon.set_menu(Some(m)));
                                }
                            }
                            // As janelas dos perfis somem, e a do app vai junto para a barra de tarefas.
                            if let (true, Some(w)) = (e.kind == "hidden", handle.get_webview_window("main")) {
                                if e.payload["hidden"] == true {
                                    // Na bandeja ela já não aparece, e minimizar a traria para a barra de tarefas.
                                    lowered = w.is_visible().unwrap_or(false) && !w.is_minimized().unwrap_or(true);
                                    if lowered {
                                        let _ = w.minimize();
                                    }
                                } else if std::mem::take(&mut lowered) {
                                    let _ = w.unminimize();
                                }
                            }
                            if e.kind == "reminder" {
                                let text = |k: &str| e.payload[k].as_str().unwrap_or("").to_string();
                                let _ = handle.notification().builder().title(t!("Lembrete: {}", text("name"))).body(text("text")).show();
                            }
                            if e.payload["alert"] == true {
                                let _ = handle.notification().builder().title("Colmeia").body(e.payload["text"].as_str().unwrap_or("")).show();
                            }
                            let _ = handle.emit("colmeia", e);
                        }
                        // Perdeu eventos numa rajada: pede à interface para recarregar tudo, e o fim de um download pode estar entre eles.
                        Err(RecvError::Lagged(_)) => drop(handle.emit("colmeia", serde_json::json!({"kind": "all", "payload": {"lost": true}}))),
                        Err(RecvError::Closed) => break,
                    }
                }
            });
            let api = app.clone();
            tauri::async_runtime::spawn(async move {
                let mut told = false;
                while let Err(e) = api.ensure_api().await {
                    if !told {
                        // Espera a interface começar a ouvir antes de avisar.
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        api.emit("notice", serde_json::json!({"ok": false, "text": t!("API local fora do ar: {e:#}. O app tenta de novo a cada meio minuto")}));
                    }
                    told = true;
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
                if told && api.is_api_up() {
                    api.emit("notice", serde_json::json!({"ok": true, "text": t!("A API local está no ar")}));
                }
                api.emit("settings", serde_json::json!({}));
            });
            let news = std::mem::take(&mut *app.news.lock().unwrap());
            if !news.is_empty() {
                let tell = app.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    news.into_iter().for_each(|(ok, text)| tell.emit("notice", serde_json::json!({"ok": ok, "text": text})));
                });
            }
            let start = app.clone();
            tauri::async_runtime::spawn(async move {
                start.start_hotkeys();
                start.blocklist_loop().await;
            });
            tauri::async_runtime::spawn(app.clone().eco_loop());
            tauri::async_runtime::spawn(app.clone().games_loop());
            tauri::async_runtime::spawn(app.clone().schedule_loop());
            tauri::async_runtime::spawn(app.backup_loop());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::Moved(_) | WindowEvent::Resized(_) = event {
                window.state::<Arc<App>>().follow_games();
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                if to_tray(&window.state::<Arc<App>>()) {
                    window.state::<Arc<App>>().hide_games(true);
                    let _ = window.hide();
                    tell_once(window.app_handle());
                } else {
                    quit(window.app_handle());
                }
            }
        })
        .invoke_handler(commands::handler())
        .build(tauri::generate_context!())
        .unwrap_or_else(|e| fail(&t!("Não foi possível iniciar: {e}")))
        .run(|handle, e| {
            if !matches!(e, tauri::RunEvent::Exit) {
                return;
            }
            if let (Some(args), Ok(exe)) = (AGAIN.lock().unwrap().take(), std::env::current_exe()) {
                // Ainda presa a esta, a nova acharia que já há uma aberta e desistiria.
                tauri_plugin_single_instance::destroy(handle);
                let _ = std::process::Command::new(exe).args(args).spawn();
            }
        });
}
