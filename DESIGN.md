# Glint design system

Impeccable v4.13.20 was used for product context, Operate-mode guidance, craft floor, glassmorphism rules, and the finishing detector. The app is an Operate surface: clarity, speed, and trust come before decoration.

## World

**Midnight glass, lit from behind.** A deep blue-black instrument panel sits over three slow, heavily blurred fields of light: mint from the upper left, cold blue from the upper right, and a small coral ember from below. Glass is used where it does a job: the ambient light shows through the main replay and health panels and ties status to depth. Lists, forms, and dialogs sit on quieter, denser surfaces so text stays sharp. The ambient fields use soft linear gradients with blur rather than accent-colored radial spots.

- Not pure black and not gray: every neutral is tinted toward midnight blue (`#070C17` family).
- No purple-to-blue gradients. Accent light runs mint (`#86F7D4`) to ice (`#7DC4FF`); coral (`#FF7F6E`) means record, warning, or stop.
- Glass is never the only contrast layer. Each glass panel carries a dark translucent fill plus blur, and a solid opaque fallback is a user setting.

## Color tokens

| Token | Value | Role |
| --- | --- | --- |
| `--ink-950` | `#070C17` | App base |
| `--ink-900` | `#0B1220` | Panels and titlebar |
| `--ink-800` | `#121C2F` | Inputs, raised rows |
| `--ink-700` | `#1B2942` | Hairlines, hover fills |
| `--text` | `#EEF4FF` | Primary text on dark |
| `--text-2` | `#B4C2DB` | Secondary text; tested at 7:1+ on base |
| `--text-3` | `#8D9DB9` | Muted labels at 16px+ or bold; never below 4.5:1 on its actual surface |
| `--mint` | `#86F7D4` | Live, primary action, selection |
| `--mint-ink` | `#06251E` | Text on mint buttons |
| `--ice` | `#7DC4FF` | Info, secondary highlight |
| `--coral` | `#FF7F6E` | Record dot, destructive actions, failure |
| `--amber` | `#FFD37A` | Recovering, caution |

Accent themes (user setting): Mint (default), Ice, Ember. Each only changes `--accent`, `--accent-soft`, and `--accent-ink`, never the semantic live/coral states.

## Type

- One workhorse family: **Manrope** (variable, self-hosted, OFL). Weights 400–800. Numerals use tabular figures for timers and metrics.
- Telemetry / hotkeys: **JetBrains Mono** (self-hosted, OFL, 600 weight) only where fixed-width digits or key labels are functional.
- Scale (desktop app, fixed px): 12 px is the minimum for all labels, chips, metadata, and keycaps; 13–14 px for body and labels; 16–22 px for section and panel titles; 29–32 px for page titles. No functional text below 12 px. Tracking: -0.03em on large titles, -0.01em on body headings, 0 on inputs.
- Labels are sentence case and describe the control or state. No eyebrow kickers.

## Layout

- Frameless window, 1280 × 820 default, minimum 1040 × 680. Titlebar 54 px; sidebar 216 px; content gutter 32 px. The window frame is painted on `body` with a 1 px overlay border, so the app shell itself is not a card.
- Sidebar: brand in the titlebar, four routes (Studio, Library, Settings, Updates), and a live engine card pinned to the bottom. The Updates route carries a 9 px status dot: light green (`--mint`) when up to date, yellow (`--amber`) when an update is ready, pulsing amber while checking, coral when a check fails, neutral before the first check. The tooltip and accessible name of the route state the same status in words, and the Updates page repeats it as a text badge, so colour is never the only signal.
- Studio: title row; a two-column grid with the large replay lens panel (minmax 0, 1fr) and a 296px stack (session health, clip length, always-ready); then recent clips.
- Library: header with search and sort, storage meter, responsive card grid (auto-fill, min 236px). Each card is a button with clip facts; a quiet three-dot button sits in its top-right corner and shows on hover, keyboard focus, or when its menu is open. The menu is a floating panel positioned to the button (Edit clip, Pin clip/Unpin clip, Rename…, Copy path, Show in folder, separator, Delete clip in coral), closes on outside click, scroll, resize, or Escape, and moves focus with Up/Down/Home/End. The dialog viewer for a selected clip has a preview column (video frame over a timeline rail with kept-piece blocks, bleep bars, a selection band, a draggable start and end handle, playhead, and controls: Play selection, Set start, Set end, Split, Delete piece, Add bleep, plus Start and End sliders) and an inspector column (facts, clip actions, editor tools: frame, speed, look, Sound switch, bleep chips, and either the master Volume and Left/Right sliders or per-app track rows with a slider, percent readout, and mute button each; sticky save bar).
- Settings: a 188px category rail plus a single comfortable form column (max 760px). Grouped rows separated by hairlines. No nested cards; the Studio panels are the only cards inside the shell.
- Breakpoint at 1160px stacks the Studio side stack below the replay panel and tightens gutters. Below 900px the settings rail becomes horizontal and the clip viewer stacks. The app remains usable at 1040px width.
- Radii: 20 px for glass panels, 16–18 px for solid panels and clip cards, 12 px for inputs and buttons, 999 px for status pills only. Shadows use offset and blur; no zero-offset glow halos.

