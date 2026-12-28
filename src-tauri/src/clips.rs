use crate::audio::{MAX_APP_STREAMS, STEM_DIR, STEM_EVENTS, STEM_MODE_FILE};
use crate::config::Config;
use crate::paths::Paths;
use crate::state::Shared;
use crate::tools::hidden_command;
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const GB: u64 = 1024 * 1024 * 1024;
/// Makes each export list file name unique when two saves overlap.
static EXPORT_SEQ: AtomicU64 = AtomicU64::new(1);

/// One separate audio track inside a clip file, recorded from one app (or
/// the microphone) when the buffer was running with app tracks on.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct ClipStem {
    pub name: String,
    /// Audio stream index in the clip file (`a:track`): 1 is the first stem.
    /// Stream `a:0` is always the full mix.
    pub track: u32,
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Clip {
    pub id: String,
    pub path: String,
    pub file_name: String,
    pub title: String,
    pub created_at: i64,
    pub duration_ms: u64,
    pub size_bytes: u64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: String,
    pub encoder: String,
    pub pinned: bool,
    pub thumbnail: String,
    pub source: String,
    /// Per-app audio tracks in the clip file. Empty for clips without them.
    pub stems: Vec<ClipStem>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct Library {
    pub version: u32,
    pub clips: Vec<Clip>,
}

#[derive(Clone, Debug, Default)]
pub struct Segment {
    pub file: String,
    pub start: f64,
    pub end: f64,
}

#[derive(Serialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct DiskInfo {
    pub clips_dir: String,
    pub free_bytes: u64,
    pub total_bytes: u64,
    pub library_bytes: u64,
    pub library_count: usize,
    pub buffer_estimate_bytes: u64,
    pub cap_bytes: u64,
}

#[derive(Debug, Default)]
pub struct MediaProbe {
    pub duration_ms: u64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: String,
    pub has_audio: bool,
    /// Channel layout from the FFmpeg stream line (for example "stereo" or "5.1").
    pub audio_layout: String,
}

/// A piece of the source clip that is kept in an edited copy, in source time.
#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct EditSegment {
    pub start_ms: u64,
    pub end_ms: u64,
}

/// Playback level of one app track (0.0 to 2.0, 100% when missing).
#[derive(Deserialize, Serialize, Clone, Debug, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct TrackGain {
    pub track: u32,
    pub gain: f64,
}

impl Default for TrackGain {
    fn default() -> Self {
        Self { track: 0, gain: 1.0 }
    }
}

/// A range of the source clip where a bleep tone replaces the sound.
#[derive(Deserialize, Serialize, Clone, Debug, Default, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct BleepRange {
    pub start_ms: u64,
    pub end_ms: u64,
}

#[derive(Deserialize, Clone, Debug)]
#[serde(default, rename_all = "camelCase")]
pub struct EditOptions {
    pub start_ms: u64,
    pub end_ms: u64,
    pub aspect: String,
    pub speed: f64,
    pub muted: bool,
    pub look: String,
    /// Master gain from 0.0 to 2.0 (0% to 200%).
    pub volume: f64,
    /// Left and right channel trims from 0.0 to 2.0 (0% to 200%).
    pub left: f64,
    pub right: f64,
    /// Kept pieces of the clip in source time. Empty keeps `start_ms..end_ms`.
    pub segments: Vec<EditSegment>,
    /// Per-app track levels for clips that have `stems` in the library.
    pub tracks: Vec<TrackGain>,
    /// Bleep ranges in source time.
    pub bleeps: Vec<BleepRange>,
}

impl Default for EditOptions {
    fn default() -> Self {
        Self {
            start_ms: 0,
            end_ms: 0,
            aspect: "original".into(),
            speed: 1.0,
            muted: false,
            look: "original".into(),
            volume: 1.0,
            left: 1.0,
            right: 1.0,
            segments: Vec::new(),
            tracks: Vec::new(),
            bleeps: Vec::new(),
        }
    }
}

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn path_in_dir(path: &Path, dir: &Path) -> bool {
    match (fs::canonicalize(path), fs::canonicalize(dir)) {
        (Ok(p), Ok(d)) => p.starts_with(d),
        _ => path.parent() == Some(dir),
    }
}

pub fn read_library(paths: &Paths, clips_dir: &Path) -> Library {
    let _ = fs::create_dir_all(clips_dir);
    let mut lib = fs::read_to_string(&paths.library_file)
        .ok()
        .and_then(|text| serde_json::from_str::<Library>(&text).ok())
        .unwrap_or_else(|| Library {
            version: 1,
            clips: Vec::new(),
        });
    lib.version = 1;
    lib.clips.retain(|c| {
        let p = Path::new(&c.path);
        p.is_file() && path_in_dir(p, clips_dir)
    });
    lib
}

pub fn save_library(shared: &Arc<Shared>) -> Result<(), String> {
    let lib = shared.library.lock().unwrap_or_else(|e| e.into_inner()).clone();
    save_library_to(&shared.paths, &lib)
}

fn save_library_to(paths: &Paths, lib: &Library) -> Result<(), String> {
    fs::create_dir_all(&paths.data_dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_string_pretty(lib).map_err(|e| e.to_string())?;
    let tmp = paths.library_file.with_extension("json.tmp");
    fs::write(&tmp, json).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &paths.library_file).map_err(|e| e.to_string())
}

pub fn read_segment_list(path: &Path) -> Vec<Segment> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    // Ignore an incomplete last record during an append.
    for line in text.split_inclusive('\n').filter(|line| line.ends_with('\n')) {
        let mut parts = line.split(',');
        let Some(file) = parts.next() else { continue };
        let Some(start) = parts.next().and_then(|s| s.trim().parse::<f64>().ok()) else {
            continue;
        };
        let Some(end) = parts.next().and_then(|s| s.trim().parse::<f64>().ok()) else {
            continue;
        };
        let Some(index) = file.strip_prefix("seg-").and_then(|s| s.strip_suffix(".mkv")) else { continue };
        if index.len() == 6 && index.bytes().all(|b| b.is_ascii_digit())
            && parts.next().is_none() && start >= 0.0 && end.is_finite() && end > start {
            out.push(Segment {
                file: file.trim().to_string(),
                start,
                end,
            });
        }
    }
    out
}

pub fn probe_media(ffmpeg: &str, file: &Path) -> Result<MediaProbe, String> {
    let out = hidden_command(ffmpeg)
        .args(["-hide_banner", "-i"])
        .arg(file)
        .output()
        .map_err(|e| format!("Could not inspect the clip: {e}"))?;
    let text = String::from_utf8_lossy(&out.stderr);
    let mut probe = MediaProbe::default();

    for line in text.lines() {
        let trimmed = line.trim_start();
        if probe.duration_ms == 0 && trimmed.contains("Duration:") {
            if let Some(pos) = trimmed.find("Duration:") {
                let rest = trimmed[pos + "Duration:".len()..].trim_start();
                let stamp = rest.split(',').next().unwrap_or("").trim();
                probe.duration_ms = parse_duration_ms(stamp).unwrap_or(0);
            }
        }
        if !probe.has_audio && trimmed.starts_with("Stream") && trimmed.contains("Audio:") {
            probe.has_audio = true;
            let after = trimmed.split("Audio:").nth(1).unwrap_or("");
            let fields: Vec<&str> = after.split(',').map(|part| part.trim()).collect();
            if let Some(rate) = fields.iter().position(|part| part.ends_with("Hz")) {
                if let Some(layout) = fields.get(rate + 1) {
                    probe.audio_layout = layout.to_string();
                }
            }
        }
        if probe.width == 0 && trimmed.starts_with("Stream") && trimmed.contains("Video:") {
            let after = trimmed.split("Video:").nth(1).unwrap_or("").trim();
            let codec = after
                .split_whitespace()
                .next()
                .unwrap_or("")
                .trim_end_matches(',')
                .split('(')
                .next()
                .unwrap_or("")
                .to_string();
            probe.codec = codec;

            for token in after.split([',', ' ', '[', ']', '(', ')']) {
                if let Some((w, h)) = parse_dimensions(token) {
                    probe.width = w;
                    probe.height = h;
                    break;
                }
            }

            let words: Vec<&str> = after.split_whitespace().collect();
            for pair in words.windows(2) {
                // FFmpeg writes "58.96 fps," with a trailing comma on stream lines.
                if pair[1].trim_end_matches([',', ';']) == "fps" {
                    if let Ok(v) = pair[0].parse::<f64>() {
                        probe.fps = v;
                        break;
                    }
                }
            }
            if probe.fps == 0.0 {
                for pair in words.windows(2) {
                    if pair[1].trim_end_matches([',', ';']) == "tbr" {
                        probe.fps = pair[0].parse::<f64>().unwrap_or(0.0);
                        break;
                    }
                }
            }
        }
    }

    if probe.duration_ms == 0 && probe.codec.is_empty() {
        return Err("The clip could not be read by FFmpeg.".into());
    }
    Ok(probe)
}

fn parse_duration_ms(stamp: &str) -> Option<u64> {
    let mut parts = stamp.split(':');
    let hours: f64 = parts.next()?.parse().ok()?;
    let minutes: f64 = parts.next()?.parse().ok()?;
    let seconds: f64 = parts.next()?.parse().ok()?;
    let ms = (hours * 3600.0 + minutes * 60.0 + seconds) * 1000.0;
    if ms.is_finite() && ms >= 0.0 {
        Some(ms as u64)
    } else {
        None
    }
}

fn parse_dimensions(token: &str) -> Option<(u32, u32)> {
    let (w, h) = token.split_once('x')?;
    if !w.chars().all(|c| c.is_ascii_digit()) || !h.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let w: u32 = w.parse().ok()?;
    let h: u32 = h.parse().ok()?;
    if (16..=16384).contains(&w) && (16..=16384).contains(&h) {
        Some((w, h))
    } else {
        None
    }
}

pub fn make_thumbnail(ffmpeg: &str, source: &Path, dest: &Path, duration_ms: u64) -> bool {
    let Some(parent) = dest.parent() else {
        return false;
    };
    if fs::create_dir_all(parent).is_err() {
        return false;
    }
    let at = if duration_ms > 1500 { 0.5 } else { 0.0 };
    let part = dest.with_file_name(format!(
        "{}.part.jpg",
        dest.file_stem().and_then(|s| s.to_str()).unwrap_or("thumb")
    ));
    for offset in [at, 0.0] {
        let status = hidden_command(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-ss"])
            .arg(format!("{offset:.2}"))
            .arg("-i")
            .arg(source)
            .args(["-frames:v", "1", "-vf", "scale=640:-2:flags=lanczos", "-q:v", "4"])
            .arg(&part)
            .status();
        if let Ok(s) = status {
            if s.success() && part.is_file() && fs::metadata(&part).map(|m| m.len() > 0).unwrap_or(false) {
                let _ = fs::rename(&part, dest);
                return true;
            }
        }
    }
    let _ = fs::remove_file(&part);
    false
}

fn thumb_for(paths: &Paths, id: &str) -> PathBuf {
    paths.thumbs_dir.join(format!("{id}.jpg"))
}

pub fn reconcile_library(shared: &Arc<Shared>, clips_dir: &Path) -> Library {
    let _ = fs::create_dir_all(clips_dir);
    let mut lib = read_library(&shared.paths, clips_dir);
    let ffmpeg = if shared.tools.found {
        Some(shared.tools.ffmpeg_path.clone())
    } else {
        None
    };

    // Existing entries: make sure thumbnails still exist.
    if let Some(ff) = ffmpeg.as_deref() {
        for clip in lib.clips.iter_mut() {
            let thumb = thumb_for(&shared.paths, &clip.id);
            let has_thumb = !clip.thumbnail.is_empty() && Path::new(&clip.thumbnail).is_file();
            if !has_thumb {
                let dest = if clip.thumbnail.is_empty() {
                    thumb.clone()
                } else {
                    PathBuf::from(&clip.thumbnail)
                };
                if make_thumbnail(ff, Path::new(&clip.path), &dest, clip.duration_ms) {
                    clip.thumbnail = dest.to_string_lossy().to_string();
                }
            }
        }
    }

    let mut known: HashSet<String> = lib
        .clips
        .iter()
        .map(|c| {
            fs::canonicalize(&c.path)
                .unwrap_or_else(|_| PathBuf::from(&c.path))
                .to_string_lossy()
                .to_lowercase()
        })
        .collect();
    let mut ids: HashSet<String> = lib.clips.iter().map(|c| c.id.clone()).collect();

    if let (Some(ff), Ok(entries)) = (ffmpeg.as_deref(), fs::read_dir(clips_dir)) {
        let mut found: Vec<PathBuf> = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if !matches!(ext.as_str(), "mp4" | "mkv") {
                continue;
            }
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if !name.starts_with("Glint_") {
                continue;
            }
            let key = fs::canonicalize(&path)
                .unwrap_or_else(|_| path.clone())
                .to_string_lossy()
                .to_lowercase();
            if known.insert(key) {
                found.push(path);
            }
        }
        found.sort();
        for path in found {
            let Ok(info) = probe_media(ff, &path) else {
                continue;
            };
            if info.duration_ms == 0 {
                continue;
            }
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or("Glint_clip")
                .to_string();
            let mut id = stem.clone();
            let mut n = 2;
            while ids.contains(&id) {
                id = format!("{stem}-{n}");
                n += 1;
            }
            ids.insert(id.clone());
            let size = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let created_at = fs::metadata(&path)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or_else(now_ms);
            let thumb = thumb_for(&shared.paths, &id);
            let thumbnail = if make_thumbnail(ff, &path, &thumb, info.duration_ms) {
                thumb.to_string_lossy().to_string()
            } else {
                String::new()
            };
            lib.clips.push(Clip {
                id,
                path: path.to_string_lossy().to_string(),
                file_name: path.file_name().and_then(|s| s.to_str()).unwrap_or("").to_string(),
                title: stem,
                created_at,
                duration_ms: info.duration_ms,
                size_bytes: size,
                width: info.width,
                height: info.height,
                fps: info.fps,
                codec: info.codec,
                encoder: String::new(),
                pinned: false,
                thumbnail,
                source: "imported".into(),
                stems: Vec::new(),
            });
        }
    }

    lib.clips.sort_by_key(|clip| std::cmp::Reverse(clip.created_at));
    if let Ok(mut guard) = shared.library.lock() {
        *guard = lib.clone();
    }
    let _ = save_library_to(&shared.paths, &lib);
    lib
}

fn unique_stem(dir: &Path, base: &str) -> String {
    let mut stem = base.to_string();
    let mut n = 2;
    loop {
        let final_path = dir.join(format!("{stem}.mp4"));
        let part_path = dir.join(format!("{stem}.part.mp4"));
        if !final_path.exists() && !part_path.exists() {
            return stem;
        }
        stem = format!("{base}_{n}");
        n += 1;
    }
}

fn clip_stem_now() -> String {
    format!("Glint_{}", Local::now().format("%Y-%m-%d_%H-%M-%S"))
}

fn edit_stem_now() -> String {
    format!("Glint_{}_edit", Local::now().format("%Y-%m-%d_%H-%M-%S"))
}

