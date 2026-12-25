# Research: what a better replay clipper needs

Research date: December 2026. This is a product brief built from official product and support documentation and selected public user reports. It is not a benchmark, and vendor performance claims are not treated as independent measurements.

The goal was simple: find out why existing game clippers disappoint people who just want to save the last few seconds, and use that to decide what Glint should build, what it should leave out, and what it must prove before claiming to be reliable.

## What people actually want

Across tools, the same five needs repeat:

1. **The buffer is already running** before the moment happens. A hotkey that sometimes does nothing is worse than no hotkey.
2. **The clip is saved locally, now.** No upload step, no account wall, no waiting for a share link.
3. **It is light in the background.** Low memory, low disk churn, hardware encoding, and no constant network traffic.
4. **It stays out of the way.** The window is optional, the tray is enough, and the hotkey works inside games.
5. **The user stays in control.** Clear state, honest errors, no surprise deletions, and every automatic behaviour can be changed.

## The landscape

| Tool | What it does well | Where it falls short for this brief |
| --- | --- | --- |
| **NVIDIA App / ShadowPlay Instant Replay** | Low-overhead NVENC capture, desktop and borderless capture, no account needed for local clips, automatic Highlights in supported games. | Requires an NVIDIA GPU and the full NVIDIA App. Desktop capture can stop or be blocked by protected content and some overlays; NVIDIA documents Discord streaming disabling Instant Replay in some configurations. Users report captures disappearing around load screens, fullscreen transitions, and driver updates. Save-destination bugs have appeared in NVIDIA's own release notes. Camera/mic routing is tied to the app's overlay model. |
| **AMD Adrenalin Record & Stream / ReLive** | Built into full Adrenalin installs, long configurable replay, local saves. | Radeon only and absent from Minimal/Driver-only installs. AMD states OpenGL capture and some multichannel audio are unsupported, and ReLive cannot run alongside Xbox Game DVR. Community reports describe "saved" notifications without a file, missing temporary files, and failures tied to device format and permissions. |
| **Xbox Game Bar ("Record what happened")** | Already in Windows, no install or account, simple Win+Alt+G shortcut. | Background capture still costs resources, and controls are limited. Behaviour depends on Windows build, active game focus, and audio scope. Conflicts with AMD ReLive. Not a general desktop recorder. |
| **OBS Studio Replay Buffer** | Free, open source, deeply configurable: sources, encoders, tracks, filters, no account or ads. | It is a studio, not a device. The user must set up scenes, start the replay buffer, bind a save hotkey, and understand tracks. Forgetting to start the buffer means no clip. Multi-track recordings can look silent in players that only read the first track. Resource use depends heavily on configuration. |
| **Medal.tv** | Cross-GPU background buffer, easy hotkey, editor, game-event auto-clipping, separate game/mic/Discord tracks, local-only options. | Account and social app model. Higher quality and auto-clipping raise resource use; uploads use bandwidth; free sharing links can expire. Support documents disk-full shutdowns, Controlled Folder Access blocks, hotkey/game-detection failures, black clips from competing overlays, and audio problems from device permissions or exclusive mode. |
| **Outplayed (Overwolf)** | Automatic match and event highlights in supported games, session recording, editor. | Requires Overwolf and an account; free tier includes ads; data practices sit with the Overwolf platform. Overlay-free games lose in-game notifications, and exclusive fullscreen can limit capture. Overwolf documents lag, frozen clips, sync issues, and no-capture cases tied to drivers and encoders. |
| **SteelSeries Moments** | Local clips, simple hotkey, game detection with screen-capture fallback, no account tied to clips. | Requires SteelSeries GG. Auto-clipping only works with supported titles and game hooks. Local files may not survive GG uninstall/reinstall, and some titles/HDR setups have capture issues. |
| **Insights Capture / ClipZero and similar newcomers** | Explore auto-bookmarks and open-source clipper models. | Small projects with less public validation; performance claims are self-reported. They show demand for an open, account-free option. |

## Failure patterns worth designing against

These recur in support documentation and user reports, even though no comparable failure rates are published:

- **Silent buffer death.** The buffer is off because the app did not start it, the capture path stopped after a resolution change or driver update, or a competing overlay took the encoder.
- **"Saved" but no file.** The destination folder was missing, not writable, disconnected, or full; or the rolling file was never finalized.
- **Hotkey conflict or no response.** Default keys collide with games or other overlays, or game detection changes focus in a way that breaks a hook-based capture.
- **Fullscreen and protected content.** Injection-based game capture fails in exclusive fullscreen, and desktop capture is blocked by DRM-protected surfaces.
- **Missing or wrong audio.** Wrong endpoint, exclusive mode, device format, sample-rate mismatch, surround device, or a track choice that basic players ignore.
- **Resource creep.** Always-on overlays, multiple background helpers, CPU encoding fallback, unbounded temporary files, or a ring buffer that keeps growing instead of wrapping.

