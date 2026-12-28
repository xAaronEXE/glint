use crate::clips::{self, Clip, DiskInfo, Library};
use crate::config::{write_config, Config};
use crate::engine::{shutdown_and_wait, EngineCommand};
use crate::paths::PathsInfo;
use crate::state::{engine_send, AppState, EngineStatus, Shared};
use crate::tools::{hidden_command, SystemInfo, ToolInfo};
use crate::updates::{UpdateInfo, CURRENT_VERSION};
use serde::Serialize;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::Duration;
use tauri::{Manager, State};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub config: Config,
    pub status: EngineStatus,
    pub library: Library,
    pub system: SystemInfo,
    pub tools: ToolInfo,
    pub paths: PathsInfo,
    pub disk: DiskInfo,
    pub version: String,
    pub latest_update: Option<UpdateInfo>,
    pub repo_url: String,
    pub started_minimized: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Diagnostics {
    pub logs: Vec<String>,
    pub tools: ToolInfo,
    pub paths: PathsInfo,
    pub version: String,
    pub status_line: String,
    pub hotkeys: String,
}

fn paths_info(shared: &Arc<Shared>, cfg: &Config) -> PathsInfo {
    PathsInfo {
        data_dir: shared.paths.data_dir.to_string_lossy().to_string(),
        clips_dir: cfg.clips_dir(&shared.paths).to_string_lossy().to_string(),
        default_clips_dir: shared.paths.default_clips_dir.to_string_lossy().to_string(),
        buffer_dir: shared.paths.buffer_dir.to_string_lossy().to_string(),
        log_file: shared.paths.log_file.to_string_lossy().to_string(),
    }
}

#[cfg(windows)]
fn process_memory_mb(pid: Option<u32>) -> f64 {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::{
        GetCurrentProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let (handle, owned) = match pid {
            Some(pid) => match OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
                Ok(h) => (h, true),
                Err(_) => return 0.0,
            },
            None => (GetCurrentProcess(), false),
        };
        let mut counters = PROCESS_MEMORY_COUNTERS::default();
        let ok = K32GetProcessMemoryInfo(
            handle,
            &mut counters,
            std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        )
        .as_bool();
        if owned {
            let _ = CloseHandle(handle);
        }
        if ok {
            counters.WorkingSetSize as f64 / 1_048_576.0
        } else {
            0.0
        }
    }
}

#[cfg(not(windows))]
fn process_memory_mb(_pid: Option<u32>) -> f64 {
    0.0
}

fn decorate_status(shared: &Arc<Shared>, st: &mut EngineStatus) {
    st.app_memory_mb = process_memory_mb(None);
    st.engine_memory_mb = st
        .engine_pid
        .filter(|_| st.phase == "live" || st.phase == "starting" || st.phase == "recovering")
        .map(|pid| process_memory_mb(Some(pid)))
        .unwrap_or(0.0);
    st.total_clips = shared
        .library
        .lock()
        .map(|l| l.clips.len() as u32)
        .unwrap_or(0);
}

fn live_status(shared: &Arc<Shared>) -> EngineStatus {
    let mut st = shared.status.read().unwrap_or_else(|e| e.into_inner()).clone();
    decorate_status(shared, &mut st);
    st
}

#[tauri::command]
pub fn get_bootstrap(state: State<AppState>) -> Result<Bootstrap, String> {
    let shared = &state.0;
    let cfg = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let library = shared.library.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let started_minimized = cfg.start_minimized
        || std::env::args().any(|a| a == "--minimized" || a == "--hidden");
    Ok(Bootstrap {
        system: crate::tools::system_info(),
        tools: shared.tools.clone(),
        paths: paths_info(shared, &cfg),
        disk: clips::disk_info(shared),
        version: CURRENT_VERSION.to_string(),
        latest_update: shared.update.lock().unwrap_or_else(|e| e.into_inner()).clone(),
        repo_url: format!("https://github.com/{}", crate::updates::REPO),
        started_minimized,
        status: live_status(shared),
        library,
        config: cfg,
    })
}

#[tauri::command]
pub fn get_status(state: State<AppState>) -> EngineStatus {
    live_status(&state.0)
}

#[tauri::command]
pub fn get_disk_info(state: State<AppState>) -> DiskInfo {
    clips::disk_info(&state.0)
}

#[tauri::command]
pub fn refresh_system() -> SystemInfo {
    crate::tools::system_info()
}

#[tauri::command]
pub fn start_buffer(state: State<AppState>) -> Result<(), String> {
    engine_send(&state.0, EngineCommand::Start)
}

#[tauri::command]
pub fn stop_buffer(state: State<AppState>) -> Result<(), String> {
    engine_send(&state.0, EngineCommand::Stop)
}

#[tauri::command]
pub fn toggle_buffer(state: State<AppState>) -> Result<(), String> {
    let phase = state
        .0
        .status
        .read()
        .map(|s| s.phase.clone())
        .unwrap_or_else(|_| "off".into());
    if phase == "off" || phase == "error" {
        engine_send(&state.0, EngineCommand::Start)
    } else {
        engine_send(&state.0, EngineCommand::Stop)
    }
}

