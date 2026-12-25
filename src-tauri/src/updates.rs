use crate::state::Shared;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::cmp::Ordering;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

pub const REPO: &str = "xAaronEXE/glint";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Runs hidden. Waits for the old Glint process to exit fully, then starts the
/// verified installer silently and asks it to reopen Glint afterwards.
const APPLY_UPDATE_SCRIPT: &str = r#"param([int]$OldPid, [string]$Installer)
$ErrorActionPreference = 'SilentlyContinue'
for ($i = 0; $i -lt 120; $i++) {
  if (-not (Get-Process -Id $OldPid -ErrorAction SilentlyContinue)) { break }
  Start-Sleep -Milliseconds 250
}
Start-Sleep -Milliseconds 500
Start-Process -FilePath $Installer -ArgumentList '/S','/R','/UPDATE'
"#;

pub fn update_staging_dir() -> PathBuf {
    std::env::temp_dir().join("glint-update")
}

/// Removes downloaded installers and helper scripts from earlier updates.
/// Returns true when no staging folder remains.
pub fn cleanup_update_cache() -> bool {
    let dir = update_staging_dir();
    if dir.exists() {
        let _ = fs::remove_dir_all(&dir);
    }
    !dir.exists()
}

/// Called at startup. Right after an update the installer can still be exiting,
/// so retry for a few seconds if its file is briefly locked.
pub fn cleanup_stale_update_files(shared: &Arc<Shared>) {
    if !update_staging_dir().exists() {
        return;
    }
    if cleanup_update_cache() {
        shared.log("Removed the temporary installer files from the last update.");
        return;
    }
    let worker = shared.clone();
    thread::spawn(move || {
        for _ in 0..12 {
            thread::sleep(Duration::from_millis(1500));
            if cleanup_update_cache() {
                worker.log("Removed the temporary installer files from the last update.");
                break;
            }
            if !update_staging_dir().exists() {
                break;
            }
        }
    });
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(default, rename_all = "camelCase")]
pub struct UpdateInfo {
    pub channel: String,
    pub current_version: String,
    pub latest_version: String,
    pub available: bool,
    /// Machine-readable state: "available", "current", "no_stable_release",
    /// or "no_releases". The UI must not infer this from display text.
    pub status: String,
    pub title: String,
    pub notes: String,
    pub published_at: String,
    pub html_url: String,
    pub asset_name: String,
    pub asset_url: String,
    pub asset_size: u64,
    pub checksum_url: Option<String>,
}

#[derive(Deserialize)]
struct RawRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    html_url: String,
    #[serde(default)]
    assets: Vec<RawAsset>,
}

#[derive(Deserialize)]
struct RawAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PreId {
    Num(u64),
    Text(String),
}

#[derive(Debug, Clone)]
struct Version {
    nums: [u64; 3],
    pre: Vec<PreId>,
}

fn parse_version(input: &str) -> Version {
    let s = input.trim().trim_start_matches(['v', 'V']);
    let core = s.split(['-', '+']).next().unwrap_or(s);
    let mut nums = [0u64; 3];
    for (i, part) in core.split('.').take(3).enumerate() {
        nums[i] = part.parse().unwrap_or(0);
    }
    let pre_text = s.split_once('-').map(|(_, p)| p.split('+').next().unwrap_or(p)).unwrap_or("");
    let pre = pre_text
        .split('.')
        .filter(|p| !p.is_empty())
        .map(|p| match p.parse::<u64>() {
            Ok(n) => PreId::Num(n),
            Err(_) => PreId::Text(p.to_ascii_lowercase()),
        })
        .collect();
    Version { nums, pre }
}

