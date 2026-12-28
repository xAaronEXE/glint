use crate::audio::{start_audio, AudioOptions};
use crate::clips::{read_segment_list, spawn_export, Clip, ExportJob};
use crate::state::{engine_send, EngineStatus, Shared};
use crate::tools::{hidden_command, DisplayInfo, ToolInfo};
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub enum EngineCommand {
    Start,
    Stop,
    ApplyConfig,
    Save {
        seconds: Option<u32>,
        recover: bool,
        reply: Sender<Result<Clip, String>>,
    },
    Shutdown(Sender<()>),
}

#[derive(Clone, Debug)]
struct Candidate {
    encoder: String,
    backend: String,
}

#[derive(Clone, Debug, Default)]
struct Progress {
    frame: u64,
    fps: f64,
    bitrate_kbps: f64,
    drop_frames: u64,
    updated: Option<Instant>,
    input_failed: bool,
    last_line: Option<String>,
}

impl Progress {
    fn observe_frame(&mut self, frame: u64) {
        if frame > self.frame {
            self.updated = Some(Instant::now());
            self.frame = frame;
        }
    }
}

struct Running {
    child: Child,
    audio: Option<crate::audio::AudioHandle>,
    reader: Option<JoinHandle<()>>,
    progress: Arc<Mutex<Progress>>,
    candidate: Candidate,
    run_dir: PathBuf,
    list_csv: PathBuf,
    started: Instant,
}

pub fn spawn(shared: Arc<Shared>, rx: Receiver<EngineCommand>) {
    let _ = thread::Builder::new()
        .name("glint-engine".into())
        .spawn(move || supervisor(shared, rx));
}

fn fwd(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

fn encoder_name(codec: &str, kind: &str) -> String {
    format!("{codec}_{kind}")
}

fn software_encoder(codec: &str) -> Option<&'static str> {
    match codec {
        "h264" => Some("libx264"),
        "hevc" => Some("libx265"),
        _ => None,
    }
}

fn friendly_encoder(enc: &str) -> &'static str {
    if enc.ends_with("_nvenc") {
        "NVIDIA NVENC"
    } else if enc.ends_with("_amf") {
        "AMD AMF"
    } else if enc.ends_with("_qsv") {
        "Intel Quick Sync"
    } else if enc == "libx264" {
        "CPU x264"
    } else if enc == "libx265" {
        "CPU x265"
    } else {
        "Hardware encoder"
    }
}

fn capture_label(backend: &str) -> &'static str {
    if backend == "ddagrab" {
        "Desktop Duplication"
    } else {
        "GDI capture"
    }
}

fn codec_label(codec: &str) -> &'static str {
    match codec {
        "hevc" => "HEVC",
        "av1" => "AV1",
        _ => "H.264",
    }
}

fn build_candidates(cfg: &crate::config::Config, tools: &ToolInfo, displays: &[DisplayInfo]) -> Vec<Candidate> {
    let mut encoders: Vec<String> = Vec::new();
    let sw = software_encoder(&cfg.codec).filter(|name| tools.has_encoder(name)).map(str::to_string);

    match cfg.encoder.as_str() {
        "auto" => {
            for kind in ["nvenc", "amf", "qsv"] {
                let name = encoder_name(&cfg.codec, kind);
                if tools.has_encoder(&name) {
                    encoders.push(name);
                }
            }
            if let Some(sw) = sw {
                encoders.push(sw);
            }
        }
        "cpu" => {
            if let Some(sw) = sw {
                encoders.push(sw);
            }
        }
        other => {
            let name = encoder_name(&cfg.codec, other);
            if tools.has_encoder(&name) {
                encoders.push(name);
            }
            if let Some(sw) = sw {
                if !encoders.contains(&sw) {
                    encoders.push(sw);
                }
            }
        }
    }

    let ddagrab_possible = tools.has_ddagrab && !displays.is_empty();
    let mut backends: Vec<String> = Vec::new();
    match cfg.capture_backend.as_str() {
        "gdigrab" => backends.push("gdigrab".into()),
        "ddagrab" => {
            if ddagrab_possible {
                backends.push("ddagrab".into());
            }
            backends.push("gdigrab".into());
        }
        _ => {
            if ddagrab_possible {
                backends.push("ddagrab".into());
            }
            backends.push("gdigrab".into());
        }
    }

    let mut candidates = Vec::new();
    for encoder in encoders {
        for backend in &backends {
            candidates.push(Candidate {
                encoder: encoder.clone(),
                backend: backend.clone(),
            });
        }
    }
    candidates
}