const EDIT_ASPECTS: [&str; 5] = ["original", "16:9", "1:1", "9:16", "4:5"];
const EDIT_SPEEDS: [f64; 4] = [0.5, 1.0, 1.5, 2.0];
const EDIT_LOOKS: [&str; 5] = ["original", "vivid", "warm", "cool", "mono"];

fn even_dimension(value: u32) -> u32 {
    (value & !1).max(2)
}

/// Center-crops the frame to the requested aspect ratio.
fn crop_for_aspect(aspect: &str, width: u32, height: u32) -> Option<String> {
    let ratio = match aspect {
        "16:9" => 16.0 / 9.0,
        "1:1" => 1.0,
        "9:16" => 9.0 / 16.0,
        "4:5" => 4.0 / 5.0,
        _ => return None,
    };
    if width < 2 || height < 2 {
        return None;
    }
    let (raw_w, raw_h) = if width as f64 / height as f64 > ratio {
        (height as f64 * ratio, height as f64)
    } else {
        (width as f64, width as f64 / ratio)
    };
    let crop_w = even_dimension(raw_w.round() as u32).min(even_dimension(width));
    let crop_h = even_dimension(raw_h.round() as u32).min(even_dimension(height));
    let x = (width - crop_w) / 2;
    let y = (height - crop_h) / 2;
    Some(format!("crop={crop_w}:{crop_h}:{x}:{y}"))
}

/// Look filters for export. Warm and cool use channel gains that match the
/// preview matrices in `ui/index.html` (#look-warm, #look-cool).
fn look_filter(look: &str) -> Option<&'static str> {
    match look {
        "vivid" => Some("eq=saturation=1.25:contrast=1.06"),
        "warm" => Some("colorchannelmixer=rr=1.08:gg=1.02:bb=0.92"),
        "cool" => Some("colorchannelmixer=rr=0.94:gg=1:bb=1.08"),
        "mono" => Some("hue=s=0,eq=contrast=1.05"),
        _ => None,
    }
}

/// Keeps edit gains inside 0% to 200%. Missing or odd values fall back to 100%.
fn gain_value(value: f64, default: f64) -> f64 {
    if value.is_finite() {
        value.clamp(0.0, 2.0)
    } else {
        default
    }
}

/// Fold-down weight of a channel on each side before normalization: fronts at
/// 1.0, center and surrounds at 1/sqrt(2), back and top centers at 0.5. These
/// match FFmpeg's stereo downmix. LFE and channels FFmpeg leaves out of a
/// stereo mix weigh nothing.
const SIDE: f64 = std::f64::consts::FRAC_1_SQRT_2;
const CHANNEL_FOLD: &[(&str, f64, f64)] = &[
    ("FL", 1.0, 0.0), ("FR", 0.0, 1.0), ("FC", SIDE, SIDE), ("LFE", 0.0, 0.0),
    ("BL", SIDE, 0.0), ("BR", 0.0, SIDE), ("FLC", 1.0, 0.0), ("FRC", 0.0, 1.0),
    ("BC", 0.5, 0.5), ("SL", SIDE, 0.0), ("SR", 0.0, SIDE), ("TC", 0.5, 0.5),
    ("TFL", 1.0, 0.0), ("TFC", SIDE, SIDE), ("TFR", 0.0, 1.0), ("TBL", SIDE, 0.0),
    ("TBC", 0.5, 0.5), ("TBR", 0.0, SIDE), ("DL", 1.0, 0.0), ("DR", 0.0, 1.0),
    ("WL", 0.0, 0.0), ("WR", 0.0, 0.0), ("SDL", 0.0, 0.0), ("SDR", 0.0, 0.0),
    ("LFE2", 0.0, 0.0), ("TSL", SIDE, 0.0), ("TSR", 0.0, SIDE), ("BFC", SIDE, SIDE),
    ("BFL", 1.0, 0.0), ("BFR", 0.0, 1.0), ("SSL", 0.0, 0.0), ("SSR", 0.0, 0.0),
    ("TTL", 0.0, 0.0), ("TTR", 0.0, 0.0), ("BIL", 1.0, 0.0), ("BIR", 0.0, 1.0),
];

/// Standard FFmpeg channel layouts: name and channels in stream order, as
/// printed by `ffmpeg -layouts`. Layouts added by FFmpeg 9 are included, and
/// older names such as 5.1.2 keep working because back and side channels fold
/// down the same way.
const LAYOUTS: &[(&str, &str)] = &[
    ("mono", "FC"),
    ("stereo", "FL+FR"),
    ("2.1", "FL+FR+LFE"),
    ("3.0", "FL+FR+FC"),
    ("3.0(back)", "FL+FR+BC"),
    ("4.0", "FL+FR+FC+BC"),
    ("quad", "FL+FR+BL+BR"),
    ("quad(side)", "FL+FR+SL+SR"),
    ("3.1", "FL+FR+FC+LFE"),
    ("5.0", "FL+FR+FC+BL+BR"),
    ("5.0(side)", "FL+FR+FC+SL+SR"),
    ("4.1", "FL+FR+FC+LFE+BC"),
    ("5.1", "FL+FR+FC+LFE+BL+BR"),
    ("5.1(side)", "FL+FR+FC+LFE+SL+SR"),
    ("6.0", "FL+FR+FC+BC+SL+SR"),
    ("6.0(front)", "FL+FR+FLC+FRC+SL+SR"),
    ("3.1.2", "FL+FR+FC+LFE+TFL+TFR"),
    ("hexagonal", "FL+FR+FC+BL+BR+BC"),
    ("6.1", "FL+FR+FC+LFE+BC+SL+SR"),
    ("6.1(back)", "FL+FR+FC+LFE+BL+BR+BC"),
    ("6.1(front)", "FL+FR+LFE+FLC+FRC+SL+SR"),
    ("7.0", "FL+FR+FC+BL+BR+SL+SR"),
    ("7.0(front)", "FL+FR+FC+FLC+FRC+SL+SR"),
    ("7.1", "FL+FR+FC+LFE+BL+BR+SL+SR"),
    ("7.1(wide)", "FL+FR+FC+LFE+BL+BR+FLC+FRC"),
    ("7.1(wide-side)", "FL+FR+FC+LFE+FLC+FRC+SL+SR"),
    ("5.1.2", "FL+FR+FC+LFE+SL+SR+TFL+TFR"),
    ("5.1.2(back)", "FL+FR+FC+LFE+BL+BR+TFL+TFR"),
    ("octagonal", "FL+FR+FC+BL+BR+BC+SL+SR"),
    ("cube", "FL+FR+BL+BR+TFL+TFR+TBL+TBR"),
    ("5.1.4", "FL+FR+FC+LFE+SL+SR+TFL+TFR+TBL+TBR"),
    ("5.1.6", "FL+FR+FC+LFE+SL+SR+TC+TFL+TFC+TFR+TBL+TBR"),
    ("7.1.2", "FL+FR+FC+LFE+BL+BR+SL+SR+TFL+TFR"),
    ("7.1.4", "FL+FR+FC+LFE+BL+BR+SL+SR+TFL+TFR+TBL+TBR"),
    ("7.1.6", "FL+FR+FC+LFE+BL+BR+SL+SR+TC+TFL+TFC+TFR+TBL+TBR"),
    ("7.2.3", "FL+FR+FC+LFE+BL+BR+SL+SR+TFL+TFR+TBC+LFE2"),
    ("9.1.4", "FL+FR+FC+LFE+BL+BR+FLC+FRC+SL+SR+TFL+TFR+TBL+TBR"),
    ("9.1.6", "FL+FR+FC+LFE+BL+BR+FLC+FRC+SL+SR+TFL+TFR+TBL+TBR+TSL+TSR"),
    ("hexadecagonal", "FL+FR+FC+BL+BR+BC+SL+SR+TFL+TFC+TFR+TBL+TBC+TBR+WL+WR"),
    ("binaural", "BIL+BIR"),
    ("downmix", "DL+DR"),
    ("22.2", "FL+FR+FC+LFE+BL+BR+FLC+FRC+BC+SL+SR+TC+TFL+TFC+TFR+TBL+TBC+TBR+LFE2+TSL+TSR+BFC+BFL+BFR"),
];

/// Stereo fold-down weights for a channel name.
fn channel_fold(name: &str) -> Option<(f64, f64)> {
    CHANNEL_FOLD
        .iter()
        .find(|(known, _, _)| name.eq_ignore_ascii_case(known))
        .map(|&(_, left, right)| (left, right))
}

const MAX_CHANNELS: usize = 64;

/// Returns the stereo fold-down weights of a layout's channels in stream
/// order: a standard layout name from `LAYOUTS`, or a custom list such as
/// `FL+FR+FC+BC` as FFmpeg prints it. Custom lists skip channel names this
/// fold-down does not use, the same way FFmpeg's own stereo mix drops them.
fn layout_weights(layout: &str) -> Option<([(f64, f64); MAX_CHANNELS], usize)> {
    let name = layout.trim();
    let (list, custom) = match LAYOUTS.iter().find(|(known, _)| name.eq_ignore_ascii_case(known)) {
        Some(&(_, list)) => (list, false),
        None if name.contains('+') => (name, true),
        None => return None,
    };
    let mut weights = [(0.0, 0.0); MAX_CHANNELS];
    let mut len = 0;
    for token in list.split('+') {
        match channel_fold(token.trim()) {
            Some(pair) => {
                if len == MAX_CHANNELS {
                    return None;
                }
                weights[len] = pair;
                len += 1;
            }
            None if custom => {}
            None => return None,
        }
    }
    (len > 0).then_some((weights, len))
}

/// Writes one side of the pan filter. Weights are cut down to steps of
/// 1/100000, so a side never adds up to more than 1.0 at full gain. An exact
/// 1.0 is cut to 0.99999: `pan` sends a matrix of only 0s and 1s through a
/// channel-map path that rejects some layouts (binaural, for example), while
/// the matrix path used for every other weight accepts them all.
fn push_fold(out: &mut String, weights: &[(f64, f64)], gain: f64, mono: bool, left: bool) {
    let mut first = true;
    for (index, &(l, r)) in weights.iter().enumerate() {
        let weight = if mono {
            1.0
        } else if left {
            l
        } else {
            r
        };
        if weight <= 0.0 {
            continue;
        }
        if !first {
            out.push('+');
        }
        first = false;
        let mut units = (weight * gain * 100_000.0 + 1e-6).floor() as u32;
        if units == 100_000 {
            units = 99_999;
        }
        let _ = write!(out, "{:.5}*c{index}", units as f64 / 100_000.0);
    }
    if first {
        out.push_str("0.00000*c0");
    }
}

/// Fallback for layouts this code cannot name: FFmpeg's own stereo downmix,
/// forced to normalize (`rematrix_maxval=1`) inside the filter graph so the
/// input trims still run first, then the left and right gains.
fn resample_gain_filter(gain_left: f64, gain_right: f64) -> String {
    format!(
        "aresample=ochl=stereo:rematrix_maxval=1,pan=stereo|c0={gain_left:.4}*c0|c1={gain_right:.4}*c1"
    )
}

/// Builds the stereo fold-down and channel gains for the audio filter chain.
///
/// Standard and custom layouts fold down in one `pan` filter, with weights
/// from `CHANNEL_FOLD` scaled so the left and right sides each add up to 1.0.
/// A full-scale mix on every channel therefore stays at full scale, and the
/// left and right gains then set the final level. Mono plays at full level on
/// both sides. Unknown layouts fall back to a normalized `aresample`.
fn gain_filter(layout: &str, gain_left: f64, gain_right: f64) -> String {
    let Some((weights, len)) = layout_weights(layout) else {
        return resample_gain_filter(gain_left, gain_right);
    };
    let weights = &weights[..len];
    let mono = len == 1;
    let (mut left_sum, mut right_sum) = (0.0, 0.0);
    for &(l, r) in weights {
        left_sum += if mono { 1.0 } else { l };
        right_sum += if mono { 1.0 } else { r };
    }
    // Scale down only: a fold-down never gets louder than its loudest channel.
    let peak = left_sum.max(right_sum);
    if peak <= 0.0 {
        return resample_gain_filter(gain_left, gain_right);
    }
    let norm = if peak > 1.0 { 1.0 / peak } else { 1.0 };
    let mut out = String::with_capacity(32 + len * 16);
    out.push_str("pan=stereo|c0=");
    push_fold(&mut out, weights, norm * gain_left, mono, true);
    out.push_str("|c1=");
    push_fold(&mut out, weights, norm * gain_right, mono, false);
    out
}

fn concat_list_line(path: &Path) -> String {
    let escaped = path.to_string_lossy().replace('\\', "/").replace('\'', "'\\''");
    format!("file '{escaped}'\n")
}

/// Checks a finished export against what was asked for. Ring segments that
/// were out of step used to export as a stretched file that played badly or
/// not at all; a clear error is better than keeping such a clip.
fn export_problem(info: &MediaProbe, expected_secs: f64, fps_hint: u32) -> Option<String> {
    let got_ms = info.duration_ms as f64;
    let want_ms = expected_secs.max(0.0) * 1000.0;
    if got_ms > want_ms * 1.03 + 800.0 || got_ms + 800.0 < want_ms * 0.9 {
        return Some(format!(
            "The clip came out {:.0} s long instead of {:.0} s, so it was not saved. Try again; if it repeats, restart the buffer.",
            got_ms / 1000.0,
            expected_secs.max(0.0)
        ));
    }
    if fps_hint > 0 && info.fps > 0.0 && info.fps < fps_hint as f64 * 0.6 {
        return Some(format!(
            "The clip came out at {:.0} fps instead of {fps_hint} fps, so it was not saved. Try again; if it repeats, restart the buffer.",
            info.fps
        ));
    }
    None
}

fn saved_end(shared: &Shared, dir: &Path) -> f64 {
    shared.last_replay.lock().unwrap_or_else(|e| e.into_inner())
        .as_ref().filter(|(path, _)| path == dir).map_or(0.0, |(_, end)| *end)
}

pub fn recovery_available(shared: &Shared, dir: &Path, csv: &Path) -> bool {
    let saved = saved_end(shared, dir);
    read_segment_list(csv).last().is_some_and(|seg| seg.end > saved)
}

/// Only return footage newer than the press (live) or the last save (recovery).
fn wait_for_segments(
    mut read: impl FnMut() -> Vec<Segment>,
    quitting: impl Fn() -> bool,
    baseline: f64,
    patience: Duration,
    poll: Duration,
) -> Result<Vec<Segment>, String> {
    let started = Instant::now();

    loop {
        if quitting() {
            return Err("Glint is closing, so the clip was not saved.".into());
        }
        let segs = read();
        if segs.last().is_some_and(|s| s.end > baseline) {
            return Ok(segs);
        }
        if started.elapsed() >= patience {
            return if segs.is_empty() {
                Err("The buffer has no finished footage yet. Let it run for a moment and try again.".into())
            } else if patience.is_zero() {
                Err("That footage has already been saved.".into())
            } else {
                Err("No new replay footage arrived. Wait for capture to resume and try again.".into())
            };
        }
        thread::sleep(poll);
    }
}

