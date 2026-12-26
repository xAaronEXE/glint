use crate::paths::Paths;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Config {
    pub buffer_seconds: u32,
    pub clip_seconds: u32,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub codec: String,
    pub encoder: String,
    pub resolution: String,
    pub display_index: u32,
    pub draw_cursor: bool,
    pub capture_backend: String,
    pub system_audio: bool,
    pub system_audio_device: String,
    pub system_audio_gain: f32,
    pub mic_enabled: bool,
    pub mic_device: String,
    pub mic_gain: f32,
    /// Record each app's sound on its own track so the editor mixer can change it.
    pub app_mixer: bool,
    pub save_hotkey: String,
    pub toggle_hotkey: String,
    pub save_folder: String,
    pub storage_cap_enabled: bool,
    pub storage_cap_gb: u32,
    pub auto_start: bool,
    pub start_minimized: bool,
    pub start_buffer_on_launch: bool,
    pub auto_recover: bool,
    pub notify_on_save: bool,
    pub sound_on_save: bool,
    pub open_folder_after_save: bool,
    pub appearance: String,
    pub accent: String,
    pub reduce_motion: bool,
    pub update_channel: String,
    pub update_check_on_launch: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            buffer_seconds: 120,
            clip_seconds: 30,
            fps: 60,
            bitrate_mbps: 16,
            codec: "h264".into(),
            encoder: "auto".into(),
            resolution: "native".into(),
            display_index: 0,
            draw_cursor: true,
            capture_backend: "auto".into(),
            system_audio: true,
            system_audio_device: String::new(),
            system_audio_gain: 1.0,
            mic_enabled: false,
            mic_device: String::new(),
            mic_gain: 1.0,
            app_mixer: true,
            save_hotkey: "F8".into(),
            toggle_hotkey: String::new(),
            save_folder: String::new(),
            storage_cap_enabled: true,
            storage_cap_gb: 25,
            auto_start: false,
            start_minimized: false,
            start_buffer_on_launch: true,
            auto_recover: true,
            notify_on_save: true,
            sound_on_save: true,
            open_folder_after_save: false,
            appearance: "glass".into(),
            accent: "mint".into(),
            reduce_motion: false,
            update_channel: "stable".into(),
            update_check_on_launch: true,
        }
    }
}

impl Config {
    pub fn normalize(&mut self) {
        if !matches!(self.fps, 30 | 60 | 120 | 144) {
            self.fps = 60;
        }
        self.bitrate_mbps = self.bitrate_mbps.clamp(4, 60);
        self.buffer_seconds = self.buffer_seconds.clamp(15, 600);
        self.clip_seconds = self.clip_seconds.clamp(5, 300);
        if self.clip_seconds > self.buffer_seconds {
            self.buffer_seconds = self.clip_seconds;
        }
        self.buffer_seconds = self.buffer_seconds.clamp(15, 600);
        if !matches!(self.codec.as_str(), "h264" | "hevc" | "av1") {
            self.codec = "h264".into();
        }
        if !matches!(self.encoder.as_str(), "auto" | "nvenc" | "amf" | "qsv" | "cpu") {
            self.encoder = "auto".into();
        }
        if !matches!(self.resolution.as_str(), "native" | "1440" | "1080" | "720") {
            self.resolution = "native".into();
        }
        if !matches!(self.capture_backend.as_str(), "auto" | "ddagrab" | "gdigrab") {
            self.capture_backend = "auto".into();
        }
        self.display_index = self.display_index.min(15);
        self.system_audio_gain = self.system_audio_gain.clamp(0.0, 1.0);
        self.mic_gain = self.mic_gain.clamp(0.0, 1.0);
        self.system_audio_device = self.system_audio_device.trim().to_string();
        self.mic_device = self.mic_device.trim().to_string();
        if self.save_hotkey.trim().is_empty() {
            self.save_hotkey = "F8".into();
        }
        self.save_hotkey = self.save_hotkey.trim().to_string();
        self.toggle_hotkey = self.toggle_hotkey.trim().to_string();
        if self.save_hotkey.chars().count() > 60 {
            self.save_hotkey = "F8".into();
        }
        if self.toggle_hotkey.chars().count() > 60 {
            self.toggle_hotkey.clear();
        }
        if self.save_hotkey.eq_ignore_ascii_case(&self.toggle_hotkey) && !self.toggle_hotkey.is_empty() {
            self.toggle_hotkey.clear();
        }
        self.save_folder = self.save_folder.trim().to_string();
        self.storage_cap_gb = self.storage_cap_gb.clamp(1, 500);
        if !matches!(self.appearance.as_str(), "glass" | "solid") {
            self.appearance = "glass".into();
        }
        if !matches!(self.accent.as_str(), "mint" | "ice" | "ember") {
            self.accent = "mint".into();
        }
        if !matches!(self.update_channel.as_str(), "stable" | "beta") {
            self.update_channel = "stable".into();
        }
    }