## Glass recipe

- Ambient layer: three large, heavily blurred linear-gradient fields plus a faint diagonal sheen (no CSS repeating-grid texture, no accent radial spotlights).
- `.glass`: `background: linear-gradient(158deg, rgba(24,40,67,.72), rgba(10,18,33,.64))`; `backdrop-filter: blur(26px) saturate(140%)`; `border: 1px solid rgba(188,218,255,.15)`; inset top highlight plus an offset shadow. Border and shadow are declared together; no nested glass.
- Solid/high-contrast mode: `#app[data-appearance="solid"]` swaps glass fills, blur, chrome, and sidebar to opaque values and hides the ambient layer. No information depends on blur or transparency.
- Each glass panel sits directly on the ambient background, never inside another glass panel.

## Components

- **Buttons:** primary is a mint fill with `--mint-ink` text, 44px tall, radius 12, weight 700. Secondary is a dark raised surface with a full hairline. Ghost is text/icon only. Destructive uses coral text/outline and a filled coral confirm. Minimum hit target 36px. Every button has hover, active, focus-visible, disabled, and loading states.
- **Save clip button:** the largest control on Studio (66px), with a leading save mark, the action label, a short expectation line, and a keycap for the live hotkey. It is never hidden or disabled without an inline reason.
- **Inputs:** 40px tall, radius 10, raised ink fill, full border, mint focus ring (2px offset), no placeholder-as-label. Selects use a custom chevron.
- **Switch:** 40 × 24 track with a clear knob, label and helper text beside it; keyboard operable via a real checkbox.
- **Range:** thin track with filled accent portion and a 18px thumb; the current value is always printed beside the label.
- **Segmented control:** raised pill group for 2–5 mutually exclusive options.
- **Status:** dot + word + detail, never color alone. Live = mint pulse, Starting/Recovering = amber, Error = coral, Off = neutral. Update badge: up to date = mint, update available = amber, checking = amber, error = coral, with the state written beside the dot.
- **Icons:** authored 24px stroke SVGs, 1.8 stroke, round caps and joins, from one sprite. No emoji or Unicode glyphs as icons.
- **Toasts:** bottom-right stacked, 320px max, icon + one or two lines, auto-dismiss 4s (errors 7s), ARIA live region.
- **Dialogs:** native `<dialog>` with backdrop blur/tint, focus returned to the trigger, Esc closes. Clip viewer is a modal because preview and actions need protected focus.

## Motion

- Defaults: 160–220 ms, cubic-bezier(0.2, 0.7, 0.2, 1) (exponential ease-out). No bounce or elastic curves.
- One authored ambient moment: the replay lens has a slow 18s orbital arc and the live dot breathes at 2.4s. Both stop under reduced motion or the off state.
- State changes (toast entry, dialog, saving spinner, copy feedback) are quick and functional.
- `prefers-reduced-motion` and the in-app Reduce motion switch force animations and transitions to 0.01ms and remove the ambient orbit.

## Copy rules

- State first: "Buffer is live." / "Buffer is stopped." / "Reconnecting the capture engine." 
- Errors name the problem and the next step: "The capture engine stopped. Reconnecting with a safer encoder." / "This clip could not be saved because the buffer restarted. Try again."
- Never claim zero resource use. "No uploads" and "0 KB/s upload" are true by architecture; performance numbers are measured or labelled as estimates.

## Impeccable checks

- `npx impeccable detect http://127.0.0.1:4173/` (the running UI preview, parsed by a real browser) reports zero findings at 1280×800; the file scan is kept as a fast secondary check.
- Previews at 1280×820 and 1040×680 are captured and inspected for hierarchy, clipping, contrast, and focus. Selected previews are stored in `docs/screenshots/`.
- Rendered checks cover Studio (live, saving, stopped, error, recovering), Library (empty, populated, search no-results, dialog), Settings (all seven sections), Updates (idle, available, downloading, up to date, error), and toast states.