pub struct ExportJob {
    pub run_dir: PathBuf,
    pub list_csv: PathBuf,
    pub requested_secs: u32,
    pub ring_count: u32,
    pub fps_hint: u32,
    pub live: bool,
    pub reply: Sender<Result<Clip, String>>,
}

pub fn spawn_export(shared: Arc<Shared>, job: ExportJob) {
    let ExportJob {
        run_dir,
        list_csv,
        requested_secs,
        ring_count,
        fps_hint,
        live,
        reply,
    } = job;
    shared.saving.fetch_add(1, Ordering::SeqCst);
    shared.emit("clip-saving", serde_json::json!({ "seconds": requested_secs }));
    let worker = shared.clone();
    thread::spawn(move || {
        let result = export_now(&worker, &run_dir, &list_csv, requested_secs, ring_count, fps_hint, live);
        worker.saving.fetch_sub(1, Ordering::SeqCst);
        match result {
            Ok(clip) => {
                worker.emit("clip-saved", clip.clone());
                let _ = reply.send(Ok(clip));
            }
            Err(error) => {
                worker.log(format!("Clip save failed: {error}"));
                worker.emit("clip-failed", serde_json::json!({ "error": error }));
                let _ = reply.send(Err(error));
            }
        }
    });
}

fn choose_segments(run_dir: &Path, segments: &[Segment], ring_count: u32, requested_secs: u32) -> Result<Vec<Segment>, String> {
    // One slot is still open for writing.
    let start_at = segments.len().saturating_sub(ring_count.saturating_sub(1) as usize);
    let recent = &segments[start_at..];
    let mut chosen: Vec<Segment> = Vec::new();
    let mut total = 0.0f64;
    for seg in recent.iter().rev() {
        let file = run_dir.join(&seg.file);
        if !file.is_file() || fs::metadata(&file).map(|m| m.len() == 0).unwrap_or(true) {
            if chosen.is_empty() {
                return Err("The latest replay segment is unavailable. Please try again.".into());
            }
            break;
        }
        chosen.push(seg.clone());
        total += seg.end - seg.start;
        if total >= requested_secs as f64 {
            break;
        }
    }
    chosen.reverse();
    if chosen.is_empty() {
        return Err("The buffer has no finished footage yet. Let it run for a moment and try again.".into());
    }

    Ok(chosen)
}

fn mux_replay(ffmpeg: &str, list_path: &Path, part_path: &Path) -> std::io::Result<std::process::Output> {
    hidden_command(ffmpeg)
        .args(["-hide_banner", "-loglevel", "warning", "-y", "-fflags", "+genpts", "-f", "concat", "-safe", "0", "-i"])
        .arg(list_path)
        .args(["-map", "0", "-c", "copy", "-movflags", "+faststart", "-avoid_negative_ts", "make_zero"])
        .arg(part_path)
        .output()
}

fn export_now(
    shared: &Arc<Shared>,
    run_dir: &Path,
    list_csv: &Path,
    requested_secs: u32,
    ring_count: u32,
    fps_hint: u32,
    live: bool,
) -> Result<Clip, String> {
    if !shared.tools.found {
        return Err("The FFmpeg engine is missing, so the clip could not be exported.".into());
    }
    let ffmpeg = shared.tools.ffmpeg_path.clone();
    let cfg = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let clips_dir = cfg.clips_dir(&shared.paths);
    fs::create_dir_all(&clips_dir).map_err(|e| format!("Could not open the clips folder: {e}"))?;

    // Wait for the segment that was open when the hotkey fired to close. This
    // captures the moment in full without stopping or interrupting the buffer.
    // `baseline` is the newest closed segment when the save was requested, so
    // one new segment ending after it is the segment that contains the press.
    // Do not add elapsed wall time here: segment timestamps advance at media
    // speed, not slightly faster, so that would wait forever for some presses.
    // A kept ring is no longer written, so it will not close another segment
    // and its newest closed seconds are used at once.
    let patience = if live {
        Duration::from_millis(2500)
    } else {
        Duration::ZERO
    };
    let saved = saved_end(shared, run_dir);
    let baseline = if live {
        // A transient CSV rewrite must not reset the press to time zero.
        let current = read_segment_list(list_csv);
        saved.max(current.last().ok_or("The replay buffer is not ready yet.")?.end)
    } else {
        saved
    };
    let segments = wait_for_segments(
        || read_segment_list(list_csv),
        || shared.quitting.load(Ordering::SeqCst),
        baseline,
        patience,
        Duration::from_millis(70),
    )?;

    let chosen = choose_segments(run_dir, &segments, ring_count, requested_secs)?;
    let list_path = run_dir.join(format!(
        "export-{}-{}.txt",
        now_ms(),
        EXPORT_SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let mut list_text = String::new();
    for seg in &chosen {
        list_text.push_str(&concat_list_line(&run_dir.join(&seg.file)));
    }
    fs::write(&list_path, list_text).map_err(|e| format!("Could not prepare the clip export: {e}"))?;

    let stem = unique_stem(&clips_dir, &clip_stem_now());
    let part_path = clips_dir.join(format!("{stem}.part.mp4"));
    let final_path = clips_dir.join(format!("{stem}.mp4"));
    // Never truncate an existing export if another writer claimed the name.
    if let Err(e) = fs::File::create_new(&part_path) {
        let _ = fs::remove_file(&list_path);
        return Err(format!("Could not start the clip file: {e}"));
    }

    let spawned = mux_replay(&ffmpeg, &list_path, &part_path);
    let _ = fs::remove_file(&list_path);
    let output = match spawned {
        Ok(output) => output,
        Err(e) => {
            let _ = fs::remove_file(&part_path);
            return Err(format!("The clip export could not start: {e}"));
        }
    };

    if !output.status.success() {
        let _ = fs::remove_file(&part_path);
        let err = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = err.lines().rev().take(3).collect();
        return Err(format!(
            "The clip export failed. {}",
            tail.into_iter().rev().collect::<Vec<_>>().join(" ")
        ));
    }
    if !part_path.is_file() || fs::metadata(&part_path).map(|m| m.len() == 0).unwrap_or(true) {
        let _ = fs::remove_file(&part_path);
        return Err("The clip export produced an empty file.".into());
    }

    // Separate app tracks recorded with the buffer become extra audio streams
    // in the saved clip. Without them the clip simply keeps the master mix.
    let mut clip_stems: Vec<ClipStem> = Vec::new();
    let clip_start = chosen[0].start;
    let clip_end = chosen.last().map(|seg| seg.end).unwrap_or(clip_start);
    match attach_app_stems(&ffmpeg, run_dir, &part_path, clip_start, clip_end) {
        Ok(Some(stems)) => clip_stems = stems,
        Ok(None) => {}
        Err(e) => shared.log(format!("Clip saved without app tracks: {e}")),
    }

    // Read the finished file back before it enters the library. A clip that is
    // stretched or at the wrong frame rate would not play right, so it is not
    // kept. Missing sound is logged, but the picture is still saved.
    let info = match probe_media(&ffmpeg, &part_path) {
        Ok(info) => info,
        Err(e) => {
            let _ = fs::remove_file(&part_path);
            shared.log(format!("Clip export rejected: {e}"));
            return Err("The saved clip could not be read back, so it was not kept. Try again.".into());
        }
    };
    let expected_secs = (clip_end - clip_start).max(0.0);
    if let Some(problem) = export_problem(&info, expected_secs, fps_hint) {
        let _ = fs::remove_file(&part_path);
        shared.log(format!(
            "Clip export rejected: {problem} ({} segments, expected {:.2} s, got {:.2} s at {:.2} fps, audio {})",
            chosen.len(),
            expected_secs,
            info.duration_ms as f64 / 1000.0,
            info.fps,
            info.has_audio
        ));
        return Err(problem);
    }
    if cfg.audio_enabled() && !info.has_audio {
        shared.log("Clip saved without sound: the ring segments held no audio.");
    }

    fs::rename(&part_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&part_path);
        format!("Could not finish the clip file: {e}")
    })?;

    *shared.last_replay.lock().unwrap_or_else(|e| e.into_inner()) = Some((run_dir.to_owned(), clip_end));
    let size = fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
    let id = stem.clone();
    let thumb_path = thumb_for(&shared.paths, &id);
    let thumbnail = if make_thumbnail(&ffmpeg, &final_path, &thumb_path, info.duration_ms) {
        thumb_path.to_string_lossy().to_string()
    } else {
        String::new()
    };

    let clip = Clip {
        id,
        path: final_path.to_string_lossy().to_string(),
        file_name: format!("{stem}.mp4"),
        title: stem,
        created_at: now_ms(),
        duration_ms: info.duration_ms,
        size_bytes: size,
        width: info.width,
        height: info.height,
        fps: info.fps,
        codec: info.codec,
        encoder: cfg.codec.clone(),
        pinned: false,
        thumbnail,
        source: "buffer".into(),
        stems: clip_stems,
    };

    {
        let mut lib = shared.library.lock().unwrap_or_else(|e| e.into_inner());
        lib.clips.insert(0, clip.clone());
        let snapshot = lib.clone();
        drop(lib);
        let _ = save_library_to(&shared.paths, &snapshot);
    }

    let freed = cleanup_storage(shared, &cfg);
    if freed > 0 {
        shared.log(format!("Storage cap: removed {:.1} MB of old clips.", freed as f64 / 1_048_576.0));
    }

    shared.log(format!(
        "Clip saved: {} ({:.1}s, {:.1} MB)",
        clip.file_name,
        clip.duration_ms as f64 / 1000.0,
        clip.size_bytes as f64 / 1_048_576.0
    ));

    if cfg.notify_on_save {
        use tauri_plugin_notification::NotificationExt;
        let seconds = (clip.duration_ms as f64 / 1000.0).round() as u64;
        let _ = shared
            .app
            .notification()
            .builder()
            .title("Glint saved your clip")
            .body(format!("Last {seconds} seconds · {}", clip.file_name))
            .show();
    }
    if cfg.open_folder_after_save {
        let _ = hidden_command("explorer.exe").arg(&clips_dir).spawn();
    }

    Ok(clip)
}

pub fn cleanup_storage(shared: &Arc<Shared>, cfg: &Config) -> u64 {
    if !cfg.storage_cap_enabled {
        return 0;
    }
    let cap = cfg.storage_cap_gb as u64 * GB;
    let mut lib = shared.library.lock().unwrap_or_else(|e| e.into_inner());
    let mut unpinned: Vec<Clip> = lib.clips.iter().filter(|c| !c.pinned).cloned().collect();
    let mut managed: u64 = unpinned.iter().map(|c| c.size_bytes).sum();
    if managed <= cap {
        return 0;
    }
    unpinned.sort_by_key(|c| c.created_at);
    let mut remove: HashSet<String> = HashSet::new();
    let mut freed = 0u64;
    for clip in unpinned {
        if managed <= cap {
            break;
        }
        let _ = fs::remove_file(&clip.path);
        if !clip.thumbnail.is_empty() {
            let _ = fs::remove_file(&clip.thumbnail);
        }
        managed = managed.saturating_sub(clip.size_bytes);
        freed = freed.saturating_add(clip.size_bytes);
        remove.insert(clip.id);
    }
    if remove.is_empty() {
        return 0;
    }
    lib.clips.retain(|c| !remove.contains(&c.id));
    let snapshot = lib.clone();
    drop(lib);
    let _ = save_library_to(&shared.paths, &snapshot);
    shared.emit("library-changed", snapshot.clips);
    freed
}

pub fn disk_space(path: &Path) -> (u64, u64) {
    #[cfg(windows)]
    unsafe {
        use windows::core::PCWSTR;
        use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
        let mut probe = path.to_path_buf();
        while !probe.exists() {
            match probe.parent() {
                Some(parent) if parent != probe.as_path() => probe = parent.to_path_buf(),
                _ => break,
            }
        }
        let wide: Vec<u16> = probe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut free = 0u64;
        let mut total = 0u64;
        if GetDiskFreeSpaceExW(PCWSTR(wide.as_ptr()), Some(&mut free as *mut u64), Some(&mut total as *mut u64), None).is_ok() {
            return (free, total);
        }
    }
    (0, 0)
}

#[cfg(windows)]
use std::os::windows::ffi::OsStrExt;

pub fn disk_info(shared: &Arc<Shared>) -> DiskInfo {
    let cfg = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let clips_dir = cfg.clips_dir(&shared.paths);
    let (free_bytes, total_bytes) = disk_space(&clips_dir);
    let lib = shared.library.lock().unwrap_or_else(|e| e.into_inner());
    let library_bytes: u64 = lib.clips.iter().map(|c| c.size_bytes).sum();
    // Video at the chosen bitrate plus 192 kbps AAC when audio is on. With
    // app tracks on, each app (up to the limit) plus the microphone keeps raw
    // 48 kHz stereo s16le audio for the whole ring.
    let audio_on = cfg.audio_enabled();
    let raw_stem_bytes = if audio_on && cfg.app_mixer {
        (MAX_APP_STREAMS as u64 + 1) * 48_000 * 4
    } else {
        0
    };
    let bytes_per_second =
        (cfg.bitrate_mbps as u64 * 1_000_000 / 8) + if audio_on { 24_000 } else { 0 } + raw_stem_bytes;
    DiskInfo {
        clips_dir: clips_dir.to_string_lossy().to_string(),
        free_bytes,
        total_bytes,
        library_bytes,
        library_count: lib.clips.len(),
        buffer_estimate_bytes: bytes_per_second * cfg.ring_count() as u64,
        cap_bytes: if cfg.storage_cap_enabled {
            cfg.storage_cap_gb as u64 * GB
        } else {
            0
        },
    }
}

fn emit_library(shared: &Arc<Shared>) {
    let clips = shared.library.lock().unwrap_or_else(|e| e.into_inner()).clips.clone();
    shared.emit("library-changed", clips);
}

pub fn delete_clip(shared: &Arc<Shared>, id: &str) -> Result<Library, String> {
    let mut lib = shared.library.lock().unwrap_or_else(|e| e.into_inner());
    let Some(pos) = lib.clips.iter().position(|c| c.id == id) else {
        return Err("That clip is no longer in the library.".into());
    };
    let clip = lib.clips.remove(pos);
    drop(lib);
    if Path::new(&clip.path).exists() {
        fs::remove_file(&clip.path).map_err(|e| format!("The clip could not be deleted: {e}"))?;
    }
    if !clip.thumbnail.is_empty() {
        let _ = fs::remove_file(&clip.thumbnail);
    }
    let snapshot = shared.library.lock().unwrap_or_else(|e| e.into_inner()).clone();
    save_library_to(&shared.paths, &snapshot)?;
    shared.log(format!("Clip deleted: {}", clip.file_name));
    emit_library(shared);
    Ok(snapshot)
}

