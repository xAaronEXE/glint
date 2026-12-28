<p align="center">
  <img src="ui/assets/logo.svg" width="84" height="84" alt="Glint logo">
</p>

<h1 align="center">Glint</h1>

<p align="center"><strong>Instant replay clips, without the weight.</strong></p>

<p align="center">
  A free, open-source, local-first replay recorder for Windows. The last seconds are always ready. One key saves them as an MP4.
</p>

<p align="center">
  <a href="LICENSE"><img alt="MIT License" src="https://img.shields.io/badge/license-MIT-86F7D4?style=flat-square&labelColor=070C17"></a>
  <img alt="Windows 10 and 11, x64" src="https://img.shields.io/badge/Windows-10%20%7C%2011%20x64-7DC4FF?style=flat-square&labelColor=070C17">
  <img alt="Tauri 2" src="https://img.shields.io/badge/Tauri-2-FF7F6E?style=flat-square&labelColor=070C17">
  <a href="https://github.com/xAaronEXE/glint/releases"><img alt="GitHub Releases" src="https://img.shields.io/github/v/release/xAaronEXE/glint?style=flat-square&labelColor=070C17&color=86F7D4&include_prereleases"></a>
</p>

---

Glint is a small Windows tray app that keeps a rolling replay buffer of your display and audio, then saves the last few seconds to a local MP4 when you press a hotkey. No account. No cloud. No uploads. No virtual audio cable.

It was built for people who tried OBS, ShadowPlay, Medal, Outplayed, ReLive, or Game Bar and got tired of buffers that quietly stopped, background apps that ate resources, constant uploads, or setup that took longer than the game.

> Screenshots below show the interface with sample data. Real libraries show your clips.

![Glint Studio showing a live buffer](docs/screenshots/studio.png)

![Glint clip editor with a 9:16 frame, 1.5× speed, Warm look, 80% volume, and channel trims](docs/screenshots/editor.png)

## Why Glint

- **Ready before you are.** The buffer starts when Glint launches. Optionally start Glint with Windows, hidden in the tray, so the last two minutes are already there when you sit down.
- **Stays alive, and tells you the truth.** A supervisor watches the capture engine, detects stalled frames, and falls back through hardware and capture options automatically. If something still fails, Studio says what happened and why.
- **Light by design.** Tauri 2 with the WebView2 runtime that ships with Windows, a plain HTML/CSS/JS interface with no frontend framework, GPU encoding (NVENC, AMF, Quick Sync), and a disk ring that overwrites old seconds instead of growing.
- **Local only.** Zero uploads, zero telemetry, zero accounts. Network use is limited to GitHub Releases checks when you ask for them (or while "Check for updates automatically" is on, which checks at launch and every six hours).
- **Your desktop audio just works.** Native WASAPI loopback records the selected playback device, optionally mixed with a microphone. No virtual audio cable or extra driver.
- **You are in control.** Every capture, audio, clipping, storage, startup, and update choice is visible in Settings and applies as you change it. Pinned clips are never deleted by cleanup. Nothing downloads or installs without your click.

## Download and install