## How Glint answers each need

| Need or failure | Glint's choice | Reason |
| --- | --- | --- |
| Buffer is ready before the moment | Start the buffer when Glint launches (default on), optionally start Glint with Windows via an HKCU Run entry, start hidden in the tray, and keep the tray alive when the window closes. | Removes the "forgot to start the buffer" failure. One small app, one background engine. |
| Buffer stays alive | A supervisor thread watches FFmpeg stderr, tracks progress, detects a stalled capture after 9 seconds, and moves through a candidate list: NVENC, AMF, Quick Sync, then CPU; Desktop Duplication first, then GDI; hardware fractional scaling and no-scaling options; soft and software fallbacks. Auto-recovery retries with backoff and reports every attempt. | Fallback is automatic and legible instead of silent. If recovery is turned off, the error is shown with a next step and diagnostics. |
| Lightweight in the background | Tauri with the Windows WebView2 runtime instead of Electron, plain HTML/CSS/JS with no frontend framework, FFmpeg ring segments written with stream copy (no re-encode), `-c copy` finalization, hardware encoding on the GPU, bounded memory and disk. | The expensive work happens in one native engine and already-installed GPU encoders. The UI process carries no framework runtime. |
| No hidden uploads | No account, no telemetry, no analytics, no cloud. Network traffic is limited to GitHub Releases API calls when the user checks or updates. | Upload bandwidth is zero by construction. The sidebar states upload as 0 KB/s because nothing uploads. |
| No virtual audio cable | Native Windows WASAPI loopback for desktop audio and WASAPI capture for a microphone, mixed in Rust and piped as 48 kHz stereo PCM into the encoder, then AAC 192 kbps. | Works with normal playback devices without extra drivers. Microphone is off by default. |
| Clips are saved reliably | Unique per-run buffer folder; clips are finalized from closed one-second Matroska segments; flat, local MP4 with `faststart`; storage cap deletes only the oldest unpinned clips; pinned clips are never auto-deleted. | Segments are bounded and closed, so saving does not cut a file that FFmpeg is still writing. Finalization is error-checked and reported. |
| Simple library workflow | Built-in viewer, trim copy (original untouched), pin, rename, copy path, reveal in Explorer, delete, search and sort. | Finishing the moment should not require another editor or a website. |
| Honest updates and control | GitHub Releases only, Stable and Beta channels, manual check, explicit download and install click, SHA-256 verification against `SHA256SUMS.txt` before running the installer. | No third-party updater service. No download or install happens without a click. |
| Know what is happening | Live state, frame rate, bitrate, dropped frames, memory split between UI and engine, recoveries, logs, and a copyable diagnostics report. | Reliability needs to be visible, not claimed. |

## Deliberately not in v1.0

- **Automatic game-event highlights** (kills, wins, deaths) need per-title hooks and face the same injection, anti-cheat, and maintenance burden documented by Outplayed and SteelSeries. Glint stays capture-path agnostic: desktop, borderless, and most fullscreen games via Desktop Duplication, with GDI fallback.
- **Cloud sharing, accounts, and a social feed.** These bring bandwidth, privacy, and account requirements that are opposite to this brief.
- **Scene composition, multiple sources, filters, overlays, and separate audio tracks.** They belong to OBS; Glint records one display and a simple two-source mix into one universally playable file.
- **In-game overlay.** It adds injection and conflict risk. Glint uses global hotkeys, a short chime, and a Windows notification.
- **Per-application audio capture.** WASAPI loopback captures the selected playback endpoint. App-level isolation needs Audio Session or process-loopback hooks and is left for a later version.

## What "reliable" must mean in practice

The following checks define done for Glint v1.0 and are part of ongoing manual release checks:

