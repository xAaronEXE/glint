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
use std::sync::atomic::Ordering;
use std::sync::mpsc::Sender;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const GB: u64 = 1024 * 1024 * 1024;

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
    for line in text.lines() {
        let mut parts = line.split(',');
        let Some(file) = parts.next() else { continue };
        let Some(start) = parts.next().and_then(|s| s.trim().parse::<f64>().ok()) else {
            continue;
        };
        let Some(end) = parts.next().and_then(|s| s.trim().parse::<f64>().ok()) else {
            continue;
        };
        if end > start {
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

/// Builds the audio filter chain for an edited copy. Channel gains apply to
/// every layout through `gain_filter`, which folds multichannel audio down to
/// stereo at a level-safe scale. The preview uses the same gains through Web
/// Audio in `ui/app.js`.
fn audio_filters(speed: f64, layout: &str, gain_left: f64, gain_right: f64) -> Option<String> {
    let mut parts: Vec<String> = Vec::new();
    if (gain_left - 1.0).abs() > 0.0005 || (gain_right - 1.0).abs() > 0.0005 {
        parts.push(gain_filter(layout, gain_left, gain_right));
    }
    if (speed - 1.0).abs() > 0.001 {
        parts.push(format!("atempo={speed:.3}"));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(","))
    }
}

fn concat_list_line(path: &Path) -> String {
    let escaped = path.to_string_lossy().replace('\\', "/").replace('\'', "'\\''");
    format!("file '{escaped}'\n")
}

pub fn spawn_export(
    shared: Arc<Shared>,
    run_dir: PathBuf,
    list_csv: PathBuf,
    requested_secs: u32,
    ring_count: u32,
    fps_hint: u32,
    reply: Sender<Result<Clip, String>>,
) {
    shared.saving.fetch_add(1, Ordering::SeqCst);
    shared.emit("clip-saving", serde_json::json!({ "seconds": requested_secs }));
    let worker = shared.clone();
    thread::spawn(move || {
        let result = export_now(&worker, &run_dir, &list_csv, requested_secs, ring_count, fps_hint);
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

fn export_now(
    shared: &Arc<Shared>,
    run_dir: &Path,
    list_csv: &Path,
    requested_secs: u32,
    ring_count: u32,
    _fps_hint: u32,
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
    let baseline = read_segment_list(list_csv).last().map(|s| s.end).unwrap_or(0.0);
    let wait_started = Instant::now();
    let needed = baseline + 0.15;
    let segments = loop {
        if shared.quitting.load(Ordering::SeqCst) {
            return Err("Glint is closing, so the clip was not saved.".into());
        }
        let segs = read_segment_list(list_csv);
        let last_end = segs.last().map(|s| s.end).unwrap_or(0.0);
        if !segs.is_empty() && last_end >= needed {
            break segs;
        }
        if wait_started.elapsed() > Duration::from_secs(9) {
            return Err("The buffer did not finish a segment in time. Try again.".into());
        }
        thread::sleep(Duration::from_millis(70));
    };

    // Only the newest `ring_count` list entries still exist on disk after wrapping.
    let start_at = segments.len().saturating_sub(ring_count.max(4) as usize);
    let recent = &segments[start_at..];
    let mut chosen: Vec<Segment> = Vec::new();
    let mut total = 0.0f64;
    for seg in recent.iter().rev() {
        let file = run_dir.join(&seg.file);
        if !file.is_file() || fs::metadata(&file).map(|m| m.len() == 0).unwrap_or(true) {
            if chosen.is_empty() {
                continue;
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

    let list_path = run_dir.join(format!("export-{}.txt", now_ms()));
    let mut list_text = String::new();
    for seg in &chosen {
        list_text.push_str(&concat_list_line(&run_dir.join(&seg.file)));
    }
    fs::write(&list_path, list_text).map_err(|e| format!("Could not prepare the clip export: {e}"))?;

    let stem = unique_stem(&clips_dir, &clip_stem_now());
    let part_path = clips_dir.join(format!("{stem}.part.mp4"));
    let final_path = clips_dir.join(format!("{stem}.mp4"));

    let output = hidden_command(&ffmpeg)
        .args(["-hide_banner", "-loglevel", "warning", "-y", "-fflags", "+genpts", "-f", "concat", "-safe", "0", "-i"])
        .arg(&list_path)
        .args(["-map", "0", "-c", "copy", "-movflags", "+faststart", "-avoid_negative_ts", "make_zero"])
        .arg(&part_path)
        .output()
        .map_err(|e| format!("The clip export could not start: {e}"))?;
    let _ = fs::remove_file(&list_path);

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
    fs::rename(&part_path, &final_path).map_err(|e| {
        let _ = fs::remove_file(&part_path);
        format!("Could not finish the clip file: {e}")
    })?;

    let info = probe_media(&ffmpeg, &final_path).unwrap_or_default();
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
    // Video at the chosen bitrate plus 192 kbps AAC when audio is on.
    let bytes_per_second = (cfg.bitrate_mbps as u64 * 1_000_000 / 8) + if cfg.audio_enabled() { 24_000 } else { 0 };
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

/// Makes an edited copy of a clip: trims the range, crops to an aspect ratio,
/// changes speed, applies a color look, and can mute the audio or change the
/// clip volume and the left and right channels. The source clip is never changed.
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
    if duration_ms < 500 {
        return Err("This clip is too short to edit.".into());
    }
    let start_ms = options.start_ms.min(duration_ms - 500);
    let end_ms = if options.end_ms == 0 { duration_ms } else { options.end_ms.min(duration_ms) };
    if end_ms < start_ms + 500 {
        return Err("Choose a range of at least half a second.".into());
    }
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
    // Zero on both channels makes the copy silent, just like the mute switch.
    let any_gain = gain_left > 0.0001 || gain_right > 0.0001;
    let keep_audio = probe.has_audio && !options.muted && any_gain;

    let mut filters: Vec<String> = Vec::new();
    if let Some(crop) = crop_for_aspect(aspect, width, height) {
        filters.push(crop);
    }
    if let Some(effect) = look_filter(look) {
        filters.push(effect.to_string());
    }
    if (speed - 1.0).abs() > 0.001 {
        filters.push(format!("setpts={:.6}*PTS", 1.0 / speed));
    }
    let sound_filter = if keep_audio {
        audio_filters(speed, &probe.audio_layout, gain_left, gain_right)
    } else {
        None
    };

    let start_s = start_ms as f64 / 1000.0;
    let range_s = (end_ms - start_ms) as f64 / 1000.0;
    let dir = src_path
        .parent()
        .ok_or_else(|| "The clip folder is unavailable.".to_string())?
        .to_path_buf();
    let stem = unique_stem(&dir, &edit_stem_now());
    let part_path = dir.join(format!("{stem}.part.mp4"));
    let final_path = dir.join(format!("{stem}.mp4"));

    let mut command = hidden_command(&ffmpeg);
    // Both -ss and -t limit the input read, so speed changes do not shorten or
    // lengthen the chosen range in the output.
    command
        .args(["-hide_banner", "-loglevel", "warning", "-y", "-ss", &format!("{start_s:.3}"), "-t", &format!("{range_s:.3}"), "-i"])
        .arg(&src_path)
        .args(["-map", "0:v:0"]);
    if keep_audio {
        command.args(["-map", "0:a:0?"]);
    } else {
        command.arg("-an");
    }
    if !filters.is_empty() {
        command.args(["-vf", &filters.join(",")]);
    }
    command.args(["-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p"]);
    if let Some(filter) = sound_filter.as_deref() {
        command.args(["-af", filter]);
    }
    if keep_audio {
        command.args(["-c:a", "aac", "-b:a", "192k"]);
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
    let new_id = stem.clone();
    let thumb_path = thumb_for(&shared.paths, &new_id);
    let thumbnail = if make_thumbnail(&ffmpeg, &final_path, &thumb_path, info.duration_ms) {
        thumb_path.to_string_lossy().to_string()
    } else {
        String::new()
    };
    let expected_ms = ((end_ms - start_ms) as f64 / speed).round() as u64;
    let final_duration = if info.duration_ms > 0 { info.duration_ms } else { expected_ms.max(1) };
    let clip = Clip {
        id: new_id,
        path: final_path.to_string_lossy().to_string(),
        file_name: format!("{stem}.mp4"),
        title: stem,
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
    fn audio_filters_add_only_needed_stages() {
        assert_eq!(audio_filters(1.0, "7.1(wide)", 1.0, 1.0), None);
        assert_eq!(
            audio_filters(1.5, "7.1(wide)", 1.0, 1.0).as_deref(),
            Some("atempo=1.500")
        );
        let filter = audio_filters(2.0, "7.1(wide)", 0.8, 0.8).unwrap();
        assert!(filter.starts_with("pan=stereo|"), "{filter}");
        assert!(filter.ends_with(",atempo=2.000"), "{filter}");
    }
}