pub fn set_pinned(shared: &Arc<Shared>, id: &str, pinned: bool) -> Result<Library, String> {
    let mut lib = shared.library.lock().unwrap_or_else(|e| e.into_inner());
    let Some(clip) = lib.clips.iter_mut().find(|c| c.id == id) else {
        return Err("That clip is no longer in the library.".into());
    };
    clip.pinned = pinned;
    let snapshot = lib.clone();
    drop(lib);
    save_library_to(&shared.paths, &snapshot)?;
    emit_library(shared);
    Ok(snapshot)
}

fn sanitize_name(input: &str) -> String {
    let trimmed = input.trim().trim_end_matches(".mp4").trim_end_matches(".mkv").trim();
    let cleaned: String = trimmed
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
                ' '
            } else {
                c
            }
        })
        .collect();
    let joined = cleaned.split_whitespace().collect::<Vec<_>>().join(" ");
    let trimmed = joined.trim_matches(|c: char| c == '.' || c == ' ').to_string();
    trimmed.chars().take(80).collect()
}

pub fn rename_clip(shared: &Arc<Shared>, id: &str, new_name: &str) -> Result<Library, String> {
    let cleaned = sanitize_name(new_name);
    if cleaned.is_empty() {
        return Err("Enter a name for the clip.".into());
    }
    let mut lib = shared.library.lock().unwrap_or_else(|e| e.into_inner());
    let Some(clip) = lib.clips.iter_mut().find(|c| c.id == id) else {
        return Err("That clip is no longer in the library.".into());
    };
    let old_path = PathBuf::from(&clip.path);
    let dir = old_path.parent().ok_or_else(|| "The clip folder is unavailable.".to_string())?;
    let ext = old_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("mp4")
        .to_string();
    let new_path = dir.join(format!("{cleaned}.{ext}"));
    let same = fs::canonicalize(&old_path).ok() == fs::canonicalize(&new_path).ok();
    if !same && new_path.exists() {
        return Err("A file with that name already exists in the clips folder.".into());
    }
    if !same {
        fs::rename(&old_path, &new_path).map_err(|e| format!("The clip could not be renamed: {e}"))?;
    }
    clip.path = new_path.to_string_lossy().to_string();
    clip.file_name = format!("{cleaned}.{ext}");
    clip.title = cleaned;
    let snapshot = lib.clone();
    drop(lib);
    save_library_to(&shared.paths, &snapshot)?;
    shared.log(format!("Clip renamed: {}", snapshot.clips.iter().find(|c| c.id == id).map(|c| c.file_name.as_str()).unwrap_or("")));
    emit_library(shared);
    Ok(snapshot)
}

/// Most pieces one edited copy can keep.
const MAX_SEGMENTS: usize = 32;
/// Most bleep ranges one edited copy can have.
const MAX_BLEEPS: usize = 16;
const MIN_PIECE_MS: u64 = 50;
const MIN_KEPT_MS: u64 = 500;
const STEM_FRAMES_PER_SEC: i64 = 48_000;
const STEM_FRAME_BYTES: usize = 4; // stereo s16le
/// Stems whose peak (i16) stays at or below this are silence and get no track.
const SILENT_PEAK: u16 = 24;

/// Works out which parts of the source clip an edited copy keeps, in source
/// time. Without `segments` the classic `start_ms..end_ms` range is used.
fn kept_segments(options: &EditOptions, duration_ms: u64) -> Result<Vec<(u64, u64)>, String> {
    if duration_ms < MIN_KEPT_MS {
        return Err("This clip is too short to edit.".into());
    }
    if options.segments.is_empty() {
        let start = options.start_ms.min(duration_ms - MIN_KEPT_MS);
        let end = if options.end_ms == 0 { duration_ms } else { options.end_ms.min(duration_ms) };
        if end < start + MIN_KEPT_MS {
            return Err("Choose a range of at least half a second.".into());
        }
        return Ok(vec![(start, end)]);
    }
    if options.segments.len() > MAX_SEGMENTS {
        return Err(format!("A clip can be cut into at most {MAX_SEGMENTS} pieces."));
    }
    let mut pieces: Vec<(u64, u64)> = options
        .segments
        .iter()
        .filter_map(|piece| {
            let start = piece.start_ms.min(duration_ms);
            let end = if piece.end_ms == 0 { duration_ms } else { piece.end_ms.min(duration_ms) };
            (end > start).then_some((start, end))
        })
        .collect();
    pieces.sort_by_key(|piece| piece.0);
    for pair in pieces.windows(2) {
        if pair[1].0 < pair[0].1 {
            return Err("Pieces cannot overlap. Move one of them first.".into());
        }
    }
    pieces.retain(|(start, end)| end - start >= MIN_PIECE_MS);
    if pieces.is_empty() {
        return Err("Keep at least one piece of the clip.".into());
    }
    let total: u64 = pieces.iter().map(|(start, end)| end - start).sum();
    if total < MIN_KEPT_MS {
        return Err("Keep at least half a second of video.".into());
    }
    Ok(pieces)
}

/// Cleans up bleep ranges: clamps them to the clip, sorts them, and joins
/// ranges that touch or overlap. Bleeps shorter than a video frame are dropped.
fn normalized_bleeps(options: &EditOptions, duration_ms: u64) -> Result<Vec<(u64, u64)>, String> {
    let mut ranges: Vec<(u64, u64)> = options
        .bleeps
        .iter()
        .filter_map(|bleep| {
            let start = bleep.start_ms.min(duration_ms);
            let end = if bleep.end_ms == 0 { duration_ms } else { bleep.end_ms.min(duration_ms) };
            (end > start).then_some((start, end))
        })
        .collect();
    ranges.sort_by_key(|range| range.0);
    let mut merged: Vec<(u64, u64)> = Vec::new();
    for (start, end) in ranges {
        if let Some(last) = merged.last_mut() {
            if start <= last.1 {
                last.1 = last.1.max(end);
                continue;
            }
        }
        merged.push((start, end));
    }
    merged.retain(|(start, end)| end - start >= MIN_PIECE_MS);
    if merged.len() > MAX_BLEEPS {
        return Err(format!("Use at most {MAX_BLEEPS} bleeps in one clip."));
    }
    Ok(merged)
}

/// Moves bleep ranges from source time to the kept timeline before speed is
/// applied: the time of the audio that is actually in the edited copy.
fn bleep_output_ranges(bleeps: &[(u64, u64)], kept: &[(u64, u64)]) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    let mut offset = 0u64;
    for &(seg_start, seg_end) in kept {
        for &(bleep_start, bleep_end) in bleeps {
            let start = bleep_start.max(seg_start);
            let end = bleep_end.min(seg_end);
            if end <= start {
                continue;
            }
            let from = (offset + (start - seg_start)) as f64 / 1000.0;
            let to = (offset + (end - seg_start)) as f64 / 1000.0;
            if let Some(last) = out.last_mut() {
                if (from - last.1).abs() < 0.0005 {
                    last.1 = to;
                    continue;
                }
            }
            out.push((from, to));
        }
        offset += seg_end - seg_start;
    }
    out
}

/// Levels for each app track of a clip, in clip order. Missing tracks stay at
/// 100%; levels are kept between 0% and 200%.
fn stem_gains(stems: &[ClipStem], tracks: &[TrackGain]) -> Vec<(u32, f64)> {
    stems
        .iter()
        .map(|stem| {
            let gain = tracks
                .iter()
                .find(|track| track.track == stem.track)
                .map(|track| gain_value(track.gain, 1.0))
                .unwrap_or(1.0);
            (stem.track, gain)
        })
        .collect()
}

/// How the copied audio is built.
enum EditAudio<'a> {
    /// Clips without app tracks: fold the master audio to stereo and apply
    /// the master and channel levels.
    Legacy {
        layout: &'a str,
        gain_left: f64,
        gain_right: f64,
    },
    /// Clips with app tracks: sum the tracks with their own levels. The
    /// master stream of the source is not used.
    Stems(&'a [(u32, f64)]),
}

struct EditGraph {
    filter: String,
    /// True when the graph reads the bleep tone from input 1.
    bleep_input: bool,
}

/// Builds the FFmpeg filter graph for an edited copy.
///
/// Input 0 is the source clip trimmed with `-ss`/`-t` to the span of the
/// kept pieces, so every time in the graph is relative to the start of
/// `kept[0]`. Video pieces are trimmed and joined, then cropped, graded and
/// sped up. Audio pieces are trimmed and joined the same way, mixed (master
/// or app tracks), gated with the bleep tone where bleep ranges fall, and
/// finally sped up. When bleeps are present, input 1 is a 1 kHz stereo tone
/// at 25% level (see `bleep_input_args`).
fn edit_filtergraph(
    kept: &[(u64, u64)],
    look_chain: &str,
    speed: f64,
    audio: Option<&EditAudio>,
    bleeps: &[(f64, f64)],
) -> EditGraph {
    let base = kept[0].0;
    let count = kept.len();
    let kept_s: f64 = kept.iter().map(|(start, end)| (end - start) as f64).sum::<f64>() / 1000.0;
    let rel = |ms: u64| (ms - base) as f64 / 1000.0;
    let mut parts: Vec<String> = Vec::new();

    for (index, &(start, end)) in kept.iter().enumerate() {
        parts.push(format!(
            "[0:v:0]trim=start={:.3}:end={:.3},setpts=PTS-STARTPTS[v{index}]",
            rel(start),
            rel(end)
        ));
    }
    let mut video = "v0".to_string();
    if count > 1 {
        let inputs: String = (0..count).map(|index| format!("[v{index}]")).collect();
        parts.push(format!("{inputs}concat=n={count}:v=1:a=0[vcat]"));
        video = "vcat".into();
    }
    let mut post = look_chain.trim().to_string();
    if (speed - 1.0).abs() > 0.001 {
        if !post.is_empty() {
            post.push(',');
        }
        post.push_str(&format!("setpts={:.6}*PTS", 1.0 / speed));
    }
    if post.is_empty() {
        post.push_str("null");
    }
    parts.push(format!("[{video}]{post}[vout]"));

    if let Some(audio) = audio {
        // Bleep ranges as an FFmpeg boolean expression in kept (pre-speed) time.
        let gate = if bleeps.is_empty() {
            None
        } else {
            Some(
                bleeps
                    .iter()
                    .map(|(start, end)| format!("between(t,{start:.4},{end:.4})"))
                    .collect::<Vec<_>>()
                    .join("+"),
            )
        };
        let mut current = match audio {
            EditAudio::Legacy {
                layout,
                gain_left,
                gain_right,
            } => {
                for (index, &(start, end)) in kept.iter().enumerate() {
                    parts.push(format!(
                        "[0:a:0]atrim=start={:.3}:end={:.3},asetpts=PTS-STARTPTS[la{index}]",
                        rel(start),
                        rel(end)
                    ));
                }
                let joined = if count > 1 {
                    let inputs: String = (0..count).map(|index| format!("[la{index}]")).collect();
                    parts.push(format!("{inputs}concat=n={count}:v=0:a=1[lcat]"));
                    "lcat".to_string()
                } else {
                    "la0".to_string()
                };
                parts.push(format!(
                    "[{joined}]{}[lmix]",
                    gain_filter(layout, *gain_left, *gain_right)
                ));
                "lmix".to_string()
            }
            EditAudio::Stems(stems) => {
                let mut labels: Vec<String> = Vec::new();
                for (track_index, &(track, gain)) in stems.iter().enumerate() {
                    for (index, &(start, end)) in kept.iter().enumerate() {
                        parts.push(format!(
                            "[0:a:{track}]atrim=start={:.3}:end={:.3},asetpts=PTS-STARTPTS[st{track_index}_{index}]",
                            rel(start),
                            rel(end)
                        ));
                    }
                    let joined = if count > 1 {
                        let inputs: String = (0..count)
                            .map(|index| format!("[st{track_index}_{index}]"))
                            .collect();
                        parts.push(format!("{inputs}concat=n={count}:v=0:a=1[st{track_index}c]"));
                        format!("st{track_index}c")
                    } else {
                        format!("st{track_index}_0")
                    };
                    // Two explicit branches: one for the stored track and one
                    // for its level in the mix. (An explicit asplit keeps
                    // FFmpeg from rewriting a shared stream into the source.)
                    parts.push(format!(
                        "[{joined}]asplit=2[st{track_index}s][st{track_index}g]"
                    ));
                    // Stored track: the same cuts, bleep gate, and speed at its
                    // own level, so an edited copy can be mixed again later.
                    let mut stem_chain: Vec<String> = Vec::new();
                    if let Some(gate) = &gate {
                        stem_chain.push(format!(
                            "volume=volume='if(gt({gate},0),0,1)':eval=frame"
                        ));
                    }
                    if (speed - 1.0).abs() > 0.001 {
                        stem_chain.push(format!("atempo={speed:.3}"));
                    }
                    if stem_chain.is_empty() {
                        stem_chain.push("anull".into());
                    }
                    // Cap at the kept length so the stored track always matches
                    // the mixed audio, even when the mix carries extra frames.
                    parts.push(format!(
                        "[st{track_index}s]atrim=end={kept_s:.3},asetpts=PTS-STARTPTS,{}[stemout{track_index}]",
                        stem_chain.join(",")
                    ));
                    let label = format!("st{track_index}m");
                    parts.push(format!("[st{track_index}g]volume={gain:.4}[{label}]"));
                    labels.push(format!("[{label}]"));
                }
                if labels.len() == 1 {
                    parts.push(format!("{}anull[smix]", labels[0]));
                } else {
                    parts.push(format!(
                        "{}amix=inputs={}:normalize=0:duration=longest[smix]",
                        labels.concat(),
                        labels.len()
                    ));
                }
                "smix".to_string()
            }
        };
        // Cap the mix at the kept length so the output never runs longer than
        // the kept pieces (amix can carry extra frames when stems are shared).
        parts.push(format!(
            "[{current}]atrim=end={kept_s:.3},asetpts=PTS-STARTPTS[acap]"
        ));
        current = "acap".into();
        if let Some(gate) = &gate {
            parts.push(format!(
                "[1:a]aformat=sample_rates=48000:channel_layouts=stereo,volume=volume='if(gt({gate},0),1,0)':eval=frame[bleeptone]"
            ));
            // A bleep replaces the sound: the mixed audio is silent under it.
            parts.push(format!(
                "[{current}]aformat=sample_rates=48000:channel_layouts=stereo,volume=volume='if(gt({gate},0),0,1)':eval=frame[mainmix]"
            ));
            parts.push("[mainmix][bleeptone]amix=inputs=2:duration=first:normalize=0[premix]".into());
            current = "premix".into();
        }
        if (speed - 1.0).abs() > 0.001 {
            parts.push(format!("[{current}]atempo={speed:.3}[aout]"));
        } else {
            parts.push(format!("[{current}]anull[aout]"));
        }
    }

    EditGraph {
        filter: parts.join(";"),
        bleep_input: audio.is_some() && !bleeps.is_empty(),
    }
}

/// Lavfi input that plays a 1 kHz stereo tone at 25% level for `seconds`.
fn bleep_input_args(kept_s: f64) -> Vec<String> {
    vec![
        "-f".into(),
        "lavfi".into(),
        "-i".into(),
        format!("aevalsrc=0.25*sin(2*PI*1000*t)|0.25*sin(2*PI*1000*t):s=48000:d={kept_s:.3}"),
    ]
}