1. Engine starts on a clean profile with the default settings and reaches Live without user action.
2. The buffer survives more than three minutes (well past the 120 s replay length) and segment wraparound still yields a correct newest clip.
3. Saving with the global hotkey while the app is hidden produces a playable MP4 with video and audio, correct duration, and no missing seconds at the end.
4. Moving a slider that changes capture restarts the buffer cleanly; changing only clip length or storage settings does not stop it.
5. Closing the window hides to the tray and the buffer stays live; quitting from the tray removes child processes.
6. The Windows startup toggle writes and removes `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` and survives a re-launch with `--minimized`.
7. An encoder or capture failure (simulated by forcing an invalid backend locally) triggers recovery or a clear error, never a silent dead buffer.
8. A storage cap over its limit removes the oldest unpinned clip and leaves pinned clips.
9. Update check reads GitHub Releases, filters channels correctly, and an installer is installed only after checksum verification.
10. `cargo clippy -- -D warnings`, `cargo check --locked`, both GitHub workflows, and the link-free UI preview stay green.

Items that depend on hardware outside the test machine, such as AMD AMF, Intel Quick Sync, HDR displays, and exclusive-fullscreen games with anti-cheat, are implemented through the same candidate chain but need confirmation on that hardware.

## Sources

- NVIDIA: [NVIDIA App features](https://www.nvidia.com/en-us/geforce/news/nvidia-app-download-and-features), [supported games and capture modes](https://nvidia.custhelp.com/app/answers/detail/a_id/3324/~/what-games-does-shadowplay-support%3F), [GPU support](https://nvidia.custhelp.com/app/answers/detail/a_id/3323/~/which-geforce-gpus-support-nvidia-app-shadowplay-technology-to-record-gameplay), [DRM/desktop capture](https://nvidia.custhelp.com/app/answers/detail/a_id/5602), [Discord streaming and Instant Replay](https://nvidia.custhelp.com/app/answers/detail/a_id/5664), [release highlights](https://www.nvidia.com/en-eu/software/nvidia-app/release-highlights).
- AMD: [Record settings](https://www.amd.com/en/resources/support-articles/faqs/DH3-023.html), [Record & Stream feature guide](https://community.amd.com/t5/pc-building-how-to-articles/how-to-stream-and-record-using-amd-software-adrenalin-edition/ta-p/665316), [video and streaming FAQ](https://www.amd.com/en/products/software/adrenalin/video-streaming.html), [installation types](https://www.amd.com/en/resources/support-articles/faqs/DH3-039.html), [community replay reports](https://pcforum.amd.com/s/question/0D5Pd000010UvrrKAC/unable-to-use-relive-on-both-recording-and-replay).
- Microsoft: [Xbox capture settings](https://support.xbox.com/en-US/help/games-apps/game-setup-and-play/adjust-capture-settings-windows-10), [Game Bar shortcuts](https://support.microsoft.com/en-us/help/4026387).
- OBS: [overview guide](https://obsproject.com/kb/obs-studio-overview-guide), [recording and replay buffer](https://obsproject.com/kb/obs-studio-overview), [multi-track audio](https://obsproject.com/kb/advanced-recording-guide-and-multi-track-audio), [application audio capture](https://obsproject.com/kb/application-audio-capture-guide), [encoding troubleshooting](https://obsproject.com/kb/encoding-performance-troubleshooting).
- Medal: [recording modes](https://support.medal.tv/support/solutions/articles/48001157616-how-to-choose-your-recording-method), [settings](https://support.medal.tv/support/solutions/articles/48001271487-getting-to-know-medal-s-settings), [multi-track audio](https://support.medal.tv/support/solutions/articles/48001220541-multi-track-recording), [resource troubleshooting](https://support.medal.tv/support/solutions/articles/48000922094), [black clips](https://support.medal.tv/support/solutions/articles/48000922110-black-clips-black-screen), [audio troubleshooting](https://support.medal.tv/support/solutions/articles/48001271823-resolving-audio-recording-issues-in-medal).
- Overwolf / Outplayed: [capture modes](https://support.outplayed.tv/support/solutions/articles/9000303860-outplayed-capture-modes), [recording requirements](https://support.outplayed.tv/support/solutions/articles/9000178267-minimum-recording-requirements-recommended-settings), [capture troubleshooting](https://support.outplayed.tv/support/solutions/articles/9000181387-common-video-capture-issues), [Overwolf plans](https://outplayed.tv/premium), [Overwolf privacy options](https://www.overwolf.com/our-commitment).
- SteelSeries: [Moments capture modes](https://support.steelseries.com/hc/en-us/articles/360060558211-How-does-Moments-Capture-Work), [local clip storage](https://support.steelseries.com/hc/en-us/articles/38840490424205-I-can-t-find-my-moments-clips), [capture troubleshooting](https://support.steelseries.com/hc/en-us/articles/360060109772-Having-Issues-Capturing-Clips).
