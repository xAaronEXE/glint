# Product

<!-- impeccable:product-schema 1 -->

## Platform

web (Windows desktop shell, built with Tauri and WebView2; product is a native Windows app)

## Stack

delegated: Tauri 2 (Rust + installed WebView2) with plain HTML/CSS/JS, native WASAPI audio capture, and a supervised FFmpeg engine. This keeps the installer and idle footprint far below Electron while allowing a hand-crafted CSS interface.

## Users

Windows players and creators who press a hotkey after a good moment and want that moment saved. They have used OBS, Medal, Outplayed, Xbox Game Bar, or ShadowPlay and were let down by missed clips, constant cloud uploads, heavy background use, or setup that is too complex. They want to set it once and forget it.

## Product Purpose

Glint keeps a short, local replay buffer ready at all times and saves the last few seconds to an MP4 with one key press. Success means the clip is always ready when the moment arrives, the app is invisible when it is not needed, and the user never has to wonder whether it is recording.

## Positioning

An open-source, local-first instant replay recorder that feels like a polished consumer product: zero uploads, zero account, hardware encoding, a true native desktop-audio loopback (no virtual cable), automatic engine recovery, and a clear, beautiful interface that keeps the user in control.

## Operating Context

Runs in the Windows system tray on Windows 10/11. The user plays a game or works on the desktop, then presses F8 (or another chosen key) to save a clip. Clips land in a local folder, are listed in a library with preview, a hover card menu (edit, pin, rename, copy path, show in folder, delete), a clip editor, pin, rename, and delete tools, and are managed by a storage cap. Updates arrive from GitHub Releases through a chosen Stable or Beta channel; a small sidebar dot turns light green when Glint is current and yellow when a new release is ready. Updates replace the old version in place instead of leaving old build files behind.

## Capabilities and Constraints

- Rolling ring buffer on local disk. No cloud service, no account, and no footage uploads. Network use is limited to GitHub update checks and optional update downloads.
- Desktop Duplication capture with NVENC, AMF, or Quick Sync; GDI fallback; software encoding as a last resort. Automatic fallback and recovery when an encoder or capture path fails.
- Native WASAPI loopback for desktop audio and WASAPI capture for a microphone, mixed directly into the encoder through a local pipe. No virtual audio cable. With **Per-app audio tracks** on, Windows process loopback also captures each app that plays sound (up to six) and the microphone as separate stems on the same clock; saved clips keep them as extra AAC tracks.
- Configurable display, frame rate, resolution, bitrate, codec, encoder, cursor, clip length, replay length, hotkeys, save folder, storage cap, startup behavior, appearance, and update channel.
- One global save hotkey plus an optional toggle-buffer hotkey. Tray controls for show, save, toggle, and quit.
- Library: search, sort, preview, clip editor and card menu. The editor cuts the timeline into pieces (split at the playhead, delete piece, up to 32 pieces), adds bleeps over pieces, sets frame crop, speed, and look, and controls audio: mute, volume and left/right channel levels on clips without app tracks, or a per-app mixer with a volume slider (0–200%) and mute button for each track on clips with app tracks. It saves a new copy and keeps the original. The card menu (three-dot button on hover or right-click) has edit, pin, rename, copy path, show in folder, and delete. Pinned clips are never auto-deleted.
- Bundled FFmpeg engine in release installers. First-run source builds may use a system FFmpeg on PATH or `GLINT_FFMPEG`.
- Windows-only. GitHub repository: https://github.com/xAaronEXE/glint. License: MIT (the bundled FFmpeg binary keeps its own license).

## Brand Commitments

Name: Glint. Voice: calm, direct, confident, human. No hype, no gamer slang, no cloud upsell. Tagline: "Instant replay clips, without the weight." Brand mark: a four-point glass glint inside a partial orbital ring. Palette: midnight ink, luminous mint, ice blue, warm coral. No purple gradients, no stock gaming neon, no mascots.

## Evidence on Hand

Competitive research and technical validation notes live in `docs/RESEARCH.md`. No testimonials, usage numbers, press, or independent benchmarks exist yet; none may be invented. Performance figures shown in the app are live measurements from the running process or labelled estimates from the selected bitrate.

## Product Principles

1. Always ready: the buffer must be live and honest about its state, and it must recover on its own.
2. Quiet by default: no account, no uploads, no clutter, and low background cost.
3. The user is in control: every capture, audio, storage, startup, and update choice is visible and reversible.
4. One clear action: saving a clip is always the most obvious thing on screen.
5. Finish the moment: finding, previewing, editing, and keeping a clip should feel like one continuous flow.

## Accessibility & Inclusion

Text contrast meets WCAG AA on the actual glass surfaces, every control is keyboard reachable with a visible focus ring, status is never shown by color alone, reduced-motion and solid-surface modes are built in, and hit targets are at least 36 px.