/// One app track found in a buffer run's stem log.
#[derive(Debug, PartialEq)]
struct StemEvent {
    id: u32,
    name: String,
    start: f64,
    end: f64,
}

/// Reads `events.log`: `start\tid\tt\tname` and `stop\tid\tt` lines.
fn read_stem_events(path: &Path) -> Vec<StemEvent> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out: Vec<StemEvent> = Vec::new();
    for line in text.lines() {
        let cols: Vec<&str> = line.split('\t').collect();
        match cols.as_slice() {
            ["start", id, time, name] => {
                let (Ok(id), Ok(time)) = (id.parse::<u32>(), time.parse::<f64>()) else {
                    continue;
                };
                if out.iter().any(|event| event.id == id) {
                    continue;
                }
                let name = name.trim();
                let name = if name.is_empty() { format!("App {id}") } else { name.to_string() };
                out.push(StemEvent {
                    id,
                    name,
                    start: time,
                    end: time,
                });
            }
            ["stop", id, time] => {
                let (Ok(id), Ok(time)) = (id.parse::<u32>(), time.parse::<f64>()) else {
                    continue;
                };
                if let Some(event) = out.iter_mut().find(|event| event.id == id) {
                    event.end = event.end.max(time);
                }
            }
            _ => {}
        }
    }
    out.retain(|event| event.end > event.start);
    out.sort_by_key(|event| event.id);
    out
}

/// Cuts the raw s16le 48 kHz stereo samples between `start_s` and `end_s` out
/// of a stem's per-second chunk files. Seconds with no chunk are silence.
fn window_raw(stem_dir: &Path, start_s: f64, end_s: f64) -> Vec<u8> {
    let start_frame = (start_s * STEM_FRAMES_PER_SEC as f64).round() as i64;
    let end_frame = (end_s * STEM_FRAMES_PER_SEC as f64).round() as i64;
    let frames = (end_frame - start_frame).max(0) as usize;
    let mut out = vec![0u8; frames * STEM_FRAME_BYTES];
    if frames == 0 || !stem_dir.is_dir() {
        return out;
    }
    let first_sec = start_frame.div_euclid(STEM_FRAMES_PER_SEC).max(0);
    let last_sec = ((end_frame - 1).div_euclid(STEM_FRAMES_PER_SEC)).max(first_sec);
    for sec in first_sec..=last_sec {
        let Ok(chunk) = fs::read(stem_dir.join(format!("{sec:06}.raw"))) else {
            continue;
        };
        let chunk_start = sec * STEM_FRAMES_PER_SEC;
        let chunk_frames = (chunk.len() / STEM_FRAME_BYTES) as i64;
        let from = chunk_start.max(start_frame);
        let to = (chunk_start + chunk_frames).min(end_frame);
        if to <= from {
            continue;
        }
        let src = ((from - chunk_start) as usize) * STEM_FRAME_BYTES;
        let dst = ((from - start_frame) as usize) * STEM_FRAME_BYTES;
        let len = ((to - from) as usize) * STEM_FRAME_BYTES;
        out[dst..dst + len].copy_from_slice(&chunk[src..src + len]);
    }
    out
}

/// Largest absolute sample value in raw s16le bytes.
fn peak_u16(bytes: &[u8]) -> u16 {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| i16::from_le_bytes(*pair).unsigned_abs())
        .max()
        .unwrap_or(0)
}

/// Adds the per-app tracks of the buffer run to a freshly saved clip.
///
/// Only runs when the buffer recorded separate app tracks (`mode` = apps).
/// Each app that was audible during the clip window becomes an audio stream
/// (AAC 128 kbps, 48 kHz stereo) after the copied master stream `a:0`, and
/// its name and stream index are returned for the library entry. Returns
/// `Ok(None)` when there are no tracks to add; the caller keeps the master
/// only clip on error too.
fn attach_app_stems(
    ffmpeg: &str,
    run_dir: &Path,
    part_path: &Path,
    clip_start: f64,
    clip_end: f64,
) -> Result<Option<Vec<ClipStem>>, String> {
    let clips_dir = part_path
        .parent()
        .ok_or_else(|| "The clip folder is unavailable.".to_string())?;
    let root = run_dir.join(STEM_DIR);
    let mode = fs::read_to_string(root.join(STEM_MODE_FILE)).unwrap_or_default();
    if mode.trim() != "apps" {
        return Ok(None);
    }
    let events = read_stem_events(&root.join(STEM_EVENTS));
    if events.is_empty() {
        return Ok(None);
    }
    let length_ms = ((clip_end - clip_start) * 1000.0).round().max(0.0) as u64;
    if length_ms == 0 {
        return Ok(None);
    }

    // Group by app name so an app that restarts inside the clip stays one track.
    let mut groups: Vec<(String, Vec<&StemEvent>)> = Vec::new();
    for event in &events {
        // Apps that started after the clip or stopped before it add nothing.
        if event.end <= clip_start + 0.02 || event.start >= clip_end - 0.02 {
            continue;
        }
        match groups.iter_mut().find(|(name, _)| *name == event.name) {
            Some((_, list)) => list.push(event),
            None => groups.push((event.name.clone(), vec![event])),
        }
    }
    let stamp = now_ms();
    let mut raw_files: Vec<(String, PathBuf)> = Vec::new();
    for (name, list) in &groups {
        let first = window_raw(&root.join(list[0].id.to_string()), clip_start, clip_end);
        let bytes = if list.len() == 1 {
            first
        } else {
            let mut mixed = first;
            for event in &list[1..] {
                let more = window_raw(&root.join(event.id.to_string()), clip_start, clip_end);
                for (dst, src) in mixed.as_chunks_mut::<2>().0.iter_mut().zip(more.as_chunks::<2>().0.iter()) {
                    let sum = i16::from_le_bytes(*dst) as i32 + i16::from_le_bytes(*src) as i32;
                    *dst = (sum.clamp(-32768, 32767) as i16).to_le_bytes();
                }
            }
            mixed
        };
        if peak_u16(&bytes) <= SILENT_PEAK {
            continue;
        }
        let raw_path = run_dir.join(format!("attach-{stamp}-{}.raw", raw_files.len()));
        fs::write(&raw_path, &bytes).map_err(|e| format!("Could not prepare an app track: {e}"))?;
        raw_files.push((name.clone(), raw_path));
    }
    if raw_files.is_empty() {
        return Ok(None);
    }

    let remux_path = clips_dir.join(format!("Glint_attach_{stamp}.part.mp4"));
    let mut command = hidden_command(ffmpeg);
    command
        .args(["-hide_banner", "-loglevel", "warning", "-y", "-i"])
        .arg(part_path);
    for (_, raw_path) in &raw_files {
        command
            .args(["-f", "s16le", "-ar", "48000", "-ac", "2", "-i"])
            .arg(raw_path);
    }
    command.args(["-map", "0:v:0", "-map", "0:a:0"]);
    for index in 0..raw_files.len() {
        command.args(["-map", &format!("{}:a:0", index + 1)]);
    }
    // Stream 0 is the copied master mix; every app track is AAC 128 kbps.
    command.args([
        "-c:v", "copy", "-c:a", "aac", "-b:a", "128k", "-c:a:0", "copy",
    ]);
    for (index, (name, _)) in raw_files.iter().enumerate() {
        command.args([
            &format!("-metadata:s:a:{}", index + 1),
            &format!("title={name}"),
        ]);
    }
    let output = command
        .args(["-movflags", "+faststart"])
        .arg(&remux_path)
        .output();
    for (_, raw_path) in &raw_files {
        let _ = fs::remove_file(raw_path);
    }
    let output = output.map_err(|e| format!("The app tracks remux could not start: {e}"))?;
    let size = fs::metadata(&remux_path).map(|m| m.len()).unwrap_or(0);
    if !output.status.success() || size == 0 {
        let _ = fs::remove_file(&remux_path);
        let err = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = err.lines().rev().take(3).collect();
        return Err(format!(
            "The app tracks remux failed. {}",
            tail.into_iter().rev().collect::<Vec<_>>().join(" ")
        ));
    }
    if let Err(e) = fs::rename(&remux_path, part_path) {
        let _ = fs::remove_file(&remux_path);
        return Err(format!("Could not finish the app tracks file: {e}"));
    }
    let stems = raw_files
        .iter()
        .enumerate()
        .map(|(index, (name, _))| ClipStem {
            name: name.clone(),
            track: (index + 1) as u32,
            start_ms: 0,
            end_ms: length_ms,
        })
        .collect();
    Ok(Some(stems))
}

/// One app track decoded to a WAV file for the editor preview.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PreviewStem {
    pub track: u32,
    pub name: String,
    pub path: String,
}