fn compute_scale(cfg: &crate::config::Config, display: Option<&DisplayInfo>) -> Option<(u32, u32)> {
    let target: u32 = match cfg.resolution.as_str() {
        "1440" => 1440,
        "1080" => 1080,
        "720" => 720,
        _ => return None,
    };
    let display = display?;
    if display.width == 0 || display.height == 0 || target >= display.height {
        return None;
    }
    let raw_width = display.width as f64 * target as f64 / display.height as f64;
    let width = ((raw_width / 2.0).round() as u32).max(2) * 2;
    Some((width, target))
}

fn video_encoder_args(encoder: &str, bitrate: u32, fps: u32) -> Vec<String> {
    let maxrate = ((bitrate as f32) * 1.35).ceil() as u32;
    let bufsize = (bitrate * 2).max(8);
    let b = format!("{bitrate}M");
    let max = format!("{maxrate}M");
    let buf = format!("{bufsize}M");
    let mut v: Vec<String> = vec!["-c:v".into(), encoder.into()];

    if encoder.ends_with("_nvenc") {
        v.extend(
            ["-preset", "p4", "-tune", "hq", "-rc", "vbr", "-b:v", &b, "-maxrate", &max, "-bufsize", &buf]
                .iter()
                .map(|s| s.to_string()),
        );
    } else if encoder.ends_with("_amf") {
        v.extend(
            ["-usage", "transcoding", "-quality", "balanced", "-rc", "vbr_peak", "-b:v", &b, "-maxrate", &max, "-bufsize", &buf]
                .iter()
                .map(|s| s.to_string()),
        );
    } else if encoder.ends_with("_qsv") {
        v.extend(
            ["-b:v", &b, "-maxrate", &max, "-bufsize", &buf]
                .iter()
                .map(|s| s.to_string()),
        );
    } else if encoder == "libx264" {
        v.extend(
            ["-preset", "veryfast", "-b:v", &b, "-maxrate", &max, "-bufsize", &buf, "-sc_threshold", "0", "-profile:v", "high"]
                .iter()
                .map(|s| s.to_string()),
        );
    } else if encoder == "libx265" {
        v.extend(
            ["-preset", "ultrafast", "-b:v", &b, "-maxrate", &max, "-bufsize", &buf, "-sc_threshold", "0"]
                .iter()
                .map(|s| s.to_string()),
        );
    } else {
        v.extend(["-b:v", &b, "-maxrate", &max, "-bufsize", &buf].iter().map(|s| s.to_string()));
    }

    if encoder.contains("hevc") {
        v.extend(["-tag:v", "hvc1"].iter().map(|s| s.to_string()));
    }

    v.extend(
        [
            "-g",
            &fps.to_string(),
            "-keyint_min",
            &fps.to_string(),
            "-force_key_frames",
            "expr:gte(t,n_forced*1)",
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    v
}

fn build_args(
    cfg: &crate::config::Config,
    candidate: &Candidate,
    displays: &[DisplayInfo],
    run_dir: &Path,
) -> Result<Vec<String>, String> {
    let audio = cfg.audio_enabled();
    let display = displays.iter().find(|d| d.index == cfg.display_index);
    let scale = compute_scale(cfg, display);
    let ddagrab = candidate.backend == "ddagrab";
    let zero_copy = ddagrab
        && (candidate.encoder.ends_with("_nvenc") || candidate.encoder.ends_with("_amf"))
        && scale.is_none();

    let mut a: Vec<String> = vec![
        "-hide_banner".into(),
        "-loglevel".into(),
        "warning".into(),
        "-nostats".into(),
        "-progress".into(),
        "pipe:2".into(),
        "-stats_period".into(),
        "1".into(),
        "-y".into(),
    ];

    if ddagrab {
        if !cfg!(windows) {
            return Err("Desktop Duplication is only available on Windows.".into());
        }
        a.push("-init_hw_device".into());
        a.push("d3d11va=dx".into());
        let output_idx = cfg.display_index;
        a.extend(["-f", "lavfi", "-i"].iter().map(|s| s.to_string()));
        a.push(format!(
            "ddagrab=output_idx={output_idx}:framerate={}:draw_mouse={}",
            cfg.fps,
            if cfg.draw_cursor { 1 } else { 0 }
        ));
    } else {
        a.extend(
            [
                "-f",
                "gdigrab",
                "-framerate",
                &cfg.fps.to_string(),
                "-draw_mouse",
                if cfg.draw_cursor { "1" } else { "0" },
                "-i",
                "desktop",
            ]
            .iter()
            .map(|s| s.to_string()),
        );
    }

    if audio {
        a.extend(
            ["-f", "s16le", "-ar", "48000", "-ac", "2", "-i", "pipe:0"]
                .iter()
                .map(|s| s.to_string()),
        );
    }

    if ddagrab {
        if zero_copy {
            a.push("-map".into());
            a.push("0:v:0".into());
        } else {
            let mut filters = String::from("[0:v:0]hwdownload,format=bgra");
            if let Some((w, h)) = scale {
                filters.push_str(&format!(",scale={w}:{h}:flags=bilinear"));
            }
            filters.push_str(",format=yuv420p[vout]");
            a.push("-filter_complex".into());
            a.push(filters);
            a.push("-map".into());
            a.push("[vout]".into());
        }
    } else {
        if let Some((w, h)) = scale {
            a.push("-vf".into());
            a.push(format!("scale={w}:{h}:flags=bilinear"));
        }
        a.push("-map".into());
        a.push("0:v:0".into());
    }

    if audio {
        a.push("-map".into());
        a.push("1:a:0".into());
    }

    if !zero_copy {
        a.push("-pix_fmt".into());
        a.push("yuv420p".into());
    }

    a.extend(video_encoder_args(&candidate.encoder, cfg.bitrate_mbps, cfg.fps));

    if audio {
        a.extend(
            ["-c:a", "aac", "-b:a", "192k", "-ar", "48000", "-ac", "2"]
                .iter()
                .map(|s| s.to_string()),
        );
    } else {
        a.push("-an".into());
    }

    // A static display stops ddagrab from sending frames, and FFmpeg catches
    // up later with a burst of duplicated frames. The audio writer fills that
    // same span, so both streams stay on wall time. Keep the muxer from
    // force-flushing audio ahead of the video burst: with the default 10 s
    // limit, a longer stall pushes the stalled audio into one segment and
    // leaves the segments around it without sound or out of order.
    a.extend(["-max_interleave_delta", "0"].iter().map(|s| s.to_string()));

    a.extend(ring_args(run_dir, cfg.ring_count()));
    Ok(a)
}

// Reserve the currently open slot. Older CSV records refer to reused filenames.
pub(crate) fn ring_args(run_dir: &Path, count: u32) -> Vec<String> {
    let list_csv = run_dir.join("segments.csv");
    let pattern = run_dir.join("seg-%06d.mkv");
    let mut a = Vec::new();
    a.extend(
        [
            "-f",
            "segment",
            "-segment_time",
            "1",
            "-segment_format",
            "matroska",
            "-reset_timestamps",
            "1",
            "-segment_list",
            &fwd(&list_csv),
            "-segment_list_type",
            "csv",
            "-segment_list_size",
            &(count - 1).to_string(),
            "-segment_wrap",
            &count.to_string(),
        ]
        .iter()
        .map(|s| s.to_string()),
    );
    a.push(fwd(&pattern));
    a
}

fn spawn_reader(
    stderr: std::process::ChildStderr,
    progress: Arc<Mutex<Progress>>,
    shared: Arc<Shared>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let reader = BufReader::new(stderr);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            let mut is_progress = false;
            if let Some((key, value)) = trimmed.split_once('=') {
                let value = value.trim();
                match key {
                    "frame" => {
                        if let Ok(v) = value.parse::<u64>() {
                            let mut p = progress.lock().unwrap_or_else(|e| e.into_inner());
                            p.observe_frame(v);
                        }
                        is_progress = true;
                    }
                    "fps" => {
                        if let Ok(v) = value.parse::<f64>() {
                            progress.lock().unwrap_or_else(|e| e.into_inner()).fps = v;
                        }
                        is_progress = true;
                    }
                    "bitrate" => {
                        if let Some(raw) = value.strip_suffix("kbits/s") {
                            if let Ok(v) = raw.trim().parse::<f64>() {
                                progress.lock().unwrap_or_else(|e| e.into_inner()).bitrate_kbps = v;
                            }
                        }
                        is_progress = true;
                    }
                    "drop_frames" => {
                        if let Ok(v) = value.parse::<u64>() {
                            progress.lock().unwrap_or_else(|e| e.into_inner()).drop_frames = v;
                        }
                        is_progress = true;
                    }
                    "out_time_us" | "out_time_ms" | "progress" => {
                        // A heartbeat alone does not mean a new frame arrived.
                        is_progress = true;
                    }
                    // Remaining `-progress pipe:2` keys. They repeat every second and are not log events.
                    "total_size" | "out_time" | "dup_frames" | "speed" | "packet" => {
                        is_progress = true;
                    }
                    key if key.ends_with("_q") => {
                        is_progress = true;
                    }
                    _ => {}
                }
            }
            if is_progress {
                continue;
            }
            if trimmed.starts_with("Codec AVOption") || trimmed.contains("Last message repeated") {
                continue;
            }
            {
                let mut p = progress.lock().unwrap_or_else(|e| e.into_inner());
                p.input_failed |= trimmed.contains("AcquireNextFrame failed")
                    || trimmed.contains("Error during demuxing");
                p.last_line = Some(trimmed.chars().take(240).collect());
            }
            shared.log(format!("ffmpeg: {trimmed}"));
        }
    })
}

