# Changelog

All notable changes to Glint are listed here. Versions follow semantic versioning. The Stable channel accepts versions without a suffix; the Beta channel also accepts pre-releases such as `v1.1.0-beta.1`.

## [1.3.1] — 2026-12-28

- Fixed repeated saves of the same moment. The replay hotkey now waits for new footage and reports a stall if capture stops advancing.
- Use **Recover previous footage** during a reconnect or after capture fails to save the last unsaved moment once.
- Glint now detects stalled video even when FFmpeg keeps sending status messages. Automatic recovery can switch capture methods.
- Prevented overlapping saves and stale file references when the buffer wraps or restarts.

## [1.3.0] — 2026-12-26

Stable release with per-app audio tracks, a multi-piece clip editor with bleeps, a clip card menu, and a rebuilt replay buffer save path that no longer drops, stretches, or loses clips.

### Replay buffer

- Fixed saved clips that came out stretched to several times their length, lost their sound, or would not play after the buffer ran for a while. A static display stops the capture from sending new frames, and FFmpeg catches up with a burst of repeated frames. While FFmpeg paused, the audio writer dropped the missed time from its clock. Later ring segments then held audio far behind their video, and the clip export stretched each of them. The audio writer now fills the pause with silence so its clock stays on wall time, and the ring muxer holds that audio until the video catch-up reaches it.
- A saved clip is now read back before it joins the library. If it comes out the wrong length or frame rate, Glint removes it and reports an error instead of keeping a clip that will not play. A clip without sound is still saved, and the log notes it.
- Saving no longer fails on a still screen. Glint waits about two seconds for the newest second to close; if the screen has not changed, it saves the newest finished seconds instead of returning an error.
- The buffer now keeps its last ring while it reconnects or restarts after a settings change. A save made during that time uses the ring that just stopped, so the moment before a hiccup is not lost, and the Save button stays usable for it while the buffer reconnects.

### Clip editor

- Multi-piece editing: **Split** (or the `S` key) cuts the piece under the playhead in two, **Delete piece** removes the selected piece, and the copy joins the pieces that remain. Click a piece on the timeline to select it; its start and end handles and sliders edit only that piece. A clip can hold up to 32 pieces and must keep at least 0.5 s in total.
- **Add bleep** replaces the sound of the selected piece with a 1 kHz tone in the copy and in the preview (up to 16 bleeps per clip). Bleeps show on the timeline and as removable chips. A muted copy has no bleeps.
- Per-app audio mixer: clips recorded with **Per-app audio tracks** keep each app that played sound as its own track inside the MP4 (Discord, a browser, a music player, the game, the microphone). The editor lists every track with its own volume slider (0–200%) and mute button. The preview plays the tracks through Web Audio at those levels, and **Save edited copy** mixes the copy from them. The tracks stay in the edited copy, so it can be opened and mixed again. Clips without app tracks keep the master Volume and Left/Right sliders.
- **Save edited copy** now also sends `segments`, `tracks`, and `bleeps` in the `edit_clip` options. App tracks in the copy go through the same piece cuts, bleeps, and speed change as the mixed audio, so an edited copy has the right length and can be opened and mixed again. New `preview_stems` command returns a WAV preview path for each app track.

### Audio capture

- New **Per-app audio tracks** setting (Audio, on by default). While the buffer runs, Glint uses Windows process loopback to capture each app that plays sound on the selected output device into a 48 kHz stereo track on the same clock as the main mix. Up to six apps are tracked, plus the microphone. Desktop audio stays in the main mix only. The buffer size estimate includes room for the app tracks.
- Saved clips with app tracks store them as extra AAC streams (128 kbps each) in the clip file. Clips made without app tracks, or with the setting off, are unchanged.

### Library

- Each clip card has a three-dot **More actions** button on hover and focus; right-click on a card works too. The menu has **Edit clip**, **Pin clip** / **Unpin clip**, **Rename…**, **Copy path**, **Show in folder**, and **Delete clip**. Cards also show how many app tracks a clip has.
- The keyboard moves through the card menu with Up, Down, Home, and End; Escape closes it.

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
