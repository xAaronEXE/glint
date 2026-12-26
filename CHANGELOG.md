# Changelog

All notable changes to Glint are listed here. Versions follow semantic versioning. The Stable channel accepts versions without a suffix; the Beta channel also accepts pre-releases such as `v1.1.0-beta.1`.

## [1.2.1] — 2026-12-26

Stable release that makes channel trims level-safe for every audio layout.

### Clip editor

- Channel trims now fold every multichannel layout down to stereo at a level-safe scale. Less common layouts such as 7.1 wide, 6.0, 3.0, and 4.0, and custom channel lists no longer get louder when a gain is applied. Fold-down and trims stay in one `pan` filter, and unknown layouts use FFmpeg's normalized stereo mix.

## [1.2.0] — 2026-12-25

Stable release that adds timeline handles and clip audio controls to the editor.

### Clip editor

- Draggable start and end handles on the timeline. Drag a handle to move the start or end; the selected range and the preview follow it. Arrow keys move a focused handle by 0.1 s (Shift: 1 s), and Home and End jump to the limits.
- New **Volume** slider for the clip audio, from 0% to 200%. 100% keeps the original level.
- New **Left** and **Right** channel sliders, from 0% to 200% each. Each side of a stereo clip can be set on its own, for example to lower one side or make one side silent. Mono and surround clips are converted to stereo first, then both trims apply.
- The preview plays the Volume, Left, and Right settings through Web Audio, so channel changes are audible before saving. The Sound switch still mutes the whole copy. With 0% volume or 0% on both channels, the copy saves without an audio track.
- The summary line lists volume and channel changes, and **Reset** returns volume and both channels to 100%.
- `edit_clip` now accepts `volume`, `left`, and `right` gains from 0.0 to 2.0 (default 1.0). The other options are unchanged.

## [1.1.0] — 2026-12-25

Stable release with the new clip editor, replacing the `v1.1.0-beta.1` pre-release.

### Clip editor

- New editor in the Library viewer: timeline scrubber with playhead and selected range, **Play selection**, **Set start** and **Set end**, `I` and `O` keys, and Start/End sliders. Arrow keys, Home, and End move the playhead.
- Frame presets: Original, 16:9, 1:1, 9:16, and 4:5. Each preset uses a center crop that keeps the source aspect.
- Speed presets: 0.5×, 1×, 1.5×, and 2×. Video and audio stay in step.
- Looks: Original, Vivid, Warm, Cool, and Mono.
- Sound can be kept or muted. Clips without an audio track save silently.
- The preview shows the chosen frame shape, look, speed, and mute state before you save.
- **Save edited copy** exports a new MP4 (`Glint_<date>_<time>_edit.mp4`) with H.264 CRF 20 and AAC 192 kbps unless muted. The original clip is never changed. Edited copies are marked as edited in the library.
- **Reset** returns all choices to the full, unedited clip.
- Trimmed copies made by earlier versions stay in the library and remain playable. The old trim-only controls and `trim_clip` command are replaced by this editor and `edit_clip`.

## [1.0.0] — 2026-12-25

First public release.

### Capture and reliability

- Rolling local replay buffer built from one-second FFmpeg Matroska segments, finalized losslessly to MP4 with `-c copy -movflags +faststart`. Saving waits for the open segment, so the clip ends right after the hotkey press.
- Capture chain: Desktop Duplication (`ddagrab`) with NVENC, AMF, or Quick Sync, then GDI (`gdigrab`) fallbacks, then CPU encoding (`libx264`, `libx265`).
- Engine supervisor with progress tracking, 9-second stall detection, automatic recovery, and unique per-run buffer folders.
- Native WASAPI loopback for desktop audio and WASAPI capture for a microphone, mixed in Rust and encoded as AAC 192 kbps. No virtual audio cable.
- Tray persistence, close-to-tray, single-instance behaviour, optional Windows startup (`HKCU\...\Run`, started hidden), and an optional start/stop buffer hotkey.
- Global save hotkey (default `F8`) and a save button that explain why they are unavailable instead of failing silently.

### Library

- Local clip library with search, sort, viewer, trim copy, pin, rename, copy path, reveal in Explorer, and delete.
- Storage cap that removes the oldest unpinned clips first. Pinned clips are never deleted automatically.
- Thumbnail cache, size and free-space meter, and storage estimates from the selected bitrate.

### Interface

- Midnight glass interface in plain HTML, CSS, and JavaScript with the Tauri 2 shell.
- Studio replay lens and live session health; settings for capture, audio, clipping and hotkeys, storage, startup and recovery, appearance, and advanced diagnostics.
- Three accent choices (Mint, Ice, Ember), Glass or Solid window material, and a Reduce motion switch. Windows reduced-motion is respected.
- Self-hosted Manrope and JetBrains Mono fonts, authored SVG icons, keyboard focus states, and ARIA live status.
- Browser preview mode (`npm run ui`) for UI work without the native shell.

### Updates

- GitHub Releases update checks with Stable and Beta channels. A typed status from the backend (`available`, `current`, `no_stable_release`, `no_releases`) drives the UI, so a missing release can never show as "up to date".
- Update indicator on the sidebar Updates item: light green when up to date, yellow when an update is ready, pulsing yellow while checking, coral if a check fails, and neutral when the channel has no releases yet. Hover text and the Updates page badge give the same state in words. Channel switching is locked while a check or install is running, and only one install can run at a time.
- Automatic checks at launch and every six hours while Glint runs, with a one-time notice for each new version (remembered across restarts). Can be turned off for zero automatic network requests.
- Explicit download and install: the installer is downloaded from the release and verified against the published `SHA256SUMS.txt`.
- Clean replacement: old update downloads are cleared before a new download; a hidden helper waits for Glint to exit; the installer runs with `/S /R /UPDATE` (in-place update, skipping the old uninstaller); and a pre-install hook removes the old executable and bundled runtime folder before the new version is copied in place. The uninstaller is replaced as well. Settings, clips, buffer/cache folders, and logs are kept, and the temporary installer files are deleted when the new version starts.
- No account, no telemetry, no analytics, and no footage uploads. Network access is limited to GitHub Releases requests made for update checks and installs.

### Packaging

- Windows x64 NSIS installer with FFmpeg bundled as a resource. The release profile uses LTO and size optimization while keeping unwinding and symbols, so a panic in one worker thread does not stop the whole app.
- GitHub Actions CI and tag-driven release workflow. The workflow sets the app version from the tag before building, and release assets include the installer and `SHA256SUMS.txt`.

### Known limits

- Windows 10/11 x64 only.
- Builds are not code-signed yet, so Windows SmartScreen can show a warning on first run. Unsigned Tauri/Rust builds can also occasionally trip Windows Defender's machine-learning false positives (for example `Trojan:Win32/Bearfoos.A!ml`); see the README for what to do if that happens.
- One display and one mixed audio file per clip; there is no scene composition, overlay, or separate game/mic/Discord tracks.
- No automatic game-event detection (kills, wins, deaths). Clip with the hotkey.
- Desktop and borderless capture cover most games; exclusive fullscreen titles that block desktop capture, and DRM-protected content, can prevent capture, as with other desktop capture tools.
- Hardware paths for AMD AMF, Intel Quick Sync, AV1, and HDR displays are implemented but were not all available for confirmation on the development machine.