fn clear_runtime_status(st: &mut EngineStatus, cfg: &crate::config::Config) {
    st.target_fps = cfg.fps;
    st.encoder.clear();
    st.capture.clear();
    st.fps = 0.0;
    st.bitrate_mbps = 0.0;
    st.buffer_fill_percent = 0.0;
    st.buffer_available_seconds = 0.0;
    st.uptime_seconds = 0;
    st.dropped_frames = 0;
    st.audio = "Off".into();
    st.session_id = 0;
    st.engine_pid = None;
    st.kept_ring = false;
}

fn stop_running(mut run: Running, shared: &Arc<Shared>, keep_dir: bool) {
    let _ = run.child.kill();
    if let Some(mut audio) = run.audio.take() {
        audio.stop_and_join();
    }
    let _ = run.child.wait();
    if let Some(reader) = run.reader.take() {
        let _ = reader.join();
    }
    if !keep_dir {
        drop_ring(&run.run_dir, shared);
    }
}

/// Removes a buffer run folder unless a clip export is still reading it.
fn drop_ring(dir: &Path, shared: &Arc<Shared>) {
    if shared.saving.load(Ordering::SeqCst) == 0 {
        let _ = fs::remove_dir_all(dir);
    }
}

fn cleanup_old_runs(shared: &Arc<Shared>, keep: &Path, also_keep: Option<&Path>) {
    if shared.saving.load(Ordering::SeqCst) > 0 {
        return;
    }
    if let Ok(entries) = fs::read_dir(&shared.paths.buffer_dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path == keep || Some(path.as_path()) == also_keep {
                continue;
            }
            if entry.file_name().to_string_lossy().starts_with("run-") {
                let _ = fs::remove_dir_all(path);
            }
        }
    }
}