#[tauri::command]
pub async fn save_clip(state: State<'_, AppState>, seconds: Option<u32>, recover: Option<bool>) -> Result<Clip, String> {
    let shared = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (tx, rx) = mpsc::channel();
        engine_send(
            &shared,
            EngineCommand::Save {
                seconds,
                recover: recover.unwrap_or(false),
                reply: tx,
            },
        )?;
        rx.recv_timeout(Duration::from_secs(25))
            .map_err(|_| "Saving took too long. Check Advanced diagnostics.".to_string())?
    })
    .await
    .map_err(|e| format!("The save task stopped unexpectedly ({e})."))?
}

pub fn trigger_save(shared: &Arc<Shared>) {
    let shared = shared.clone();
    thread::spawn(move || {
        let (tx, rx) = mpsc::channel();
        if let Err(error) = engine_send(
            &shared,
            EngineCommand::Save {
                seconds: None,
                recover: false,
                reply: tx,
            },
        ) {
            shared.emit("clip-failed", serde_json::json!({ "error": error }));
            return;
        }
        let _ = rx.recv_timeout(Duration::from_secs(25));
    });
}

pub fn trigger_toggle(shared: &Arc<Shared>) {
    let shared = shared.clone();
    let _ = engine_send(
        &shared,
        if shared
            .status
            .read()
            .map(|s| s.phase == "off" || s.phase == "error")
            .unwrap_or(true)
        {
            EngineCommand::Start
        } else {
            EngineCommand::Stop
        },
    );
}

#[tauri::command]
pub fn save_config(state: State<AppState>, mut new: Config) -> Result<Config, String> {
    let shared = &state.0;
    let old = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    new.normalize();

    // Global hotkeys are re-bound before settings are persisted so a conflict
    // can be reported without losing the previous working shortcuts.
    if new.save_hotkey != old.save_hotkey || new.toggle_hotkey != old.toggle_hotkey {
        if let Err(e) = crate::bind_hotkeys(&shared.app, &new.save_hotkey, &new.toggle_hotkey) {
            let _ = crate::bind_hotkeys(&shared.app, &old.save_hotkey, &old.toggle_hotkey);
            return Err(format!(
                "That shortcut could not be registered. It may be used by another app or Windows. ({e})"
            ));
        }
    }

    if new.auto_start != old.auto_start {
        if let Err(e) = crate::set_autostart(new.auto_start) {
            if new.save_hotkey != old.save_hotkey || new.toggle_hotkey != old.toggle_hotkey {
                let _ = crate::bind_hotkeys(&shared.app, &old.save_hotkey, &old.toggle_hotkey);
            }
            return Err(format!("Windows startup could not be updated: {e}"));
        }
    }

    if let Err(e) = write_config(&shared.paths, &new) {
        if new.auto_start != old.auto_start {
            let _ = crate::set_autostart(old.auto_start);
        }
        if new.save_hotkey != old.save_hotkey || new.toggle_hotkey != old.toggle_hotkey {
            let _ = crate::bind_hotkeys(&shared.app, &old.save_hotkey, &old.toggle_hotkey);
        }
        return Err(e);
    }

    *shared.config.lock().unwrap_or_else(|e| e.into_inner()) = new.clone();

    let old_dir = old.clips_dir(&shared.paths);
    let new_dir = new.clips_dir(&shared.paths);
    let folder_changed = !crate::config::same_dir(&old_dir, &new_dir);
    let _ = std::fs::create_dir_all(&new_dir);
    let _ = shared
        .app
        .asset_protocol_scope()
        .allow_directory(&new_dir, true);
    let _ = shared
        .app
        .asset_protocol_scope()
        .allow_directory(&shared.paths.thumbs_dir, true);

    if folder_changed {
        clips::reconcile_library(shared, &new_dir);
        shared.log(format!("Clips folder changed to {}", new_dir.display()));
    }

    if new.engine_signature() != old.engine_signature() {
        let _ = engine_send(shared, EngineCommand::ApplyConfig);
    }

    let freed = clips::cleanup_storage(shared, &new);
    if freed > 0 {
        shared.log(format!(
            "Storage cap: removed {:.1} MB of old clips.",
            freed as f64 / 1_048_576.0
        ));
    }

    shared.emit("config-changed", new.clone());
    Ok(new)
}

#[tauri::command]
pub async fn pick_folder(state: State<'_, AppState>) -> Result<Option<String>, String> {
    let shared = state.0.clone();
    let start = shared
        .config
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .clips_dir(&shared.paths);
    let app = shared.app.clone();
    tauri::async_runtime::spawn_blocking(move || {
        use tauri_plugin_dialog::DialogExt;
        let picked = app
            .dialog()
            .file()
            .set_title("Choose where Glint saves clips")
            .set_directory(&start)
            .blocking_pick_folder();
        Ok(picked
            .and_then(|p| p.into_path().ok())
            .map(|p| p.to_string_lossy().to_string()))
    })
    .await
    .map_err(|e| format!("The folder picker failed ({e})."))?
}

