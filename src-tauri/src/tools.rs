use crate::paths::Paths;
use serde::{Deserialize, Serialize};
use std::env;
use std::path::PathBuf;
use std::process::Command;
use tauri::{AppHandle, Manager};

#[cfg(windows)]
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub fn hidden_command<S: AsRef<std::ffi::OsStr>>(program: S) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub found: bool,
    pub ffmpeg_path: String,
    pub version: String,
    pub encoders: Vec<String>,
    pub has_ddagrab: bool,
    pub has_gdigrab: bool,
}

impl ToolInfo {
    pub fn has_encoder(&self, name: &str) -> bool {
        self.encoders.iter().any(|e| e == name)
    }
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct DisplayInfo {
    pub index: u32,
    pub label: String,
    pub device_name: String,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub primary: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemInfo {
    pub displays: Vec<DisplayInfo>,
    pub audio: crate::audio::AudioEndpoints,
}

pub fn find_ffmpeg(app: &AppHandle, paths: &Paths) -> Option<PathBuf> {
    if let Ok(override_path) = env::var("GLINT_FFMPEG") {
        let p = PathBuf::from(override_path);
        if p.is_file() {
            return Some(p);
        }
    }

    let managed = paths.managed_bin_dir.join("ffmpeg.exe");
    if managed.is_file() {
        return Some(managed);
    }

    if let Ok(resource_dir) = app.path().resource_dir() {
        for candidate in [
            resource_dir.join("bin").join("ffmpeg.exe"),
            resource_dir.join("ffmpeg.exe"),
            resource_dir.join("_up_").join("bin").join("ffmpeg.exe"),
        ] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    if let Ok(exe) = env::current_exe() {
        if let Some(dir) = exe.parent() {
            for candidate in [dir.join("ffmpeg.exe"), dir.join("bin").join("ffmpeg.exe")] {
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }

    // Fall back to PATH. `where.exe` gives us an absolute path for diagnostics.
    let output = hidden_command("where.exe").arg("ffmpeg").output().ok()?;
    if output.status.success() {
        let text = String::from_utf8_lossy(&output.stdout);
        if let Some(first) = text.lines().map(str::trim).find(|l| !l.is_empty()) {
            let p = PathBuf::from(first);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    None
}

pub fn detect_tools(app: &AppHandle, paths: &Paths) -> ToolInfo {
    let Some(path) = find_ffmpeg(app, paths) else {
        return ToolInfo::default();
    };
    let path_str = path.to_string_lossy().to_string();
    let mut info = ToolInfo {
        found: true,
        ffmpeg_path: path_str,
        version: "FFmpeg".into(),
        ..Default::default()
    };

    if let Ok(out) = hidden_command(&path).args(["-hide_banner", "-version"]).output() {
        let text = String::from_utf8_lossy(&out.stdout);
        if let Some(first) = text.lines().next() {
            let cleaned = first.split(" Copyright").next().unwrap_or(first).trim();
            if !cleaned.is_empty() {
                info.version = cleaned.replace("ffmpeg version ", "FFmpeg ").replace("ffmpeg ", "FFmpeg ");
            }
        }
    }

    if let Ok(out) = hidden_command(&path)
        .args(["-hide_banner", "-encoders"])
        .output()
    {
        let text = String::from_utf8_lossy(&out.stdout);
        let mut started = false;
        for line in text.lines() {
            if line.trim_start().starts_with("------") {
                started = true;
                continue;
            }
            if !started {
                continue;
            }
            let mut parts = line.split_whitespace();
            let flags = parts.next().unwrap_or("");
            let name = parts.next().unwrap_or("");
            if (flags.starts_with('V') || flags.starts_with('A')) && !name.is_empty() {
                info.encoders.push(name.to_string());
            }
        }
    }

    if let Ok(out) = hidden_command(&path).args(["-hide_banner", "-filters"]).output() {
        let text = String::from_utf8_lossy(&out.stdout);
        info.has_ddagrab = text.lines().any(|l| l.split_whitespace().any(|w| w == "ddagrab"));
        info.has_gdigrab = true;
    }

    info
}

pub fn list_displays() -> Vec<DisplayInfo> {
    let mut displays = Vec::new();
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Graphics::Dxgi::CreateDXGIFactory1;
        let factory = CreateDXGIFactory1::<windows::Win32::Graphics::Dxgi::IDXGIFactory1>();
        if let Ok(factory) = factory {
            let mut adapter_index = 0u32;
            let mut display_index = 0u32;
            loop {
                let Ok(adapter) = factory.EnumAdapters1(adapter_index) else {
                    break;
                };
                let mut output_index = 0u32;
                loop {
                    let Ok(output) = adapter.EnumOutputs(output_index) else {
                        break;
                    };
                    if let Ok(desc) = output.GetDesc() {
                        if desc.AttachedToDesktop.as_bool() {
                            let rect = desc.DesktopCoordinates;
                            let width = (rect.right - rect.left).max(0) as u32;
                            let height = (rect.bottom - rect.top).max(0) as u32;
                            let device_name = String::from_utf16_lossy(&desc.DeviceName)
                                .trim_end_matches('\0')
                                .to_string();
                            displays.push(DisplayInfo {
                                index: display_index,
                                label: format!("Display {} · {} × {}", display_index + 1, width, height),
                                device_name,
                                width,
                                height,
                                x: rect.left,
                                y: rect.top,
                                primary: display_index == 0,
                            });
                            display_index += 1;
                        }
                    }
                    output_index += 1;
                }
                adapter_index += 1;
                if adapter_index > 16 {
                    break;
                }
            }
        }
    }

    if displays.is_empty() {
        displays.push(DisplayInfo {
            index: 0,
            label: "Primary display".into(),
            device_name: String::new(),
            width: 0,
            height: 0,
            x: 0,
            y: 0,
            primary: true,
        });
    }
    displays
}

pub fn system_info() -> SystemInfo {
    SystemInfo {
        displays: list_displays(),
        audio: crate::audio::list_audio_endpoints(),
    }
}