/// Decodes every app track of a clip to a WAV file under the cache folder so
/// the editor can play and mix the tracks in the browser while previewing.
pub fn preview_stems(shared: &Arc<Shared>, id: &str) -> Result<Vec<PreviewStem>, String> {
    if !shared.tools.found {
        return Err("The FFmpeg engine is missing, so audio tracks cannot be previewed.".into());
    }
    let ffmpeg = shared.tools.ffmpeg_path.clone();
    let source = {
        let lib = shared.library.lock().unwrap_or_else(|e| e.into_inner());
        lib.clips
            .iter()
            .find(|c| c.id == id)
            .cloned()
            .ok_or_else(|| "That clip is no longer in the library.".to_string())?
    };
    if source.stems.is_empty() {
        return Ok(Vec::new());
    }
    let src_path = PathBuf::from(&source.path);
    if !src_path.is_file() {
        return Err("The clip file is missing from disk.".into());
    }
    // One folder per clip, so previews of another clip never remove these files.
    let folder: String = source
        .id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
        .collect();
    let dir = shared.paths.cache_dir.join("preview").join(folder);
    fs::create_dir_all(&dir).map_err(|e| format!("Could not prepare audio previews: {e}"))?;
    let mut out = Vec::new();
    for stem in &source.stems {
        let dest = dir.join(format!("stem-{}.wav", stem.track));
        let output = hidden_command(&ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-y", "-i"])
            .arg(&src_path)
            .args([
                "-map",
                &format!("0:a:{}", stem.track),
                "-vn",
                "-ac",
                "2",
                "-ar",
                "48000",
                "-c:a",
                "pcm_s16le",
            ])
            .arg(&dest)
            .output()
            .map_err(|e| format!("The audio preview could not start: {e}"))?;
        if output.status.success() && dest.is_file() {
            out.push(PreviewStem {
                track: stem.track,
                name: stem.name.clone(),
                path: dest.to_string_lossy().to_string(),
            });
        }
    }
    Ok(out)
}

/// Makes an edited copy of a clip: keeps the chosen pieces, crops to an aspect
/// ratio, changes speed, applies a color look, and builds the audio from the
/// master or from the app tracks with their own levels plus bleeps. The source
/// clip is never changed.
pub fn edit_clip(shared: &Arc<Shared>, id: &str, options: &EditOptions) -> Result<Clip, String> {
    if !shared.tools.found {
        return Err("The FFmpeg engine is missing, so editing is unavailable.".into());
    }
    let ffmpeg = shared.tools.ffmpeg_path.clone();
    let source = {
        let lib = shared.library.lock().unwrap_or_else(|e| e.into_inner());
        lib.clips
            .iter()
            .find(|c| c.id == id)
            .cloned()
            .ok_or_else(|| "That clip is no longer in the library.".to_string())?
    };
    let src_path = PathBuf::from(&source.path);
    if !src_path.is_file() {
        return Err("The clip file is missing from disk.".into());
    }
    let probe = probe_media(&ffmpeg, &src_path).unwrap_or_default();
    let duration_ms = if probe.duration_ms > 0 { probe.duration_ms } else { source.duration_ms };
    let width = if probe.width > 0 { probe.width } else { source.width };
    let height = if probe.height > 0 { probe.height } else { source.height };
    let kept = kept_segments(options, duration_ms)?;
    let bleeps_src = normalized_bleeps(options, duration_ms)?;
    // A muted copy is silent: no sound effects are mixed into it.
    let bleeps = if options.muted { Vec::new() } else { bleep_output_ranges(&bleeps_src, &kept) };
    let speed = if EDIT_SPEEDS.iter().any(|s| (s - options.speed).abs() < 0.001) {
        options.speed
    } else {
        1.0
    };
    let aspect = if EDIT_ASPECTS.contains(&options.aspect.as_str()) {
        options.aspect.as_str()
    } else {
        "original"
    };
    let look = if EDIT_LOOKS.contains(&options.look.as_str()) {
        options.look.as_str()
    } else {
        "original"
    };
    let volume = gain_value(options.volume, 1.0);
    let gain_left = gain_value(options.left, 1.0) * volume;
    let gain_right = gain_value(options.right, 1.0) * volume;

    // Clips with app tracks always keep their stems. The mixed stream `a:0`
    // is built from the track levels (all zero when muted), so the copy can
    // be opened in the editor again with every track still there.
    let stems_mode = !source.stems.is_empty() && probe.has_audio;
    let stem_levels: Vec<(u32, f64)> = if stems_mode {
        stem_gains(&source.stems, &options.tracks)
            .into_iter()
            .map(|(track, gain)| (track, if options.muted { 0.0 } else { gain }))
            .collect()
    } else {
        Vec::new()
    };
    // Zero gain on both master channels makes the copy silent, like mute.
    let edit_audio = if !probe.has_audio {
        None
    } else if stems_mode {
        Some(EditAudio::Stems(&stem_levels))
    } else if !options.muted && (gain_left > 0.0001 || gain_right > 0.0001) {
        Some(EditAudio::Legacy {
            layout: &probe.audio_layout,
            gain_left,
            gain_right,
        })
    } else {
        None
    };
    let keep_audio = edit_audio.is_some();

    let mut look_parts: Vec<String> = Vec::new();
    if let Some(crop) = crop_for_aspect(aspect, width, height) {
        look_parts.push(crop);
    }
    if let Some(effect) = look_filter(look) {
        look_parts.push(effect.to_string());
    }
    let graph = edit_filtergraph(
        &kept,
        &look_parts.join(","),
        speed,
        edit_audio.as_ref(),
        &bleeps,
    );
    let kept_ms: u64 = kept.iter().map(|(start, end)| end - start).sum();
    let kept_s = kept_ms as f64 / 1000.0;
    let base_ms = kept[0].0;
    let span_ms = kept.last().map(|piece| piece.1).unwrap_or(kept[0].1) - base_ms;
    let base_s = base_ms as f64 / 1000.0;
    let span_s = span_ms as f64 / 1000.0;

    let dir = src_path
        .parent()
        .ok_or_else(|| "The clip folder is unavailable.".to_string())?
        .to_path_buf();
    let name = unique_stem(&dir, &edit_stem_now());
    let part_path = dir.join(format!("{name}.part.mp4"));
    let final_path = dir.join(format!("{name}.mp4"));

    let mut command = hidden_command(&ffmpeg);
    // One input trimmed to the span of the kept pieces; the filter graph cuts
    // the pieces out of it. This keeps speed changes from shortening or
    // lengthening the chosen pieces.
    command
        .args([
            "-hide_banner",
            "-loglevel",
            "warning",
            "-y",
            "-ss",
            &format!("{base_s:.3}"),
            "-t",
            &format!("{span_s:.3}"),
            "-i",
        ])
        .arg(&src_path);
    if graph.bleep_input {
        command.args(bleep_input_args(kept_s));
    }
    command.args(["-filter_complex", &graph.filter, "-map", "[vout]"]);
    if keep_audio {
        command.args(["-map", "[aout]"]);
        if stems_mode {
            // Every app track stays its own stream after the mixed one, cut,
            // bleeped, and sped up by the same graph as the mix.
            for index in 0..stem_levels.len() {
                command.args(["-map", &format!("[stemout{index}]")]);
            }
        }
    } else {
        command.arg("-an");
    }
    command.args([
        "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p",
    ]);
    if keep_audio {
        command.args(["-c:a", "aac", "-b:a", "128k", "-b:a:0", "192k"]);
        if stems_mode {
            for (index, stem) in source.stems.iter().enumerate() {
                command.args([
                    &format!("-metadata:s:a:{}", index + 1),
                    &format!("title={}", stem.name),
                ]);
            }
        }
    }
    let output = command
        .args(["-movflags", "+faststart", "-avoid_negative_ts", "make_zero"])
        .arg(&part_path)
        .output()
        .map_err(|e| format!("The edit could not start: {e}"))?;
    if !output.status.success() {
        let _ = fs::remove_file(&part_path);
        let err = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = err.lines().rev().take(3).collect();
        return Err(format!("The edit failed. {}", tail.into_iter().rev().collect::<Vec<_>>().join(" ")));
    }
    if !part_path.is_file() || fs::metadata(&part_path).map(|m| m.len() == 0).unwrap_or(true) {
        let _ = fs::remove_file(&part_path);
        return Err("The edit produced an empty file.".into());
    }
    fs::rename(&part_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&part_path);
        format!("Could not finish the edited clip: {e}")
    })?;

    let info = probe_media(&ffmpeg, &final_path).unwrap_or_default();
    let size = fs::metadata(&final_path).map(|m| m.len()).unwrap_or(0);
    let new_id = name.clone();
    let thumb_path = thumb_for(&shared.paths, &new_id);
    let thumbnail = if make_thumbnail(&ffmpeg, &final_path, &thumb_path, info.duration_ms) {
        thumb_path.to_string_lossy().to_string()
    } else {
        String::new()
    };
    let expected_ms = (kept_ms as f64 / speed).round() as u64;
    let final_duration = if info.duration_ms > 0 { info.duration_ms } else { expected_ms.max(1) };
    let copy_stems: Vec<ClipStem> = if stems_mode && keep_audio {
        source
            .stems
            .iter()
            .map(|stem| ClipStem {
                name: stem.name.clone(),
                track: stem.track,
                start_ms: 0,
                end_ms: final_duration,
            })
            .collect()
    } else {
        Vec::new()
    };
    let clip = Clip {
        id: new_id,
        path: final_path.to_string_lossy().to_string(),
        file_name: format!("{name}.mp4"),
        title: name,
        created_at: now_ms(),
        duration_ms: final_duration,
        size_bytes: size,
        width: info.width,
        height: info.height,
        fps: info.fps,
        codec: info.codec,
        encoder: "libx264".into(),
        pinned: source.pinned,
        thumbnail,
        source: "edit".into(),
        stems: copy_stems,
    };
    {
        let mut lib = shared.library.lock().unwrap_or_else(|e| e.into_inner());
        lib.clips.insert(0, clip.clone());
    }
    save_library(shared)?;
    let cfg = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
    cleanup_storage(shared, &cfg);
    shared.log(format!("Saved an edited copy: {}", clip.file_name));
    emit_library(shared);
    Ok(clip)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `(weight, input channel index)` for one side of a pan filter.
    type Terms = Vec<(f64, usize)>;

    /// Reads a generated `pan=stereo|c0=...|c1=...` filter into per-side terms.
    fn pan_terms(filter: &str) -> (Terms, Terms) {
        let rest = filter
            .strip_prefix("pan=stereo|c0=")
            .unwrap_or_else(|| panic!("not a pan filter: {filter}"));
        let (left, right) = rest
            .split_once("|c1=")
            .unwrap_or_else(|| panic!("missing c1: {filter}"));
        let parse = |side: &str| -> Terms {
            side.split('+')
                .map(|term| {
                    let (weight, channel) = term
                        .split_once("*c")
                        .unwrap_or_else(|| panic!("bad term: {term}"));
                    (
                        weight.parse::<f64>().unwrap_or_else(|_| panic!("bad weight: {weight}")),
                        channel.parse::<usize>().unwrap_or_else(|_| panic!("bad channel: {channel}")),
                    )
                })
                .collect()
        };
        (parse(left), parse(right))
    }

    fn sum(terms: &[(f64, usize)]) -> f64 {
        terms.iter().map(|(weight, _)| weight).sum()
    }

    #[test]
    fn channel_weights_match_ffmpeg_stereo_downmix() {
        const S: f64 = std::f64::consts::FRAC_1_SQRT_2;
        // FFmpeg 9's stereo downmix weight for every channel position.
        let expected = [
            ("FL", 1.0, 0.0), ("FR", 0.0, 1.0), ("FC", S, S), ("LFE", 0.0, 0.0),
            ("BL", S, 0.0), ("BR", 0.0, S), ("FLC", 1.0, 0.0), ("FRC", 0.0, 1.0),
            ("BC", 0.5, 0.5), ("SL", S, 0.0), ("SR", 0.0, S), ("TC", 0.5, 0.5),
            ("TFL", 1.0, 0.0), ("TFC", S, S), ("TFR", 0.0, 1.0), ("TBL", S, 0.0),
            ("TBC", 0.5, 0.5), ("TBR", 0.0, S), ("DL", 1.0, 0.0), ("DR", 0.0, 1.0),
            ("WL", 0.0, 0.0), ("WR", 0.0, 0.0), ("SDL", 0.0, 0.0), ("SDR", 0.0, 0.0),
            ("LFE2", 0.0, 0.0), ("TSL", S, 0.0), ("TSR", 0.0, S), ("BFC", S, S),
            ("BFL", 1.0, 0.0), ("BFR", 0.0, 1.0), ("SSL", 0.0, 0.0), ("SSR", 0.0, 0.0),
            ("TTL", 0.0, 0.0), ("TTR", 0.0, 0.0), ("BIL", 1.0, 0.0), ("BIR", 0.0, 1.0),
        ];
        assert_eq!(expected.len(), CHANNEL_FOLD.len());
        for (name, left, right) in expected {
            assert_eq!(channel_fold(name), Some((left, right)), "{name}");
            assert_eq!(
                channel_fold(&name.to_ascii_lowercase()),
                Some((left, right)),
                "{name} in lowercase"
            );
        }
        for (name, _, _) in CHANNEL_FOLD {
            assert!(
                expected.iter().any(|(known, ..)| known.eq_ignore_ascii_case(name)),
                "channel {name} is not pinned by this test"
            );
        }
        assert_eq!(channel_fold("ZZ"), None);
    }

    #[test]
    fn layout_table_is_consistent() {
        for (index, (name, list)) in LAYOUTS.iter().enumerate() {
            for (other, _) in &LAYOUTS[index + 1..] {
                assert!(!name.eq_ignore_ascii_case(other), "duplicate layout {name}");
            }
            let (_, len) = layout_weights(name).expect("known layout");
            assert_eq!(len, list.split('+').count(), "{name}: channel count");
        }
        for (index, (name, _, _)) in CHANNEL_FOLD.iter().enumerate() {
            for (other, _, _) in &CHANNEL_FOLD[index + 1..] {
                assert!(!name.eq_ignore_ascii_case(other), "duplicate channel {name}");
            }
        }
    }

    #[test]
    fn standard_layouts_fold_down_level_safe() {
        for (name, _) in LAYOUTS {
            let (_, len) = layout_weights(name).expect("known layout");
            let filter = gain_filter(name, 1.0, 1.0);
            let (left, right) = pan_terms(&filter);
            for (side, terms) in [("left", &left), ("right", &right)] {
                let total = sum(terms);
                assert!(total > 0.999, "{name}: {side} sum {total} ({filter})");
                assert!(total <= 1.0, "{name}: {side} sum {total} is over 1 ({filter})");
                let mut seen = vec![false; len];
                for &(weight, index) in terms {
                    assert!(index < len, "{name}: channel {index} out of {len}");
                    assert!(!seen[index], "{name}: channel {index} used twice");
                    assert!(weight > 0.0, "{name}: zero term for channel {index}");
                    seen[index] = true;
                }
            }
        }
    }

    #[test]
    fn layouts_match_ffmpeg_normalized_downmix() {
        // Exact filters from FFmpeg 9's normalized stereo downmix, cut to five
        // decimals so each side stays at or below 1.0.
        let cases = [
            (
                "5.1",
                "pan=stereo|c0=0.41421*c0+0.29289*c2+0.29289*c4|c1=0.41421*c1+0.29289*c2+0.29289*c5",
            ),
            (
                "7.1(wide)",
                "pan=stereo|c0=0.29289*c0+0.20710*c2+0.20710*c4+0.29289*c6|c1=0.29289*c1+0.20710*c2+0.20710*c5+0.29289*c7",
            ),
            (
                "7.1(wide-side)",
                "pan=stereo|c0=0.29289*c0+0.20710*c2+0.29289*c4+0.20710*c6|c1=0.29289*c1+0.20710*c2+0.29289*c5+0.20710*c7",
            ),
            (
                "6.0",
                "pan=stereo|c0=0.34314*c0+0.24264*c2+0.17157*c3+0.24264*c4|c1=0.34314*c1+0.24264*c2+0.17157*c3+0.24264*c5",
            ),
            (
                "6.0(front)",
                "pan=stereo|c0=0.36939*c0+0.36939*c2+0.26120*c4|c1=0.36939*c1+0.36939*c3+0.26120*c5",
            ),
            (
                "3.0",
                "pan=stereo|c0=0.58578*c0+0.41421*c2|c1=0.58578*c1+0.41421*c2",
            ),
            (
                "4.0",
                "pan=stereo|c0=0.45308*c0+0.32037*c2+0.22654*c3|c1=0.45308*c1+0.32037*c2+0.22654*c3",
            ),
            (
                "cube",
                "pan=stereo|c0=0.29289*c0+0.20710*c2+0.29289*c4+0.20710*c6|c1=0.29289*c1+0.20710*c3+0.29289*c5+0.20710*c7",
            ),
            (
                "5.1.4",
                "pan=stereo|c0=0.24264*c0+0.17157*c2+0.17157*c4+0.24264*c6+0.17157*c8|c1=0.24264*c1+0.17157*c2+0.17157*c5+0.24264*c7+0.17157*c9",
            ),
            (
                "22.2",
                "pan=stereo|c0=0.09569*c0+0.06766*c2+0.06766*c4+0.09569*c6+0.04784*c8+0.06766*c9+0.04784*c11+0.09569*c12+0.06766*c13+0.06766*c15+0.04784*c16+0.06766*c19+0.06766*c21+0.09569*c22|c1=0.09569*c1+0.06766*c2+0.06766*c5+0.09569*c7+0.04784*c8+0.06766*c10+0.04784*c11+0.06766*c13+0.09569*c14+0.04784*c16+0.06766*c17+0.06766*c20+0.06766*c21+0.09569*c23",
            ),
        ];
        for (layout, expected) in cases {
            assert_eq!(gain_filter(layout, 1.0, 1.0), expected, "{layout}");
        }
    }

    #[test]
    fn custom_and_unknown_layouts_stay_level_safe() {
        // A custom list that FFmpeg's own resampler rejects (odd side count).
        let filter = gain_filter("FL+FR+FC+BC+SL", 1.0, 1.0);
        let (left, right) = pan_terms(&filter);
        assert_eq!(left.len(), 4);
        assert_eq!(right.len(), 3);
        assert!(sum(&left) > 0.999 && sum(&left) <= 1.0, "{filter}");
        assert!((sum(&right) - 0.75735).abs() < 0.0001, "{filter}");

        // WL and WR have no stereo weight and are left out of the mix.
        assert_eq!(
            gain_filter("FL+FR+FC+SL+SR+WL+WR", 1.0, 1.0),
            "pan=stereo|c0=0.41421*c0+0.29289*c2+0.29289*c3|c1=0.41421*c1+0.29289*c2+0.29289*c4"
        );

        // Unknown layouts use FFmpeg's normalized stereo mix inside the graph.
        for layout in ["8 channels", "5 channels", "7 channels", "", "surround"] {
            assert_eq!(
                gain_filter(layout, 0.8, 1.2),
                "aresample=ochl=stereo:rematrix_maxval=1,pan=stereo|c0=0.8000*c0|c1=1.2000*c1",
                "{layout}"
            );
        }
    }

    #[test]
    fn channel_trims_scale_the_fold_down() {
        let (left, right) = pan_terms(&gain_filter("7.1(wide)", 0.5, 1.5));
        assert!((sum(&left) - 0.5).abs() < 0.0001, "left {}", sum(&left));
        assert!((sum(&right) - 1.5).abs() < 0.0001, "right {}", sum(&right));

        // A silent side is still a valid pan expression.
        let filter = gain_filter("6.0", 1.0, 0.0);
        let (left, right) = pan_terms(&filter);
        assert!(sum(&left) > 0.999 && sum(&left) <= 1.0, "{filter}");
        assert_eq!(sum(&right), 0.0, "{filter}");
    }

    #[test]
    fn mono_and_stereo_keep_existing_levels() {
        assert_eq!(
            gain_filter("mono", 0.5, 1.5),
            "pan=stereo|c0=0.50000*c0|c1=1.50000*c0"
        );
        assert_eq!(
            gain_filter("stereo", 0.4, 0.6),
            "pan=stereo|c0=0.40000*c0|c1=0.60000*c1"
        );
        // Unity is 0.99999, not 1.0, so pan never uses its pure channel-map
        // path (which rejects layouts such as binaural).
        assert_eq!(
            gain_filter("mono", 1.0, 1.0),
            "pan=stereo|c0=0.99999*c0|c1=0.99999*c0"
        );
        assert_eq!(
            gain_filter("stereo", 1.0, 1.0),
            "pan=stereo|c0=0.99999*c0|c1=0.99999*c1"
        );
        assert_eq!(
            gain_filter("stereo", 1.0, 0.0),
            "pan=stereo|c0=0.99999*c0|c1=0.00000*c1"
        );
    }

    #[test]
    fn kept_segments_keep_legacy_range_and_cut_pieces() {
        let mut options = EditOptions::default();
        options.start_ms = 4000;
        options.end_ms = 2000;
        assert!(kept_segments(&options, 10_000).is_err(), "end before start");
        options.end_ms = 0;
        assert_eq!(kept_segments(&options, 10_000).unwrap(), vec![(4000, 10_000)]);
        options.end_ms = 6500;
        assert_eq!(kept_segments(&options, 10_000).unwrap(), vec![(4000, 6500)]);
        assert!(kept_segments(&options, 400).is_err(), "too short to edit");

        // Explicit pieces are clamped, sorted, and tiny pieces are dropped.
        options.segments = vec![
            EditSegment { start_ms: 7000, end_ms: 12_000 },
            EditSegment { start_ms: 500, end_ms: 520 },
            EditSegment { start_ms: 1000, end_ms: 5000 },
            EditSegment { start_ms: 3000, end_ms: 2500 },
        ];
        assert_eq!(
            kept_segments(&options, 10_000).unwrap(),
            vec![(1000, 5000), (7000, 10_000)]
        );
        // Pieces that overlap are refused instead of silently cut.
        options.segments = vec![
            EditSegment { start_ms: 0, end_ms: 3000 },
            EditSegment { start_ms: 2500, end_ms: 5000 },
        ];
        assert!(kept_segments(&options, 10_000).is_err());
        // Under half a second of kept video is refused.
        options.segments = vec![EditSegment { start_ms: 100, end_ms: 350 }];
        assert!(kept_segments(&options, 10_000).is_err());
        options.segments = vec![EditSegment { start_ms: 100, end_ms: 110 }];
        assert!(kept_segments(&options, 10_000).is_err());
        let many: Vec<EditSegment> = (0..=MAX_SEGMENTS as u64)
            .map(|index| EditSegment { start_ms: index * 100, end_ms: index * 100 + 60 })
            .collect();
        options.segments = many;
        assert!(kept_segments(&options, 10_000).is_err(), "too many pieces");
    }

    #[test]
    fn bleeps_clamp_merge_and_move_to_kept_time() {
        let mut options = EditOptions::default();
        options.bleeps = vec![
            BleepRange { start_ms: 4000, end_ms: 2000 },
            BleepRange { start_ms: 2000, end_ms: 3000 },
            BleepRange { start_ms: 2800, end_ms: 3500 },
            BleepRange { start_ms: 5500, end_ms: 6200 },
            BleepRange { start_ms: 9000, end_ms: 20_000 },
            BleepRange { start_ms: 5000, end_ms: 5040 },
        ];
        let merged = normalized_bleeps(&options, 10_000).unwrap();
        assert_eq!(merged, vec![(2000, 3500), (5500, 6200), (9000, 10_000)]);

        let kept = vec![(1000, 3000), (5000, 7000)];
        let ranges = bleep_output_ranges(&merged, &kept);
        assert_eq!(ranges, vec![(1.0, 2.0), (2.5, 3.2)]);

        // A bleep that spans two touching pieces becomes one range.
        let kept = vec![(0, 1000), (1000, 3000)];
        assert_eq!(
            bleep_output_ranges(&[(500, 2500)], &kept),
            vec![(0.5, 2.5)]
        );

        let many: Vec<BleepRange> = (0..=MAX_BLEEPS as u64)
            .map(|index| BleepRange {
                start_ms: index * 300,
                end_ms: index * 300 + 100,
            })
            .collect();
        options.bleeps = many;
        assert!(normalized_bleeps(&options, 10_000).is_err(), "too many bleeps");
    }

    #[test]
    fn stem_gains_follow_clip_order_and_defaults() {
        let stems = vec![
            ClipStem { name: "Discord".into(), track: 1, start_ms: 0, end_ms: 0 },
            ClipStem { name: "Browser".into(), track: 2, start_ms: 0, end_ms: 0 },
            ClipStem { name: "Music".into(), track: 3, start_ms: 0, end_ms: 0 },
        ];
        let tracks = vec![
            TrackGain { track: 2, gain: 0.4 },
            TrackGain { track: 9, gain: 1.5 },
            TrackGain { track: 1, gain: 5.0 },
        ];
        assert_eq!(stem_gains(&stems, &tracks), vec![(1, 2.0), (2, 0.4), (3, 1.0)]);
        assert_eq!(stem_gains(&stems, &[]), vec![(1, 1.0), (2, 1.0), (3, 1.0)]);
    }

    #[test]
    fn filtergraph_cuts_joins_and_adds_bleeps() {
        let kept = vec![(1000, 2000), (3000, 4500)];
        let audio = EditAudio::Legacy {
            layout: "stereo",
            gain_left: 1.0,
            gain_right: 1.0,
        };
        let graph = edit_filtergraph(
            &kept,
            "crop=640:360:0:0",
            2.0,
            Some(&audio),
            &[(0.25, 0.5)],
        );
        assert!(graph.bleep_input);
        let expected = [
            "[0:v:0]trim=start=0.000:end=1.000,setpts=PTS-STARTPTS[v0]",
            "[0:v:0]trim=start=2.000:end=3.500,setpts=PTS-STARTPTS[v1]",
            "[v0][v1]concat=n=2:v=1:a=0[vcat]",
            "[vcat]crop=640:360:0:0,setpts=0.500000*PTS[vout]",
            "[0:a:0]atrim=start=0.000:end=1.000,asetpts=PTS-STARTPTS[la0]",
            "[0:a:0]atrim=start=2.000:end=3.500,asetpts=PTS-STARTPTS[la1]",
            "[la0][la1]concat=n=2:v=0:a=1[lcat]",
            "[lcat]pan=stereo|c0=0.99999*c0|c1=0.99999*c1[lmix]",
            "[lmix]atrim=end=2.500,asetpts=PTS-STARTPTS[acap]",
            "[1:a]aformat=sample_rates=48000:channel_layouts=stereo,volume=volume='if(gt(between(t,0.2500,0.5000),0),1,0)':eval=frame[bleeptone]",
            "[acap]aformat=sample_rates=48000:channel_layouts=stereo,volume=volume='if(gt(between(t,0.2500,0.5000),0),0,1)':eval=frame[mainmix]",
            "[mainmix][bleeptone]amix=inputs=2:duration=first:normalize=0[premix]",
            "[premix]atempo=2.000[aout]",
        ];
        assert_eq!(graph.filter, expected.join(";"));

        // No audio and no bleeps: video chain only, bleep input not needed.
        let graph = edit_filtergraph(&kept, "", 1.0, None, &[(0.25, 0.5)]);
        assert!(!graph.bleep_input);
        assert_eq!(
            graph.filter,
            [
                "[0:v:0]trim=start=0.000:end=1.000,setpts=PTS-STARTPTS[v0]",
                "[0:v:0]trim=start=2.000:end=3.500,setpts=PTS-STARTPTS[v1]",
                "[v0][v1]concat=n=2:v=1:a=0[vcat]",
                "[vcat]null[vout]",
            ]
            .join(";")
        );
    }

    #[test]
    fn stem_filtergraph_sums_tracks_and_keeps_zero_level() {
        let kept = vec![(0, 2000)];
        let levels = vec![(1, 0.5), (2, 0.0)];
        let audio = EditAudio::Stems(&levels);
        let graph = edit_filtergraph(&kept, "", 1.0, Some(&audio), &[]);
        assert!(!graph.bleep_input);
        let expected = [
            "[0:v:0]trim=start=0.000:end=2.000,setpts=PTS-STARTPTS[v0]",
            "[v0]null[vout]",
            "[0:a:1]atrim=start=0.000:end=2.000,asetpts=PTS-STARTPTS[st0_0]",
            "[st0_0]asplit=2[st0s][st0g]",
            "[st0s]atrim=end=2.000,asetpts=PTS-STARTPTS,anull[stemout0]",
            "[st0g]volume=0.5000[st0m]",
            "[0:a:2]atrim=start=0.000:end=2.000,asetpts=PTS-STARTPTS[st1_0]",
            "[st1_0]asplit=2[st1s][st1g]",
            "[st1s]atrim=end=2.000,asetpts=PTS-STARTPTS,anull[stemout1]",
            "[st1g]volume=0.0000[st1m]",
            "[st0m][st1m]amix=inputs=2:normalize=0:duration=longest[smix]",
            "[smix]atrim=end=2.000,asetpts=PTS-STARTPTS[acap]",
            "[acap]anull[aout]",
        ];
        assert_eq!(graph.filter, expected.join(";"));

        // One track is passed through with its level, no amix.
        let levels = vec![(1, 1.25)];
        let audio = EditAudio::Stems(&levels);
        let graph = edit_filtergraph(
            &[(0, 400)],
            "",
            1.0,
            Some(&audio),
            &[(0.1, 0.2)],
        );
        assert!(graph.bleep_input);
        assert!(graph.filter.contains("[st0_0]asplit=2[st0s][st0g]"));
        assert!(graph.filter.contains("[st0g]volume=1.2500[st0m]"));
        assert!(graph.filter.contains(
            "[st0s]atrim=end=0.400,asetpts=PTS-STARTPTS,volume=volume='if(gt(between(t,0.1000,0.2000),0),0,1)':eval=frame[stemout0]"
        ));
        assert!(graph.filter.contains("[smix]atrim=end=0.400,asetpts=PTS-STARTPTS[acap]"));
        assert!(graph.filter.contains(
            "[acap]aformat=sample_rates=48000:channel_layouts=stereo,volume=volume='if(gt(between(t,0.1000,0.2000),0),0,1)':eval=frame[mainmix]"
        ));
        assert!(graph.filter.ends_with("[mainmix][bleeptone]amix=inputs=2:duration=first:normalize=0[premix];[premix]anull[aout]"));

        // Gapped pieces at 2x: the stored track gets the same cuts, gate, and speed.
        let levels = vec![(1, 1.0), (2, 0.5)];
        let audio = EditAudio::Stems(&levels);
        let graph = edit_filtergraph(
            &[(0, 1000), (2000, 3000)],
            "",
            2.0,
            Some(&audio),
            &[(0.2, 0.4)],
        );
        let expected = [
            "[0:a:1]atrim=start=0.000:end=1.000,asetpts=PTS-STARTPTS[st0_0]",
            "[0:a:1]atrim=start=2.000:end=3.000,asetpts=PTS-STARTPTS[st0_1]",
            "[st0_0][st0_1]concat=n=2:v=0:a=1[st0c]",
            "[st0c]asplit=2[st0s][st0g]",
            "[st0s]atrim=end=2.000,asetpts=PTS-STARTPTS,volume=volume='if(gt(between(t,0.2000,0.4000),0),0,1)':eval=frame,atempo=2.000[stemout0]",
            "[st0g]volume=1.0000[st0m]",
            "[0:a:2]atrim=start=0.000:end=1.000,asetpts=PTS-STARTPTS[st1_0]",
            "[0:a:2]atrim=start=2.000:end=3.000,asetpts=PTS-STARTPTS[st1_1]",
            "[st1_0][st1_1]concat=n=2:v=0:a=1[st1c]",
            "[st1c]asplit=2[st1s][st1g]",
            "[st1s]atrim=end=2.000,asetpts=PTS-STARTPTS,volume=volume='if(gt(between(t,0.2000,0.4000),0),0,1)':eval=frame,atempo=2.000[stemout1]",
            "[st1g]volume=0.5000[st1m]",
            "[st0m][st1m]amix=inputs=2:normalize=0:duration=longest[smix]",
            "[smix]atrim=end=2.000,asetpts=PTS-STARTPTS[acap]",
            "[acap]aformat=sample_rates=48000:channel_layouts=stereo,volume=volume='if(gt(between(t,0.2000,0.4000),0),0,1)':eval=frame[mainmix]",
            "[mainmix][bleeptone]amix=inputs=2:duration=first:normalize=0[premix]",
            "[premix]atempo=2.000[aout]",
        ];
        for line in expected {
            assert!(graph.filter.contains(line), "missing filter: {line}");
        }
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("glint-clips-test-{name}-{}", now_ms()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn stem_frame(value: i16) -> [u8; 4] {
        let mut frame = [0u8; 4];
        frame[..2].copy_from_slice(&value.to_le_bytes());
        frame[2..].copy_from_slice(&value.to_le_bytes());
        frame
    }

    #[test]
    fn window_raw_cuts_chunks_and_pads_gaps_with_silence() {
        let dir = temp_dir("window");
        // Chunk 1 holds frames 48000..96000 with value = half the local frame index.
        let mut chunk = Vec::with_capacity(48_000 * 4);
        for index in 0..48_000i32 {
            chunk.extend_from_slice(&stem_frame((index / 2) as i16));
        }
        fs::write(dir.join("000001.raw"), &chunk).unwrap();
        // Chunk 3 is a partial second (only 100 frames written so far).
        let mut tail = Vec::with_capacity(100 * 4);
        for _ in 0..100 {
            tail.extend_from_slice(&stem_frame(1234));
        }
        fs::write(dir.join("000003.raw"), &tail).unwrap();

        // 1.5 s .. 2.25 s: second half of chunk 1, then silence for chunk 2.
        let bytes = window_raw(&dir, 1.5, 2.25);
        assert_eq!(bytes.len(), 36_000 * 4);
        assert_eq!(&bytes[..4], &stem_frame(12_000));
        assert_eq!(&bytes[23_999 * 4..24_000 * 4], &stem_frame(23_999));
        assert_eq!(&bytes[24_000 * 4..24_001 * 4], &[0u8; 4]);
        assert_eq!(&bytes[35_999 * 4..], &[0u8; 4]);

        // 2.5 s .. 3.5 s: chunk 2 is missing, chunk 3 starts at 3.0 s.
        let bytes = window_raw(&dir, 2.5, 3.5);
        assert_eq!(bytes.len(), 48_000 * 4);
        assert_eq!(&bytes[23_999 * 4..24_000 * 4], &[0u8; 4]);
        assert_eq!(&bytes[24_000 * 4..24_001 * 4], &stem_frame(1234));
        assert_eq!(&bytes[24_099 * 4..24_100 * 4], &stem_frame(1234));
        assert_eq!(&bytes[24_100 * 4..24_101 * 4], &[0u8; 4]);
        assert_eq!(peak_u16(&bytes), 1234);

        // No chunk files at all: all silence of the right length.
        let empty = temp_dir("window-empty");
        let bytes = window_raw(&empty, 0.0, 0.5);
        assert_eq!(bytes.len(), 24_000 * 4);
        assert_eq!(peak_u16(&bytes), 0);
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&empty);
    }

    #[test]
    fn stem_events_read_start_and_stop_lines() {
        let dir = temp_dir("events");
        let log = dir.join("events.log");
        fs::write(
            &log,
            "start\t1\t0.500\tDiscord\nstart\t0\t0.500\tMicrophone\nstart\t1\t1.000\tDuplicate\nstop\t0\t5.250\nstop\t1\t4.000\nstart\t2\t1.000\tNo stop\nstop\t9\t3.000\ngarbage\nstop\tx\t1.0\n",
        )
        .unwrap();
        let events = read_stem_events(&log);
        assert_eq!(
            events,
            vec![
                StemEvent { id: 0, name: "Microphone".into(), start: 0.5, end: 5.25 },
                StemEvent { id: 1, name: "Discord".into(), start: 0.5, end: 4.0 },
            ]
        );
        assert!(read_stem_events(&dir.join("missing.log")).is_empty());

        // Stems from the classic desktop/mic fallback are never attached as
        // app tracks.
        let part = dir.join("clip.part.mp4");
        fs::write(&part, b"x").unwrap();
        for mode in [None, Some("mix")] {
            let run = temp_dir(&format!("attach-{}", mode.unwrap_or("none")));
            fs::create_dir_all(run.join(STEM_DIR)).unwrap();
            if let Some(mode) = mode {
                fs::write(run.join(STEM_DIR).join(STEM_MODE_FILE), mode).unwrap();
            }
            let attached = attach_app_stems("ffmpeg-missing", &run, &part, 0.0, 1.0).unwrap();
            assert!(attached.is_none());
            let _ = fs::remove_dir_all(&run);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    fn goertzel(samples: &[i16], rate: f64, freq: f64) -> f64 {
        let n = samples.len() as f64;
        let mut re = 0.0;
        let mut im = 0.0;
        for (i, &s) in samples.iter().enumerate() {
            let ang = 2.0 * std::f64::consts::PI * freq * i as f64 / rate;
            re += s as f64 * ang.cos();
            im -= s as f64 * ang.sin();
        }
        2.0 * (re * re + im * im).sqrt() / n
    }

    fn decode_mono(ffmpeg: &Path, file: &Path, stream: usize) -> Vec<i16> {
        let out = hidden_command(ffmpeg)
            .args(["-hide_banner", "-loglevel", "error", "-i"])
            .arg(file)
            .args([
                "-map",
                &format!("0:a:{stream}"),
                "-ac",
                "1",
                "-ar",
                "48000",
                "-f",
                "s16le",
                "pipe:1",
            ])
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "decode a:{stream} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        out.stdout
            .as_chunks::<2>()
            .0
            .iter()
            .map(|p| i16::from_le_bytes(*p))
            .collect()
    }

    fn run_graphed(
        ffmpeg: &Path,
        src: &Path,
        out_path: &Path,
        kept: &[(u64, u64)],
        speed: f64,
        audio: &EditAudio,
        bleeps: &[(f64, f64)],
    ) {
        let graph = edit_filtergraph(kept, "", speed, Some(audio), bleeps);
        let base_ms = kept[0].0;
        let span_ms = kept.last().unwrap().1 - base_ms;
        let kept_ms: u64 = kept.iter().map(|(a, b)| b - a).sum();
        let mut cmd = hidden_command(ffmpeg);
        cmd.args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-y",
            "-ss",
            &format!("{:.3}", base_ms as f64 / 1000.0),
            "-t",
            &format!("{:.3}", span_ms as f64 / 1000.0),
            "-i",
        ])
        .arg(src);
        if graph.bleep_input {
            cmd.args(bleep_input_args(kept_ms as f64 / 1000.0));
        }
        cmd.args(["-filter_complex", &graph.filter, "-map", "[vout]", "-map", "[aout]"]);
        if let EditAudio::Stems(levels) = audio {
            for i in 0..levels.len() {
                cmd.args(["-map", &format!("[stemout{i}]")]);
            }
        }
        cmd.args([
            "-c:v", "libx264", "-preset", "ultrafast", "-crf", "30", "-pix_fmt", "yuv420p",
            "-c:a", "aac", "-b:a", "128k", "-b:a:0", "192k", "-movflags", "+faststart",
            "-avoid_negative_ts", "make_zero",
        ])
        .arg(out_path);
        let res = cmd.output().unwrap();
        assert!(
            res.status.success(),
            "graph run failed: {}",
            String::from_utf8_lossy(&res.stderr)
        );
    }

    #[test]
    fn e2e_stems_speed_gap_bleep_and_legacy_bleep() {
        let ffmpeg = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("bin")
            .join("ffmpeg.exe");
        if !ffmpeg.is_file() {
            eprintln!("skipped: bundled ffmpeg not found");
            return;
        }
        let dir = temp_dir("e2e");
        let src = dir.join("src.mp4");
        let gen = hidden_command(&ffmpeg)
            .args([
                "-hide_banner", "-loglevel", "error", "-y",
                "-f", "lavfi", "-i", "testsrc=size=160x90:rate=30:duration=4",
                "-f", "lavfi", "-i", "sine=frequency=500:sample_rate=48000:duration=4",
                "-f", "lavfi", "-i", "sine=frequency=300:sample_rate=48000:duration=4",
                "-f", "lavfi", "-i", "sine=frequency=900:sample_rate=48000:duration=4",
                "-filter_complex", "[1:a]aformat=channel_layouts=stereo[a0];[2:a]aformat=channel_layouts=stereo[a1];[3:a]aformat=channel_layouts=stereo[a2]",
                "-map", "0:v", "-map", "[a0]", "-map", "[a1]", "-map", "[a2]",
                "-c:v", "libx264", "-preset", "ultrafast", "-crf", "30", "-pix_fmt", "yuv420p",
                "-c:a", "aac", "-b:a", "128k",
            ])
            .arg(&src)
            .output()
            .unwrap();
        assert!(gen.status.success(), "gen failed: {}", String::from_utf8_lossy(&gen.stderr));

        // Stems edit: pieces (0-1s)+(2-3s), 2x speed, bleep 0-0.5s kept time,
        // Discord at 100%, YouTube muted.
        let levels = vec![(1, 1.0), (2, 0.0)];
        let out = dir.join("stems.mp4");
        run_graphed(&ffmpeg, &src, &out, &[(0, 1000), (2000, 3000)], 2.0, &EditAudio::Stems(&levels), &[(0.0, 0.5)]);
        let mix = decode_mono(&ffmpeg, &out, 0);
        let discord = decode_mono(&ffmpeg, &out, 1);
        let youtube = decode_mono(&ffmpeg, &out, 2);
        let dur = |v: &[i16]| v.len() as f64 / 48000.0;
        for v in [&mix, &discord, &youtube] {
            assert!((dur(v) - 1.0).abs() < 0.06, "stream duration {:.3}, expected 1.0", dur(v));
        }
        let win = |v: &[i16], a: f64, b: f64| -> Vec<i16> {
            let s = ((a * 48000.0) as usize).min(v.len());
            let e = ((b * 48000.0) as usize).min(v.len());
            v[s..e].to_vec()
        };
        // Mix in the bleep window: original tones gone, 1 kHz tone present.
        let m_bleep = win(&mix, 0.04, 0.18);
        let (b300, b1000) = (goertzel(&m_bleep, 48000.0, 300.0), goertzel(&m_bleep, 48000.0, 1000.0));
        assert!(b300 < 150.0, "mix 300 Hz under bleep: {b300:.0}");
        assert!(b1000 > 1500.0, "mix bleep tone: {b1000:.0}");
        // Mix after the bleep: Discord 300 Hz only (500 master and 900 muted are absent).
        let m_plain = win(&mix, 0.30, 0.48);
        let (p300, p500, p900, p1000) = (
            goertzel(&m_plain, 48000.0, 300.0),
            goertzel(&m_plain, 48000.0, 500.0),
            goertzel(&m_plain, 48000.0, 900.0),
            goertzel(&m_plain, 48000.0, 1000.0),
        );
        assert!(p300 > 1500.0, "mix 300 Hz after bleep: {p300:.0}");
        assert!(p500 < 150.0, "mix 500 Hz: {p500:.0}");
        assert!(p900 < 150.0, "mix 900 Hz: {p900:.0}");
        assert!(p1000 < 150.0, "mix 1 kHz after bleep: {p1000:.0}");
        // Stored Discord track: present after the bleep, silent under it.
        let d300 = goertzel(&win(&discord, 0.30, 0.48), 48000.0, 300.0);
        let db300 = goertzel(&win(&discord, 0.04, 0.18), 48000.0, 300.0);
        assert!(d300 > 1500.0, "discord stem 300 Hz: {d300:.0}");
        assert!(db300 < 150.0, "discord stem under bleep: {db300:.0}");
        // Stored YouTube track: kept at its own level, bleeped, absent from the mix.
        let y900 = goertzel(&win(&youtube, 0.30, 0.48), 48000.0, 900.0);
        let yb900 = goertzel(&win(&youtube, 0.04, 0.18), 48000.0, 900.0);
        assert!(y900 > 1500.0, "youtube stem 900 Hz: {y900:.0}");
        assert!(yb900 < 150.0, "youtube stem under bleep: {yb900:.0}");
        // Second kept piece still carries the Discord tone (cut join did not drift).
        let late = goertzel(&win(&discord, 0.6, 0.95), 48000.0, 300.0);
        assert!(late > 1500.0, "discord stem in second piece: {late:.0}");

        // Legacy edit: same pieces at 1x speed, bleep 0.2-0.4s kept time.
        let out2 = dir.join("legacy.mp4");
        let legacy = EditAudio::Legacy { layout: "stereo", gain_left: 1.0, gain_right: 1.0 };
        run_graphed(&ffmpeg, &src, &out2, &[(0, 1000), (2000, 3000)], 1.0, &legacy, &[(0.2, 0.4)]);
        let a = decode_mono(&ffmpeg, &out2, 0);
        assert!((dur(&a) - 2.0).abs() < 0.06, "legacy duration {:.3}", dur(&a));
        let l500 = goertzel(&win(&a, 0.24, 0.36), 48000.0, 500.0);
        let l1000 = goertzel(&win(&a, 0.24, 0.36), 48000.0, 1000.0);
        assert!(l500 < 150.0, "legacy 500 Hz under bleep: {l500:.0}");
        assert!(l1000 > 1500.0, "legacy bleep tone: {l1000:.0}");
        let l_plain = win(&a, 1.2, 1.6);
        assert!(goertzel(&l_plain, 48000.0, 500.0) > 1500.0);
        assert!(goertzel(&l_plain, 48000.0, 1000.0) < 150.0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn export_problem_catches_stretched_and_low_rate_clips() {
        let probe = |duration_ms: u64, fps: f64| MediaProbe {
            duration_ms,
            fps,
            ..Default::default()
        };
        // A normal 30 s export at 60 fps.
        assert_eq!(export_problem(&probe(29_900, 60.0), 30.0, 60), None);
        // Within the tolerance: a little over is fine.
        assert_eq!(export_problem(&probe(31_000, 59.94), 30.0, 60), None);
        // The broken clip from the field: 223 s at 8 fps for a 30 s save.
        assert!(export_problem(&probe(223_000, 60.0), 30.0, 60).is_some());
        assert!(export_problem(&probe(30_000, 8.07), 30.0, 60).is_some());
        // Too short: most of the clip is missing.
        assert!(export_problem(&probe(20_000, 60.0), 30.0, 60).is_some());
    }

    #[test]
    fn live_save_requires_new_footage_and_recovery_is_single_use() {
        let seg = |end: f64| Segment {
            file: "seg-00001.mkv".into(),
            start: end - 1.0,
            end,
        };
        // No progress must never be reported as another successful save.
        let closed = vec![seg(9.0), seg(10.0)];
        let got = wait_for_segments(
            || closed.clone(),
            || false,
            10.0,
            Duration::from_millis(40),
            Duration::from_millis(5),
        )
        .expect_err("the live replay is stale");
        assert!(got.contains("No new"));
        let recover = |end| wait_for_segments(|| closed.clone(), || false, end, Duration::ZERO, Duration::ZERO);
        assert_eq!(recover(0.0).unwrap().len(), 2);
        assert!(recover(10.0).is_err());
        // A healthy ring: the next segment closes and the wait returns at once.
        let mut polls = 0;
        let got = wait_for_segments(
            || {
                polls += 1;
                if polls < 2 {
                    vec![seg(10.0)]
                } else {
                    vec![seg(10.0), seg(11.0)]
                }
            },
            || false,
            10.0,
            Duration::from_secs(5),
            Duration::from_millis(1),
        )
        .expect("new segment is picked up");
        assert_eq!(got.len(), 2);
        // A ring with no closed segment yet still reports that there is nothing.
        let err = wait_for_segments(
            Vec::new,
            || false,
            0.0,
            Duration::from_millis(20),
            Duration::from_millis(5),
        )
        .expect_err("nothing to save");
        assert!(err.contains("no finished footage"));
        // Closing the app stops the wait.
        let err = wait_for_segments(
            || vec![seg(10.0)],
            || true,
            10.0,
            Duration::from_secs(5),
            Duration::from_millis(1),
        )
        .expect_err("quitting");
        assert!(err.contains("closing"));
    }

    #[test]
    fn incomplete_or_missing_tail_cannot_substitute_an_older_clip() {
        let dir = temp_dir("tail");
        let csv = dir.join("segments.csv");
        fs::write(&csv, "seg-000001.mkv,1,2\n../old.mkv,2,3\nseg-000002.mkv,2,inf\nseg-000003.mkv,3,4").unwrap();
        assert_eq!(read_segment_list(&csv).len(), 1);
        fs::write(dir.join("seg-000001.mkv"), b"old").unwrap();
        fs::write(&csv, "seg-000001.mkv,1,2\nseg-000002.mkv,2,3\n").unwrap();
        assert!(choose_segments(&dir, &read_segment_list(&csv), 6, 2).is_err());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn consecutive_replays_decode_different_frames_across_wraps() {
        let exe = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("bin/ffmpeg.exe");
        let dir = temp_dir("replay");
        let csv = dir.join("segments.csv");
        // Each second is brighter. Run one writer through two full turns.
        let mut writer = hidden_command(&exe)
            .args(["-loglevel", "error", "-re", "-f", "lavfi", "-i",
                "nullsrc=s=64x48:r=10:d=11,geq=lum='20+18*floor(T)':cb=128:cr=128",
                "-c:v", "libx264", "-preset", "ultrafast", "-tune", "zerolatency",
                "-g", "10", "-bf", "0"])
            .args(crate::engine::ring_args(&dir, 5))
            .spawn().unwrap();
        for (n, baseline) in [2.0, 8.0].into_iter().enumerate() {
            let segments = wait_for_segments(|| read_segment_list(&csv), || false,
                baseline, Duration::from_secs(15), Duration::from_millis(30)).unwrap();
            assert!(segments.len() <= 4);
            let chosen = choose_segments(&dir, &segments, 5, 2).unwrap();
            assert_eq!(chosen.len(), 2);
            let list = dir.join("concat.txt");
            fs::write(&list, chosen.iter().map(|s| concat_list_line(&dir.join(&s.file))).collect::<String>()).unwrap();
            let out = dir.join(format!("clip{n}.mp4"));
            let mux = mux_replay(exe.to_str().unwrap(), &list, &out).unwrap();
            assert!(mux.status.success(), "{}", String::from_utf8_lossy(&mux.stderr));
            let decoded = hidden_command(&exe).args(["-loglevel", "error", "-i"]).arg(&out)
                .args(["-pix_fmt", "yuv420p", "-f", "rawvideo", "-"]).output().unwrap();
            let frame = 64 * 48 * 3 / 2;
            assert_eq!(decoded.stdout.len(), 20 * frame);
            for (i, seg) in chosen.iter().enumerate() {
                let expected = (20.0 + 18.0 * seg.start) as u8;
                assert!(decoded.stdout[(i * 10 + 5) * frame].abs_diff(expected) <= 3);
            }
        }
        assert!(writer.wait().unwrap().success());
        fs::remove_dir_all(dir).unwrap();
    }
}