#[tauri::command]
pub fn open_clips_folder(state: State<AppState>) -> Result<(), String> {
    let shared = &state.0;
    let cfg = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let dir = cfg.clips_dir(&shared.paths);
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not open the clips folder: {e}"))?;
    hidden_command("explorer.exe")
        .arg(&dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open File Explorer: {e}"))
}

#[tauri::command]
pub fn open_data_folder(state: State<AppState>) -> Result<(), String> {
    let dir = &state.0.paths.data_dir;
    std::fs::create_dir_all(dir).map_err(|e| format!("Could not open the data folder: {e}"))?;
    hidden_command("explorer.exe")
        .arg(dir)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open File Explorer: {e}"))
}

#[tauri::command]
pub fn reveal_clip(state: State<AppState>, id: String) -> Result<(), String> {
    let shared = &state.0;
    let lib = shared.library.lock().unwrap_or_else(|e| e.into_inner());
    let clip = lib
        .clips
        .iter()
        .find(|c| c.id == id)
        .cloned()
        .ok_or_else(|| "That clip is no longer in the library.".to_string())?;
    drop(lib);
    let path = std::path::Path::new(&clip.path);
    if !path.is_file() {
        return Err("The clip file is missing from disk.".into());
    }
    hidden_command("explorer.exe")
        .arg(format!("/select,{}", path.display()))
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open File Explorer: {e}"))
}

#[tauri::command]
pub fn delete_clip(state: State<AppState>, id: String) -> Result<Library, String> {
    clips::delete_clip(&state.0, &id)
}

#[tauri::command]
pub fn set_pinned(state: State<AppState>, id: String, pinned: bool) -> Result<Library, String> {
    clips::set_pinned(&state.0, &id, pinned)
}

#[tauri::command]
pub fn rename_clip(state: State<AppState>, id: String, name: String) -> Result<Library, String> {
    clips::rename_clip(&state.0, &id, &name)
}

#[tauri::command]
pub async fn edit_clip(
    state: State<'_, AppState>,
    id: String,
    options: clips::EditOptions,
) -> Result<Clip, String> {
    let shared = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || clips::edit_clip(&shared, &id, &options))
        .await
        .map_err(|e| format!("The edit task stopped unexpectedly ({e})."))?
}

#[tauri::command]
pub async fn preview_stems(
    state: State<'_, AppState>,
    id: String,
) -> Result<Vec<clips::PreviewStem>, String> {
    let shared = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || clips::preview_stems(&shared, &id))
        .await
        .map_err(|e| format!("The audio preview task stopped unexpectedly ({e})."))?
}

#[tauri::command]
pub async fn check_update(
    state: State<'_, AppState>,
    channel: Option<String>,
) -> Result<UpdateInfo, String> {
    let shared = state.0.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let channel = channel.unwrap_or_else(|| {
            shared
                .config
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .update_channel
                .clone()
        });
        let info = crate::updates::check_for_updates(&channel)?;
        *shared.update.lock().unwrap_or_else(|e| e.into_inner()) = Some(info.clone());
        Ok(info)
    })
    .await
    .map_err(|e| format!("The update check stopped unexpectedly ({e})."))?
}

#[tauri::command]
pub fn install_update(state: State<AppState>) -> Result<(), String> {
    crate::updates::start_install(state.0.clone())
}

#[tauri::command]
pub fn open_repo_url(url: String) -> Result<(), String> {
    let allowed_prefix = format!("https://github.com/{}", crate::updates::REPO);
    if !url.starts_with(&allowed_prefix) {
        return Err("Glint only opens its own GitHub pages from this button.".into());
    }
    hidden_command("rundll32.exe")
        .args(["url.dll,FileProtocolHandler", &url])
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("Could not open the link: {e}"))
}

#[tauri::command]
pub fn get_diagnostics(state: State<AppState>) -> Diagnostics {
    let shared = &state.0;
    let cfg = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let st = live_status(shared);
    Diagnostics {
        logs: shared.log_tail(160),
        tools: shared.tools.clone(),
        paths: paths_info(shared, &cfg),
        version: CURRENT_VERSION.to_string(),
        status_line: format!(
            "phase={} encoder={} capture={} fps={:.1} bitrate={:.1}Mbps restarts={} last_error={}",
            st.phase,
            st.encoder,
            st.capture,
            st.fps,
            st.bitrate_mbps,
            st.restarts,
            st.last_error.clone().unwrap_or_default()
        ),
        hotkeys: format!(
            "save={} toggle={}",
            cfg.save_hotkey,
            if cfg.toggle_hotkey.is_empty() {
                "(none)"
            } else {
                &cfg.toggle_hotkey
            }
        ),
    }
}

#[tauri::command]
pub fn quit_app(state: State<AppState>) {
    let shared = state.0.clone();
    shared.quitting.store(true, Ordering::SeqCst);
    shutdown_and_wait(&shared, Duration::from_millis(1500));
    shared.app.exit(0);
}