1. Open [Releases](https://github.com/xAaronEXE/glint/releases).
2. Download the newest `Glint_<version>_x64-setup.exe` from the **Stable** channel (or a pre-release from **Beta**).
3. Run the installer and launch Glint.
4. FFmpeg is included in the installer. Nothing else is needed.

**Requirements:** Windows 10 or 11, x64. WebView2 is present on current Windows 10/11; the installer adds it if missing.

**About the SmartScreen warning:** Glint installers are not code-signed yet, so Windows SmartScreen can show "Windows protected your PC" on first run. Use **More info → Run anyway**, or build from source if you prefer.

**Antivirus false positives:** Unsigned Rust and Tauri builds can sometimes be flagged by Windows Defender's machine-learning scanner, for example as `Trojan:Win32/Bearfoos.A!ml`. This is a known false positive, not malware. If Defender removes Glint on your PC, open **Windows Security → Protection history**, allow the item (or add an exclusion for `%LOCALAPPDATA%\Glint`), and report it to Microsoft as a false positive. Code signing is the long-term fix.

Every release publishes `SHA256SUMS.txt`. Glint verifies the installer against that file before running an in-app update. You can also check a download yourself:

```powershell
Get-FileHash .\Glint_1.3.0_x64-setup.exe -Algorithm SHA256
Get-Content .\SHA256SUMS.txt
```

## Quick start

1. **Start Glint.** On first launch the buffer starts automatically. Studio shows **Buffer is live.** when frames are flowing.
2. **Play something good.** Glint keeps the last **2:00** in a replay buffer by default (adjustable from 15 s to 10 min). Only a small ring of one-second files is written, and old seconds are overwritten.
3. **Press `F8`.** Glint finishes the current second, joins the newest segments, and saves the last **30 seconds** as an MP4 in `Videos\Glint`. You hear a quiet chime and get a small toast or Windows notification outside the app.
4. **Close the window when you are done.** Glint hides to the tray and keeps buffering. Left-click the tray icon to reopen. To exit completely, right-click the tray icon and choose **Quit Glint**.
5. **Make it always ready.** In Studio, click **Start with Windows** (or use Settings → Startup & recovery). Glint then starts hidden in the tray with Windows.

Changing the hotkey, clip length, display, encoder, audio, or save folder is done in **Settings**. Capture changes restart the buffer for about a second; clip length and storage changes apply immediately.

## What is in the app

### Studio

- Live state: **Live**, **Starting**, **Reconnecting**, **Needs attention**, or **Stopped**, with the encoder and capture method in view.
- Replay lens showing how much of the buffer is filled and available.
- One large **Save last N seconds** button, disabled with a clear reason when the buffer is not ready, plus a quick clip-length slider.
- Session health: frame rate, bitrate, dropped frames, total memory (Glint UI + capture engine), recoveries, and active capture summary.
- Recent clips row and an **Always ready** card.
- Inline error panel with a direct link to diagnostics when the engine needs attention.

### Library

- All clips in the current clips folder, newest first, with thumbnails, length, size, and pin badge.
- Search across name, date, resolution, and type; sort by newest, oldest, largest, or longest.
- Storage meter against your cap, plus free disk space.
- Each card has a three-dot **More actions** button on hover and focus (right-click also opens it): **Edit clip**, **Pin clip** / **Unpin clip**, **Rename…**, **Copy path**, **Show in folder**, and **Delete clip**.
- Clip viewer with playback, file details, and a built-in editor. Click a piece on the timeline to select it, drag its start and end handles, click the bar to move the playhead, or use the Start and End sliders, the buttons, and the `I` and `O` keys. **Split** (or `S`) cuts the piece under the playhead in two and **Delete piece** removes the selected piece; the copy joins the pieces that stay. **Add bleep** replaces the sound of the selected piece with a 1 kHz tone, shown on the timeline and as a removable chip. Then choose a frame (`Original`, `16:9`, `1:1`, `9:16`, or `4:5` center crop), a speed (`0.5×`, `1×`, `1.5×`, or `2×`), and a look (`Original`, `Vivid`, `Warm`, `Cool`, or `Mono`). For the audio, keep or mute sound. Clips without app tracks get **Volume** (0%–200%) and **Left** / **Right** channel trims (0%–200% each). Clips with app tracks get a mixer row per track (for example Discord, YouTube, a music player, the game): each row has its own volume slider (0%–200%) and mute button. The preview plays the audio settings through Web Audio before you save. **Save edited copy** writes a new `Glint_<date>_<time>_edit.mp4` (H.264 CRF 20, AAC 192 kbps, or no audio when muted or set to 0%) and never changes the original clip. Edited copies of clips with app tracks keep those tracks for later edits. **Reset** returns every choice to the full clip at 100% volume. The viewer also has **Show folder**, **Copy path**, **Pin**, **Rename**, and **Delete**.
- Pin clips to protect them from the storage cap. If the cap is on, Glint removes the oldest unpinned clips first.

### Settings

Every change applies immediately and is saved to `%APPDATA%\Glint\config.json`.

| Section | What you can change |
| --- | --- |
| **Capture** | Display; frame rate (30, 60, 120, 144); codec (H.264, HEVC, AV1); encoder (Auto, NVENC, AMF, Quick Sync, CPU); output size (native, 1440p, 1080p, 720p); bitrate (4–60 Mbps); mouse cursor; capture method (Automatic, Desktop Duplication, GDI). |
| **Audio** | Desktop audio on/off, playback device, desktop volume; microphone on/off, input device, mic volume; per-app audio tracks on/off (captures each app that plays sound as its own track, on by default). Live mix summary. |
| **Clipping & hotkeys** | Clip length (5–300 s), replay buffer (15–600 s), save shortcut, optional start/stop shortcut, save chime, Windows notification, open clips folder after saving. |
| **Storage** | Clips folder picker and open button; library size limit on/off and limit in GB (1–500); usage meter. |
| **Startup & recovery** | Start with Windows; start hidden in the tray; start the buffer on launch; recover the buffer automatically. |
| **Appearance** | Glass or Solid window material; Mint, Ice, or Ember accent; Reduce motion. |
| **Advanced** | Engine and encoder info, config/log folder, **Copy diagnostics**, **Restart buffer**, and **Restore defaults**. |

### Updates

- Updates come straight from **GitHub Releases**; there is no separate updater service.
- The small dot at the end of the **Updates** item in the sidebar shows update status: **light green** when Glint is up to date, **yellow** when an update is ready (pulsing while checking), neutral before the first check, and coral if a check fails. Hover the item or open Updates for the same state in words.
- **Stable** takes releases such as `v1.0.0`. **Beta** also takes pre-releases such as `v1.1.0-beta.1`.
- **Check now** reads the release list for your channel. Nothing downloads until you click **Download & install**.
- **Check for updates automatically** checks GitHub when Glint starts and then every six hours while Glint is running. It only reads release names and versions. Turn it off if you want zero automatic network requests. A new version produces one notice; it is remembered across restarts. Manual checks always report the result.
- When you click install, Glint clears earlier update downloads, downloads the `*_x64-setup.exe` asset, reads `SHA256SUMS.txt` from the same release, and verifies the SHA-256 hash. Nothing is installed if the hash does not match.
- A small helper waits until Glint has fully closed, then runs the NSIS installer silently with `/S /R /UPDATE`. `/UPDATE` tells the installer this is an in-place update (it skips the old uninstaller and keeps existing shortcuts and autostart). The installer hook removes the old `glint.exe` and the bundled `bin` runtime folder (FFmpeg) before copying the new version in place, and the old uninstaller is replaced. No second copy and no old program files stay behind. Settings, the clip library, clips, buffer/cache folders, and logs are kept. The new version deletes the temporary installer files when it starts.

## Defaults

| Setting | Default |
| --- | --- |
| Clip length | 30 seconds |
| Replay buffer | 2:00 |
| Frame rate / bitrate | 60 fps / 16 Mbps |
| Codec / encoder | H.264 / Auto |
| Output size / display | Native / Display 1 |
| Capture method | Automatic (Desktop Duplication, then GDI) |
| Desktop audio | On, system default playback device, 100% |
| Microphone | Off |
| Save hotkey / toggle hotkey | `F8` / not set |
| Clips folder | `%USERPROFILE%\Videos\Glint` |
| Storage cap | On, 25 GB |
| Start with Windows | Off (one click to enable in Studio) |
| Start hidden in tray | Off |
| Start buffer on launch | On |
| Auto-recover | On |
| Notifications / chime | On / On |
| Open folder after save | Off |
| Appearance / accent / reduce motion | Glass / Mint / Off |
| Update channel / automatic checks | Stable / On (at launch, then every 6 hours) |

## How it works

```text
Display ──(ddagrab or gdigrab)──┐
                                ├─ FFmpeg ring: 1-second Matroska segments (stream copy, bounded on disk)
Desktop (WASAPI loopback) ─┐    │
Microphone (WASAPI capture) ─┼─ Rust mixer → 48 kHz stereo s16le pipe → AAC 192 kbps
Each playing app (WASAPI process loopback) ─┴─ 48 kHz stereo stem files on the same clock
                                │
Hotkey / Save button ── supervisor ── waits for the current segment to close
                                         └─ concat newest N seconds + audio → MP4 (faststart), no video re-encode
```

- **Capture.** Desktop Duplication (`ddagrab`) with NVENC, AMF, or Quick Sync is preferred. If that path fails, the engine tries other hardware options, then GDI (`gdigrab`), then CPU encoding (`libx264` or `libx265`). HEVC uses the matching encoders. AV1 needs a supported recent GPU; CPU fallback is not available for AV1.
- **Replay ring.** FFmpeg writes short Matroska segments into a unique per-run folder under `%LOCALAPPDATA%\Glint\buffer` and wraps around, so the buffer stays bounded and nothing unbounded accumulates. A CSV segment list records the newest segments.
- **Saving.** The hotkey or button asks the supervisor to finish the current second and join the newest segments with audio into an MP4 in your clips folder (`-c copy -movflags +faststart`). Video is not re-encoded, so saving is fast and does not stop the live buffer. Glint waits up to about two seconds for the one-second segment that is open when you press save, so the clip ends right after the key press. If the buffer stops advancing, Glint reports that no new footage arrived. The hotkey only saves live footage. During a reconnect or after a capture failure, use **Recover previous footage** in Glint to save the last unsaved moment once. The finished file is read back before it enters the library: a clip with the wrong length or frame rate is rejected with a clear error instead of being kept.
- **Threads and processes.** The UI is the Tauri/WebView2 app. One supervisor thread owns the FFmpeg child process and a small audio thread feeds the PCM pipe. FFmpeg is the only separate process, and it is stopped when you quit.
- **Recovery.** The supervisor reads FFmpeg progress and logs. If frames stop advancing for 9 seconds, it stops that attempt and moves to the next candidate with backoff. With **Recover the buffer automatically** on, it keeps trying safe options until the buffer is live again. Errors and attempts are written to the log and shown in Studio and Diagnostics.
- **Audio failure is not video failure.** If a selected audio device disappears, Glint logs a warning and keeps recording video rather than losing the clip. If audio cannot open at all, the buffer still runs without audio and says so.
- **Per-app audio tracks.** With **Per-app audio tracks** on (the default), the audio thread opens a Windows process-loopback stream for each app that plays sound on the selected output device (up to six apps, plus the microphone). On Windows builds without process loopback, clips have no app tracks and the editor shows the master audio controls. Stems are written as short raw files in the per-run buffer folder on the same 20 ms clock as the main mix. When you save, the stems that are not silent are added to the MP4 as extra AAC streams (128 kbps each), and the clip records their names. Apps that stay silent are left out. Desktop audio is kept in the main mix only. Some audio tools (for example virtual mixers that mirror the whole output) can appear as an app track too.

### Where your files live

| What | Where |
| --- | --- |
| Installer app | `%LOCALAPPDATA%\Glint` (installed by the NSIS installer; FFmpeg is bundled next to it) |
| Settings and library index | `%APPDATA%\Glint\config.json`, `%APPDATA%\Glint\library.json` |
| Log | `%APPDATA%\Glint\glint.log` |
| Replay scratch ring | `%LOCALAPPDATA%\Glint\buffer` (cleared on exit; safe to delete when Glint is closed) |
| Thumbnails | `%LOCALAPPDATA%\Glint\cache\thumbs` |
| Update staging | `%TEMP%\glint-update` (verified installer; deleted when the new version starts and cleared on every launch) |
| Clips | `%USERPROFILE%\Videos\Glint` by default, or your chosen folder |

Nothing is uploaded. The only outbound requests are HTTPS calls to `api.github.com` / `github.com` for release checks and downloads you initiate (or automatic version checks if enabled).

## Installing, uninstalling, and updates

- **Install:** run the NSIS installer. It installs for the current user and adds Start Menu and Desktop shortcuts.
- **Uninstall:** Windows Settings → Apps → Glint → Uninstall. Settings and clips folders are left in place.
- **Update:** use Updates → **Download & install**, or download the newer installer manually. The new version replaces the old one in the same install folder and removes the old app files and temporary installer files. Settings and clips stay in place.
- **Channels:** change the channel in Updates. Switching channels checks the other channel immediately; it does not install anything.
- **Rollback:** install an older release from the Releases page. Keep in mind that newer settings keys may be ignored by older versions.

## Build from source

Prerequisites:

- Windows 10/11 x64 with WebView2
- Rust stable with the MSVC toolchain and Visual Studio C++ Build Tools
- Node.js 22 or newer and npm
- PowerShell 5+ (for the FFmpeg fetch script)
- Network access the first time to install npm and Cargo dependencies and download FFmpeg

```powershell
git clone https://github.com/xAaronEXE/glint.git
cd glint
npm install
npm run engine     # downloads FFmpeg essentials into src-tauri\bin\ffmpeg.exe
npm run build      # builds the release app and NSIS installer into src-tauri\target\release\bundle\nsis
```

Development:

```powershell
npm run dev        # runs the real Tauri app with the native engine
npm run ui         # serves the UI with sample data at http://127.0.0.1:4173 (no native engine)
npx --yes impeccable@latest detect ui/   # design anti-pattern check
```

The browser preview (`npm run ui`) loads `ui/mock.js` with a demo library, demo status, simulated saving, editing, and update install. It never loads in the Windows app. Use it for fast visual work; use `npm run dev` or the built app to test real capture and audio.

Checks used by CI:

```powershell
cd src-tauri
cargo check --locked
cargo clippy --locked -- -D warnings
```

## Repository layout

```text
glint/
├─ ui/                        Interface (plain HTML, CSS, JS) + fonts + logo + browser preview layer
│  ├─ index.html              All screens, dialogs, and the icon sprite
│  ├─ styles.css              Midnight glass design system and responsive layout
│  ├─ app.js                  UI controller: routes, state, library, settings, updates, diagnostics
│  ├─ mock.js                 Preview-only demo backend (never loaded in the Windows app)
│  └─ assets/                 Logo, self-hosted Manrope and JetBrains Mono
├─ src-tauri/
│  ├─ src/engine.rs           FFmpeg candidate chain, ring buffer, supervisor, save pipeline
│  ├─ src/audio.rs            WASAPI loopback + microphone capture and PCM mixer
│  ├─ src/clips.rs            Finalize, probe, thumbnails, library, clip editor export, rename, storage cleanup
│  ├─ src/updates.rs          GitHub Releases channels, checksum verify, update staging cleanup, installer helper
│  ├─ src/commands.rs         Tauri commands and bootstrap/diagnostics payloads
│  ├─ src/lib.rs              Tray, hotkeys, startup, single instance, window lifecycle
│  ├─ src/config.rs, state.rs, paths.rs, tools.rs
│  ├─ capabilities/           Tauri capabilities
│  ├─ windows/hooks.nsi       NSIS pre-install hook that removes old app files during updates
│  └─ tauri.conf.json         Window, CSP, bundle, and resource config
├─ scripts/                   FFmpeg fetch, local UI preview server
├─ docs/RESEARCH.md           Landscape research and reliability requirements
├─ docs/screenshots/          Interface previews
├─ .github/workflows/         CI and tag-driven Release builds
├─ PRODUCT.md, DESIGN.md      Product truth and design system contract
└─ CHANGELOG.md, LICENSE, THIRD_PARTY_NOTICES.md
```

## Limits and good-to-know behaviour

- **One display, single-clip edits.** Glint records the selected display into one clip. Audio goes to one main mix (desktop audio and the optional microphone); with **Per-app audio tracks** on, each app that plays sound and the microphone are also kept as separate tracks inside the clip. The built-in editor makes edits to a new copy: split the timeline into pieces, delete pieces, add bleeps, crop the frame, change speed and look, mute, set volume and left/right channel levels, or mix each app track on its own. Scenes, overlays, transitions, and editing across several clips are out of scope.
- **Hotkey clipping, not automatic highlights.** Glint does not inject into games or detect kills/wins. That keeps it away from anti-cheat hooks and game-specific maintenance. Desktop Duplication captures borderless and most fullscreen games; games in exclusive fullscreen that block desktop capture, and DRM-protected content, can prevent capture, just like other desktop-capture tools.
- **Resolution and HDR.** Scale-to-fit and hardware scaling options are tried automatically for hardware encoders. HDR displays are captured through the desktop image path, which may tone-map; the software path downloads frames and is heavier. Check clips on your own HDR setup.
- **Hardware coverage.** NVENC on NVIDIA RTX was exercised during development. AMD AMF, Intel Quick Sync, AV1, and multi-monitor mixes use the same candidate chain but need confirmation on each vendor's hardware.
- **Fullscreen content protection.** Some DRM video players and protected surfaces intentionally prevent desktop capture. Glint reports when the capture stops; it cannot bypass protection.
- **Antivirus and Controlled Folder Access.** If Windows blocks writes to `Videos\Glint` or to the chosen folder, saving fails with an error. Choose a folder that Glint can write, or allow the app in Windows Security.
- **Disk space.** The storage cap applies to your saved clips. The replay ring also needs scratch space, shown in Storage as an estimate. Saving fails cleanly if the drive is full.
- **Small input edge cases.** Glint accepts letter, digit, function-key, and a few safe named keys for global shortcuts, with at least one modifier unless the key is a function key. Some keys are reserved by games or Windows.
- **Unsigned builds.** See the SmartScreen and antivirus notes above.

## Privacy

Glint does not collect analytics, crash reports, or usage data. It has no server. Settings, the library index, logs, thumbnails, buffer segments, and clips stay on your PC. When an update check runs, Glint sends a normal HTTPS request to GitHub's public Releases API (`https://api.github.com/repos/xAaronEXE/glint/releases`), which GitHub receives like any web request. Automatic update checks can be turned off in Updates.

## Contributing

Issues and pull requests are welcome at [github.com/xAaronEXE/glint](https://github.com/xAaronEXE/glint).

- Keep the product local-first and account-free.
- Keep the UI framework-free and accessible. Run `npx --yes impeccable@latest detect ui/` and include it before a UI pull request.
- Keep `cargo clippy --locked -- -D warnings` clean.
- If you change capture or audio behaviour, test a real hotkey save in a hidden/tray state and a long run past the replay length, and say what hardware you tested on.

## License and credits

Glint's own source is released under the [MIT License](LICENSE).

Release installers bundle an unmodified [FFmpeg](https://ffmpeg.org) executable as a separate program (GPL build from [gyan.dev](https://www.gyan.dev/ffmpeg/builds/)). FFmpeg is a trademark of Fabrice Bellard. Third-party licenses are listed in [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md).

Fonts are self-hosted under the SIL Open Font License 1.1: [Manrope](https://fonts.google.com/specimen/Manrope) and [JetBrains Mono](https://www.jetbrains.com/lp/mono/).

Built with [Tauri](https://tauri.app), Windows Desktop Duplication, WASAPI, and FFmpeg. Design system and product notes live in [DESIGN.md](DESIGN.md) and [PRODUCT.md](PRODUCT.md); the landscape research behind the product choices is in [docs/RESEARCH.md](docs/RESEARCH.md).
