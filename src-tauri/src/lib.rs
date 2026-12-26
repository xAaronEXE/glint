mod audio;
mod clips;
mod commands;
mod config;
mod engine;
mod paths;
mod state;
mod tools;
mod updates;

use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::time::Duration;
use state::{engine_send, AppState, Shared};
use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

pub fn set_autostart(enabled: bool) -> Result<(), String> {
    use winreg::enums::{HKEY_CURRENT_USER, KEY_SET_VALUE};
    use winreg::RegKey;
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let path = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    let key = hkcu
        .open_subkey_with_flags(path, KEY_SET_VALUE)
        .map_err(|e| e.to_string())?;
    if enabled {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let value = format!("\"{}\" --minimized", exe.display());
        key.set_value("Glint", &value).map_err(|e| e.to_string())
    } else {
        match key.delete_value("Glint") {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.to_string()),
        }
    }
}

fn bind_hotkeys(app: &AppHandle, save: &str, toggle: &str) -> Result<(), String> {
    let gs = app.global_shortcut();
    let _ = gs.unregister_all();

    let app_save = app.clone();
    if let Err(e) = gs.on_shortcut(save, move |_app, _shortcut, event| {
        if event.state() == ShortcutState::Pressed {
            let app = app_save.clone();
            std::thread::spawn(move || {
                let state = app.state::<AppState>();
                commands::trigger_save(&state.0);
            });
        }
    }) {
        let _ = gs.unregister_all();
        return Err(e.to_string());
    }

    if !toggle.is_empty() {
        let app_toggle = app.clone();
        if let Err(e) = gs.on_shortcut(toggle, move |_app, _shortcut, event| {
            if event.state() == ShortcutState::Pressed {
                let app = app_toggle.clone();
                std::thread::spawn(move || {
                    let state = app.state::<AppState>();
                    commands::trigger_toggle(&state.0);
                });
            }
        }) {
            let _ = gs.unregister_all();
            return Err(e.to_string());
        }
    }
    Ok(())
}

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn quit_app(app: &AppHandle) {
    let state = app.state::<AppState>();
    if state.0.quitting.swap(true, Ordering::SeqCst) {
        return;
    }
    engine::shutdown_and_wait(&state.0, Duration::from_millis(1500));
    app.exit(0);
}

fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let open = MenuItem::with_id(app, "open", "Open Glint", true, None::<&str>)?;
    let save = MenuItem::with_id(app, "save", "Save last clip", true, None::<&str>)?;
    let toggle = MenuItem::with_id(app, "toggle", "Start / stop buffer", true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit Glint", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &save, &toggle, &separator, &quit])?;

    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("Glint")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => show_main(app),
            "save" => {
                let app = app.clone();
                std::thread::spawn(move || {
                    let state = app.state::<AppState>();
                    commands::trigger_save(&state.0);
                });
            }
            "toggle" => {
                let app = app.clone();
                std::thread::spawn(move || {
                    let state = app.state::<AppState>();
                    commands::trigger_toggle(&state.0);
                });
            }
            "quit" => quit_app(app),
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        builder = builder.icon(icon.clone());
    }
    builder.build(app)?;
    Ok(())
}

fn start_engine(shared: &std::sync::Arc<Shared>) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    shared
        .engine_tx
        .lock()
        .map_err(|_| "Engine channel is unavailable.".to_string())?
        .replace(tx);
    engine::spawn(shared.clone(), rx);
    Ok(())
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build())
        .setup(|app| {
            let handle = app.handle().clone();
            let shared = Shared::new(handle.clone());
            updates::cleanup_stale_update_files(&shared);
            let cfg = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let clips_dir = cfg.clips_dir(&shared.paths);
            let _ = std::fs::create_dir_all(&clips_dir);
            clips::reconcile_library(&shared, &clips_dir);
            let _ = handle
                .asset_protocol_scope()
                .allow_directory(&clips_dir, true);
            let _ = handle
                .asset_protocol_scope()
                .allow_directory(&shared.paths.thumbs_dir, true);
            let preview_dir = shared.paths.cache_dir.join("preview");
            let _ = std::fs::create_dir_all(&preview_dir);
            let _ = handle
                .asset_protocol_scope()
                .allow_directory(&preview_dir, true);

            app.manage(AppState(shared.clone()));

            if let Err(e) = setup_tray(&handle) {
                shared.log(format!("Tray icon could not be created: {e}"));
            }
            if let Err(e) = bind_hotkeys(&handle, &cfg.save_hotkey, &cfg.toggle_hotkey) {
                shared.log(format!(
                    "Global hotkeys could not be registered ({} / {}): {e}",
                    cfg.save_hotkey, cfg.toggle_hotkey
                ));
            }
            if cfg.auto_start {
                if let Err(e) = set_autostart(true) {
                    shared.log(format!("Windows startup entry could not be refreshed: {e}"));
                }
            }

            if let Err(e) = start_engine(&shared) {
                shared.log(format!("Capture engine could not start: {e}"));
                shared.set_phase("error", "The capture engine could not start. Restart Glint.");
            }

            if cfg.start_buffer_on_launch {
                if let Err(e) = engine_send(&shared, engine::EngineCommand::Start) {
                    shared.log(format!("Buffer start failed: {e}"));
                }
            } else {
                shared.set_phase("off", "Buffer is stopped.");
            }

            let launch_args: Vec<String> = std::env::args().collect();
            let minimized = cfg.start_minimized
                || launch_args.iter().any(|a| a == "--minimized" || a == "--hidden");
            if let Some(window) = handle.get_webview_window("main") {
                if minimized {
                    let _ = window.hide();
                } else {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            shared.log(format!(
                "Glint {} started. Engine: {}.",
                updates::CURRENT_VERSION,
                if shared.tools.found {
                    shared.tools.version.as_str()
                } else {
                    "FFmpeg not found"
                }
            ));
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let state = app.state::<AppState>();
                if !state.0.quitting.load(Ordering::SeqCst) {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_bootstrap,
            commands::get_status,
            commands::get_disk_info,
            commands::refresh_system,
            commands::start_buffer,
            commands::stop_buffer,
            commands::toggle_buffer,
            commands::save_clip,
            commands::save_config,
            commands::pick_folder,
            commands::open_clips_folder,
            commands::open_data_folder,
            commands::reveal_clip,
            commands::delete_clip,
            commands::set_pinned,
            commands::rename_clip,
            commands::edit_clip,
            commands::preview_stems,
            commands::check_update,
            commands::install_update,
            commands::open_repo_url,
            commands::get_diagnostics,
            commands::quit_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Glint");
}