    /// Number of one-second segments kept on disk. A few spare segments make
    /// exports safe while FFmpeg rotates the ring.
    pub fn ring_count(&self) -> u32 {
        self.buffer_seconds.max(self.clip_seconds) + 8
    }

    pub fn clips_dir(&self, paths: &Paths) -> PathBuf {
        if self.save_folder.is_empty() {
            paths.default_clips_dir.clone()
        } else {
            PathBuf::from(&self.save_folder)
        }
    }

    pub fn audio_enabled(&self) -> bool {
        self.system_audio || self.mic_enabled
    }

    pub fn engine_signature(&self) -> EngineSignature {
        EngineSignature {
            buffer_seconds: self.buffer_seconds,
            fps: self.fps,
            bitrate_mbps: self.bitrate_mbps,
            codec: self.codec.clone(),
            encoder: self.encoder.clone(),
            resolution: self.resolution.clone(),
            display_index: self.display_index,
            draw_cursor: self.draw_cursor,
            capture_backend: self.capture_backend.clone(),
            system_audio: self.system_audio,
            system_audio_device: self.system_audio_device.clone(),
            system_audio_gain: self.system_audio_gain,
            mic_enabled: self.mic_enabled,
            mic_device: self.mic_device.clone(),
            mic_gain: self.mic_gain,
            app_mixer: self.app_mixer,
        }
    }
}

#[derive(PartialEq, Clone, Debug)]
pub struct EngineSignature {
    pub buffer_seconds: u32,
    pub fps: u32,
    pub bitrate_mbps: u32,
    pub codec: String,
    pub encoder: String,
    pub resolution: String,
    pub display_index: u32,
    pub draw_cursor: bool,
    pub capture_backend: String,
    pub system_audio: bool,
    pub system_audio_device: String,
    pub system_audio_gain: f32,
    pub mic_enabled: bool,
    pub mic_device: String,
    pub mic_gain: f32,
    pub app_mixer: bool,
}

pub fn read_config(paths: &Paths) -> Config {
    let mut cfg = fs::read_to_string(&paths.config_file)
        .ok()
        .and_then(|text| serde_json::from_str::<Config>(&text).ok())
        .unwrap_or_default();
    cfg.normalize();
    cfg
}

pub fn write_config(paths: &Paths, cfg: &Config) -> Result<(), String> {
    fs::create_dir_all(&paths.data_dir).map_err(|e| format!("Could not create the settings folder: {e}"))?;
    let json = serde_json::to_string_pretty(cfg).map_err(|e| e.to_string())?;
    let tmp = paths.config_file.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| format!("Could not write settings: {e}"))?;
    fs::rename(&tmp, &paths.config_file).map_err(|e| format!("Could not save settings: {e}"))
}

pub fn same_dir(a: &Path, b: &Path) -> bool {
    match (fs::canonicalize(a), fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => a == b,
    }
}