// The UI can change phase between rendering a button and receiving its command.
// A request for one source must never be redirected to the other.
fn replay_source<T>(phase: &str, recover: bool, live: Option<T>, previous: Option<T>) -> Option<T> {
    match (phase, recover) {
        ("live", false) => live,
        ("recovering" | "error", true) => previous,
        _ => None,
    }
}

fn supervisor(shared: Arc<Shared>, rx: Receiver<EngineCommand>) {
    let mut desired = false;
    let mut running: Option<Running> = None;
    // Run folder and segment list of the ring that stopped last. It stays
    // readable while the buffer reconnects, so a save pressed then still gets
    // the last footage instead of failing.
    let mut last_ring: Option<(PathBuf, PathBuf)> = None;
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut cand_idx: usize = 0;
    let mut failures: u32 = 0;
    let mut restarts: u32 = 0;
    let mut ever_live = false;
    let mut retry_at = Instant::now();
    let mut session: u64 = 0;
    let mut last_scan = Instant::now() - Duration::from_secs(1);
    let mut available: f64 = 0.0;
    let mut last_closed = Instant::now();

    loop {
        let wait = if running.is_some() {
            Duration::from_millis(120)
        } else if desired {
            Duration::from_millis(40)
        } else {
            Duration::from_millis(800)
        };

        match rx.recv_timeout(wait) {
            Ok(EngineCommand::Start) => {
                if !desired || running.is_none() {
                    desired = true;
                    if running.is_none() {
                        let cfg = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
                        failures = 0;
                        restarts = 0;
                        cand_idx = 0;
                        available = 0.0;
                        retry_at = Instant::now();
                        {
                            let mut st = shared.status.write().unwrap_or_else(|e| e.into_inner());
                            st.last_error = None;
                            st.restarts = 0;
                            clear_runtime_status(&mut st, &cfg);
                        }
                        shared.set_phase("starting", "Opening the capture engine…");
                        shared.log("Buffer start requested.");
                    }
                }
            }
            Ok(EngineCommand::Stop) => {
                desired = false;
                if let Some(run) = running.take() {
                    stop_running(run, &shared, false);
                }
                if let Some((dir, _)) = last_ring.take() {
                    drop_ring(&dir, &shared);
                }
                available = 0.0;
                failures = 0;
                {
                    let cfg = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    let mut st = shared.status.write().unwrap_or_else(|e| e.into_inner());
                    clear_runtime_status(&mut st, &cfg);
                    st.restarts = 0;
                }
                shared.set_phase("off", "Buffer is stopped.");
                shared.log("Buffer stopped.");
            }
            Ok(EngineCommand::ApplyConfig) => {
                if desired {
                    if let Some(run) = running.take() {
                        // Keep this ring so a save right after the change still
                        // gets the footage from before it. A ring without
                        // segments does not replace one that has them.
                        let kept = (run.run_dir.clone(), run.list_csv.clone());
                        let had_segments = !read_segment_list(&run.list_csv).is_empty();
                        stop_running(run, &shared, true);
                        if had_segments {
                            if let Some((old, _)) = last_ring.replace(kept) {
                                drop_ring(&old, &shared);
                            }
                        } else {
                            drop_ring(&kept.0, &shared);
                        }
                    }
                    failures = 0;
                    cand_idx = 0;
                    restarts = 0;
                    available = 0.0;
                    retry_at = Instant::now();
                    shared.set_phase("starting", "Applying the new capture settings…");
                    shared.log("Capture settings changed. Restarting the buffer.");
                }
            }
            Ok(EngineCommand::Save { seconds, recover, reply }) => {
                let phase = shared
                    .status
                    .read()
                    .map(|st| st.phase.clone())
                    .unwrap_or_else(|_| "off".to_string());
                let live = phase == "live";
                let cfg = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let secs = seconds
                    .unwrap_or(cfg.clip_seconds)
                    .clamp(5, 300)
                    .min(cfg.buffer_seconds.max(cfg.clip_seconds));
                // Never reinterpret a hotkey press as a recovery request.
                if shared.saving.load(Ordering::SeqCst) != 0 {
                    let _ = reply.send(Err("A replay is already being saved.".into()));
                    continue;
                }
                let source = replay_source(
                    &phase,
                    recover,
                    running.as_ref().map(|run| (&run.run_dir, &run.list_csv)),
                    last_ring.as_ref().map(|(dir, csv)| (dir, csv)),
                )
                .map(|(dir, csv)| (dir.clone(), csv.clone()));
                if let Some((run_dir, list_csv)) = source {
                    spawn_export(
                        shared.clone(),
                        ExportJob {
                            run_dir,
                            list_csv,
                            requested_secs: secs,
                            ring_count: cfg.ring_count(),
                            fps_hint: cfg.fps,
                            live,
                            reply,
                        },
                    );
                } else {
                    let message = if recover {
                        "The previous buffer is no longer available. Try saving a live replay."
                    } else if last_ring.is_some() {
                        "Capture stopped. Open Glint to recover the previous footage."
                    } else if phase == "starting" || phase == "recovering" {
                        "The buffer is still getting ready. Try again in a moment."
                    } else {
                        "The buffer is stopped. Start it before saving a clip."
                    };
                    shared.emit("clip-failed", serde_json::json!({ "error": message }));
                    let _ = reply.send(Err(message.to_string()));
                }
            }
            Ok(EngineCommand::Shutdown(ack)) => {
                if let Some(run) = running.take() {
                    stop_running(run, &shared, false);
                }
                if let Some((dir, _)) = last_ring.take() {
                    drop_ring(&dir, &shared);
                }
                shared.set_phase("off", "Buffer is stopped.");
                let _ = ack.send(());
                return;
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                if let Some(run) = running.take() {
                    stop_running(run, &shared, false);
                }
                if let Some((dir, _)) = last_ring.take() {
                    drop_ring(&dir, &shared);
                }
                return;
            }
        }

        // Tell the UI when a ring is ready to save even while the buffer is not
        // live (kept through a reconnect or after a failure).
        {
            let has_ring = last_ring.as_ref().is_some_and(|(dir, csv)| {
                dir.is_dir() && crate::clips::recovery_available(&shared, dir, csv)
            });
            if let Ok(mut st) = shared.status.write() {
                st.kept_ring = has_ring;
            }
        }

        // Start a new attempt when one is due.
        if desired && running.is_none() && Instant::now() >= retry_at {
            let cfg = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let displays = crate::tools::list_displays();
            candidates = build_candidates(&cfg, &shared.tools, &displays);

            if candidates.is_empty() {
                let msg = if !shared.tools.found {
                    "The FFmpeg engine is missing. Reinstall Glint or add FFmpeg to PATH.".to_string()
                } else if cfg.encoder == "cpu" && software_encoder(&cfg.codec).is_none() {
                    "AV1 needs a supported GPU encoder. Choose H.264 or HEVC for CPU encoding."
                        .to_string()
                } else {
                    "No usable encoder is available for the selected codec. Choose Auto or another codec in Settings."
                        .to_string()
                };
                shared.log(msg.clone());
                if cfg.auto_recover {
                    failures = failures.saturating_add(1);
                    retry_at = Instant::now() + Duration::from_secs(5);
                    let detail = "No encoder was available. Retrying in 5 seconds…";
                    {
                        let mut st = shared.status.write().unwrap_or_else(|e| e.into_inner());
                        st.last_error = Some(msg);
                    }
                    shared.set_phase("recovering", detail);
                    continue;
                } else {
                    desired = false;
                    {
                        let mut st = shared.status.write().unwrap_or_else(|e| e.into_inner());
                        st.last_error = Some(msg);
                    }
                    shared.set_phase("error", "The capture engine could not start. Check Advanced diagnostics.");
                    continue;
                }
            }

            let candidate = candidates[cand_idx % candidates.len()].clone();
            let encoder_friendly = friendly_encoder(&candidate.encoder);
            let encoder_label = format!("{} · {}", encoder_friendly, codec_label(&cfg.codec));
            let capture = capture_label(&candidate.backend);
            let audio_enabled = cfg.audio_enabled();
            let recovering = ever_live || failures > 0;

            session += 1;
            let run_dir = shared.paths.buffer_dir.join(format!("run-{}-{}-{session}", std::process::id(), crate::clips::now_ms()));
            if let Err(e) = fs::create_dir_all(&run_dir) {
                let msg = format!("Could not create the replay buffer folder ({e}).");
                shared.log(msg.clone());
                if cfg.auto_recover {
                    failures = failures.saturating_add(1);
                    retry_at = Instant::now() + Duration::from_secs(3);
                    shared.status.write().unwrap_or_else(|e| e.into_inner()).last_error = Some(msg);
                    shared.set_phase("recovering", "The replay buffer folder is not writable. Retrying…");
                } else {
                    desired = false;
                    shared.status.write().unwrap_or_else(|e| e.into_inner()).last_error = Some(msg);
                    shared.set_phase("error", "The replay buffer folder is not writable.");
                }
                continue;
            }
            cleanup_old_runs(
                &shared,
                &run_dir,
                last_ring.as_ref().map(|(dir, _)| dir.as_path()),
            );
            let list_csv = run_dir.join("segments.csv");

            let args = match build_args(&cfg, &candidate, &displays, &run_dir) {
                Ok(a) => a,
                Err(e) => {
                    failures = failures.saturating_add(1);
                    cand_idx += 1;
                    retry_at = Instant::now() + Duration::from_millis(400);
                    shared.log(format!("Capture option skipped: {e}"));
                    continue;
                }
            };

            let mut command = hidden_command(&shared.tools.ffmpeg_path);
            command
                .args(&args)
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .stdin(if audio_enabled { Stdio::piped() } else { Stdio::null() });

            let spawn_result = command.spawn();
            let mut child = match spawn_result {
                Ok(child) => child,
                Err(e) => {
                    let msg = format!("The capture engine could not start: {e}");
                    shared.log(msg.clone());
                    if cfg.auto_recover {
                        failures = failures.saturating_add(1);
                        cand_idx += 1;
                        retry_at = Instant::now() + Duration::from_millis(500);
                        shared.status.write().unwrap_or_else(|e| e.into_inner()).last_error = Some(msg);
                        shared.set_phase("recovering", "The capture engine did not start. Trying the next safe option…");
                    } else {
                        desired = false;
                        shared.status.write().unwrap_or_else(|e| e.into_inner()).last_error = Some(msg);
                        shared.set_phase("error", "The capture engine did not start. Check Advanced diagnostics.");
                    }
                    continue;
                }
            };

            let pid = child.id();
            let progress = Arc::new(Mutex::new(Progress::default()));
            let reader = child
                .stderr
                .take()
                .map(|stderr| spawn_reader(stderr, progress.clone(), shared.clone()));

            let audio = if audio_enabled {
                child.stdin.take().map(|stdin| {
                    let options = AudioOptions {
                        loopback_device: if cfg.system_audio {
                            Some(cfg.system_audio_device.clone())
                        } else {
                            None
                        },
                        loopback_gain: cfg.system_audio_gain,
                        mic_device: if cfg.mic_enabled {
                            Some(cfg.mic_device.clone())
                        } else {
                            None
                        },
                        mic_gain: cfg.mic_gain,
                        app_mixer: cfg.app_mixer,
                        keep_seconds: cfg.ring_count(),
                        run_dir: Some(run_dir.clone()),
                    };
                    let shared_log = shared.clone();
                    start_audio(stdin, options, move |line| shared_log.log(line))
                })
            } else {
                None
            };

            {
                let mut st = shared.status.write().unwrap_or_else(|e| e.into_inner());
                st.encoder = encoder_label.clone();
                st.capture = capture.to_string();
                st.target_fps = cfg.fps;
                st.fps = 0.0;
                st.bitrate_mbps = 0.0;
                st.dropped_frames = 0;
                st.buffer_fill_percent = 0.0;
                st.buffer_available_seconds = 0.0;
                st.uptime_seconds = 0;
                st.audio = if audio_enabled {
                    match (&cfg.system_audio, &cfg.mic_enabled) {
                        (true, true) => "Desktop audio + microphone".to_string(),
                        (true, false) => "Desktop audio".to_string(),
                        (false, true) => "Microphone".to_string(),
                        _ => "Off".to_string(),
                    }
                } else {
                    "Off".to_string()
                };
                st.session_id = session;
                st.restarts = restarts;
                st.engine_pid = Some(pid);
            }

            let detail = if recovering {
                format!("Reconnecting with {encoder_friendly} and {capture}…")
            } else {
                format!("Opening {encoder_friendly} with {capture}…")
            };
            shared.set_phase(if recovering { "recovering" } else { "starting" }, &detail);
            shared.log(format!(
                "Starting buffer: {} / {} / {} fps / {} Mbps / {}s replay{}",
                encoder_label,
                capture,
                cfg.fps,
                cfg.bitrate_mbps,
                cfg.buffer_seconds,
                if audio_enabled { " / audio on" } else { " / no audio" }
            ));

            available = 0.0;
            last_scan = Instant::now() - Duration::from_secs(1);
            last_closed = Instant::now();
            running = Some(Running {
                child,
                audio,
                reader,
                progress,
                candidate,
                run_dir,
                list_csv,
                started: Instant::now(),
            });
        }

        // Watch the running engine.
        let mut failure: Option<String> = None;
        if let Some(run) = running.as_mut() {
            match run.child.try_wait() {
                Ok(Some(status)) => {
                    failure = Some(format!("The capture engine exited unexpectedly ({status})."));
                }
                Err(e) => {
                    failure = Some(format!("Could not read the capture engine state ({e})."));
                }
                Ok(None) => {}
            }

            if failure.is_none() {
                let p = run.progress.lock().unwrap_or_else(|e| e.into_inner()).clone();
                let elapsed = run.started.elapsed();
                let stale = p
                    .updated
                    .map(|t| t.elapsed() > Duration::from_secs(9))
                    .unwrap_or(false)
                    || (p.frame == 0 && elapsed > Duration::from_secs(8));

                if p.input_failed || last_closed.elapsed() > Duration::from_secs(9) {
                    failure = Some("Capture interrupted or no new replay segments for 9 seconds.".into());
                } else if stale {
                    failure = Some(if p.frame == 0 {
                        "No video frames arrived. The display capture path did not start.".to_string()
                    } else {
                        "Capture stalled: the encoder stopped producing frames.".to_string()
                    });
                } else if p.frame > 0 {
                    if last_scan.elapsed() >= Duration::from_millis(400) {
                        last_scan = Instant::now();
                        if let Some(last) = read_segment_list(&run.list_csv).last() {
                            if last.end > available {
                                last_closed = Instant::now();
                                available = last.end;
                            }
                        }
                    }
                    if available == 0.0 {
                        continue;
                    }
                    let was_live = shared
                        .status
                        .read()
                        .map(|st| st.phase == "live")
                        .unwrap_or(false);

                    // Retry cleanup on the next tick if an export was reading the
                    // previous run when the first new segment arrived.
                    if shared.saving.load(Ordering::SeqCst) == 0 {
                        if let Some((old, _)) = last_ring.take() {
                            drop_ring(&old, &shared);
                        }
                    }
                    if !was_live {
                        ever_live = true;
                        failures = 0;
                        shared.log(format!(
                            "Buffer is live with {} and {}. First frames are in the ring.",
                            friendly_encoder(&run.candidate.encoder),
                            capture_label(&run.candidate.backend)
                        ));
                    }

                    let cfg = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
                    let audio_detail = run
                        .audio
                        .as_ref()
                        .and_then(|a| a.health.lock().ok().map(|h| h.detail.clone()));

                    let detail = format!(
                        "Capturing {} with {} at {} fps.",
                        if run.candidate.backend == "ddagrab" {
                            "your display"
                        } else {
                            "the desktop"
                        },
                        friendly_encoder(&run.candidate.encoder),
                        cfg.fps
                    );

                    {
                        let mut st = shared.status.write().unwrap_or_else(|e| e.into_inner());
                        st.encoder = format!(
                            "{} · {}",
                            friendly_encoder(&run.candidate.encoder),
                            codec_label(&cfg.codec)
                        );
                        st.capture = capture_label(&run.candidate.backend).to_string();
                        st.fps = if p.fps > 0.0 { p.fps as f32 } else { cfg.fps as f32 };
                        st.bitrate_mbps = p.bitrate_kbps / 1000.0;
                        st.dropped_frames = p.drop_frames;
                        st.uptime_seconds = elapsed.as_secs();
                        st.buffer_available_seconds = (available as f32).min(cfg.buffer_seconds as f32);
                        st.buffer_fill_percent = (available as f32 / cfg.buffer_seconds.max(1) as f32 * 100.0).clamp(0.0, 100.0);
                        st.engine_pid = Some(run.child.id());
                        if let Some(detail) = audio_detail {
                            st.audio = detail;
                        }
                        if !was_live {
                            st.phase = "live".into();
                            st.detail = detail.clone();
                            st.last_error = if failures > 0 { st.last_error.clone() } else { None };
                        } else {
                            st.detail = detail;
                        }
                    }
                    if !was_live {
                        shared.tray_tooltip(&format!(
                            "Glint — buffer live · {}s clip at {}",
                            cfg.clip_seconds, cfg.fps
                        ));
                    }
                }
            }
        }

        if let Some(error) = failure {
            let run = running.take().expect("running engine exists");
            let last_line = run
                .progress
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .last_line
                .clone();
            let run_dir = run.run_dir.clone();
            let list_csv = run.list_csv.clone();
            shared.log(format!("Engine failure: {error}"));
            // Keep a ring that holds segments on disk: a save that comes in
            // while the buffer reconnects (or after it gave up) still gets
            // the footage from before the failure.
            stop_running(run, &shared, true);
            if read_segment_list(&list_csv).is_empty() {
                drop_ring(&run_dir, &shared);
            } else if let Some((old, _)) = last_ring.replace((run_dir, list_csv)) {
                drop_ring(&old, &shared);
            }

            let cfg = shared.config.lock().unwrap_or_else(|e| e.into_inner()).clone();
            let message = match last_line {
                Some(line) if !line.is_empty() => format!("{error} Last engine message: {line}"),
                _ => error,
            };
            {
                let mut st = shared.status.write().unwrap_or_else(|e| e.into_inner());
                st.engine_pid = None;
                st.fps = 0.0;
                st.bitrate_mbps = 0.0;
                st.buffer_fill_percent = 0.0;
                st.buffer_available_seconds = 0.0;
                st.last_error = Some(message.clone());
            }
            available = 0.0;

            if desired && cfg.auto_recover {
                failures = failures.saturating_add(1);
                if ever_live {
                    restarts = restarts.saturating_add(1);
                }
                cand_idx += 1;
                let option_count = candidates.len().max(1);
                let delay = if failures as usize <= option_count {
                    Duration::from_millis(350)
                } else {
                    let extra = (failures as usize - option_count).min(3) as u32;
                    Duration::from_millis((500u64 << extra).min(4000))
                };
                retry_at = Instant::now() + delay;
                shared.status.write().unwrap_or_else(|e| e.into_inner()).restarts = restarts;
                let detail = if ever_live {
                    "Capture stopped. Reconnecting with the next safe option…"
                } else {
                    "The first capture option did not start. Trying the next safe option…"
                };
                shared.set_phase("recovering", detail);
            } else if desired {
                desired = false;
                shared.set_phase(
                    "error",
                    "The capture engine stopped. Auto-recover is off, so start the buffer again when you are ready.",
                );
            } else {
                shared.set_phase("off", "Buffer is stopped.");
            }
        }
    }
}