fn cmp_version(a: &str, b: &str) -> Ordering {
    let a = parse_version(a);
    let b = parse_version(b);
    for i in 0..3 {
        match a.nums[i].cmp(&b.nums[i]) {
            Ordering::Equal => {}
            non => return non,
        }
    }
    match (a.pre.is_empty(), b.pre.is_empty()) {
        (true, true) => Ordering::Equal,
        (true, false) => Ordering::Greater,
        (false, true) => Ordering::Less,
        (false, false) => {
            for (x, y) in a.pre.iter().zip(b.pre.iter()) {
                let ord = match (x, y) {
                    (PreId::Num(nx), PreId::Num(ny)) => nx.cmp(ny),
                    (PreId::Num(_), PreId::Text(_)) => Ordering::Less,
                    (PreId::Text(_), PreId::Num(_)) => Ordering::Greater,
                    (PreId::Text(sx), PreId::Text(sy)) => sx.cmp(sy),
                };
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            a.pre.len().cmp(&b.pre.len())
        }
    }
}

fn is_prerelease_tag(tag: &str) -> bool {
    let ver = parse_version(tag);
    !ver.pre.is_empty()
}

fn friendly_http_error(err: ureq::Error) -> String {
    match err {
        ureq::Error::Status(code, _) if code == 403 || code == 429 => {
            "GitHub is limiting update checks right now. Try again in a few minutes.".into()
        }
        ureq::Error::Status(404, _) => "The GitHub repository or its releases could not be found.".into(),
        ureq::Error::Status(code, _) => format!("GitHub answered with an error ({code}). Try again later."),
        other => format!("Could not reach GitHub. Check your connection and try again. ({other})"),
    }
}

fn github_get(url: &str) -> Result<ureq::Response, String> {
    ureq::get(url)
        .set("User-Agent", &format!("Glint/{CURRENT_VERSION}"))
        .set("Accept", "application/vnd.github+json")
        .timeout(Duration::from_secs(12))
        .call()
        .map_err(friendly_http_error)
}

pub fn check_for_updates(channel: &str) -> Result<UpdateInfo, String> {
    let channel = if channel == "beta" { "beta" } else { "stable" };
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=30");
    let response = github_get(&url)?;
    let releases: Vec<RawRelease> = response
        .into_json()
        .map_err(|e| format!("GitHub sent an unexpected update response ({e})."))?;

    let mut candidates: Vec<&RawRelease> = releases
        .iter()
        .filter(|r| !r.draft)
        .filter(|r| channel == "beta" || (!r.prerelease && !is_prerelease_tag(&r.tag_name)))
        .collect();
    candidates.sort_by(|a, b| cmp_version(&a.tag_name, &b.tag_name));

    let fallback = |status: &str, title: &str, notes: &str| UpdateInfo {
        channel: channel.into(),
        current_version: CURRENT_VERSION.into(),
        latest_version: CURRENT_VERSION.into(),
        available: false,
        status: status.into(),
        title: title.into(),
        notes: notes.into(),
        ..Default::default()
    };

    let Some(release) = candidates.last().copied() else {
        if channel == "stable" && !releases.is_empty() {
            return Ok(fallback(
                "no_stable_release",
                "No stable release yet",
                "Only preview builds are published right now. Choose the Beta channel to try them.",
            ));
        }
        return Ok(fallback(
            "no_releases",
            "No releases published yet",
            "When a release is published on GitHub, it will show up here.",
        ));
    };

    let latest_version = release.tag_name.trim_start_matches(['v', 'V']).to_string();
    let installer = release
        .assets
        .iter()
        .find(|a| a.name.ends_with("_x64-setup.exe"))
        .or_else(|| release.assets.iter().find(|a| a.name.ends_with(".msi")));
    let checksum = release.assets.iter().find(|a| a.name == "SHA256SUMS.txt");
    let available = cmp_version(&latest_version, CURRENT_VERSION) == Ordering::Greater;

    Ok(UpdateInfo {
        channel: channel.into(),
        current_version: CURRENT_VERSION.into(),
        latest_version: latest_version.clone(),
        available,
        status: if available { "available" } else { "current" }.into(),
        title: release
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| format!("Glint {latest_version}")),
        notes: release.body.clone().unwrap_or_default(),
        published_at: release.published_at.clone().unwrap_or_default(),
        html_url: release.html_url.clone(),
        asset_name: installer.map(|a| a.name.clone()).unwrap_or_default(),
        asset_url: installer.map(|a| a.browser_download_url.clone()).unwrap_or_default(),
        asset_size: installer.map(|a| a.size).unwrap_or(0),
        checksum_url: checksum.map(|a| a.browser_download_url.clone()),
    })
}

