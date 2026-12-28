use crate::clips::{read_library, Library};
use crate::config::read_config;
use crate::engine::EngineCommand;
use crate::paths::Paths;
use crate::tools::{detect_tools, ToolInfo};
use crate::updates::UpdateInfo;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::sync::atomic::{AtomicBool, AtomicU32};
use std::sync::{mpsc::Sender, Arc, Mutex, RwLock};
use tauri::{AppHandle, Emitter};

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct EngineStatus {
    pub phase: String,
    pub detail: String,
    pub encoder: String,
    pub capture: String,
    pub fps: f32,
    pub target_fps: u32,
    pub bitrate_mbps: f64,
    pub buffer_fill_percent: f32,
    pub buffer_available_seconds: f32,
    pub uptime_seconds: u64,
    pub dropped_frames: u64,
    pub restarts: u32,
    pub total_clips: u32,
    pub last_error: Option<String>,
    pub audio: String,
    pub session_id: u64,
    pub engine_pid: Option<u32>,
    pub kept_ring: bool,
    pub app_memory_mb: f64,
    pub engine_memory_mb: f64,
}

impl Default for EngineStatus {
    fn default() -> Self {
        Self {
            phase: "off".into(),
            detail: "Buffer is stopped.".into(),
            encoder: String::new(),
            capture: String::new(),
            fps: 0.0,
            target_fps: 60,
            bitrate_mbps: 0.0,
            buffer_fill_percent: 0.0,
            buffer_available_seconds: 0.0,
            uptime_seconds: 0,
            dropped_frames: 0,
            restarts: 0,
            total_clips: 0,
            last_error: None,
            audio: "Off".into(),
            session_id: 0,
            engine_pid: None,
            kept_ring: false,
            app_memory_mb: 0.0,
            engine_memory_mb: 0.0,
        }
    }
}

pub struct Shared {
    pub app: AppHandle,
    pub paths: Paths,
    pub config: Mutex<crate::config::Config>,
    pub status: RwLock<EngineStatus>,
    pub library: Mutex<Library>,
    pub logs: Mutex<VecDeque<String>>,
    pub tools: ToolInfo,
    pub update: Mutex<Option<UpdateInfo>>,
    pub saving: AtomicU32,
    pub last_replay: Mutex<Option<(std::path::PathBuf, f64)>>,
    pub quitting: AtomicBool,
    pub engine_tx: Mutex<Option<Sender<EngineCommand>>>,
}

pub struct AppState(pub Arc<Shared>);

impl Shared {
    pub fn new(app: AppHandle) -> Arc<Self> {
        let paths = Paths::resolve();
        paths.ensure();
        let cfg = read_config(&paths);
        let tools = detect_tools(&app, &paths);
        let library = read_library(&paths, &cfg.clips_dir(&paths));
        Arc::new(Self {
            app,
            paths,
            config: Mutex::new(cfg),
            status: RwLock::new(EngineStatus::default()),
            library: Mutex::new(library),
            logs: Mutex::new(VecDeque::new()),
            tools,
            update: Mutex::new(None),
            saving: AtomicU32::new(0),
            last_replay: Mutex::new(None),
            quitting: AtomicBool::new(false),
            engine_tx: Mutex::new(None),
        })
    }

    pub fn log(&self, message: impl AsRef<str>) {
        let stamp = chrono::Local::now().format("%H:%M:%S");
        let line = format!("[{stamp}] {}", message.as_ref());
        if let Ok(mut logs) = self.logs.lock() {
            logs.push_back(line.clone());
            while logs.len() > 400 {
                logs.pop_front();
            }
        }
        // Keep the log small and predictable: when it passes 2 MiB, drop the older half on a line boundary.
        if fs::metadata(&self.paths.log_file).map(|m| m.len() > 2 * 1024 * 1024).unwrap_or(false) {
            if let Ok(content) = fs::read(&self.paths.log_file) {
                let middle = content.len() / 2;
                let cut = content[middle..]
                    .iter()
                    .position(|&b| b == b'\n')
                    .map(|i| middle + i + 1)
                    .unwrap_or(middle);
                let _ = fs::write(&self.paths.log_file, &content[cut..]);
            }
        }
        if let Ok(mut file) = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.paths.log_file)
        {
            let _ = writeln!(file, "{line}");
        }
    }

    pub fn emit<T: Serialize + Clone>(&self, event: &str, payload: T) {
        let _ = self.app.emit(event, payload);
    }

    pub fn tray_tooltip(&self, text: &str) {
        if let Some(tray) = self.app.tray_by_id("main") {
            let _ = tray.set_tooltip(Some(text));
        }
    }

    pub fn set_phase(&self, phase: &str, detail: &str) {
        if let Ok(mut st) = self.status.write() {
            st.phase = phase.to_string();
            st.detail = detail.to_string();
        }
        let tip = match phase {
            "live" => format!("Glint — buffer live. {detail}"),
            "starting" => "Glint — starting buffer…".to_string(),
            "recovering" => "Glint — reconnecting the buffer…".to_string(),
            "error" => "Glint — buffer needs attention".to_string(),
            _ => "Glint — buffer stopped".to_string(),
        };
        self.tray_tooltip(&tip);
    }

    pub fn log_tail(&self, count: usize) -> Vec<String> {
        let logs = self.logs.lock().unwrap_or_else(|e| e.into_inner());
        let skip = logs.len().saturating_sub(count);
        logs.iter().skip(skip).cloned().collect()
    }

}

pub fn engine_send(shared: &Arc<Shared>, cmd: EngineCommand) -> Result<(), String> {
    let guard = shared.engine_tx.lock().map_err(|_| "Engine channel is unavailable.".to_string())?;
    let tx = guard.as_ref().ok_or_else(|| "The capture engine is not running.".to_string())?;
    tx.send(cmd).map_err(|_| "The capture engine is not responding.".to_string())
}