/// Sends Shutdown and waits briefly for the supervisor to kill FFmpeg.
pub fn shutdown_and_wait(shared: &Arc<Shared>, timeout: Duration) {
    let (tx, rx) = std::sync::mpsc::channel();
    if engine_send(shared, EngineCommand::Shutdown(tx)).is_ok() {
        let _ = rx.recv_timeout(timeout);
    }
}

#[cfg(test)]
mod replay_tests {
    use super::*;

    #[test]
    fn hotkey_and_recovery_never_swap_sources() {
        for phase in ["starting", "off", "error", "recovering"] {
            assert_eq!(replay_source(phase, false, Some(2), Some(1)), None);
        }
        assert_eq!(replay_source("live", false, None, Some(1)), None);
        assert_eq!(replay_source("live", false, Some(2), Some(1)), Some(2));
        assert_eq!(replay_source("live", true, Some(2), Some(1)), None);
        assert_eq!(replay_source("recovering", true, Some(2), Some(1)), Some(1));
        assert_eq!(replay_source("error", true, None, Some(1)), Some(1));
    }

    #[test]
    fn repeated_frames_do_not_reset_the_watchdog() {
        let then = Instant::now() - Duration::from_secs(12);
        let mut progress = Progress { frame: 80, updated: Some(then), ..Default::default() };
        progress.observe_frame(80);
        assert_eq!(progress.updated, Some(then));
        progress.observe_frame(81);
        assert!(progress.updated.unwrap() > then);
    }
}