fn emit_progress(shared: &Arc<Shared>, phase: &str, received: u64, total: u64, percent: Option<u8>, message: Option<&str>) {
    shared.emit(
        "update-progress",
        serde_json::json!({
            "phase": phase,
            "received": received,
            "total": total,
            "percent": percent,
            "message": message,
        }),
    );
}

fn fetch_checksum(url: &str, asset_name: &str) -> Result<String, String> {
    let response = github_get(url)?;
    let text = response
        .into_string()
        .map_err(|e| format!("The checksum file could not be read ({e})."))?;
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let file = parts.next().unwrap_or("");
        if (file == asset_name || file == format!("*{asset_name}"))
            && hash.len() == 64
            && hash.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Ok(hash.to_ascii_lowercase());
        }
    }
    Err("The release checksum file does not list this installer.".into())
}

/// Set while an install is being prepared or applied. The flag stays set once
/// the helper starts, so nothing can delete the staged installer mid-update.
static INSTALL_IN_FLIGHT: AtomicBool = AtomicBool::new(false);

struct InstallGuard;

impl Drop for InstallGuard {
    fn drop(&mut self) {
        INSTALL_IN_FLIGHT.store(false, AtomicOrdering::SeqCst);
    }
}

/// Checks GitHub, downloads and verifies the installer, then starts a tiny
/// helper that waits for Glint to exit before running the installer silently.
/// The installer hook removes the old app files, and the temporary installer
/// files are deleted when the new version starts.
pub fn start_install(shared: Arc<Shared>) -> Result<(), String> {
    if INSTALL_IN_FLIGHT
        .compare_exchange(false, true, AtomicOrdering::SeqCst, AtomicOrdering::SeqCst)
        .is_err()
    {
        return Err("An update is already being prepared or installed.".into());
    }
    thread::spawn(move || {
        let guard = InstallGuard;
        emit_progress(&shared, "checking", 0, 0, None, Some("Checking GitHub Releases…"));
        let channel = shared.config.lock().unwrap_or_else(|e| e.into_inner()).update_channel.clone();
        let info = match check_for_updates(&channel) {
            Ok(info) => info,
            Err(e) => {
                emit_progress(&shared, "error", 0, 0, None, Some(&e));
                return;
            }
        };
        if !info.available || info.asset_url.is_empty() {
            emit_progress(
                &shared,
                "error",
                0,
                0,
                None,
                Some("This release has no installer attached. Open the release page on GitHub to download it."),
            );
            return;
        }
        let Some(checksum_url) = info.checksum_url.as_deref() else {
            emit_progress(
                &shared,
                "error",
                0,
                0,
                None,
                Some("This release has no checksum file, so Glint will not install it automatically. Download it from GitHub instead."),
            );
            return;
        };

        // Clear any installer or helper left by an earlier update before downloading again.
        let update_dir = update_staging_dir();
        let _ = fs::remove_dir_all(&update_dir);
        if let Err(e) = fs::create_dir_all(&update_dir) {
            emit_progress(&shared, "error", 0, 0, None, Some(&format!("Could not prepare the update folder: {e}")));
            return;
        }
        let asset_name = info
            .asset_name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            .collect::<String>();
        if asset_name.is_empty() {
            emit_progress(&shared, "error", 0, 0, None, Some("The release asset name is not valid."));
            return;
        }
        let installer_path: PathBuf = update_dir.join(&asset_name);
        let part_path = update_dir.join(format!("{asset_name}.part"));

        emit_progress(&shared, "downloading", 0, info.asset_size, Some(0), None);
        let response = match github_get(&info.asset_url) {
            Ok(r) => r,
            Err(e) => {
                emit_progress(&shared, "error", 0, 0, None, Some(&e));
                return;
            }
        };
        let total = response
            .header("Content-Length")
            .and_then(|v| v.parse::<u64>().ok())
            .unwrap_or(info.asset_size);
        let mut reader = response.into_reader();
        let mut file = match File::create(&part_path) {
            Ok(f) => f,
            Err(e) => {
                emit_progress(&shared, "error", 0, 0, None, Some(&format!("Could not save the update: {e}")));
                return;
            }
        };
        let mut hasher = Sha256::new();
        let mut received = 0u64;
        let mut last_emit = Instant::now();
        let mut buf = vec![0u8; 128 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    if let Err(e) = file.write_all(&buf[..n]) {
                        emit_progress(&shared, "error", 0, 0, None, Some(&format!("Could not write the update: {e}")));
                        let _ = fs::remove_file(&part_path);
                        return;
                    }
                    hasher.update(&buf[..n]);
                    received += n as u64;
                    if last_emit.elapsed() > Duration::from_millis(200) || (total > 0 && received >= total) {
                        last_emit = Instant::now();
                        let percent = if total > 0 { Some(((received as f64 / total as f64) * 100.0).clamp(0.0, 100.0) as u8) } else { None };
                        emit_progress(&shared, "downloading", received, total, percent, None);
                    }
                }
                Err(e) => {
                    let _ = fs::remove_file(&part_path);
                    emit_progress(&shared, "error", 0, 0, None, Some(&format!("The update download was interrupted: {e}")));
                    return;
                }
            }
        }
        drop(file);
        let digest = hex::encode(hasher.finalize());
        emit_progress(&shared, "verifying", received, total, Some(100), Some("Verifying the download…"));

        match fetch_checksum(checksum_url, &info.asset_name) {
            Ok(expected) if expected == digest => {}
            Ok(_) => {
                let _ = fs::remove_file(&part_path);
                emit_progress(&shared, "error", 0, 0, None, Some("The update file did not match the checksum published on GitHub. Nothing was installed."));
                return;
            }
            Err(e) => {
                let _ = fs::remove_file(&part_path);
                emit_progress(&shared, "error", 0, 0, None, Some(&e));
                return;
            }
        }
        if let Err(e) = fs::rename(&part_path, &installer_path) {
            let _ = fs::remove_file(&part_path);
            emit_progress(&shared, "error", 0, 0, None, Some(&format!("Could not finish the update download: {e}")));
            return;
        }

        emit_progress(
            &shared,
            "installing",
            received,
            total,
            Some(100),
            Some("Installing the update. Glint closes, replaces the old version, and reopens when it is ready."),
        );
        shared.log(format!("Verified update {} ({digest}); preparing to install", info.latest_version));

        let script_path = update_dir.join("apply-update.ps1");
        if let Err(e) = fs::write(&script_path, APPLY_UPDATE_SCRIPT) {
            emit_progress(&shared, "error", 0, 0, None, Some(&format!("Could not prepare the update helper: {e}")));
            return;
        }
        let old_pid = std::process::id().to_string();
        let mut helper = crate::tools::hidden_command("powershell.exe");
        helper
            .args(["-NoProfile", "-NonInteractive", "-ExecutionPolicy", "Bypass", "-WindowStyle", "Hidden", "-File"])
            .arg(&script_path)
            .args(["-OldPid", old_pid.as_str(), "-Installer"])
            .arg(&installer_path)
            .current_dir(&update_dir);
        if let Err(e) = helper.spawn() {
            let _ = fs::remove_file(&script_path);
            emit_progress(&shared, "error", 0, 0, None, Some(&format!("The update helper could not start: {e}")));
            return;
        }
        shared.log(format!("Update helper started for {}; waiting for Glint to close.", info.latest_version));
        // Keep the guard armed: the staged installer must not be cleared while the helper runs.
        std::mem::forget(guard);
        thread::sleep(Duration::from_millis(300));
        shared.quitting.store(true, AtomicOrdering::SeqCst);
        crate::engine::shutdown_and_wait(&shared, Duration::from_millis(1500));
        shared.app.exit(0);
    });
    Ok(())
}
