/* Glint UI controller. Plain JavaScript, no framework, no network calls except GitHub update checks. */
(() => {
  'use strict';

  const TAURI = window.__TAURI__;
  const IS_TAURI = !!(TAURI && TAURI.core && typeof TAURI.core.invoke === 'function');
  const mock = IS_TAURI ? null : window.__GLINT_MOCK__.create();
  const invoke = IS_TAURI ? (cmd, args) => TAURI.core.invoke(cmd, args || {}) : mock.invoke;
  const listen = IS_TAURI ? (event, cb) => TAURI.event.listen(event, cb) : mock.listen;
  const convertFileSrc = IS_TAURI ? (path) => TAURI.core.convertFileSrc(path) : (path) => path;
  const appWindow = () => (IS_TAURI && TAURI.window ? TAURI.window.getCurrentWindow() : null);
  const mediaUrl = (path) => (IS_TAURI ? convertFileSrc(path) : path);

  const $ = (selector, root = document) => root.querySelector(selector);
  const $$ = (selector, root = document) => Array.from(root.querySelectorAll(selector));
  const icon = (name, cls = 'icon') => `<svg class="${cls}" aria-hidden="true"><use href="#i-${name}"/></svg>`;
  const esc = (value) => String(value == null ? '' : value).replace(/[&<>"']/g, (ch) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[ch]));
  const clamp = (value, min, max) => Math.min(max, Math.max(min, value));
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const errorMessage = (error) => {
    if (!error) return 'Something went wrong. Try again.';
    if (typeof error === 'string') return error;
    return error.message || String(error);
  };
  const GB = 1024 * 1024 * 1024;
  const MB = 1024 * 1024;
  const AUTO_CHECK_INTERVAL_MS = 6 * 60 * 60 * 1000;

  const DEFAULTS = {
    bufferSeconds: 120, clipSeconds: 30, fps: 60, bitrateMbps: 16, codec: 'h264', encoder: 'auto',
    resolution: 'native', displayIndex: 0, drawCursor: true, captureBackend: 'auto',
    systemAudio: true, systemAudioDevice: '', systemAudioGain: 1, micEnabled: false, micDevice: '', micGain: 1, appMixer: true,
    saveHotkey: 'F8', toggleHotkey: '', saveFolder: '', storageCapEnabled: true, storageCapGb: 25,
    autoStart: false, startMinimized: false, startBufferOnLaunch: true, autoRecover: true,
    notifyOnSave: true, soundOnSave: true, openFolderAfterSave: false,
    appearance: 'glass', accent: 'mint', reduceMotion: false,
    updateChannel: 'stable', updateCheckOnLaunch: true,
  };

  const state = {
    cfg: null, status: null, library: [], system: null, tools: null, paths: null, disk: null, version: '1.0.0',
    repoUrl: 'https://github.com/xAaronEXE/glint', latestUpdate: null,
    route: 'studio', settingsTab: 'capture', search: '', sort: 'newest', selectedClipId: null,
    hotkeyTarget: null, hotkeyHintTimer: 0, savingCount: 0, saveBusy: false, lastClipFailureAt: 0,
    updateUi: { checking: false, error: null, progress: null, installing: false },
    lastUpdateCheckAt: 0, notifiedUpdateVersion: '', updateRequest: 0, updateChannelBusy: false,
    edit: {
      clipId: null, duration: 0, busy: false, aspect: 'original', speed: 1, muted: false, look: 'original',
      volume: 1, left: 1, right: 1, previewTime: 0, playing: false, timer: 0, width: 0, height: 0,
      pieces: [], selectedPiece: 0, pieceSeq: 0, playPieceId: 0, mockAt: 0,
      bleeps: [], bleepSeq: 0,
      stems: [], tracks: {}, lastGains: {}, stemToken: 0,
    },
    cardMenuId: null, cardMenuAnchor: null,
    renameClipId: null, renameBusy: false,
    confirmResolver: null, diagnostics: null, diagnosticsLoadedFor: 0,
    statusInFlight: false, diskInFlight: false, booted: false,
  };

  /* ---------- Formatting ---------- */

  const timeFmt = new Intl.DateTimeFormat(undefined, { hour: 'numeric', minute: '2-digit' });
  const dateFmt = new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' });
  const dateYearFmt = new Intl.DateTimeFormat(undefined, { month: 'short', day: 'numeric', year: 'numeric' });

  function formatClock(seconds) {
    const total = Math.max(0, Math.round(Number(seconds) || 0));
    const h = Math.floor(total / 3600);
    const m = Math.floor((total % 3600) / 60);
    const s = total % 60;
    return h > 0 ? `${h}:${String(m).padStart(2, '0')}:${String(s).padStart(2, '0')}` : `${m}:${String(s).padStart(2, '0')}`;
  }

  function formatDuration(ms) {
    return formatClock(Math.max(1, Math.round((Number(ms) || 0) / 1000)));
  }

  function formatLongDuration(ms) {
    const value = Math.max(0, Number(ms) || 0);
    if (value < 60000) return `${(value / 1000).toFixed(1)} s`;
    const minutes = Math.floor(value / 60000);
    const seconds = Math.round((value % 60000) / 1000);
    if (seconds === 60) return `${minutes + 1}:00`;
    return `${minutes}:${String(seconds).padStart(2, '0')}`;
  }

  function formatTrimTime(ms) {
    const value = Math.max(0, Number(ms) || 0);
    const minutes = Math.floor(value / 60000);
    const seconds = Math.floor((value % 60000) / 1000);
    const tenths = Math.floor((value % 1000) / 100);
    return `${minutes}:${String(seconds).padStart(2, '0')}.${tenths}`;
  }

  function formatBytes(bytes) {
    const value = Number(bytes) || 0;
    if (value < 1024) return `${Math.round(value)} B`;
    if (value < MB) return `${(value / 1024).toFixed(value < 10 * 1024 ? 1 : 0)} KB`;
    if (value < 1024 * MB) return `${(value / MB).toFixed(1)} MB`;
    const gb = value / GB;
    return `${gb >= 100 ? Math.round(gb) : gb.toFixed(1)} GB`;
  }

  function formatBytesShort(bytes) {
    const value = Number(bytes) || 0;
    if (value < GB) return `${(value / MB).toFixed(0)} MB`;
    return `${(value / GB).toFixed(2)} GB`;
  }

  function formatDate(ms) {
    const value = Number(ms) || 0;
    if (!value) return '—';
    const date = new Date(value);
    const now = new Date();
    const sameDay = date.getFullYear() === now.getFullYear() && date.getMonth() === now.getMonth() && date.getDate() === now.getDate();
    if (sameDay) return `Today, ${timeFmt.format(date)}`;
    if (date.getFullYear() === now.getFullYear()) return dateFmt.format(date);
    return dateYearFmt.format(date);
  }

  const PHASE_LABEL = { live: 'Live', starting: 'Starting', recovering: 'Reconnecting', error: 'Needs attention', off: 'Stopped' };
  const HEALTH_LABEL = { live: 'Stable', starting: 'Warming up', recovering: 'Recovering', error: 'Needs attention', off: 'Stopped' };

  function formatAccel(accel) {
    if (!accel) return 'Not set';
    return String(accel).split('+').map((part) => ({ Control: 'Ctrl', CommandOrControl: 'Ctrl', CmdOrCtrl: 'Ctrl', Super: 'Win', Command: 'Win', Option: 'Alt' }[part] || part)).join('+');
  }

  function isRunning(phase) { return phase === 'live' || phase === 'starting' || phase === 'recovering'; }

  function codecSummary(clip) {
    const codecRaw = String(clip.codec || '').toLowerCase();
    const codec = { h264: 'H.264', hevc: 'HEVC', av1: 'AV1' }[codecRaw] || codecRaw.toUpperCase() || '—';
    const encRaw = String(clip.encoder || '').toLowerCase();
    if (!encRaw || encRaw === codecRaw) return codec;
    const labels = {
      h264_nvenc: 'NVENC', hevc_nvenc: 'NVENC', av1_nvenc: 'NVENC', nvenc: 'NVENC',
      h264_amf: 'AMF', hevc_amf: 'AMF', av1_amf: 'AMF', amf: 'AMF',
      h264_qsv: 'Quick Sync', hevc_qsv: 'Quick Sync', av1_qsv: 'Quick Sync', qsv: 'Quick Sync',
      libx264: 'x264 · CPU', libx265: 'x265 · CPU', cpu: 'CPU',
    };
    return `${codec} · ${labels[encRaw] || clip.encoder}`;
  }

  function clipDisplayTitle(clip) {
    const title = String(clip.title || '');
    if (clip.source === 'edit' && /^Glint_/.test(title)) return 'Edited copy';
    if (/^Glint_trim_/.test(title) || (clip.source === 'trim' && /^Glint_/.test(title))) return 'Trimmed copy';
    if (/^Glint_\d{4}-\d{2}-\d{2}_\d{2}-\d{2}-\d{2}/.test(title)) return 'Instant replay';
    return title || clip.fileName || 'Clip';
  }

  function clipMetaLine(clip) {
    return `${formatDuration(clip.durationMs)} · ${formatBytes(clip.sizeBytes)} · ${formatDate(clip.createdAt)}`;
  }

  function bytesPerSecond(cfg = state.cfg) {
    return (cfg.bitrateMbps * 1e6) / 8 + (cfg.systemAudio || cfg.micEnabled ? 24000 : 0);
  }

  function estimateBufferBytes(cfg = state.cfg) {
    return Math.round(bytesPerSecond(cfg) * (Math.max(cfg.bufferSeconds, cfg.clipSeconds) + 8));
  }

  function audioLabelFor(cfg = state.cfg, status = state.status) {
    if (status && status.phase === 'live' && status.audio && status.audio !== 'Off' && status.audio !== '—') return status.audio;
    const sys = cfg.systemAudio, mic = cfg.micEnabled;
    if (sys && mic) return 'Desktop + mic';
    if (sys) return 'Desktop audio';
    if (mic) return 'Microphone';
    return 'No audio';
  }

  function setText(el, value) {
    if (!el) return;
    const text = value == null ? '' : String(value);
    if (el.textContent !== text) el.textContent = text;
  }

  function setHTML(el, html) {
    if (!el) return;
    if (el._glintHtml === html) return;
    el._glintHtml = html;
    el.innerHTML = html;
  }

  function setHidden(el, hidden) {
    if (!el) return;
    // Use the attribute: SVG elements do not reflect the `.hidden` property.
    if (hidden) { if (!el.hasAttribute('hidden')) el.setAttribute('hidden', ''); }
    else if (el.hasAttribute('hidden')) el.removeAttribute('hidden');
  }

  function setRange(input, value) {
    if (!input) return;
    const min = Number(input.min) || 0;
    const max = Number(input.max) || 100;
    const v = clamp(Number(value) || 0, min, max);
    input.value = String(v);
    const pct = max > min ? ((v - min) / (max - min)) * 100 : 0;
    input.style.setProperty('--fill', `${clamp(pct, 0, 100)}%`);
  }

  /* ---------- Toasts and chime ---------- */

  function toast(title, message, type = 'info', timeout) {
    const root = $('#toasts');
    if (!root) return;
    while (root.children.length >= 4) root.firstElementChild.remove();
    const iconName = type === 'success' ? 'check' : type === 'error' ? 'alert' : 'info';
    const el = document.createElement('div');
    el.className = `toast ${type}`;
    el.setAttribute('role', type === 'error' ? 'alert' : 'status');
    el.innerHTML = `<span class="toast-icon">${icon(iconName)}</span><div class="toast-copy"><strong></strong><p></p></div>`;
    $('strong', el).textContent = title;
    const p = $('p', el);
    if (message) p.textContent = message; else p.remove();
    root.appendChild(el);
    const remove = () => {
      if (!el.isConnected) return;
      el.classList.add('is-leaving');
      setTimeout(() => el.remove(), 220);
    };
    el.addEventListener('click', remove);
    const delay = timeout || (type === 'error' ? 6500 : 4200);
    setTimeout(remove, delay);
  }

  let audioCtx = null;
  function chime() {
    if (!state.cfg || !state.cfg.soundOnSave) return;
    try {
      const Ctx = window.AudioContext || window.webkitAudioContext;
      if (!Ctx) return;
      audioCtx = audioCtx || new Ctx();
      if (audioCtx.state === 'suspended') audioCtx.resume();
      const t = audioCtx.currentTime + 0.02;
      const master = audioCtx.createGain();
      master.gain.value = 0.055;
      master.connect(audioCtx.destination);
      [[659.25, 0, 0.22, 0.1], [987.77, 0.07, 0.3, 0.08]].forEach(([freq, offset, dur, peak]) => {
        const osc = audioCtx.createOscillator();
        const gain = audioCtx.createGain();
        osc.type = 'sine';
        osc.frequency.value = freq;
        gain.gain.setValueAtTime(0.0001, t + offset);
        gain.gain.exponentialRampToValueAtTime(peak, t + offset + 0.015);
        gain.gain.exponentialRampToValueAtTime(0.0001, t + offset + dur);
        osc.connect(gain);
        gain.connect(master);
        osc.start(t + offset);
        osc.stop(t + offset + dur + 0.03);
      });
    } catch (_) { /* The chime is optional. */ }
  }

  async function copyText(text) {
    try {
      if (navigator.clipboard && navigator.clipboard.writeText) {
        await navigator.clipboard.writeText(text);
        return true;
      }
    } catch (_) { /* fall through */ }
    try {
      const area = document.createElement('textarea');
      area.value = text;
      area.setAttribute('readonly', '');
      area.style.position = 'fixed';
      area.style.opacity = '0';
      document.body.appendChild(area);
      area.select();
      const ok = document.execCommand('copy');
      area.remove();
      return ok;
    } catch (_) { return false; }
  }

  /* ---------- Appearance and config rendering ---------- */

  function applyAppearance() {
    const app = $('#app');
    if (!app || !state.cfg) return;
    app.dataset.appearance = state.cfg.appearance;
    app.dataset.accent = state.cfg.accent;
    app.dataset.reduceMotion = state.cfg.reduceMotion ? 'true' : 'false';
    document.documentElement.dataset.appearance = state.cfg.appearance;
  }

  function softwareFor(codec) {
    return codec === 'h264' ? 'libx264' : codec === 'hevc' ? 'libx265' : null;
  }

  function encoderAvailable(kind, codec = state.cfg.codec) {
    if (kind === 'auto') return true;
    if (!state.tools) return true;
    const list = state.tools.encoders || [];
    if (kind === 'cpu') {
      const soft = softwareFor(codec);
      return !!soft && list.includes(soft);
    }
    return list.includes(`${codec}_${kind}`);
  }

  function hwName(kind) {
    return kind === 'nvenc' ? 'NVIDIA NVENC' : kind === 'amf' ? 'AMD AMF' : kind === 'qsv' ? 'Intel Quick Sync' : kind;
  }

  function renderDisplayOptions() {
    const select = $('#set-display');
    const displays = (state.system && state.system.displays) || [];
    const current = String(state.cfg.displayIndex);
    const options = displays.map((d) => `<option value="${esc(d.index)}">${esc(d.label)}</option>`);
    if (!options.length) options.push('<option value="0">Display 1</option>');
    if (!displays.some((d) => String(d.index) === current)) options.push(`<option value="${esc(current)}">Saved display (unavailable)</option>`);
    setHTML(select, options.join(''));
    select.value = current;
  }

  function renderDeviceInto(select, devices, currentId, emptyLabel) {
    const list = devices || [];
    const current = String(currentId || '');
    const options = [`<option value="">System default${list.length ? ` (${esc(list.find((d) => d.isDefault)?.name || list[0].name)})` : ''}</option>`];
    list.forEach((d) => options.push(`<option value="${esc(d.id)}">${esc(d.name)}${d.isDefault ? ' · default' : ''}</option>`));
    if (current && !list.some((d) => String(d.id) === current)) options.push(`<option value="${esc(current)}">Saved device (unavailable)</option>`);
    if (!list.length) options.push(`<option value="" disabled>${esc(emptyLabel)}</option>`);
    setHTML(select, options.join(''));
    select.value = current;
  }

  function renderDeviceSelects() {
    const audio = (state.system && state.system.audio) || { render: [], capture: [] };
    renderDeviceInto($('#set-render-device'), audio.render, state.cfg.systemAudioDevice, 'No playback devices found');
    renderDeviceInto($('#set-mic-device'), audio.capture, state.cfg.micDevice, 'No microphones found');
  }

  function renderEncoderOptions() {
    const select = $('#set-encoder');
    const cfg = state.cfg;
    for (const option of select.options) {
      if (option.value === 'auto') { option.disabled = false; continue; }
      const ok = encoderAvailable(option.value, cfg.codec);
      option.disabled = !ok;
      const label = { nvenc: 'NVIDIA NVENC', amf: 'AMD AMF', qsv: 'Intel Quick Sync', cpu: 'CPU encoding' }[option.value];
      option.textContent = ok ? label : `${label} · unavailable`;
    }
    select.value = cfg.encoder;
    const hw = ['nvenc', 'amf', 'qsv'].filter((kind) => encoderAvailable(kind, cfg.codec));
    let help;
    if (hw.length) {
      const names = hw.map(hwName);
      const list = names.length === 1 ? names[0] : names.length === 2 ? `${names[0]} and ${names[1]}` : `${names[0]}, ${names[1]}, and ${names[2]}`;
      help = `Auto finds ${list} for this codec and uses the fastest one that works. If it stops, Glint tries the next safe option, then CPU.`;
    } else if (encoderAvailable('cpu', cfg.codec)) {
      help = 'No hardware encoder was found for this codec. Auto uses CPU encoding, which is heavier on the processor but still saves clips.';
    } else {
      help = 'No working encoder was found for this codec. Choose H.264 or HEVC, or use Auto.';
    }
    setText($('#encoder-help'), help);
  }

  function renderHotkeyTexts() {
    if (!state.cfg) return;
    const target = state.hotkeyTarget;
    const saveBtn = $('#save-hotkey-button');
    const toggleBtn = $('#toggle-hotkey-button');
    const saveKbd = $('#save-hotkey-text');
    const toggleKbd = $('#toggle-hotkey-text');
    const saveEdit = $('.hotkey-edit', saveBtn);
    const toggleEdit = $('.hotkey-edit', toggleBtn);
    saveBtn.classList.toggle('is-recording', target === 'save');
    toggleBtn.classList.toggle('is-recording', target === 'toggle');
    setText(saveKbd, target === 'save' ? 'Press keys…' : formatAccel(state.cfg.saveHotkey));
    setText(toggleKbd, target === 'toggle' ? 'Press keys…' : (state.cfg.toggleHotkey ? formatAccel(state.cfg.toggleHotkey) : 'Not set'));
    setText(saveEdit, target === 'save' ? 'Esc to cancel' : 'Change');
    setText(toggleEdit, target === 'toggle' ? 'Esc to cancel' : 'Change');
    setHidden($('#toggle-hotkey-clear'), !state.cfg.toggleHotkey || target === 'toggle');
    setText($('#save-hotkey'), formatAccel(state.cfg.saveHotkey));
  }

  function renderClippingNote() {
    const cfg = state.cfg;
    const perClip = Math.round(bytesPerSecond(cfg) * cfg.clipSeconds);
    setText($('#clipping-estimate'), `${cfg.clipSeconds}-second clips at ${cfg.bitrateMbps} Mbps are about ${formatBytes(perClip)} each. Clips save in one to two seconds without stopping the buffer.`);
    const max = Math.min(cfg.bufferSeconds, 300);
    const quick = $('#quick-clip-range');
    quick.max = String(max);
    const quickValue = clamp(cfg.clipSeconds, 5, max);
    setRange(quick, quickValue);
    setText($('#quick-clip-value'), `${quickValue} s`);
    setText($('#quick-clip-note'), cfg.bufferSeconds > 300
      ? `Clips can be 5 s to 5:00. Your replay keeps ${formatClock(cfg.bufferSeconds)}.`
      : `Up to ${formatClock(cfg.bufferSeconds)} — your replay length in Settings.`);
    setHTML($('#replay-clip-seconds'), `${cfg.clipSeconds} seconds`);
  }

  function renderConfigUI() {
    const cfg = state.cfg;
    if (!cfg) return;
    applyAppearance();

    // Studio config-dependent pieces
    renderClippingNote();
    renderHotkeyTexts();

    // Capture
    renderDisplayOptions();
    $$('input[name="fps"]').forEach((radio) => { radio.checked = Number(radio.value) === Number(cfg.fps); });
    $('#set-codec').value = cfg.codec;
    renderEncoderOptions();
    $('#set-resolution').value = cfg.resolution;
    $('#set-backend').value = cfg.captureBackend;
    setRange($('#set-bitrate'), cfg.bitrateMbps);
    setText($('#set-bitrate-value'), `${cfg.bitrateMbps} Mbps`);
    $('#set-cursor').checked = !!cfg.drawCursor;
    const cfgEnc = cfg.encoder === 'cpu' ? 'CPU' : cfg.encoder === 'auto' ? 'Auto' : hwName(cfg.encoder);
    setText($('#capture-estimate'), `At ${cfg.bitrateMbps} Mbps and ${cfg.fps} fps, this replay uses about ${formatBytes(estimateBufferBytes(cfg))} of disk. Clips stay sharp because ${cfg.encoder === 'cpu' ? 'the CPU encodes them' : 'the encoder runs on your GPU'} and the ring overwrites old seconds.`);

    // Audio
    renderDeviceSelects();
    $('#set-system-audio').checked = !!cfg.systemAudio;
    $('#set-mic-enabled').checked = !!cfg.micEnabled;
    $('#set-app-mixer').checked = cfg.appMixer !== false;
    $('#set-render-device').disabled = !cfg.systemAudio;
    $('#set-system-gain').disabled = !cfg.systemAudio;
    $('#set-mic-device').disabled = !cfg.micEnabled;
    $('#set-mic-gain').disabled = !cfg.micEnabled;
    const sysPct = Math.round(cfg.systemAudioGain * 100);
    const micPct = Math.round(cfg.micGain * 100);
    setRange($('#set-system-gain'), sysPct);
    setText($('#set-system-gain-value'), `${sysPct}%`);
    setRange($('#set-mic-gain'), micPct);
    setText($('#set-mic-gain-value'), `${micPct}%`);
    const mix = [];
    if (cfg.systemAudio) mix.push(`desktop audio at ${sysPct}%`);
    if (cfg.micEnabled) mix.push(`microphone at ${micPct}%`);
    const tracksNote = cfg.appMixer !== false && mix.length ? ' Per-app tracks are on: clips also keep each app on its own track.' : '';
    setText($('#audio-live-note'), (mix.length ? `Current mix: ${mix.join(' and ')}.` : 'No audio will be recorded. Turn on desktop audio or the microphone above.') + tracksNote + ' Audio stays on this PC and is never uploaded.');

    // Clipping
    setRange($('#set-clip-seconds'), cfg.clipSeconds);
    setText($('#set-clip-seconds-value'), `${cfg.clipSeconds} s`);
    const bufferRange = $('#set-buffer-seconds');
    bufferRange.min = String(Math.min(600, Math.max(15, cfg.clipSeconds)));
    setRange(bufferRange, cfg.bufferSeconds);
    setText($('#set-buffer-seconds-value'), formatClock(cfg.bufferSeconds));
    $('#set-sound').checked = !!cfg.soundOnSave;
    $('#set-notify').checked = !!cfg.notifyOnSave;
    $('#set-open-folder').checked = !!cfg.openFolderAfterSave;

    // Storage
    setText($('#set-save-folder'), state.paths ? state.paths.clipsDir : 'Videos\\Glint');
    const folder = $('#set-save-folder');
    if (folder) folder.title = state.paths ? state.paths.clipsDir : '';
    $('#set-cap-enabled').checked = !!cfg.storageCapEnabled;
    const capInput = $('#set-cap-gb');
    if (document.activeElement !== capInput) capInput.value = String(cfg.storageCapGb);
    capInput.disabled = !cfg.storageCapEnabled;

    // Startup
    $('#set-auto-start').checked = !!cfg.autoStart;
    $('#set-start-minimized').checked = !!cfg.startMinimized;
    $('#set-start-buffer').checked = !!cfg.startBufferOnLaunch;
    $('#set-auto-recover').checked = !!cfg.autoRecover;

    // Appearance
    $$('input[name="appearance"]').forEach((radio) => { radio.checked = radio.value === cfg.appearance; });
    $$('input[name="accent"]').forEach((radio) => { radio.checked = radio.value === cfg.accent; });
    $('#set-reduce-motion').checked = !!cfg.reduceMotion;

    // Updates
    $$('input[name="channel"]').forEach((radio) => { radio.checked = radio.value === cfg.updateChannel; });
    $('#set-update-auto').checked = !!cfg.updateCheckOnLaunch;
    setText($('#update-current'), `v${state.version}`);

    renderReadyPanel();
    renderStorage();
    renderDebugInfo();
  }

  function renderReadyPanel() {
    const cfg = state.cfg;
    const ready = !!cfg.autoStart;
    const panel = $('#ready-panel');
    panel.classList.toggle('is-ready', ready);
    setHTML($('#ready-icon'), icon(ready ? 'shield' : 'clock'));
    setText($('#ready-title'), ready ? 'Always ready' : 'Make Glint always ready');
    setText($('#ready-text'), ready
      ? `Glint starts with Windows and waits in the tray${cfg.startMinimized ? ' without opening a window' : ''}. The last ${cfg.bufferSeconds} seconds are kept ready before you launch a game.`
      : 'Start it with Windows and keep it waiting in the tray, so the buffer is live before you launch a game.');
    setHidden($('#enable-always-ready'), ready);
  }

  function renderStorage() {
    const cfg = state.cfg;
    if (!cfg) return;
    const clips = state.library || [];
    const bytes = clips.reduce((sum, clip) => sum + (Number(clip.sizeBytes) || 0), 0);
    const count = clips.length;
    const disk = state.disk || {};
    const countLabel = `${count} clip${count === 1 ? '' : 's'} · ${formatBytes(bytes)}`;
    const freeText = disk.freeBytes ? `Free ${formatBytes(disk.freeBytes)} of ${formatBytes(disk.totalBytes)}` : '';
    const capBytes = cfg.storageCapEnabled ? cfg.storageCapGb * GB : 0;
    const pct = capBytes > 0 ? clamp((bytes / capBytes) * 100, 0, 100) : 0;

    setText($('#library-usage-text'), countLabel);
    setText($('#library-free-text'), freeText);
    const meter = $('#library-meter');
    meter.setAttribute('aria-valuenow', String(Math.round(pct)));
    $('#library-meter-fill').style.width = `${pct}%`;
    setText($('#library-cap-note'), capBytes > 0
      ? `Oldest unpinned clips are removed first when the library passes ${cfg.storageCapGb} GB. Pinned clips stay.`
      : 'No size limit is set. Glint keeps clips until you delete them.');

    setText($('#storage-usage-text'), countLabel);
    setText($('#storage-free-text'), freeText);
    const storageMeter = $('#storage-meter');
    storageMeter.setAttribute('aria-valuenow', String(Math.round(pct)));
    $('#storage-meter-fill').style.width = `${pct}%`;
    const bufferBytes = disk.bufferEstimateBytes || estimateBufferBytes(cfg);
    setText($('#storage-note'), `The replay buffer needs about ${formatBytes(bufferBytes)} of scratch space, separate from your library. It reuses the same few files and is cleared on exit.`);
  }

  function renderDebugInfo() {
    const tools = state.tools || {};
    const encoders = tools.encoders || [];
    const hw = [['nvenc', 'NVENC'], ['amf', 'AMF'], ['qsv', 'Quick Sync']].filter(([kind]) => ['h264', 'hevc', 'av1'].some((codec) => encoders.includes(`${codec}_${kind}`))).map(([, label]) => label);
    setText($('#adv-engine'), tools.found ? `${tools.version || 'FFmpeg'} · local` : 'FFmpeg not found · capture unavailable');
    setText($('#adv-encoders'), hw.length ? hw.join(' · ') : 'CPU only (x264 / x265)');
    setText($('#adv-capture'), tools.hasDdagrab ? 'Desktop Duplication + GDI fallback' : 'GDI only');
    setText($('#adv-data-dir'), state.paths ? state.paths.dataDir : '—');
  }

  /* ---------- Studio status rendering ---------- */

  function renderSaveButton(st) {
    const cfg = state.cfg;
    const phase = st ? st.phase : 'off';
    const live = phase === 'live';
    // A kept ring (after a failure or during a reconnect) can still be saved.
    const kept = !!(st && st.keptRing && (phase === 'recovering' || phase === 'error'));
    const canSave = live || kept;
    const saving = state.savingCount > 0 || state.saveBusy;
    const btn = $('#save-clip');
    const disabled = !canSave || saving;
    btn.disabled = disabled;
    btn.setAttribute('aria-busy', saving ? 'true' : 'false');
    setHTML($('.save-icon', btn), saving ? '<span class="spinner"></span>' : icon('save'));
    if (saving) {
      setText($('#save-main-label'), 'Saving your clip…');
      setText($('#save-sub-label'), 'Finishing the current second. Hang tight.');
    } else {
      const clipSize = Math.round(bytesPerSecond(cfg) * cfg.clipSeconds);
      setText($('#save-main-label'), `Save last ${cfg.clipSeconds} seconds`);
      if (live) {
        setText($('#save-sub-label'), `MP4 · about ${formatBytes(clipSize)} · saves in 1–2 s`);
      } else if (kept) {
        setText($('#save-main-label'), 'Recover previous footage');
        setText($('#save-sub-label'), 'Saves the last moment before capture stopped');
      } else {
        setText($('#save-sub-label'), phase === 'starting' || phase === 'recovering'
          ? 'Available as soon as the buffer is live'
          : 'Start the buffer to save clips');
      }
    }
    setText($('#save-hotkey'), formatAccel(cfg.saveHotkey));
  }

  function renderStatus(st) {
    if (!st || !state.cfg) return;
    const cfg = state.cfg;
    const phase = PHASE_LABEL[st.phase] ? st.phase : 'off';
    const live = phase === 'live';
    const running = isRunning(phase);
    const clipLabel = `${cfg.clipSeconds} seconds`;

    // Title bar and engine card
    const titleStatus = $('#title-status');
    titleStatus.dataset.phase = phase;
    setText($('#title-status-text'), phase === 'live' ? 'Live' : PHASE_LABEL[phase]);
    const engineDot = $('#engine-card-dot');
    engineDot.dataset.phase = phase;
    setText($('#engine-card-state'), phase === 'recovering' ? 'Reconnecting' : PHASE_LABEL[phase]);
    let engineDetail;
    if (live) engineDetail = st.encoder || 'Capture is running';
    else if (phase === 'starting') engineDetail = 'Opening the capture engine…';
    else if (phase === 'recovering') engineDetail = 'Trying the next safe option…';
    else if (phase === 'error') engineDetail = 'Could not keep the capture running';
    else engineDetail = 'Buffer is off. Start it when ready.';
    setText($('#engine-card-detail'), engineDetail);
    setText($('#engine-card-replay'), formatClock(live ? st.bufferAvailableSeconds : 0));
    const engineCard = $('#engine-card');
    engineCard.title = live ? `${st.encoder || 'Capture'} · ${st.capture || 'active'}` : engineDetail;

    // Page head
    const phaseText = {
      live: ['Buffer is live.', `You're covered. Press ${formatAccel(cfg.saveHotkey)} and the last ${clipLabel} are saved.`],
      starting: ['Buffer is starting.', 'Glint is opening your display and audio. This usually takes a few seconds.'],
      recovering: ['Reconnecting the buffer.', 'Glint is switching to the next safe capture option. Your settings are safe.'],
      error: ['Buffer needs attention.', 'Glint could not keep the capture running. Read the message below, then start the buffer again.'],
      off: ['Buffer is stopped.', `Nothing is recording yet. Start the buffer and Glint will keep the last ${formatClock(cfg.bufferSeconds)} ready to save.`],
    }[phase];
    setText($('#studio-title'), phaseText[0]);
    setText($('#studio-sub'), phaseText[1]);

    // Buffer toggle
    const toggle = $('#buffer-toggle');
    toggle.classList.toggle('btn-primary', !running);
    toggle.classList.toggle('btn-secondary', running);
    setText($('#buffer-toggle-label'), running ? 'Stop buffer' : 'Start buffer');
    const toggleIcon = $('#buffer-toggle-icon');
    toggleIcon.setAttribute('href', running ? '#i-stop' : '#i-play');

    // Replay panel
    const pill = $('#replay-status');
    pill.dataset.phase = phase;
    setText($('#replay-status-text'), phase === 'starting' ? 'Starting' : phase === 'live' ? 'Live' : phase === 'recovering' ? 'Reconnecting' : phase === 'error' ? 'Needs attention' : 'Stopped');
    setText($('#capture-meta-text'), (live || phase === 'starting' || phase === 'recovering') && st.encoder ? st.encoder : phase === 'error' ? 'Capture stopped' : 'Encoder idle');

    const pct = live ? clamp(Number(st.bufferFillPercent) || 0, 0, 100) : 0;
    const lensFill = $('#lens-fill');
    lensFill.style.strokeDasharray = '100';
    lensFill.style.strokeDashoffset = String(100 - pct);
    const lens = $('#lens');
    lens.setAttribute('aria-label', `Replay buffer fill: ${Math.round(pct)} percent`);
    setText($('#lens-time'), formatClock(live ? st.bufferAvailableSeconds : 0));
    setText($('#lens-label'), !live
      ? (phase === 'starting' ? 'warming up…' : phase === 'recovering' ? 'reconnecting…' : 'buffer stopped')
      : `of ${formatClock(cfg.bufferSeconds)} buffered`);

    const lead = {
      live: `The last <strong>${esc(clipLabel)}</strong> are ready to keep.`,
      starting: `Glint is getting the last <strong>${esc(clipLabel)}</strong> ready.`,
      recovering: `Glint is getting your replay buffer back. The last <strong>${esc(clipLabel)}</strong> will be ready shortly.`,
      error: `The buffer stopped before it could keep your last <strong>${esc(clipLabel)}</strong>.`,
      off: `Your last <strong>${esc(clipLabel)}</strong> will be ready to keep here.`,
    }[phase];
    setHTML($('#replay-lead'), lead);
    let detail;
    if (live) detail = `${st.detail || 'Capture is running.'} Clips stay local on your PC.`;
    else if (phase === 'starting') detail = `${st.detail || 'Glint is opening your display and audio.'} Nothing leaves this PC.`;
    else if (phase === 'recovering') detail = `${st.detail || 'Glint is trying the next safe capture option.'} It returns as soon as a safe option starts.`;
    else if (phase === 'error') detail = 'Glint could not keep a capture running. Open diagnostics for the exact reason, then start the buffer again.';
    else detail = 'Nothing is recording yet. Start the buffer and Glint keeps your last moments ready in memory and on disk.';
    setText($('#capture-detail'), detail);

    const display = ((state.system && state.system.displays) || []).find((d) => Number(d.index) === Number(cfg.displayIndex));
    setText($('#fact-display'), display ? display.label.split(' · ')[0] : `Display ${cfg.displayIndex + 1}`);
    setText($('#fact-fps'), `${cfg.fps} fps`);
    setText($('#fact-audio'), audioLabelFor(cfg, st));

    renderSaveButton(st);

    const errorPanel = $('#capture-error');
    const showError = phase === 'error' || (phase === 'recovering' && !!st.lastError);
    setHidden(errorPanel, !showError);
    if (showError) {
      setText($('#capture-error-title'), phase === 'error' ? 'The capture engine needs attention.' : 'The buffer is recovering.');
      setText($('#capture-error-text'), st.lastError || 'The last capture stopped unexpectedly.');
      setText($('#capture-error-action'), phase === 'error' ? 'Open diagnostics' : 'See details');
    }

    // Health panel
    const healthTag = $('#health-tag');
    healthTag.dataset.state = phase;
    setText(healthTag, HEALTH_LABEL[phase]);
    setText($('#metric-fps'), live && st.fps > 0 ? (Math.round(st.fps * 10) / 10).toFixed(1).replace(/\.0$/, '') : '—');
    setText($('#metric-bitrate'), live && st.bitrateMbps > 0 ? Number(st.bitrateMbps).toFixed(1) : '—');
    setText($('#metric-dropped'), live ? Math.round(Number(st.droppedFrames) || 0).toLocaleString() : '—');
    const appMb = Number(st.appMemoryMb) || 0;
    const engineMb = Number(st.engineMemoryMb) || 0;
    const totalMb = appMb + engineMb;
    setText($('#metric-memory'), totalMb > 0 ? String(Math.round(totalMb)) : '—');
    const memoryCell = $('#metric-memory').closest('div');
    if (memoryCell) memoryCell.title = totalMb > 0 ? `Glint ${appMb.toFixed(0)} MB + capture engine ${engineMb.toFixed(0)} MB` : 'Measured after the app starts';
    setText($('#metric-restarts'), String(Math.round(Number(st.restarts) || 0)));
    let metricCapture;
    if (live) metricCapture = `${st.capture || 'Capture active'} · ${Math.round(Number(st.fps) || 0)} fps · ${st.audio && st.audio !== 'Off' ? st.audio : 'no audio'}`;
    else if (phase === 'starting' || phase === 'recovering') metricCapture = st.detail || 'Waiting for the first frames…';
    else if (phase === 'error') metricCapture = 'Capture stopped. Start the buffer to try again.';
    else metricCapture = 'No capture running';
    const metricCaptureEl = $('#metric-capture');
    setText(metricCaptureEl, metricCapture);
    metricCaptureEl.title = metricCapture;

    // Empty library action
    setHidden($('#empty-start-buffer'), running || state.library.length > 0);
  }

  /* ---------- Library rendering ---------- */

  function sortClips(clips, mode) {
    const list = clips.slice();
    if (mode === 'oldest') list.sort((a, b) => a.createdAt - b.createdAt);
    else if (mode === 'largest') list.sort((a, b) => b.sizeBytes - a.sizeBytes);
    else if (mode === 'longest') list.sort((a, b) => b.durationMs - a.durationMs);
    else list.sort((a, b) => b.createdAt - a.createdAt);
    return list;
  }

  function clipMatches(clip, query) {
    if (!query) return true;
    const haystack = [
      clipDisplayTitle(clip), clip.fileName, clip.title, formatDate(clip.createdAt), `${clip.width} × ${clip.height}`, `${clip.width}x${clip.height}`,
      clip.codec, clip.source === 'edit' ? 'edited copy' : clip.source === 'trim' ? 'trimmed copy' : 'instant replay',
      clip.stems && clip.stems.length ? `app tracks mixer ${clip.stems.map((stem) => stem.name).join(' ')}` : '',
    ].join(' ').toLowerCase();
    return query.split(/\s+/).filter(Boolean).every((part) => haystack.includes(part));
  }

  function thumbFallbackHTML(label) {
    return `<span class="clip-thumb-fallback"><img src="assets/logo.svg" alt=""><span>${esc(label)}</span></span>`;
  }

  function clipCardHTML(clip) {
    const title = clipDisplayTitle(clip);
    const thumb = clip.thumbnail
      ? `<img class="clip-thumb-img" src="${esc(mediaUrl(clip.thumbnail))}" alt="" loading="lazy" draggable="false">`
      : thumbFallbackHTML('Clip saved');
    const trackCount = Array.isArray(clip.stems) ? clip.stems.length : 0;
    const tracksMeta = trackCount ? `<span class="sep">·</span><span>${trackCount} app track${trackCount === 1 ? '' : 's'}</span>` : '';
    return `<div class="clip-card" data-clip-id="${esc(clip.id)}">
      <button class="clip-card-main" type="button" data-clip-id="${esc(clip.id)}" aria-label="Open ${esc(title)}. ${esc(clipMetaLine(clip))}">
        <span class="clip-thumb">${thumb}<span class="duration-chip">${esc(formatDuration(clip.durationMs))}</span>${clip.pinned ? `<span class="pin-chip">${icon('pin')}Pinned</span>` : ''}</span>
        <span class="clip-body">
          <span class="clip-title">${esc(title)}</span>
          <span class="clip-meta"><span>${esc(formatDate(clip.createdAt))}</span><span class="sep">·</span><span>${esc(formatDuration(clip.durationMs))}</span><span class="sep">·</span><span>${esc(formatBytes(clip.sizeBytes))}</span>${tracksMeta}</span>
        </span>
      </button>
      <button class="clip-card-menu-btn" type="button" data-clip-menu="${esc(clip.id)}" aria-label="More actions for ${esc(title)}" aria-haspopup="menu" aria-expanded="false" title="More actions">${icon('more')}</button>
    </div>`;
  }

  function recentEmptyHTML() {
    const key = esc(formatAccel(state.cfg.saveHotkey));
    return `<div class="recent-empty">
      <span class="recent-empty-icon" aria-hidden="true">${icon('studio')}</span>
      <div class="recent-empty-copy"><h3>No clips yet.</h3><p>Your saved moments land here. Press ${key} when something worth keeping happens.</p></div>
      <button class="link-btn" type="button" data-route="library">Open library ${icon('arrow-right')}</button>
    </div>`;
  }

  function renderLibrary() {
    if (!state.cfg) return;
    closeCardMenu();
    const total = state.library.length;
    const librarySub = $('#library-sub');
    const navCount = $('#nav-count');
    setHidden(navCount, total === 0);
    setText(navCount, total > 99 ? '99+' : String(total));

    const query = state.search.trim().toLowerCase();
    const filtered = sortClips(state.library.filter((clip) => clipMatches(clip, query)), state.sort);
    const grid = $('#clip-grid');
    const empty = $('#library-empty');
    const noResults = $('#library-no-results');

    if (total === 0) {
      setHidden(empty, false);
      setHidden(noResults, true);
      setHidden(grid, true);
      grid.innerHTML = '';
      setText($('#empty-text'), `Press ${formatAccel(state.cfg.saveHotkey)} after a good moment. Glint keeps the last ${state.cfg.clipSeconds} seconds and saves them as an MP4 in your clips folder.`);
      const clipBytes = state.library.reduce((sum, clip) => sum + (Number(clip.sizeBytes) || 0), 0);
      setText(librarySub, 'Every clip stays on this PC. Pin the ones you want to keep forever.');
    } else {
      setHidden(empty, true);
      const bytes = state.library.reduce((sum, clip) => sum + (Number(clip.sizeBytes) || 0), 0);
      setText(librarySub, `${total} clip${total === 1 ? '' : 's'} · ${formatBytes(bytes)} on this PC. Pin the ones you want to keep.`);
      if (filtered.length === 0) {
        setHidden(noResults, false);
        setHidden(grid, true);
        grid.innerHTML = '';
      } else {
        setHidden(noResults, true);
        setHidden(grid, false);
        setHTML(grid, filtered.map(clipCardHTML).join(''));
      }
    }

    const recent = sortClips(state.library, 'newest').slice(0, 3);
    setHTML($('#recent-list'), recent.length ? recent.map(clipCardHTML).join('') : recentEmptyHTML());

    renderStorage();
    renderStatus(state.status);
  }

  function applyLibrary(lib) {
    state.library = Array.isArray(lib) ? lib : (lib && lib.clips) || [];
    renderLibrary();
    refreshViewerChrome();
    refreshDisk();
  }

  function upsertClip(clip) {
    const index = state.library.findIndex((item) => item.id === clip.id);
    if (index >= 0) state.library.splice(index, 1, clip);
    else state.library.unshift(clip);
    renderLibrary();
  }

  /* ---------- Card actions menu ---------- */

  function closeCardMenu(refocus) {
    const menu = $('#clip-menu');
    if (!menu || menu.hidden) return;
    menu.hidden = true;
    const anchor = state.cardMenuAnchor;
    if (anchor) anchor.setAttribute('aria-expanded', 'false');
    if (refocus && anchor && anchor.isConnected) { try { anchor.focus({ preventScroll: true }); } catch (_) { /* ignore */ } }
    state.cardMenuId = null;
    state.cardMenuAnchor = null;
  }

  function openCardMenu(id, anchor) {
    const clip = state.library.find((item) => item.id === id);
    const menu = $('#clip-menu');
    if (!clip || !menu || !anchor) return;
    if (state.cardMenuId === id && !menu.hidden) { closeCardMenu(true); return; }
    if (state.cardMenuAnchor) state.cardMenuAnchor.setAttribute('aria-expanded', 'false');
    state.cardMenuId = id;
    state.cardMenuAnchor = anchor;
    anchor.setAttribute('aria-expanded', 'true');
    setText($('#clip-menu-pin-label'), clip.pinned ? 'Unpin clip' : 'Pin clip');
    menu.hidden = false;
    const rect = anchor.getBoundingClientRect();
    const box = menu.getBoundingClientRect();
    const left = clamp(rect.right - box.width, 8, Math.max(8, window.innerWidth - box.width - 8));
    let top = rect.bottom + 6;
    if (top + box.height > window.innerHeight - 8) top = Math.max(8, rect.top - box.height - 6);
    menu.style.left = `${Math.round(left)}px`;
    menu.style.top = `${Math.round(top)}px`;
    const first = $('.clip-menu-item', menu);
    if (first) first.focus({ preventScroll: true });
  }

  async function runCardAction(action) {
    const clip = state.library.find((item) => item.id === state.cardMenuId);
    if (!clip) { closeCardMenu(); return; }
    const id = clip.id;
    closeCardMenu();
    if (action === 'edit') openClipDialog(id);
    else if (action === 'pin') await setClipPinned(id, !clip.pinned);
    else if (action === 'rename') openRenameDialog(id);
    else if (action === 'copy') await copyClipPath(clip);
    else if (action === 'reveal') await revealClip(clip);
    else if (action === 'delete') await deleteClipById(id);
  }

  async function setClipPinned(id, next) {
    try {
      const lib = await invoke('set_pinned', { id, pinned: next });
      applyLibrary(lib);
      refreshViewerChrome();
      toast(next ? 'Clip pinned' : 'Clip unpinned', next ? 'Glint will never remove this clip automatically.' : 'The storage limit can remove this clip when it needs space.', 'info');
    } catch (error) { toast('Could not change the pin', errorMessage(error), 'error'); }
  }

  async function copyClipPath(clip) {
    const ok = await copyText(clip.path);
    if (!ok) { toast('Could not copy the path', 'Select the clip in File Explorer to copy it there.', 'error'); return false; }
    toast('Path copied', `${clip.fileName} is on your clipboard.`, 'info');
    return true;
  }

  async function revealClip(clip) {
    if (!IS_TAURI) { toast('Browser preview', 'The real app opens File Explorer here.', 'info'); return; }
    try { await invoke('reveal_clip', { id: clip.id }); }
    catch (error) { toast('Could not open the folder', errorMessage(error), 'error'); }
  }

  async function deleteClipById(id) {
    const clip = state.library.find((item) => item.id === id);
    if (!clip) return;
    const ok = await confirmAction({
      title: 'Delete this clip?',
      text: `"${clip.fileName}" will be removed from disk and from your library. This cannot be undone.`,
      okLabel: 'Delete clip',
      danger: true,
    });
    if (!ok) return;
    try {
      const lib = await invoke('delete_clip', { id });
      if (state.selectedClipId === id) { state.selectedClipId = null; closeClipDialog(); }
      applyLibrary(lib);
      toast('Clip deleted', `${clip.fileName} was removed from your library.`, 'info');
    } catch (error) { toast('Clip not deleted', errorMessage(error), 'error'); }
  }

  /* ---------- Events ---------- */

  function onClipSaving() {
    state.savingCount += 1;
    state.saveBusy = false;
    if (state.status) renderSaveButton(state.status);
  }

  function onClipSaved(clip) {
    state.savingCount = Math.max(0, state.savingCount - 1);
    state.saveBusy = false;
    if (!clip) { renderLibrary(); return; }
    upsertClip(clip);
    refreshViewerChrome();
    refreshDisk();
    toast('Clip saved', `${clipDisplayTitle(clip)} · ${formatLongDuration(clip.durationMs)} · ${formatBytes(clip.sizeBytes)}. Ready in your library.`, 'success');
    chime();
  }

  function onClipFailed(payload) {
    state.savingCount = Math.max(0, state.savingCount - 1);
    state.saveBusy = false;
    state.lastClipFailureAt = Date.now();
    const message = (payload && (payload.error || payload.message)) || 'Glint could not save the clip. Try again.';
    toast('Clip not saved', message, 'error');
    if (state.status) renderSaveButton(state.status);
  }

  function onConfigChanged(cfg) {
    if (!cfg) return;
    const previousChannel = state.cfg && state.cfg.updateChannel;
    state.cfg = cfg;
    renderConfigUI();
    if (state.status) renderStatus(state.status);
    renderLibrary();
    if (cfg.updateChannel !== previousChannel) {
      // Settings can change the channel without the radio handler (for example
      // Restore defaults). Invalidate any check for the old channel first.
      state.updateRequest += 1;
      if (!installInFlight(state.updateUi)) {
        state.latestUpdate = null;
        state.updateUi = { checking: false, error: null, progress: null, installing: false };
      }
      if (state.route === 'updates') renderUpdates();
      refreshDisk();
      if (state.booted && !state.updateChannelBusy && !installInFlight(state.updateUi)) checkUpdates(false);
      return;
    }
    if (state.route === 'updates') renderUpdates();
    refreshDisk();
  }

  function onUpdateProgress(payload) {
    const ui = state.updateUi;
    if (!payload) return;
    ui.progress = payload;
    if (payload.phase === 'error') {
      ui.installing = false;
      renderUpdates();
      toast('Update not installed', payload.message || 'The update did not finish. Try again, or download it from GitHub Releases.', 'error');
      return;
    }
    if (payload.phase === 'installing') ui.installing = true;
    renderUpdates();
  }

  async function registerEvents() {
    const handlers = {
      'clip-saving': onClipSaving,
      'clip-saved': (payload) => onClipSaved(payload),
      'clip-failed': (payload) => onClipFailed(payload),
      'library-changed': (payload) => applyLibrary(payload),
      'config-changed': (payload) => onConfigChanged(payload),
      'update-progress': (payload) => onUpdateProgress(payload),
    };
    for (const [event, handler] of Object.entries(handlers)) {
      try {
        await listen(event, (message) => {
          try { handler(message.payload); } catch (error) { console.error(`Glint event "${event}" failed`, error); }
        });
      } catch (error) { console.error(`Could not listen for "${event}"`, error); }
    }
  }

  /* ---------- Status and disk polling ---------- */

  async function refreshStatus() {
    if (state.statusInFlight || !state.booted) return;
    state.statusInFlight = true;
    try {
      const st = await invoke('get_status');
      if (st) {
        state.status = st;
        renderStatus(st);
      }
    } catch (_) { /* Keep the last known state; the next poll retries. */ }
    finally { state.statusInFlight = false; }
  }

  async function refreshDisk() {
    if (state.diskInFlight) return;
    state.diskInFlight = true;
    try {
      const disk = await invoke('get_disk_info');
      if (disk) { state.disk = disk; renderStorage(); }
    } catch (_) { /* Non-critical. */ }
    finally { state.diskInFlight = false; }
  }

  async function refreshSystem() {
    try {
      const system = await invoke('refresh_system');
      if (system) {
        state.system = system;
        if (state.cfg) { renderDisplayOptions(); renderDeviceSelects(); }
        if (state.status) renderStatus(state.status);
      }
    } catch (_) { /* Keep the cached device list. */ }
  }

  /* ---------- Config commits ---------- */

  async function commitConfig(partial, opts = {}) {
    if (!state.cfg) return null;
    const previous = state.cfg;
    const next = { ...state.cfg, ...partial };
    try {
      const saved = await invoke('save_config', { new: next });
      if (saved) {
        state.cfg = saved;
        renderConfigUI();
        if (state.status) renderStatus(state.status);
        renderLibrary();
        if (state.route === 'updates') renderUpdates();
        refreshDisk();
        if (opts.success) toast('Setting saved', opts.success, 'success');
      }
      return saved || null;
    } catch (error) {
      state.cfg = previous;
      renderConfigUI();
      if (state.status) renderStatus(state.status);
      renderLibrary();
      const message = errorMessage(error);
      toast(opts.errorTitle || 'Setting not saved', message, 'error');
      return null;
    }
  }

  /* ---------- Studio actions ---------- */

  async function triggerSave() {
    const st = state.status;
    const canSave = !!st && (st.phase === 'live' || (st.keptRing && (st.phase === 'recovering' || st.phase === 'error')));
    if (!canSave) {
      if (st && st.phase !== 'starting' && st.phase !== 'recovering') {
        toast('The buffer is not running', 'Start the buffer first, then save your clip.', 'info');
      }
      return;
    }
    if (state.saveBusy || state.savingCount > 0) return;
    state.saveBusy = true;
    state.lastClipFailureAt = 0;
    renderSaveButton(state.status);
    try {
      await invoke('save_clip', { seconds: null, recover: st.phase !== 'live' });
    } catch (error) {
      if (Date.now() - state.lastClipFailureAt > 1500) {
        state.lastClipFailureAt = Date.now();
        toast('Clip not saved', errorMessage(error), 'error');
      }
    } finally {
      state.saveBusy = false;
      await refreshStatus();
      if (state.savingCount === 0 && state.status) renderSaveButton(state.status);
    }
  }

  async function toggleBuffer() {
    if (!state.status) return;
    const running = isRunning(state.status.phase);
    try {
      await invoke(running ? 'stop_buffer' : 'start_buffer');
      await refreshStatus();
    } catch (error) {
      toast(running ? 'Could not stop the buffer' : 'Could not start the buffer', errorMessage(error), 'error');
    }
  }

  async function enableAlwaysReady() {
    const saved = await commitConfig({ autoStart: true, startMinimized: true }, { errorTitle: 'Could not enable Windows startup' });
    if (saved) {
      $('#set-start-minimized').checked = !!saved.startMinimized;
      toast('Always ready', 'Glint will start hidden in the tray when Windows starts.', 'success');
    }
  }

  /* ---------- Routing ---------- */

  function go(route, options = {}) {
    const valid = ['studio', 'library', 'settings', 'updates'];
    const next = valid.includes(route) ? route : 'studio';
    state.route = next;
    $$('.nav-item').forEach((item) => {
      const active = item.dataset.route === next;
      item.classList.toggle('is-active', active);
      if (active) item.setAttribute('aria-current', 'page'); else item.removeAttribute('aria-current');
    });
    $$('.page').forEach((page) => setHidden(page, page.dataset.page !== next));
    const content = $('#content');
    if (content) content.scrollTop = 0;
    if (next === 'settings') {
      switchSettingsTab(options.tab || state.settingsTab);
      refreshSystem();
    } else if (next === 'library') {
      refreshDisk();
    } else if (next === 'updates') {
      renderUpdates();
    } else if (next === 'studio') {
      refreshStatus();
    }
  }

  function switchSettingsTab(tab) {
    const valid = $$('.settings-tab').map((btn) => btn.dataset.settings);
    const next = valid.includes(tab) ? tab : 'capture';
    state.settingsTab = next;
    $$('.settings-tab').forEach((btn) => {
      const active = btn.dataset.settings === next;
      btn.classList.toggle('is-active', active);
      if (active) btn.setAttribute('aria-current', 'true'); else btn.removeAttribute('aria-current');
    });
    $$('.settings-panel').forEach((panel) => {
      const active = panel.dataset.settingsPanel === next;
      panel.classList.toggle('is-active', active);
      setHidden(panel, !active);
    });
    const content = $('#content');
    if (content) content.scrollTop = 0;
    if (next === 'advanced') loadDiagnostics();
  }

  /* ---------- Hotkey recording ---------- */

  const KEY_NAMES = { ' ': 'Space', Enter: 'Enter', Tab: 'Tab' };

  function accelFromEvent(event) {
    const mods = [];
    if (event.ctrlKey) mods.push('Control');
    if (event.altKey) mods.push('Alt');
    if (event.shiftKey) mods.push('Shift');
    if (event.metaKey) mods.push('Super');
    let base = null;
    if (/^Key[A-Z]$/.test(event.code)) base = event.code.slice(3);
    else if (/^Digit[0-9]$/.test(event.code)) base = event.code.slice(5);
    else if (/^F([1-9]|1[0-9]|2[0-4])$/.test(event.key)) base = event.key;
    else if (KEY_NAMES[event.key]) base = KEY_NAMES[event.key];
    return { mods, base };
  }

  function endHotkeyRecording() {
    state.hotkeyTarget = null;
    clearTimeout(state.hotkeyHintTimer);
    renderHotkeyTexts();
  }

  function startHotkeyRecording(target) {
    if (state.hotkeyTarget === target) { endHotkeyRecording(); return; }
    state.hotkeyTarget = target;
    renderHotkeyTexts();
    const kbd = target === 'save' ? $('#save-hotkey-text') : $('#toggle-hotkey-text');
    if (kbd) kbd.focus();
  }

  async function saveHotkey(target, accel) {
    clearTimeout(state.hotkeyHintTimer);
    state.hotkeyTarget = null;
    renderHotkeyTexts();
    const partial = target === 'save' ? { saveHotkey: accel } : { toggleHotkey: accel };
    const saved = await commitConfig(partial, { errorTitle: 'Could not bind that shortcut' });
    if (saved) {
      const label = target === 'save' ? 'Save clip shortcut' : 'Start / stop shortcut';
      toast('Shortcut updated', accel ? `${label} is now ${formatAccel(accel)}.` : `${label} is cleared.`, 'success');
    }
  }

  function handleHotkeyKeydown(event) {
    const target = state.hotkeyTarget;
    if (target) {
      event.preventDefault();
      event.stopPropagation();
      if (event.key === 'Escape') { endHotkeyRecording(); return; }
      if (event.key === 'Backspace' && target === 'toggle' && !event.ctrlKey && !event.altKey && !event.shiftKey && !event.metaKey) {
        saveHotkey('toggle', '');
        return;
      }
      const { mods, base } = accelFromEvent(event);
      const kbd = target === 'save' ? $('#save-hotkey-text') : $('#toggle-hotkey-text');
      if (!base) {
        if (kbd) kbd.textContent = mods.length ? `${mods.map((m) => ({ Control: 'Ctrl', Super: 'Win' }[m] || m)).join('+')}+…` : 'Press keys…';
        return;
      }
      const isFunctionKey = /^F\d+$/.test(base);
      const safeBase = ['Space', 'Enter', 'Tab'].includes(base);
      if (!mods.length && !isFunctionKey) {
        if (kbd) kbd.textContent = 'Need Ctrl, Alt, or Shift';
        return;
      }
      if (safeBase && !mods.length) {
        if (kbd) kbd.textContent = 'Need a modifier';
        return;
      }
      saveHotkey(target, [...mods, base].join('+'));
      return;
    }
    const clipDialog = $('#clip-dialog');
    if (clipDialog && clipDialog.open && !state.edit.busy && !event.ctrlKey && !event.altKey && !event.metaKey && !$('#confirm-dialog').open && !$('#rename-dialog').open) {
      const el = event.target;
      const typing = el && (el.tagName === 'TEXTAREA' || el.tagName === 'SELECT' || (el.tagName === 'INPUT' && !['radio', 'checkbox', 'range'].includes(el.type)));
      const key = String(event.key || '').toLowerCase();
      if (!typing && (key === 'i' || key === 'o')) {
        event.preventDefault();
        setEditBound(key === 'i' ? 'start' : 'end');
        return;
      }
      if (!typing && key === 's') {
        event.preventDefault();
        splitPieceAtPlayhead();
        return;
      }
    }
    if (!IS_TAURI) {
      const typing = event.target && /^(INPUT|TEXTAREA|SELECT)$/.test(event.target.tagName);
      if (typing) return;
      if (event.key === 'F8' && $('#clip-dialog').open === false && !$('#confirm-dialog').open && !$('#rename-dialog').open) {
        event.preventDefault();
        triggerSave();
      }
    }
  }

  /* ---------- Clip viewer ---------- */

  function selectedClip() {
    return state.library.find((clip) => clip.id === state.selectedClipId) || null;
  }

  function updateClipDialogHeader(clip) {
    setText($('#clip-dialog-title'), clipDisplayTitle(clip));
    setText($('#clip-dialog-meta'), `${clip.fileName} · ${formatDate(clip.createdAt)}`);
    $('#clip-dialog').setAttribute('aria-label', clipDisplayTitle(clip));
  }

  function refreshViewerChrome() {
    const dialog = $('#clip-dialog');
    if (!dialog.open) return;
    const clip = selectedClip();
    if (!clip) { closeClipDialog(); return; }
    updateClipDialogHeader(clip);
    setText($('#clip-fact-duration'), formatLongDuration(clip.durationMs));
    setText($('#clip-fact-size'), formatBytes(clip.sizeBytes));
    setText($('#clip-fact-resolution'), clip.width && clip.height ? `${clip.width} × ${clip.height}` : '—');
    setText($('#clip-fact-fps'), clip.fps ? `${Math.round(Number(clip.fps))} fps` : '—');
    setText($('#clip-fact-codec'), codecSummary(clip));
    setText($('#clip-fact-saved'), formatDate(clip.createdAt));
    const pin = $('#clip-pin');
    pin.setAttribute('aria-pressed', clip.pinned ? 'true' : 'false');
    setText($('#clip-pin-label'), clip.pinned ? 'Unpin clip' : 'Pin clip');
    updateClipDialogHeader(clip);
  }

  function openClipDialog(id) {
    const clip = state.library.find((item) => item.id === id);
    if (!clip) return;
    state.selectedClipId = id;
    const dialog = $('#clip-dialog');
    const video = $('#clip-video');
    const fallback = $('#player-fallback');

    updateClipDialogHeader(clip);
    setText($('#clip-fact-duration'), formatLongDuration(clip.durationMs));
    setText($('#clip-fact-size'), formatBytes(clip.sizeBytes));
    setText($('#clip-fact-resolution'), clip.width && clip.height ? `${clip.width} × ${clip.height}` : '—');
    setText($('#clip-fact-fps'), clip.fps ? `${Math.round(Number(clip.fps))} fps` : '—');
    setText($('#clip-fact-codec'), codecSummary(clip));
    setText($('#clip-fact-saved'), formatDate(clip.createdAt));

    if (IS_TAURI) {
      setHidden(fallback, true);
      video.hidden = false;
      video.src = mediaUrl(clip.path);
      video.load();
    } else {
      video.pause();
      video.removeAttribute('src');
      video.load();
      video.hidden = true;
      setHidden(fallback, false);
    }
    setText($('#player-fallback-text'), IS_TAURI
      ? 'This preview cannot play in the current view, but the file is safe in your clips folder.'
      : 'Browser preview: in Glint for Windows this clip plays here. The real app uses your local MP4 file.');
    $('#player-fallback-reveal').textContent = IS_TAURI ? 'Show in folder' : 'Mock preview';

    // Editor state for this clip
    const duration = Math.max(1, Number(clip.durationMs) || 1000);
    if (state.edit.timer) clearInterval(state.edit.timer);
    teardownStemAudio();
    const stems = Array.isArray(clip.stems)
      ? clip.stems.map((stem) => ({ track: Number(stem.track) || 0, name: String(stem.name || `Track ${stem.track}`), path: '' }))
      : [];
    const tracks = {};
    const lastGains = {};
    for (const stem of stems) { tracks[stem.track] = 1; lastGains[stem.track] = 1; }
    state.edit = {
      clipId: clip.id, duration, busy: false,
      aspect: 'original', speed: 1, muted: false, look: 'original',
      volume: 1, left: 1, right: 1,
      previewTime: 0, playing: false, timer: 0, playPieceId: 1, mockAt: 0,
      width: Number(clip.width) || 0, height: Number(clip.height) || 0,
      pieces: [{ id: 1, start: 0, end: duration }], selectedPiece: 1, pieceSeq: 1,
      bleeps: [], bleepSeq: 0,
      stems, tracks, lastGains, stemToken: 0,
    };
    renderTrackRows();
    if (stems.length && IS_TAURI) loadStemPreviews(clip.id);

    // Reset copy feedback
    const copyLabel = $('#clip-copy-label');
    copyLabel.textContent = 'Copy path';
    $('#clip-copy')._copiedTimer && clearTimeout($('#clip-copy')._copiedTimer);
    setText($('#clip-pin-label'), clip.pinned ? 'Unpin clip' : 'Pin clip');
    $('#clip-pin').setAttribute('aria-pressed', clip.pinned ? 'true' : 'false');

    dialog.showModal();
    refreshEditor();
    requestAnimationFrame(fitPreviewFrame);
    $('#clip-dialog-close').focus();
  }

  function closeClipDialog() {
    const dialog = $('#clip-dialog');
    if (!dialog.open) return;
    if (state.edit.busy) { toast('Saving the edited copy', 'Wait for the copy to finish before closing.', 'info'); return; }
    dialog.close();
  }

  /* ---------- Clip editor ---------- */

  const EDIT_LOOK_CSS = {
    original: 'none',
    vivid: 'saturate(1.25) contrast(1.06)',
    // Warm and cool use the same channel gains as look_filter in clips.rs.
    warm: 'url(#look-warm)',
    cool: 'url(#look-cool)',
    mono: 'grayscale(1) contrast(1.05)',
  };
  const EDIT_LOOK_LABELS = { original: 'Original', vivid: 'Vivid', warm: 'Warm', cool: 'Cool', mono: 'Mono' };
  const EDIT_ASPECT_RATIOS = { '16:9': 16 / 9, '1:1': 1, '9:16': 9 / 16, '4:5': 4 / 5 };
  const EDIT_MIN_RANGE_MS = 500;
  const EDIT_MIN_PIECE_MS = 100;
  const EDIT_MAX_PIECES = 32;
  const EDIT_MAX_BLEEPS = 16;
  const editorAudio = { ctx: null, gainL: null, gainR: null, bleepGain: null, failed: false };
  const stemAudio = { ctx: null, gains: {}, osc: null, bleepGain: null, failed: false };

  // Output gains for the preview. These match the pan filter in clips.rs.
  function editorGains() {
    const edit = state.edit;
    const master = clamp(Number(edit.volume) || 0, 0, 2);
    return [
      master * clamp(Number(edit.left) || 0, 0, 2),
      master * clamp(Number(edit.right) || 0, 0, 2),
    ];
  }

  function isStemEdit() {
    return Array.isArray(state.edit.stems) && state.edit.stems.length > 0;
  }

  function stemGainValue(track) {
    const gain = Number(state.edit.tracks[track]);
    return Number.isFinite(gain) ? clamp(gain, 0, 2) : 1;
  }

  function stemAudios() {
    return $$('#stem-audios audio[data-track]');
  }

  // Routes the preview through Web Audio so the left and right trims (and the
  // bleep tone) are audible. Built on play (a user click), which lets the
  // audio context run.
  function ensureEditorAudio() {
    if (editorAudio.ctx || editorAudio.failed || !IS_TAURI) return editorAudio.ctx;
    const AudioCtor = window.AudioContext || window.webkitAudioContext;
    if (!AudioCtor) { editorAudio.failed = true; return null; }
    try {
      const video = $('#clip-video');
      const ctx = new AudioCtor();
      const source = ctx.createMediaElementSource(video);
      const splitter = ctx.createChannelSplitter(2);
      const gainL = ctx.createGain();
      const gainR = ctx.createGain();
      const merger = ctx.createChannelMerger(2);
      source.connect(splitter);
      splitter.connect(gainL, 0, 0);
      splitter.connect(gainR, 1, 0);
      gainL.connect(merger, 0, 0);
      gainR.connect(merger, 0, 1);
      merger.connect(ctx.destination);
      const osc = ctx.createOscillator();
      osc.type = 'sine';
      osc.frequency.value = 1000;
      const bleepGain = ctx.createGain();
      bleepGain.gain.value = 0;
      osc.connect(bleepGain);
      bleepGain.connect(ctx.destination);
      osc.start();
      editorAudio.ctx = ctx;
      editorAudio.gainL = gainL;
      editorAudio.gainR = gainR;
      editorAudio.bleepGain = bleepGain;
    } catch (_) {
      editorAudio.failed = true;
    }
    return editorAudio.ctx;
  }

  // Web Audio chain for clips with app tracks: one gain per stem plus the
  // bleep tone. The video element is muted and only drives the picture.
  function ensureStemAudio() {
    if (stemAudio.ctx || stemAudio.failed || !IS_TAURI || !isStemEdit()) return stemAudio.ctx;
    const els = stemAudios();
    if (!els.length) return null;
    const AudioCtor = window.AudioContext || window.webkitAudioContext;
    if (!AudioCtor) { stemAudio.failed = true; return null; }
    try {
      const ctx = new AudioCtor();
      for (const el of els) {
        const track = Number(el.dataset.track) || 0;
        const gain = ctx.createGain();
        gain.gain.value = 0;
        const source = ctx.createMediaElementSource(el);
        source.connect(gain);
        gain.connect(ctx.destination);
        stemAudio.gains[track] = gain;
      }
      const osc = ctx.createOscillator();
      osc.type = 'sine';
      osc.frequency.value = 1000;
      const bleepGain = ctx.createGain();
      bleepGain.gain.value = 0;
      osc.connect(bleepGain);
      bleepGain.connect(ctx.destination);
      osc.start();
      stemAudio.ctx = ctx;
      stemAudio.osc = osc;
      stemAudio.bleepGain = bleepGain;
    } catch (_) {
      stemAudio.failed = true;
    }
    return stemAudio.ctx;
  }

  function teardownStemAudio() {
    for (const el of stemAudios()) { try { el.pause(); el.removeAttribute('src'); el.load(); } catch (_) { /* ignore */ } }
    const host = $('#stem-audios');
    if (host) host.innerHTML = '';
    const old = stemAudio.ctx;
    stemAudio.ctx = null; stemAudio.gains = {}; stemAudio.osc = null; stemAudio.bleepGain = null; stemAudio.failed = false;
    if (old) { try { const pending = old.close(); if (pending && pending.catch) pending.catch(() => {}); } catch (_) { /* ignore */ } }
  }

  async function loadStemPreviews(clipId) {
    const edit = state.edit;
    const token = ++edit.stemToken;
    try {
      const list = await invoke('preview_stems', { id: clipId });
      if (state.edit !== edit || edit.stemToken !== token || edit.clipId !== clipId) return;
      const byTrack = new Map((Array.isArray(list) ? list : []).map((item) => [Number(item.track), item]));
      for (const stem of edit.stems) {
        const found = byTrack.get(stem.track);
        if (found && found.path) stem.path = found.path;
      }
      const withAudio = edit.stems.filter((stem) => stem.path);
      if (!withAudio.length) return;
      teardownStemAudio();
      setHTML($('#stem-audios'), withAudio.map((stem) => `<audio data-track="${stem.track}" preload="auto" src="${esc(mediaUrl(stem.path))}"></audio>`).join(''));
      // The preview context is built on the next play click, once the files exist.
      applyEditorAudio();
    } catch (_) {
      // Preview stays silent; the mixer levels still apply when saving.
    }
  }

  function bleepAt(ms) {
    return state.edit.bleeps.some((bleep) => ms >= bleep.start && ms <= bleep.end);
  }

  // A bleep replaces the sound: while the playhead is over a bleep, the
  // preview is silent under a 1 kHz tone (this matches the saved copy).
  function updateBleepPreview(sourceMs) {
    const edit = state.edit;
    const on = !!edit.playing && !edit.muted && bleepAt(sourceMs);
    if (isStemEdit()) {
      for (const [track, gain] of Object.entries(stemAudio.gains)) {
        try { gain.gain.value = edit.muted || on ? 0 : stemGainValue(Number(track)); } catch (_) { /* ignore */ }
      }
      if (stemAudio.bleepGain) { try { stemAudio.bleepGain.gain.value = on ? 0.25 : 0; } catch (_) { /* ignore */ } }
      if (editorAudio.bleepGain) { try { editorAudio.bleepGain.gain.value = 0; } catch (_) { /* ignore */ } }
      return;
    }
    if (editorAudio.ctx) {
      const [gainLeft, gainRight] = editorGains();
      try {
        editorAudio.gainL.gain.value = edit.muted || on ? 0 : gainLeft;
        editorAudio.gainR.gain.value = edit.muted || on ? 0 : gainRight;
        if (editorAudio.bleepGain) editorAudio.bleepGain.gain.value = on ? 0.25 : 0;
      } catch (_) { /* ignore */ }
    }
    if (stemAudio.bleepGain) { try { stemAudio.bleepGain.gain.value = 0; } catch (_) { /* ignore */ } }
  }

  function applyEditorAudio() {
    const video = $('#clip-video');
    if (!video) return;
    const edit = state.edit;
    const stems = isStemEdit();
    // With app tracks the video element stays muted; the stem players carry the sound.
    video.muted = stems ? true : !!edit.muted;
    if (stems) {
      if (editorAudio.ctx) {
        try { editorAudio.gainL.gain.value = 0; editorAudio.gainR.gain.value = 0; } catch (_) { /* ignore */ }
      }
      for (const [track, gain] of Object.entries(stemAudio.gains)) {
        try { gain.gain.value = edit.muted ? 0 : stemGainValue(Number(track)); } catch (_) { /* ignore */ }
      }
      for (const el of stemAudios()) {
        try { el.volume = 1; el.playbackRate = Number(edit.speed) || 1; } catch (_) { /* ignore */ }
      }
      updateBleepPreview(edit.previewTime);
      return;
    }
    if (editorAudio.ctx) {
      updateBleepPreview(edit.previewTime);
      try { video.volume = 1; } catch (_) { /* ignore */ }
      return;
    }
    // Plain element audio: volume previews up to 100%. Channel trims apply on save.
    try { video.volume = clamp(Number(edit.volume) || 0, 0, 1); } catch (_) { /* ignore */ }
  }

  function resumeEditorAudio() {
    if (!IS_TAURI) return;
    const ctx = isStemEdit() ? ensureStemAudio() : ensureEditorAudio();
    if (ctx && ctx.state === 'suspended') {
      try {
        const pending = ctx.resume();
        if (pending && pending.catch) pending.catch(() => {});
      } catch (_) { /* ignore */ }
    }
    applyEditorAudio();
  }

  function syncStemAudio(playing, sourceMs) {
    const edit = state.edit;
    if (!IS_TAURI || !isStemEdit()) return;
    if (playing && !stemAudio.ctx) {
      // Build the Web Audio chain first: stems must never play at full level
      // without their mixer gains. If the files are not ready, wait for a tick.
      const ctx = ensureStemAudio();
      if (!ctx) return;
      if (ctx.state === 'suspended') {
        try {
          const pending = ctx.resume();
          if (pending && pending.catch) pending.catch(() => {});
        } catch (_) { /* ignore */ }
      }
    }
    for (const el of stemAudios()) {
      try {
        el.playbackRate = Number(edit.speed) || 1;
        if (playing) {
          if (Math.abs(el.currentTime - sourceMs / 1000) > 0.12) el.currentTime = sourceMs / 1000;
          if (el.paused) { const pending = el.play(); if (pending && pending.catch) pending.catch(() => {}); }
        } else if (!el.paused) {
          el.pause();
        }
      } catch (_) { /* ignore */ }
    }
  }

  function suspendEditorAudio() {
    for (const el of stemAudios()) { try { el.pause(); } catch (_) { /* ignore */ } }
    if (stemAudio.bleepGain) { try { stemAudio.bleepGain.gain.value = 0; } catch (_) { /* ignore */ } }
    if (editorAudio.bleepGain) { try { editorAudio.bleepGain.gain.value = 0; } catch (_) { /* ignore */ } }
    const ctx = editorAudio.ctx;
    if (!ctx || ctx.state !== 'running') return;
    try {
      const pending = ctx.suspend();
      if (pending && pending.catch) pending.catch(() => {});
    } catch (_) { /* ignore */ }
  }

  function speedLabel(speed) {
    return `${Number(speed) || 1}×`;
  }

  function editAspectRatio() {
    const edit = state.edit;
    if (edit.aspect === 'original') {
      const w = Number(edit.width) || 0, h = Number(edit.height) || 0;
      return w > 0 && h > 0 ? w / h : 16 / 9;
    }
    return EDIT_ASPECT_RATIOS[edit.aspect] || 16 / 9;
  }

  function fitPreviewFrame() {
    const frame = $('#video-frame');
    const area = $('#video-area');
    if (!frame || !area) return;
    const maxW = Math.max(180, area.clientWidth - 28);
    const maxH = Math.min(410, Math.max(210, Math.round(window.innerHeight * 0.44)));
    const ratio = editAspectRatio();
    let width = maxW;
    let height = width / ratio;
    if (height > maxH) { height = maxH; width = height * ratio; }
    frame.style.width = `${Math.round(width)}px`;
    frame.style.height = `${Math.round(height)}px`;
  }

  function applyEditorPreview() {
    const edit = state.edit;
    const video = $('#clip-video');
    if (!video) return;
    video.style.filter = EDIT_LOOK_CSS[edit.look] || 'none';
    applyEditorAudio();
    try { video.playbackRate = Number(edit.speed) || 1; } catch (_) { /* ignore */ }
    fitPreviewFrame();
  }

  function refreshTimelineUi() {
    const edit = state.edit;
    const duration = Math.max(1, edit.duration);
    const time = clamp(edit.previewTime, 0, duration);
    const pct = (value) => clamp((value / duration) * 100, 0, 100);
    $('#timeline-playhead').style.left = `${pct(time)}%`;
    const track = $('#timeline-track');
    track.setAttribute('aria-valuemax', String(Math.round(duration)));
    track.setAttribute('aria-valuenow', String(Math.round(time)));
    track.setAttribute('aria-valuetext', `${formatTrimTime(time)} of ${formatTrimTime(duration)}`);
    setText($('#timeline-current'), formatTrimTime(time));
    setText($('#timeline-total'), formatTrimTime(duration));
    const split = $('#edit-split');
    if (split) split.disabled = edit.busy || !pieceAt(edit.previewTime);
  }

  function updatePlayButton() {
    const edit = state.edit;
    const playing = !!edit.playing;
    setText($('#edit-play-label'), playing ? 'Pause' : 'Play selection');
    const icon = $('#edit-play-icon');
    if (icon) icon.setAttribute('href', playing ? '#i-pause' : '#i-play');
    const button = $('#edit-play');
    button.setAttribute('aria-label', playing ? 'Pause preview' : 'Play the selection');
    button.disabled = edit.busy || keptTotalMs() < EDIT_MIN_RANGE_MS;
  }

  function editPiece() {
    return state.edit.pieces.find((piece) => piece.id === state.edit.selectedPiece) || null;
  }

  function pieceAt(ms) {
    const pieces = state.edit.pieces;
    const hit = pieces.find((piece) => ms >= piece.start && ms < piece.end);
    if (hit) return hit;
    const last = pieces[pieces.length - 1];
    return last && ms >= last.start && ms <= last.end ? last : null;
  }

  function keptTotalMs() {
    return state.edit.pieces.reduce((sum, piece) => sum + Math.max(0, piece.end - piece.start), 0);
  }

  function renderTimelinePieces() {
    const edit = state.edit;
    const duration = Math.max(1, edit.duration);
    const pct = (value) => clamp((value / duration) * 100, 0, 100);
    const pieces = $('#timeline-pieces');
    if (pieces) {
      setHTML(pieces, edit.pieces.map((piece, index) => `<span class="timeline-piece${piece.id === edit.selectedPiece ? ' is-selected' : ''}" style="left:${pct(piece.start)}%;width:${Math.max(0, pct(piece.end) - pct(piece.start))}%" title="Piece ${index + 1}: ${esc(formatTrimTime(piece.start))}–${esc(formatTrimTime(piece.end))}"></span>`).join(''));
    }
    const bleepLayer = $('#timeline-bleeps');
    if (bleepLayer) {
      setHTML(bleepLayer, edit.bleeps.map((bleep) => `<span class="timeline-bleep" style="left:${pct(bleep.start)}%;width:${Math.max(0, pct(bleep.end) - pct(bleep.start))}%"></span>`).join(''));
    }
  }

  // Builds the per-app mixer rows for clips that have app tracks.
  function renderTrackRows() {
    const edit = state.edit;
    const stems = isStemEdit();
    const box = $('#edit-tracks');
    const note = $('#edit-track-note');
    const master = $('#edit-audio');
    if (master) master.classList.toggle('is-hidden', stems);
    if (box) setHidden(box, !stems);
    if (note) setHidden(note, !stems);
    if (!box) return;
    if (!stems) { setHTML(box, ''); return; }
    setHTML(box, edit.stems.map((stem) => `<div class="track-row" data-track-row="${stem.track}">
      <span class="track-name" title="${esc(stem.name)}">${esc(stem.name)}</span>
      <input class="range" id="edit-track-${stem.track}" type="range" min="0" max="200" step="5" value="100" data-track-range="${stem.track}" aria-label="${esc(stem.name)} volume">
      <output data-track-output="${stem.track}" for="edit-track-${stem.track}">100%</output>
      <button class="track-mute" type="button" data-track-mute="${stem.track}" aria-pressed="false" aria-label="Mute ${esc(stem.name)}" title="Mute ${esc(stem.name)}">${icon('speaker')}</button>
    </div>`).join(''));
  }

  function refreshEditor() {
    const edit = state.edit;
    const duration = Math.max(1, edit.duration);
    const piece = editPiece();
    const start = clamp(piece ? piece.start : 0, 0, duration);
    const end = clamp(piece ? piece.end : duration, start, duration);
    const pct = (value) => clamp((value / duration) * 100, 0, 100);
    renderTimelinePieces();
    const startRange = $('#trim-start');
    const endRange = $('#trim-end');
    startRange.max = String(duration);
    endRange.max = String(duration);
    startRange.value = String(start);
    endRange.value = String(end);
    startRange.style.setProperty('--fill', `${pct(start)}%`);
    endRange.style.setProperty('--fill', `${pct(end)}%`);
    startRange.setAttribute('aria-valuetext', formatTrimTime(start));
    endRange.setAttribute('aria-valuetext', formatTrimTime(end));
    setText($('#trim-start-label'), formatTrimTime(start));
    setText($('#trim-end-label'), formatTrimTime(end));
    $('#timeline-band').style.left = `${pct(start)}%`;
    $('#timeline-band').style.width = `${Math.max(0, pct(end) - pct(start))}%`;
    for (const [selector, value, label] of [['#timeline-in', start, 'Piece start'], ['#timeline-out', end, 'Piece end']]) {
      const handle = $(selector);
      handle.style.left = `${pct(value)}%`;
      handle.setAttribute('aria-label', label);
      handle.setAttribute('aria-valuemin', '0');
      handle.setAttribute('aria-valuemax', String(Math.round(duration)));
      handle.setAttribute('aria-valuenow', String(Math.round(value)));
      handle.setAttribute('aria-valuetext', formatTrimTime(value));
      handle.setAttribute('aria-disabled', edit.busy || !piece ? 'true' : 'false');
    }
    refreshTimelineUi();

    $$('input[name="edit-aspect"]').forEach((input) => { input.checked = input.value === edit.aspect; input.disabled = edit.busy; });
    $$('input[name="edit-speed"]').forEach((input) => { input.checked = Math.abs(Number(input.value) - Number(edit.speed)) < 0.001; input.disabled = edit.busy; });
    $$('input[name="edit-look"]').forEach((input) => { input.checked = input.value === edit.look; input.disabled = edit.busy; });
    const keepAudio = $('#edit-keep-audio');
    keepAudio.checked = !edit.muted;
    keepAudio.disabled = edit.busy;

    const stems = isStemEdit();
    const keptMs = keptTotalMs();
    const validRange = keptMs >= EDIT_MIN_RANGE_MS;
    const volumePct = Math.round(clamp(Number(edit.volume) || 0, 0, 2) * 100);
    const leftPct = Math.round(clamp(Number(edit.left) || 0, 0, 2) * 100);
    const rightPct = Math.round(clamp(Number(edit.right) || 0, 0, 2) * 100);
    for (const [selector, value] of [['#edit-volume', volumePct], ['#edit-left', leftPct], ['#edit-right', rightPct]]) {
      const input = $(selector);
      input.value = String(value);
      input.style.setProperty('--fill', `${(value / 200) * 100}%`);
      input.setAttribute('aria-valuetext', `${value}%`);
      input.disabled = edit.busy || edit.muted;
    }
    setText($('#edit-volume-label'), `${volumePct}%`);
    setText($('#edit-left-label'), `${leftPct}%`);
    setText($('#edit-right-label'), `${rightPct}%`);
    $('#edit-audio').classList.toggle('is-off', edit.muted || edit.busy);

    // App track mixer
    const trackBox = $('#edit-tracks');
    if (trackBox) trackBox.classList.toggle('is-off', edit.muted || edit.busy);
    let mutedTracks = 0;
    for (const stem of edit.stems) {
      const gain = stemGainValue(stem.track);
      const pctValue = Math.round(gain * 100);
      const row = trackBox ? $(`[data-track-row="${stem.track}"]`, trackBox) : null;
      if (!row) continue;
      const range = $('[data-track-range]', row);
      const output = $('[data-track-output]', row);
      const mute = $('[data-track-mute]', row);
      range.value = String(pctValue);
      range.style.setProperty('--fill', `${(pctValue / 200) * 100}%`);
      range.setAttribute('aria-valuetext', `${pctValue}%`);
      range.disabled = edit.busy || edit.muted;
      setText(output, `${pctValue}%`);
      if (gain <= 0) mutedTracks += 1;
      row.classList.toggle('is-muted', gain <= 0 || edit.muted);
      const iconEl = $('use', mute);
      if (iconEl) iconEl.setAttribute('href', gain <= 0 ? '#i-bleep' : '#i-speaker');
      mute.setAttribute('aria-pressed', gain <= 0 ? 'true' : 'false');
      mute.disabled = edit.busy;
      mute.title = gain <= 0 ? `Unmute ${stem.name}` : `Mute ${stem.name}`;
      mute.setAttribute('aria-label', mute.title);
    }

    const silentGain = volumePct === 0 || (leftPct === 0 && rightPct === 0);
    const channelTrimmed = leftPct !== 100 || rightPct !== 100;
    let soundHint = 'Keep the clip audio';
    if (edit.muted) soundHint = 'The new copy is silent';
    else if (stems) soundHint = mutedTracks ? `${edit.stems.length} app tracks · ${mutedTracks} muted` : `${edit.stems.length} app tracks · mixer on`;
    else if (volumePct === 0) soundHint = 'Volume is 0%, so the new copy is silent';
    else if (silentGain) soundHint = 'Both channels are 0%, so the new copy is silent';
    else if (volumePct !== 100 || channelTrimmed) soundHint = `Volume ${volumePct}% · L ${leftPct}% · R ${rightPct}%`;
    setText($('#edit-sound-hint'), soundHint);

    // Bleep list
    const bleepBox = $('#edit-bleep-box');
    if (bleepBox) {
      setHidden(bleepBox, edit.bleeps.length === 0);
      setHTML($('#edit-bleep-list'), edit.bleeps.slice().sort((a, b) => a.start - b.start).map((bleep) => `<span class="bleep-chip"><span>${esc(formatTrimTime(bleep.start))}–${esc(formatTrimTime(bleep.end))}</span><button class="bleep-remove" type="button" data-bleep-remove="${bleep.id}" aria-label="Remove bleep ${esc(formatTrimTime(bleep.start))} to ${esc(formatTrimTime(bleep.end))}" title="Remove bleep"${edit.busy ? ' disabled' : ''}>${icon('x')}</button></span>`).join(''));
    }

    const outMs = keptMs / (Number(edit.speed) || 1);
    const parts = [edit.pieces.length > 1 ? `${edit.pieces.length} pieces · ${formatTrimTime(keptMs)}` : formatTrimTime(keptMs), `${formatTrimTime(outMs)} at ${speedLabel(edit.speed)}`];
    if (edit.aspect !== 'original') parts.push(`${edit.aspect} frame`);
    if (edit.look !== 'original') parts.push(EDIT_LOOK_LABELS[edit.look] || edit.look);
    if (edit.muted) parts.push('muted');
    else if (stems) parts.push(mutedTracks ? `${edit.stems.length - mutedTracks}/${edit.stems.length} app tracks` : `${edit.stems.length} app tracks`);
    else if (silentGain) parts.push('silent');
    else {
      if (volumePct !== 100) parts.push(`volume ${volumePct}%`);
      if (channelTrimmed) parts.push(`channels L ${leftPct}% R ${rightPct}%`);
    }
    if (edit.bleeps.length) parts.push(`${edit.bleeps.length} bleep${edit.bleeps.length === 1 ? '' : 's'}`);
    if (!validRange) parts.push('keep at least 0.5 s');
    setText($('#edit-summary'), `New copy: ${parts.join(' · ')}`);

    startRange.disabled = edit.busy;
    endRange.disabled = edit.busy;
    $('#edit-set-in').disabled = edit.busy;
    $('#edit-set-out').disabled = edit.busy;
    $('#edit-split').disabled = edit.busy || !pieceAt(edit.previewTime);
    $('#edit-delete-piece').disabled = edit.busy || edit.pieces.length <= 1;
    $('#edit-add-bleep').disabled = edit.busy || !piece;
    $('#edit-reset').disabled = edit.busy;
    $('#edit-save').disabled = edit.busy || !validRange;
    updatePlayButton();
    applyEditorPreview();
  }

  function setEditBusy(busy) {
    state.edit.busy = busy;
    setHidden($('#edit-spinner'), !busy);
    setHidden($('#edit-save-icon'), busy);
    setText($('#edit-save-label'), busy ? 'Saving copy…' : 'Save edited copy');
    refreshEditor();
  }

  // Splits the piece under the playhead into two pieces at the playhead.
  function splitPieceAtPlayhead() {
    const edit = state.edit;
    if (edit.busy) return;
    const piece = pieceAt(edit.previewTime);
    if (!piece) { toast('Nothing to split', 'Move the playhead onto a piece first.', 'info'); return; }
    if (edit.pieces.length >= EDIT_MAX_PIECES) { toast('Too many pieces', 'A clip can be cut into at most 32 pieces.', 'info'); return; }
    const time = Math.round(edit.previewTime);
    if (time - piece.start < EDIT_MIN_PIECE_MS || piece.end - time < EDIT_MIN_PIECE_MS) {
      toast('Too close to the edge', 'Leave at least 0.1 seconds on each side of a cut.', 'info');
      return;
    }
    if (edit.playing) pauseEditPlayback();
    const right = { id: ++edit.pieceSeq, start: time, end: piece.end };
    piece.end = time;
    edit.pieces.splice(edit.pieces.indexOf(piece) + 1, 0, right);
    edit.selectedPiece = right.id;
    edit.previewTime = time;
    refreshEditor();
  }

  // Removes the selected piece; the gap is cut out of the copy and skipped on play.
  function deleteSelectedPiece() {
    const edit = state.edit;
    if (edit.busy) return;
    if (edit.pieces.length <= 1) { toast('Keep one piece', 'A clip needs at least one piece. Use Reset to restore the full clip.', 'info'); return; }
    const index = edit.pieces.findIndex((piece) => piece.id === edit.selectedPiece);
    if (index < 0) return;
    if (edit.playing) pauseEditPlayback();
    edit.pieces.splice(index, 1);
    const next = edit.pieces[Math.min(index, edit.pieces.length - 1)];
    edit.selectedPiece = next.id;
    refreshEditor();
  }

  function addBleepForSelectedPiece() {
    const edit = state.edit;
    if (edit.busy) return;
    const piece = editPiece();
    if (!piece) return;
    if (edit.muted) { toast('Sound is off', 'Turn Sound on to preview and add bleeps.', 'info'); return; }
    if (edit.bleeps.length >= EDIT_MAX_BLEEPS) { toast('Bleep limit reached', 'A clip can have at most 16 bleeps.', 'info'); return; }
    const start = Math.round(piece.start);
    const end = Math.round(piece.end);
    if (edit.bleeps.some((bleep) => bleep.start <= start && bleep.end >= end)) {
      toast('Already bleeped', 'This piece already has a bleep over it.', 'info');
      return;
    }
    edit.bleeps.push({ id: ++edit.bleepSeq, start, end });
    updateBleepPreview(edit.previewTime);
    refreshEditor();
  }

  function removeBleep(id) {
    const edit = state.edit;
    if (edit.busy) return;
    const before = edit.bleeps.length;
    edit.bleeps = edit.bleeps.filter((bleep) => bleep.id !== id);
    if (edit.bleeps.length !== before) { updateBleepPreview(edit.previewTime); refreshEditor(); }
  }

  function pauseEditPlayback() {
    const edit = state.edit;
    if (edit.timer) { clearInterval(edit.timer); edit.timer = 0; }
    edit.playing = false;
    if (IS_TAURI) { try { $('#clip-video').pause(); } catch (_) { /* ignore */ } }
    syncStemAudio(false, edit.previewTime);
    updateBleepPreview(edit.previewTime);
    updatePlayButton();
  }

  function seekEdit(ms) {
    const edit = state.edit;
    const time = clamp(Number(ms) || 0, 0, edit.duration);
    edit.previewTime = time;
    const video = $('#clip-video');
    if (IS_TAURI && video.getAttribute('src')) {
      try { video.currentTime = time / 1000; } catch (_) { /* ignore */ }
    }
    if (IS_TAURI && isStemEdit()) {
      for (const el of stemAudios()) { try { if (!el.paused) el.pause(); el.currentTime = time / 1000; } catch (_) { /* ignore */ } }
    }
    updateBleepPreview(time);
    refreshTimelineUi();
  }

  // Where play starts: the playhead when it is inside a piece, else the next piece.
  function playbackStart() {
    const edit = state.edit;
    const time = edit.previewTime;
    const piece = pieceAt(time);
    if (piece && time < piece.end - 20) return { time, pieceId: piece.id };
    const next = edit.pieces.find((item) => item.start > time) || edit.pieces[0];
    if (!next && piece) return { time: piece.start, pieceId: piece.id };
    return next ? { time: next.start, pieceId: next.id } : null;
  }

  // Runs while the preview plays: moves the playhead, skips deleted gaps, stops at
  // the last piece, keeps app tracks in step, and gates the bleep tone.
  function editPlaybackTick() {
    const edit = state.edit;
    if (!edit.playing) return;
    const video = $('#clip-video');
    const piece = edit.pieces.find((item) => item.id === edit.playPieceId);
    if (!IS_TAURI || !video.getAttribute('src')) {
      const now = performance.now();
      const elapsed = Math.max(0, now - (edit.mockAt || now));
      edit.mockAt = now;
      let time = edit.previewTime + elapsed * (Number(edit.speed) || 1);
      if (!piece) { pauseEditPlayback(); return; }
      if (time >= piece.end) {
        const index = edit.pieces.indexOf(piece);
        const next = edit.pieces[index + 1];
        if (next) { time = next.start; edit.playPieceId = next.id; edit.mockAt = now; }
        else { edit.previewTime = piece.end; pauseEditPlayback(); refreshTimelineUi(); return; }
      }
      edit.previewTime = time;
      updateBleepPreview(time);
      refreshTimelineUi();
      return;
    }
    const ms = video.currentTime * 1000;
    if (piece && ms >= piece.end - 12) {
      const index = edit.pieces.indexOf(piece);
      const next = edit.pieces[index + 1];
      if (next) {
        try { video.currentTime = next.start / 1000; } catch (_) { /* ignore */ }
        edit.playPieceId = next.id;
        edit.previewTime = next.start;
        syncStemAudio(true, next.start);
      } else {
        edit.previewTime = piece.end;
        pauseEditPlayback();
        try { video.currentTime = piece.end / 1000; } catch (_) { /* ignore */ }
        refreshTimelineUi();
        return;
      }
    } else {
      edit.previewTime = clamp(ms, 0, edit.duration);
      syncStemAudio(true, ms);
    }
    updateBleepPreview(edit.previewTime);
    refreshTimelineUi();
  }

  function toggleEditPlayback() {
    const edit = state.edit;
    const video = $('#clip-video');
    if (edit.busy || keptTotalMs() < EDIT_MIN_RANGE_MS) return;
    if (edit.playing) { pauseEditPlayback(); return; }
    const begin = playbackStart();
    if (!begin) return;
    edit.playPieceId = begin.pieceId;
    edit.previewTime = begin.time;
    edit.playing = true;
    edit.mockAt = performance.now();
    if (IS_TAURI && video.getAttribute('src')) {
      try { video.currentTime = begin.time / 1000; } catch (_) { /* ignore */ }
      try { video.playbackRate = Number(edit.speed) || 1; } catch (_) { /* ignore */ }
      resumeEditorAudio();
      syncStemAudio(true, begin.time);
      video.play().catch(() => { edit.playing = false; syncStemAudio(false, begin.time); updatePlayButton(); });
    }
    updateBleepPreview(begin.time);
    refreshTimelineUi();
    updatePlayButton();
    if (edit.timer) clearInterval(edit.timer);
    edit.timer = setInterval(editPlaybackTick, 60);
  }

  // Moves the start or end of the selected piece to `rawMs` without crossing
  // its neighbours and keeping at least 0.1 seconds in the piece.
  function setEditBoundFromTime(edge, rawMs, snap) {
    const edit = state.edit;
    const piece = editPiece();
    if (edit.busy || !edit.duration || !piece) return;
    const index = edit.pieces.indexOf(piece);
    const prevEnd = index > 0 ? edit.pieces[index - 1].end : 0;
    const nextStart = index < edit.pieces.length - 1 ? edit.pieces[index + 1].start : edit.duration;
    const time = snap ? Math.round(rawMs / 10) * 10 : Math.round(rawMs);
    if (edit.playing) pauseEditPlayback();
    if (edge === 'start') {
      piece.start = clamp(time, prevEnd, Math.max(prevEnd, piece.end - EDIT_MIN_PIECE_MS));
    } else {
      piece.end = clamp(time, Math.min(nextStart, piece.start + EDIT_MIN_PIECE_MS), nextStart);
    }
    refreshEditor();
    seekEdit(edge === 'start' ? piece.start : piece.end);
  }

  function setEditBound(edge) {
    const edit = state.edit;
    if (edit.busy || !editPiece()) return;
    setEditBoundFromTime(edge, Math.round(clamp(edit.previewTime, 0, edit.duration)), false);
  }

  function resetEditor() {
    const edit = state.edit;
    if (edit.busy) return;
    pauseEditPlayback();
    edit.pieces = [{ id: ++edit.pieceSeq, start: 0, end: edit.duration }];
    edit.selectedPiece = edit.pieces[0].id;
    edit.bleeps = [];
    for (const stem of edit.stems) { edit.tracks[stem.track] = 1; edit.lastGains[stem.track] = 1; }
    edit.aspect = 'original';
    edit.speed = 1;
    edit.muted = false;
    edit.look = 'original';
    edit.volume = 1;
    edit.left = 1;
    edit.right = 1;
    edit.previewTime = 0;
    edit.playPieceId = edit.pieces[0].id;
    const video = $('#clip-video');
    if (IS_TAURI && video.getAttribute('src')) { try { video.currentTime = 0; } catch (_) { /* ignore */ } }
    seekEdit(0);
    refreshEditor();
  }

  async function saveEditedCopy() {
    const clip = selectedClip();
    const edit = state.edit;
    if (!clip || edit.busy) return;
    if (keptTotalMs() < EDIT_MIN_RANGE_MS) { toast('Range too short', 'Keep at least half a second in the new copy.', 'info'); return; }
    if (edit.pieces.length > EDIT_MAX_PIECES) { toast('Too many pieces', 'A clip can be cut into at most 32 pieces.', 'info'); return; }
    if (edit.bleeps.length > EDIT_MAX_BLEEPS) { toast('Too many bleeps', 'Use at most 16 bleeps in one clip.', 'info'); return; }
    if (edit.playing) pauseEditPlayback();
    setEditBusy(true);
    const stems = isStemEdit();
    try {
      const copy = await invoke('edit_clip', {
        id: clip.id,
        options: {
          startMs: Math.round(edit.pieces[0].start), endMs: Math.round(edit.pieces[edit.pieces.length - 1].end),
          segments: edit.pieces.map((piece) => ({ startMs: Math.round(piece.start), endMs: Math.round(piece.end) })),
          tracks: stems ? edit.stems.map((stem) => ({ track: stem.track, gain: stemGainValue(stem.track) })) : [],
          bleeps: edit.bleeps.map((bleep) => ({ startMs: Math.round(bleep.start), endMs: Math.round(bleep.end) })),
          aspect: edit.aspect, speed: Number(edit.speed), muted: !!edit.muted, look: edit.look,
          volume: Number(edit.volume), left: Number(edit.left), right: Number(edit.right),
        },
      });
      if (copy && !state.library.some((item) => item.id === copy.id)) { state.library.unshift(copy); renderLibrary(); }
      refreshDisk();
      toast('Edited copy saved', `${copy.fileName} · ${formatLongDuration(copy.durationMs)} · ${formatBytes(copy.sizeBytes)}. The original is unchanged.`, 'success');
      chime();
    } catch (error) {
      toast('Edit not saved', errorMessage(error), 'error');
    } finally {
      if (state.edit === edit) setEditBusy(false);
    }
  }

  async function revealSelected() {
    const clip = selectedClip();
    if (clip) await revealClip(clip);
  }

  async function copySelectedPath() {
    const clip = selectedClip();
    if (!clip) return;
    const ok = await copyText(clip.path);
    if (!ok) { toast('Could not copy the path', 'Select the clip in File Explorer to copy it there.', 'error'); return; }
    const label = $('#clip-copy-label');
    label.textContent = 'Copied';
    const button = $('#clip-copy');
    clearTimeout(button._copiedTimer);
    button._copiedTimer = setTimeout(() => { label.textContent = 'Copy path'; }, 1800);
  }

  async function togglePinned() {
    const clip = selectedClip();
    if (clip) await setClipPinned(clip.id, !clip.pinned);
  }

  async function deleteSelected() {
    const clip = selectedClip();
    if (clip) await deleteClipById(clip.id);
  }

  /* ---------- Confirm and rename dialogs ---------- */

  function confirmAction(options) {
    return new Promise((resolve) => {
      state.confirmResolver = resolve;
      setText($('#confirm-title'), options.title || 'Are you sure?');
      setText($('#confirm-text'), options.text || '');
      const okButton = $('#confirm-ok');
      okButton.textContent = options.okLabel || 'Confirm';
      okButton.className = `btn ${options.danger ? 'btn-danger' : 'btn-primary'}`;
      const dialog = $('#confirm-dialog');
      if (!dialog.open) dialog.showModal();
      $('#confirm-cancel').focus();
    });
  }

  function settleConfirm(value) {
    const resolve = state.confirmResolver;
    state.confirmResolver = null;
    const dialog = $('#confirm-dialog');
    if (dialog.open) dialog.close();
    if (resolve) resolve(value);
  }

  function openRenameDialog(id) {
    const clip = (id ? state.library.find((item) => item.id === id) : null) || selectedClip();
    if (!clip) return;
    state.renameClipId = clip.id;
    const input = $('#rename-input');
    input.value = clip.title || '';
    setHidden($('#rename-error'), true);
    const dialog = $('#rename-dialog');
    if (!dialog.open) dialog.showModal();
    input.focus();
    input.select();
  }

  function closeRenameDialog() {
    state.renameClipId = null;
    state.renameBusy = false;
    setText($('#rename-ok'), 'Save name');
    $('#rename-ok').disabled = false;
    $('#rename-input').disabled = false;
    const dialog = $('#rename-dialog');
    if (dialog.open) dialog.close();
  }

  async function submitRename() {
    if (state.renameBusy || !state.renameClipId) return;
    const id = state.renameClipId;
    const name = $('#rename-input').value.trim();
    const errorEl = $('#rename-error');
    if (!name) { setText(errorEl, 'Enter a name for the clip.'); setHidden(errorEl, false); $('#rename-input').focus(); return; }
    state.renameBusy = true;
    $('#rename-ok').disabled = true;
    $('#rename-ok').textContent = 'Saving…';
    $('#rename-input').disabled = true;
    setHidden(errorEl, true);
    try {
      const lib = await invoke('rename_clip', { id, name });
      applyLibrary(lib);
      closeRenameDialog();
      refreshViewerChrome();
      toast('Clip renamed', `The clip is now "${name}.mp4".`, 'success');
    } catch (error) {
      state.renameBusy = false;
      $('#rename-ok').disabled = false;
      $('#rename-ok').textContent = 'Save name';
      $('#rename-input').disabled = false;
      setText(errorEl, errorMessage(error));
      setHidden(errorEl, false);
      $('#rename-input').focus();
    }
  }

  /* ---------- Updates ---------- */

  function channelLabel(channel) { return channel === 'beta' ? 'Beta' : 'Stable'; }

  const NOTIFIED_UPDATE_KEY = 'glint.notifiedUpdateVersion';

  function updateStatusOf(update) {
    if (!update) return '';
    return update.status || (update.available ? 'available' : 'current');
  }

  function isUpdateAvailable(update) { return updateStatusOf(update) === 'available'; }

  function isEmptyUpdate(update) {
    const status = updateStatusOf(update);
    return status === 'no_stable_release' || status === 'no_releases';
  }

  function loadNotifiedVersion() {
    try { return localStorage.getItem(NOTIFIED_UPDATE_KEY) || ''; } catch (_) { return ''; }
  }

  function rememberNotifiedVersion(version) {
    state.notifiedUpdateVersion = version;
    try { localStorage.setItem(NOTIFIED_UPDATE_KEY, version); } catch (_) { /* The in-memory value still covers this session. */ }
  }

  function updatePanelState() {
    const ui = state.updateUi;
    if (ui.checking) return { badge: 'checking', label: 'Checking…' };
    if (ui.error) return { badge: 'error', label: "Couldn't check" };
    if (isUpdateAvailable(state.latestUpdate)) return { badge: 'available', label: 'Update available' };
    if (state.latestUpdate && isEmptyUpdate(state.latestUpdate)) return { badge: 'idle', label: 'No releases' };
    if (state.latestUpdate) return { badge: 'current', label: 'Up to date' };
    return { badge: 'idle', label: 'Not checked' };
  }

  function renderUpdateIndicator() {
    const dot = $('#nav-update-dot');
    const nav = $('#nav-updates');
    if (!dot) return;
    const ui = state.updateUi;
    const update = state.latestUpdate;
    let key = 'idle';
    let label = 'Update status not checked yet';
    if (ui.checking) { key = 'checking'; label = 'Checking for updates…'; }
    else if (ui.error) { key = 'error'; label = "Couldn't check for updates"; }
    else if (isUpdateAvailable(update)) { key = 'available'; label = `Update available: v${update.latestVersion}`; }
    else if (isEmptyUpdate(update)) { key = 'idle'; label = 'No releases yet'; }
    else if (update) { key = 'current'; label = 'Glint is up to date'; }
    dot.dataset.state = key;
    if (nav) {
      nav.title = `Updates — ${label}`;
      nav.setAttribute('aria-label', `Updates. ${label}`);
    }
  }

  function installInFlight(ui) {
    if (!ui) return false;
    const phase = ui.progress && ui.progress.phase;
    return !!(ui.installing || (phase && phase !== 'error'));
  }

  function renderUpdateButtons() {
    const ui = state.updateUi;
    const checking = ui.checking;
    const busy = installInFlight(ui);
    const locked = checking || busy || state.updateChannelBusy;
    setHidden($('#check-updates-spinner'), !checking);
    setHidden($('#check-updates-icon'), checking);
    $('#check-updates').disabled = locked;
    setText($('#check-updates-label'), checking ? 'Checking…' : 'Check now');
    const update = state.latestUpdate;
    const canInstall = !!(isUpdateAvailable(update) && update.assetUrl && !locked);
    const install = $('#install-update');
    install.disabled = !canInstall;
    setHidden($('#install-update-spinner'), !busy);
    setHidden($('#install-update-icon'), busy);
    let label = 'Download & install';
    if (busy) {
      const phase = ui.progress && ui.progress.phase;
      if (phase === 'installing') label = 'Installing…';
      else if (phase === 'verifying') label = 'Verifying…';
      else if (phase === 'downloading') label = 'Downloading…';
      else label = 'Preparing…';
    } else if (isUpdateAvailable(update) && !update.assetUrl) {
      label = 'No installer attached';
    }
    setText($('#install-update-label'), label);
  }

  function renderUpdateProgress() {
    const ui = state.updateUi;
    const wrap = $('#update-progress-wrap');
    const progress = ui.progress;
    const update = state.latestUpdate;
    if (!progress || !update || !isUpdateAvailable(update)) { setHidden(wrap, true); return; }
    setHidden(wrap, false);
    const phase = progress.phase;
    let percent = Number(progress.percent);
    if (!Number.isFinite(percent)) percent = phase === 'checking' ? 0 : phase === 'verifying' || phase === 'installing' ? 100 : 0;
    percent = clamp(percent, 0, 100);
    $('#update-meter').setAttribute('aria-valuenow', String(Math.round(percent)));
    $('#update-progress-fill').style.width = `${percent}%`;
    let text;
    if (phase === 'checking') text = 'Checking GitHub Releases…';
    else if (phase === 'downloading') text = progress.total ? `Downloading… ${Math.round(percent)}% · ${formatBytes(progress.received)} of ${formatBytes(progress.total)}` : `Downloading… ${formatBytes(progress.received)}`;
    else if (phase === 'verifying') text = 'Verifying the SHA-256 checksum…';
    else if (phase === 'installing') text = 'Installing the update. Glint closes, replaces the old version, and reopens when it is ready.';
    else text = progress.message || 'The update did not finish.';
    setText($('#update-progress-text'), text);
  }

  function renderReleaseNotes(markdown) {
    const lines = String(markdown || '').replace(/\r\n/g, '\n').split('\n');
    const inline = (text) => esc(text).replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>').replace(/`([^`]+)`/g, '<code>$1</code>');
    let html = '';
    let inList = false;
    const closeList = () => { if (inList) { html += '</ul>'; inList = false; } };
    for (const raw of lines) {
      const line = raw.trim();
      if (!line) { closeList(); continue; }
      const heading = line.match(/^#{1,4}\s+(.*)$/);
      const bullet = line.match(/^[-*]\s+(.*)$/);
      if (heading) {
        closeList();
        html += `<h4>${inline(heading[1])}</h4>`;
      } else if (bullet) {
        if (!inList) { html += '<ul>'; inList = true; }
        html += `<li>${inline(bullet[1])}</li>`;
      } else {
        closeList();
        html += `<p>${inline(line)}</p>`;
      }
    }
    closeList();
    return html || '<p>Release notes were not added to this release.</p>';
  }

  function renderUpdates() {
    const cfg = state.cfg;
    if (!cfg) return;
    const ui = state.updateUi;
    const channelLocked = ui.checking || installInFlight(ui) || state.updateChannelBusy;
    $$('input[name="channel"]').forEach((radio) => { radio.checked = radio.value === cfg.updateChannel; radio.disabled = channelLocked; });
    $('#set-update-auto').checked = !!cfg.updateCheckOnLaunch;
    setText($('#update-current'), `v${state.version}`);

    const update = state.latestUpdate;
    const status = updatePanelState();
    const badge = $('#update-badge');
    badge.dataset.state = status.badge;
    badge.textContent = status.label;
    renderUpdateIndicator();
    setHidden($('#update-available'), true);
    setHidden($('#update-quiet'), true);

    if (ui.checking && !update) {
      setText($('#update-status-title'), `Checking the ${channelLabel(cfg.updateChannel).toLowerCase()} channel…`);
      setText($('#update-status-sub'), 'Glint is reading the newest release from GitHub Releases. Nothing is downloaded yet.');
      renderUpdateButtons();
      renderUpdateProgress();
      return;
    }
    if (ui.error) {
      setText($('#update-status-title'), 'Could not check for updates.');
      setText($('#update-status-sub'), ui.error);
      setHidden($('#update-quiet'), false);
      renderUpdateButtons();
      renderUpdateProgress();
      return;
    }
    if (!update) {
      setText($('#update-status-title'), 'Check for the latest release');
      setText($('#update-status-sub'), 'Glint compares your installed version with the newest release on your chosen channel.');
      renderUpdateButtons();
      renderUpdateProgress();
      return;
    }

    const channel = channelLabel(update.channel || cfg.updateChannel);
    if (isUpdateAvailable(update)) {
      setText($('#update-status-title'), `Glint ${update.latestVersion} is ready`);
      setText($('#update-status-sub'), `You are on v${state.version}. The ${channel.toLowerCase()} installer${update.assetSize ? ` is ${formatBytes(update.assetSize)}` : ''} and is checked against the published SHA-256 checksum before it runs. It replaces the old version in place and removes the temporary installer files.`);
      setHidden($('#update-available'), false);
      setText($('#update-title'), update.title || `Glint ${update.latestVersion}`);
      const metaParts = [];
      if (update.assetName) metaParts.push(update.assetName);
      if (update.assetSize) metaParts.push(formatBytes(update.assetSize));
      if (update.publishedAt) metaParts.push(formatDate(Date.parse(update.publishedAt)));
      setText($('#update-meta'), metaParts.join(' · '));
      setHTML($('#update-notes'), renderReleaseNotes(update.notes));
      renderUpdateButtons();
      renderUpdateProgress();
      return;
    }

    if (isEmptyUpdate(update)) {
      setText($('#update-status-title'), update.title);
      setText($('#update-status-sub'), update.notes || 'Nothing has been published on this channel yet. Switch channels or check again after the first release.');
    } else {
      setText($('#update-status-title'), `You're on the latest ${channel.toLowerCase()} build.`);
      setText($('#update-status-sub'), `v${state.version} is current. ${update.latestVersion ? `The newest release on this channel is v${update.latestVersion}.` : ''} New versions appear here first.`);
    }
    setHidden($('#update-quiet'), false);
    renderUpdateButtons();
    renderUpdateProgress();
  }

  async function checkUpdates(manual) {
    if (!state.cfg) return;
    const ui = state.updateUi;
    if (ui.checking || installInFlight(ui) || state.updateChannelBusy) return;
    const request = ++state.updateRequest;
    const channel = state.cfg.updateChannel;
    ui.checking = true;
    ui.error = null;
    if (!manual) { renderUpdateButtons(); }
    renderUpdates();
    try {
      const info = await invoke('check_update', { channel });
      // A newer request or a channel change owns the UI now; drop this reply.
      if (request !== state.updateRequest) return;
      if (state.cfg.updateChannel !== channel) {
        ui.checking = false;
        renderUpdates();
        checkUpdates(false);
        return;
      }
      state.latestUpdate = info || null;
      state.lastUpdateCheckAt = Date.now();
      ui.checking = false;
      ui.error = null;
      ui.progress = null;
      ui.installing = false;
      renderUpdates();
      const update = state.latestUpdate;
      if (isUpdateAvailable(update)) {
        const version = update.latestVersion || 'new';
        if (manual || state.notifiedUpdateVersion !== version) {
          rememberNotifiedVersion(version);
          const channelName = channelLabel(update.channel || state.cfg.updateChannel).toLowerCase();
          toast('Update available', `Glint ${version} is ready on the ${channelName} channel. ${manual ? 'Review it on the Updates page.' : 'Open Updates to review it.'}`, 'success');
        }
      } else if (manual) {
        if (isEmptyUpdate(update)) toast('No releases yet', update.notes || update.title, 'info');
        else toast('You are up to date', `v${state.version} is the newest build on the ${channelLabel(state.cfg.updateChannel).toLowerCase()} channel.`, 'success');
      }
    } catch (error) {
      if (request !== state.updateRequest) return;
      ui.checking = false;
      ui.error = errorMessage(error);
      state.lastUpdateCheckAt = Date.now();
      renderUpdates();
      if (manual) toast('Update check failed', ui.error, 'error');
    }
  }

  async function installUpdate() {
    const update = state.latestUpdate;
    const ui = state.updateUi;
    if (!isUpdateAvailable(update) || !update.assetUrl || installInFlight(ui) || ui.checking || state.updateChannelBusy) return;
    ui.error = null;
    ui.progress = { phase: 'checking', received: 0, total: 0, percent: null, message: '' };
    renderUpdates();
    try {
      await invoke('install_update');
    } catch (error) {
      ui.installing = false;
      ui.progress = { phase: 'error', received: 0, total: 0, percent: 0, message: errorMessage(error) };
      renderUpdates();
      toast('Update not installed', errorMessage(error), 'error');
    }
  }

  async function openExternal(url) {
    if (!url) return;
    if (!IS_TAURI) { toast('Browser preview', `In Glint for Windows this opens ${url}`, 'info'); return; }
    try { await invoke('open_repo_url', { url }); }
    catch (error) { toast('Could not open the link', errorMessage(error), 'error'); }
  }

  /* ---------- Diagnostics ---------- */

  async function loadDiagnostics(force) {
    if (!force && state.diagnostics && Date.now() - state.diagnosticsLoadedFor < 2500) return;
    try {
      const diag = await invoke('get_diagnostics');
      state.diagnostics = diag;
      state.diagnosticsLoadedFor = Date.now();
      const log = (diag.logs || []).join('\n');
      setText($('#diag-log'), log || 'No log entries yet. Glint writes here when the engine starts, recovers, or saves a clip.');
      if (diag.tools) {
        const tools = state.tools || {};
        const encoders = (diag.tools.encoders || tools.encoders || []);
        const hw = [['nvenc', 'NVENC'], ['amf', 'AMF'], ['qsv', 'Quick Sync']].filter(([kind]) => ['h264', 'hevc', 'av1'].some((codec) => encoders.includes(`${codec}_${kind}`))).map(([, label]) => label);
        setText($('#adv-engine'), diag.tools.found ? `${diag.tools.version || 'FFmpeg'} · local` : 'FFmpeg not found · capture unavailable');
        setText($('#adv-encoders'), hw.length ? hw.join(' · ') : 'CPU only (x264 / x265)');
        setText($('#adv-capture'), diag.tools.hasDdagrab ? 'Desktop Duplication + GDI fallback' : 'GDI only');
      }
      if (diag.paths) setText($('#adv-data-dir'), diag.paths.dataDir || '—');
    } catch (error) {
      setText($('#diag-log'), `Could not load diagnostics: ${errorMessage(error)}`);
    }
  }

  function diagnosticsText() {
    const diag = state.diagnostics;
    if (!diag) return '';
    const tools = diag.tools || {};
    return [
      `Glint ${diag.version} diagnostics`,
      `Status: ${diag.statusLine}`,
      `Hotkeys: ${diag.hotkeys}`,
      `Engine: ${tools.found ? `${tools.version} at ${tools.ffmpegPath}` : 'FFmpeg not found'}`,
      `Encoders: ${(tools.encoders || []).join(', ') || 'none'}`,
      `Display capture: ddagrab=${!!tools.hasDdagrab} gdigrab=${!!tools.hasGdigrab}`,
      `Clips folder: ${diag.paths?.clipsDir || ''}`,
      `Data folder: ${diag.paths?.dataDir || ''}`,
      '',
      '--- Recent engine log ---',
      ...(diag.logs || []),
    ].join('\n');
  }

  async function copyDiagnostics() {
    await loadDiagnostics(true);
    const text = diagnosticsText();
    if (!text) { toast('Diagnostics not ready', 'Try again in a moment.', 'info'); return; }
    const ok = await copyText(text);
    if (ok) toast('Diagnostics copied', 'Paste them into a GitHub issue if you need help.', 'success');
    else toast('Could not copy diagnostics', 'Select the log text below and copy it with Ctrl+C.', 'error');
  }

  async function restartBuffer() {
    if (!state.status) return;
    const phase = state.status.phase;
    try {
      if (phase === 'off' || phase === 'error') {
        await invoke('start_buffer');
      } else {
        await invoke('stop_buffer');
        await sleep(280);
        await invoke('start_buffer');
      }
      toast('Buffer restarting', 'Glint is opening a fresh capture session with your current settings.', 'info');
      await refreshStatus();
    } catch (error) { toast('Could not restart the buffer', errorMessage(error), 'error'); }
  }

  async function resetDefaults() {
    const ok = await confirmAction({
      title: 'Restore default settings?',
      text: 'Capture, audio, clipping, storage, startup, and appearance settings return to their defaults. Your clips and folder choice stay in place.',
      okLabel: 'Restore defaults',
      danger: false,
    });
    if (!ok) return;
    const defaults = { ...DEFAULTS, saveFolder: '', systemAudioDevice: '', micDevice: '', toggleHotkey: '' };
    const saved = await commitConfig(defaults, { errorTitle: 'Could not restore defaults' });
    if (saved) {
      toast('Defaults restored', 'Glint reapplied the standard capture, audio, clipping, and appearance settings.', 'success');
      if (state.route === 'updates') renderUpdates();
    }
  }

  async function pickFolder() {
    try {
      const folder = await invoke('pick_folder');
      if (!folder) return;
      const saved = await commitConfig({ saveFolder: folder }, { errorTitle: 'Could not use that folder' });
      if (saved) {
        toast('Clips folder updated', `New clips will be saved in ${folder}. Old clips stay in their original folder.`, 'success');
        await refreshSystem();
        renderConfigUI();
      }
    } catch (error) { toast('Could not choose a folder', errorMessage(error), 'error'); }
  }

  async function openClipsFolder() {
    if (!IS_TAURI) { toast('Browser preview', 'In Glint for Windows this opens your clips folder in File Explorer.', 'info'); return; }
    try { await invoke('open_clips_folder'); }
    catch (error) { toast('Could not open the clips folder', errorMessage(error), 'error'); }
  }

  /* ---------- Settings bindings ---------- */

  function bindCheckbox(id, key, opts = {}) {
    $(id).addEventListener('change', (event) => {
      const checked = event.target.checked;
      const partial = { [key]: checked };
      if (opts.also) Object.assign(partial, opts.also(checked));
      commitConfig(partial, { success: opts.success ? opts.success(checked) : undefined, errorTitle: opts.errorTitle });
    });
  }

  function bindSelect(id, key, transform) {
    $(id).addEventListener('change', (event) => {
      let value = transform ? transform(event.target.value) : event.target.value;
      if (value === null) return;
      commitConfig({ [key]: value });
    });
  }

  function bindLiveRange(id, outputId, labelFn) {
    const input = $(id);
    input.addEventListener('input', () => {
      const value = Number(input.value);
      input.style.setProperty('--fill', `${((value - Number(input.min)) / (Number(input.max) - Number(input.min))) * 100}%`);
      setText($(outputId), labelFn(value));
    });
  }

  function bindCommittedRange(id, outputId, key, transform, labelFn, opts = {}) {
    const input = $(id);
    input.addEventListener('input', () => {
      const value = Number(input.value);
      input.style.setProperty('--fill', `${((value - Number(input.min)) / (Number(input.max) - Number(input.min))) * 100}%`);
      setText($(outputId), labelFn(value));
    });
    input.addEventListener('change', () => {
      let value = transform(Number(input.value));
      if (opts.beforeCommit) value = opts.beforeCommit(value);
      const partial = { [key]: value };
      if (opts.also) Object.assign(partial, opts.also(value, input));
      commitConfig(partial, { errorTitle: opts.errorTitle }).then((saved) => {
        if (!saved) { renderConfigUI(); if (state.status) renderStatus(state.status); }
      });
    });
  }

  function bindSettings() {
    // Capture
    bindSelect('#set-display', 'displayIndex', (value) => Number(value));
    $$('input[name="fps"]').forEach((radio) => radio.addEventListener('change', (event) => {
      if (event.target.checked) commitConfig({ fps: Number(event.target.value) });
    }));
    $('#set-codec').addEventListener('change', (event) => {
      const codec = event.target.value;
      let encoder = state.cfg.encoder;
      if (encoder !== 'auto' && !encoderAvailable(encoder, codec)) encoder = 'auto';
      commitConfig({ codec, encoder });
    });
    bindSelect('#set-encoder', 'encoder');
    bindSelect('#set-resolution', 'resolution');
    bindSelect('#set-backend', 'captureBackend');
    bindCheckbox('#set-cursor', 'drawCursor');
    bindCommittedRange('#set-bitrate', '#set-bitrate-value', 'bitrateMbps', (v) => clamp(Math.round(v), 4, 60), (v) => `${v} Mbps`);
    bindLiveRange('#set-bitrate', '#set-bitrate-value', (v) => `${v} Mbps`);

    // Audio
    bindCheckbox('#set-system-audio', 'systemAudio');
    bindSelect('#set-render-device', 'systemAudioDevice');
    bindCheckbox('#set-mic-enabled', 'micEnabled');
    bindCheckbox('#set-app-mixer', 'appMixer');
    bindSelect('#set-mic-device', 'micDevice');
    bindCommittedRange('#set-system-gain', '#set-system-gain-value', 'systemAudioGain', (v) => Number((Math.round(v) / 100).toFixed(2)), (v) => `${Math.round(v)}%`);
    bindCommittedRange('#set-mic-gain', '#set-mic-gain-value', 'micGain', (v) => Number((Math.round(v) / 100).toFixed(2)), (v) => `${Math.round(v)}%`);
    bindLiveRange('#set-system-gain', '#set-system-gain-value', (v) => `${v}%`);
    bindLiveRange('#set-mic-gain', '#set-mic-gain-value', (v) => `${v}%`);

    // Studio + clipping sliders
    bindCommittedRange('#quick-clip-range', '#quick-clip-value', 'clipSeconds', (v) => Math.round(v / 5) * 5, (v) => `${v} s`);
    bindCommittedRange('#set-clip-seconds', '#set-clip-seconds-value', 'clipSeconds', (v) => Math.round(v / 5) * 5, (v) => `${v} s`, {
      also: (value) => (value > state.cfg.bufferSeconds ? { bufferSeconds: value } : {}),
    });
    bindCommittedRange('#set-buffer-seconds', '#set-buffer-seconds-value', 'bufferSeconds', (v) => clamp(Math.round(v / 5) * 5, Math.max(15, state.cfg.clipSeconds), 600), (v) => formatClock(v), {
      errorTitle: 'Replay buffer not saved',
    });
    bindLiveRange('#set-clip-seconds', '#set-clip-seconds-value', (v) => `${v} s`);
    bindLiveRange('#set-buffer-seconds', '#set-buffer-seconds-value', (v) => formatClock(v));

    bindCheckbox('#set-sound', 'soundOnSave');
    bindCheckbox('#set-notify', 'notifyOnSave');
    bindCheckbox('#set-open-folder', 'openFolderAfterSave');

    // Storage
    $('#pick-folder').addEventListener('click', pickFolder);
    $('#open-folder').addEventListener('click', openClipsFolder);
    bindCheckbox('#set-cap-enabled', 'storageCapEnabled');
    $('#set-cap-gb').addEventListener('change', (event) => {
      const value = Math.round(clamp(Number(event.target.value) || 25, 1, 500));
      event.target.value = String(value);
      commitConfig({ storageCapGb: value }, { errorTitle: 'Library limit not saved' });
    });

    // Startup
    $('#set-auto-start').addEventListener('change', (event) => {
      const autoStart = event.target.checked;
      commitConfig({ autoStart }, {
        errorTitle: 'Could not change Windows startup',
        success: autoStart ? 'Glint will start with Windows and wait in the tray.' : 'Glint will no longer start with Windows.',
      }).then((saved) => { if (!saved) event.target.checked = !!state.cfg.autoStart; });
    });
    bindCheckbox('#set-start-minimized', 'startMinimized');
    bindCheckbox('#set-start-buffer', 'startBufferOnLaunch');
    bindCheckbox('#set-auto-recover', 'autoRecover');

    // Appearance
    $$('input[name="appearance"]').forEach((radio) => radio.addEventListener('change', (event) => {
      if (event.target.checked) commitConfig({ appearance: event.target.value });
    }));
    $$('input[name="accent"]').forEach((radio) => radio.addEventListener('change', (event) => {
      if (event.target.checked) commitConfig({ accent: event.target.value });
    }));
    bindCheckbox('#set-reduce-motion', 'reduceMotion');

    // Updates
    $$('input[name="channel"]').forEach((radio) => radio.addEventListener('change', async (event) => {
      if (!event.target.checked) return;
      const ui = state.updateUi;
      if (state.updateChannelBusy || ui.checking || installInFlight(ui)) { renderUpdates(); return; }
      const channel = event.target.value;
      state.updateChannelBusy = true;
      state.updateRequest += 1;
      renderUpdates();
      const saved = await commitConfig({ updateChannel: channel });
      state.updateChannelBusy = false;
      if (!saved) { renderUpdates(); return; }
      state.latestUpdate = null;
      state.updateUi = { checking: false, error: null, progress: null, installing: false };
      renderUpdates();
      await checkUpdates(true);
    }));
    bindCheckbox('#set-update-auto', 'updateCheckOnLaunch');
    $('#check-updates').addEventListener('click', () => checkUpdates(true));
    $('#install-update').addEventListener('click', installUpdate);
    $('#update-github').addEventListener('click', () => openExternal(state.latestUpdate?.htmlUrl || `${state.repoUrl}/releases`));
    $('#update-releases').addEventListener('click', () => openExternal(`${state.repoUrl}/releases`));
    $('#open-repo').addEventListener('click', () => openExternal(state.repoUrl));

    // Settings tabs
    $$('.settings-tab').forEach((btn) => btn.addEventListener('click', () => switchSettingsTab(btn.dataset.settings)));

    // Hotkeys
    $('#save-hotkey-button').addEventListener('click', () => startHotkeyRecording('save'));
    $('#toggle-hotkey-button').addEventListener('click', () => startHotkeyRecording('toggle'));
    $('#toggle-hotkey-clear').addEventListener('click', () => { endHotkeyRecording(); saveHotkey('toggle', ''); });

    // Advanced
    $('#adv-copy-diag').addEventListener('click', copyDiagnostics);
    $('#adv-open-logs').addEventListener('click', async () => {
      if (!IS_TAURI) { toast('Browser preview', 'In Glint for Windows this opens the folder with Glint logs and settings.', 'info'); return; }
      try { await invoke('open_data_folder'); } catch (error) { toast('Could not open the log folder', errorMessage(error), 'error'); }
    });
    $('#adv-restart-buffer').addEventListener('click', restartBuffer);
    $('#adv-reset').addEventListener('click', resetDefaults);

    // Studio actions
    $('#save-clip').addEventListener('click', triggerSave);
    $('#buffer-toggle').addEventListener('click', toggleBuffer);
    $('#enable-always-ready').addEventListener('click', enableAlwaysReady);
    $('#quick-to-settings').addEventListener('click', () => go('settings', { tab: 'clipping' }));
    $('#recent-open-library').addEventListener('click', () => go('library'));
    $('#capture-error-action').addEventListener('click', () => go('settings', { tab: 'advanced' }));
    $('#empty-start-buffer').addEventListener('click', toggleBuffer);
    $('#empty-open-settings').addEventListener('click', () => go('settings', { tab: 'clipping' }));
    $('#clear-search').addEventListener('click', clearSearch);

    // Library controls
    const searchInput = $('#library-search');
    searchInput.addEventListener('input', () => { state.search = searchInput.value; renderLibrary(); });
    $('#library-sort').addEventListener('change', (event) => { state.sort = event.target.value; renderLibrary(); });

    // Clip viewer controls
    $('#clip-dialog-close').addEventListener('click', closeClipDialog);
    $('#clip-dialog').addEventListener('close', () => {
      if (state.edit.timer) { clearInterval(state.edit.timer); state.edit.timer = 0; }
      state.edit.playing = false;
      state.edit.stemToken += 1;
      const video = $('#clip-video');
      try { video.pause(); video.removeAttribute('src'); video.load(); } catch (_) { /* ignore */ }
      suspendEditorAudio();
      teardownStemAudio();
      state.selectedClipId = null;
    });
    $('#clip-dialog').addEventListener('click', (event) => { if (event.target === $('#clip-dialog')) closeClipDialog(); });
    $('#clip-dialog').addEventListener('cancel', (event) => {
      if (!state.edit.busy) return;
      event.preventDefault();
      toast('Saving the edited copy', 'Wait for the copy to finish before closing.', 'info');
    });
    const video = $('#clip-video');
    video.addEventListener('error', () => {
      if (!IS_TAURI || !$('#clip-dialog').open || !video.getAttribute('src')) return;
      video.hidden = true;
      setHidden($('#player-fallback'), false);
      setText($('#player-fallback-text'), 'This preview cannot play in the current view, but the file is safe in your clips folder.');
    });
    $('#player-fallback-reveal').addEventListener('click', revealSelected);
    $('#clip-reveal').addEventListener('click', revealSelected);
    $('#clip-copy').addEventListener('click', copySelectedPath);
    $('#clip-pin').addEventListener('click', togglePinned);
    $('#clip-rename').addEventListener('click', () => openRenameDialog());
    $('#clip-delete').addEventListener('click', deleteSelected);

    // Clip editor
    let scrubbing = false;
    const timelineTrack = $('#timeline-track');
    const timelineSeek = (event) => {
      if (!state.edit.duration || state.edit.busy) return;
      const rect = timelineTrack.getBoundingClientRect();
      const ratio = clamp((event.clientX - rect.left) / Math.max(1, rect.width), 0, 1);
      if (state.edit.playing) pauseEditPlayback();
      seekEdit(ratio * state.edit.duration);
    };
    timelineTrack.addEventListener('pointerdown', (event) => {
      if ((event.button !== undefined && event.button !== 0) || state.edit.busy) return;
      scrubbing = true;
      try { timelineTrack.setPointerCapture(event.pointerId); } catch (_) { /* ignore */ }
      const rect = timelineTrack.getBoundingClientRect();
      const ratio = clamp((event.clientX - rect.left) / Math.max(1, rect.width), 0, 1);
      const hit = pieceAt(ratio * state.edit.duration);
      if (hit && hit.id !== state.edit.selectedPiece) {
        if (state.edit.playing) pauseEditPlayback();
        state.edit.selectedPiece = hit.id;
        refreshEditor();
      }
      timelineSeek(event);
    });
    timelineTrack.addEventListener('pointermove', (event) => { if (scrubbing) timelineSeek(event); });
    const endScrub = () => { scrubbing = false; };
    timelineTrack.addEventListener('pointerup', endScrub);
    timelineTrack.addEventListener('pointercancel', endScrub);

    // Draggable start and end handles on the timeline.
    const boundTimeAt = (event) => {
      const rect = timelineTrack.getBoundingClientRect();
      const ratio = clamp((event.clientX - rect.left) / Math.max(1, rect.width), 0, 1);
      return ratio * state.edit.duration;
    };
    let boundDrag = null;
    const endBoundDrag = (event) => {
      if (!boundDrag || (event && event.pointerId !== boundDrag.pointerId)) return;
      boundDrag.el.classList.remove('is-dragging');
      boundDrag = null;
    };
    const handleBoundKey = (edge, event) => {
      const edit = state.edit;
      const piece = editPiece();
      if (!edit.duration || edit.busy || !piece) return;
      const step = event.shiftKey ? 1000 : 100;
      const current = edge === 'start' ? piece.start : piece.end;
      let next;
      if (event.key === 'ArrowLeft' || event.key === 'ArrowDown') next = current - step;
      else if (event.key === 'ArrowRight' || event.key === 'ArrowUp') next = current + step;
      else if (event.key === 'Home') next = edge === 'start' ? 0 : piece.start + EDIT_MIN_PIECE_MS;
      else if (event.key === 'End') next = edge === 'start' ? piece.end - EDIT_MIN_PIECE_MS : edit.duration;
      else return;
      event.preventDefault();
      event.stopPropagation();
      setEditBoundFromTime(edge, next, false);
    };
    for (const [id, edge] of [['timeline-in', 'start'], ['timeline-out', 'end']]) {
      const handle = $(`#${id}`);
      handle.addEventListener('pointerdown', (event) => {
        const edit = state.edit;
        if ((event.button !== undefined && event.button !== 0) || edit.busy || !edit.duration) return;
        event.preventDefault();
        event.stopPropagation();
        // Keep the grab point under the pointer so the handle never jumps.
        const piece = editPiece();
        if (!piece) return;
        const current = edge === 'start' ? piece.start : piece.end;
        boundDrag = { edge, el: handle, pointerId: event.pointerId, offset: current - boundTimeAt(event) };
        handle.classList.add('is-dragging');
        if (edit.playing) pauseEditPlayback();
        try { handle.focus({ preventScroll: true }); } catch (_) { /* ignore */ }
        try { handle.setPointerCapture(event.pointerId); } catch (_) { /* ignore */ }
      });
      handle.addEventListener('pointermove', (event) => {
        if (!boundDrag || boundDrag.pointerId !== event.pointerId) return;
        event.preventDefault();
        setEditBoundFromTime(edge, boundTimeAt(event) + boundDrag.offset, true);
      });
      handle.addEventListener('pointerup', endBoundDrag);
      handle.addEventListener('pointercancel', endBoundDrag);
      handle.addEventListener('lostpointercapture', endBoundDrag);
      handle.addEventListener('keydown', (event) => handleBoundKey(edge, event));
    }
    timelineTrack.addEventListener('keydown', (event) => {
      const edit = state.edit;
      if (!edit.duration || edit.busy) return;
      const step = event.shiftKey ? 5000 : 1000;
      let next = edit.previewTime;
      if (event.key === 'ArrowLeft' || event.key === 'ArrowDown') next -= step;
      else if (event.key === 'ArrowRight' || event.key === 'ArrowUp') next += step;
      else if (event.key === 'Home') next = 0;
      else if (event.key === 'End') next = edit.duration;
      else return;
      event.preventDefault();
      if (edit.playing) pauseEditPlayback();
      seekEdit(next);
    });
    $('#trim-start').addEventListener('input', (event) => setEditBoundFromTime('start', Number(event.target.value), false));
    $('#trim-end').addEventListener('input', (event) => setEditBoundFromTime('end', Number(event.target.value), false));
    $$('input[name="edit-aspect"]').forEach((input) => input.addEventListener('change', (event) => {
      if (!event.target.checked) return;
      state.edit.aspect = event.target.value;
      refreshEditor();
    }));
    $$('input[name="edit-speed"]').forEach((input) => input.addEventListener('change', (event) => {
      if (!event.target.checked) return;
      state.edit.speed = Number(event.target.value) || 1;
      refreshEditor();
    }));
    $$('input[name="edit-look"]').forEach((input) => input.addEventListener('change', (event) => {
      if (!event.target.checked) return;
      state.edit.look = event.target.value;
      refreshEditor();
    }));
    $('#edit-keep-audio').addEventListener('change', (event) => {
      state.edit.muted = !event.target.checked;
      refreshEditor();
    });
    for (const [id, key] of [['edit-volume', 'volume'], ['edit-left', 'left'], ['edit-right', 'right']]) {
      $(`#${id}`).addEventListener('input', (event) => {
        if (state.edit.busy) return;
        state.edit[key] = clamp((Number(event.target.value) || 0) / 100, 0, 2);
        refreshEditor();
      });
    }
    $('#edit-play').addEventListener('click', toggleEditPlayback);
    $('#edit-set-in').addEventListener('click', () => setEditBound('start'));
    $('#edit-set-out').addEventListener('click', () => setEditBound('end'));
    $('#edit-split').addEventListener('click', splitPieceAtPlayhead);
    $('#edit-delete-piece').addEventListener('click', deleteSelectedPiece);
    $('#edit-add-bleep').addEventListener('click', addBleepForSelectedPiece);
    $('#edit-bleep-list').addEventListener('click', (event) => {
      const button = event.target.closest('[data-bleep-remove]');
      if (button) removeBleep(Number(button.dataset.bleepRemove));
    });
    $('#edit-tracks').addEventListener('input', (event) => {
      const input = event.target.closest('[data-track-range]');
      if (!input || state.edit.busy) return;
      const track = Number(input.dataset.trackRange);
      const gain = clamp((Number(input.value) || 0) / 100, 0, 2);
      state.edit.tracks[track] = gain;
      if (gain > 0) state.edit.lastGains[track] = gain;
      refreshEditor();
    });
    $('#edit-tracks').addEventListener('click', (event) => {
      const button = event.target.closest('[data-track-mute]');
      if (!button || state.edit.busy) return;
      const track = Number(button.dataset.trackMute);
      const edit = state.edit;
      const current = stemGainValue(track);
      if (current > 0) { edit.lastGains[track] = current; edit.tracks[track] = 0; }
      else { edit.tracks[track] = edit.lastGains[track] || 1; }
      refreshEditor();
    });
    $('#edit-reset').addEventListener('click', resetEditor);
    $('#edit-save').addEventListener('click', saveEditedCopy);

    // Keep the editor preview and playhead in step with the video element.
    video.addEventListener('timeupdate', () => {
      const edit = state.edit;
      if (!$('#clip-dialog').open || !IS_TAURI || !edit.duration) return;
      if (edit.playing) return; // editPlaybackTick handles piece skips, app tracks, and the playhead
      edit.previewTime = clamp(video.currentTime * 1000, 0, edit.duration);
      refreshTimelineUi();
    });
    video.addEventListener('play', () => {
      const edit = state.edit;
      if (!edit.duration) return;
      try { video.playbackRate = Number(edit.speed) || 1; } catch (_) { /* ignore */ }
      resumeEditorAudio();
      if (!edit.playing) {
        edit.playing = true;
        const piece = pieceAt(video.currentTime * 1000);
        const start = piece || playbackStart() || edit.pieces[0];
        edit.playPieceId = start ? start.id : 0;
        edit.mockAt = performance.now();
        syncStemAudio(true, video.currentTime * 1000);
        if (edit.timer) clearInterval(edit.timer);
        edit.timer = setInterval(editPlaybackTick, 60);
        updatePlayButton();
      }
    });
    video.addEventListener('pause', () => {
      if (state.edit.playing) pauseEditPlayback();
    });
    video.addEventListener('ended', () => {
      if (state.edit.playing) pauseEditPlayback();
    });
    window.addEventListener('resize', () => { if ($('#clip-dialog').open) fitPreviewFrame(); });

    // Confirm dialog
    $('#confirm-ok').addEventListener('click', () => settleConfirm(true));
    $('#confirm-cancel').addEventListener('click', () => settleConfirm(false));
    $('#confirm-dialog').addEventListener('cancel', (event) => { event.preventDefault(); settleConfirm(false); });
    $('#confirm-dialog').addEventListener('close', () => {
      if (state.confirmResolver) { const resolve = state.confirmResolver; state.confirmResolver = null; resolve(false); }
    });

    // Rename dialog
    $('#rename-ok').addEventListener('click', submitRename);
    $('#rename-cancel').addEventListener('click', closeRenameDialog);
    $('#rename-input').addEventListener('input', () => setHidden($('#rename-error'), true));
    $('#rename-input').addEventListener('keydown', (event) => {
      if (event.key === 'Enter') { event.preventDefault(); submitRename(); }
    });
    $('#rename-dialog').addEventListener('cancel', (event) => { event.preventDefault(); if (!state.renameBusy) closeRenameDialog(); });

    // Window chrome
    $('#win-min').addEventListener('click', () => { const win = appWindow(); if (win) win.minimize().catch(() => {}); });
    $('#win-close').addEventListener('click', () => { const win = appWindow(); if (win) win.hide().catch(() => {}); });
    $('.titlebar').addEventListener('dblclick', (event) => {
      if (!IS_TAURI || event.target.closest('button')) return;
      if (event.target.closest('[data-tauri-drag-region]')) { appWindow().toggleMaximize().catch(() => {}); }
    });

    // Card actions menu
    const clipMenu = $('#clip-menu');
    clipMenu.addEventListener('click', (event) => {
      const item = event.target.closest('[data-menu-action]');
      if (item) runCardAction(item.dataset.menuAction);
    });
    clipMenu.addEventListener('keydown', (event) => {
      const items = $$('.clip-menu-item', clipMenu);
      const index = items.indexOf(document.activeElement);
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        if (!items.length) return;
        const next = event.key === 'ArrowDown' ? (index + 1 + items.length) % items.length : (index - 1 + items.length) % items.length;
        items[next].focus();
      } else if (event.key === 'Home' || event.key === 'End') {
        event.preventDefault();
        if (items.length) items[event.key === 'Home' ? 0 : items.length - 1].focus();
      } else if (event.key === 'Escape' || event.key === 'Tab') {
        event.preventDefault();
        closeCardMenu(true);
      }
    });
    window.addEventListener('resize', () => closeCardMenu());
    window.addEventListener('scroll', () => closeCardMenu(), true);

    // Global keys and delegated clicks
    window.addEventListener('keydown', handleHotkeyKeydown, true);
    document.addEventListener('click', (event) => {
      const routeEl = event.target.closest('[data-route]');
      if (routeEl) { go(routeEl.dataset.route); return; }
      const menuBtn = event.target.closest('[data-clip-menu]');
      if (menuBtn) { event.preventDefault(); event.stopPropagation(); openCardMenu(menuBtn.dataset.clipMenu, menuBtn); return; }
      if (!event.target.closest('#clip-menu')) closeCardMenu();
      const card = event.target.closest('.clip-card-main');
      if (card && card.dataset.clipId) openClipDialog(card.dataset.clipId);
    }, true);
    document.addEventListener('contextmenu', (event) => {
      const card = event.target.closest('.clip-card');
      if (!card || !card.dataset.clipId) return;
      const menuBtn = $('[data-clip-menu]', card);
      if (!menuBtn) return;
      event.preventDefault();
      if (state.cardMenuId !== card.dataset.clipId) openCardMenu(card.dataset.clipId, menuBtn);
    });
    document.addEventListener('error', (event) => {
      const img = event.target;
      if (!img || !img.classList || !img.classList.contains('clip-thumb-img') || !img.parentElement) return;
      const fallback = document.createElement('span');
      fallback.className = 'clip-thumb-fallback';
      fallback.innerHTML = '<img src="assets/logo.svg" alt=""><span>Preview unavailable</span>';
      img.parentElement.insertBefore(fallback, img.nextSibling);
      img.remove();
    }, true);
    window.addEventListener('error', (event) => {
      console.error('Glint UI error:', event.message);
    });
    document.addEventListener('visibilitychange', () => {
      if (!document.hidden && state.booted) { refreshStatus(); refreshDisk(); }
    });
    window.addEventListener('focus', () => { if (state.booted) refreshStatus(); });
  }

  function clearSearch() {
    state.search = '';
    $('#library-search').value = '';
    renderLibrary();
    $('#library-search').focus();
  }

  /* ---------- Boot ---------- */

  function hideBootScreen() {
    const boot = $('#boot-screen');
    if (!boot) return;
    boot.style.transition = 'opacity 0.25s ease';
    boot.style.opacity = '0';
    boot.style.pointerEvents = 'none';
    setTimeout(() => boot.remove(), 300);
  }

  function showBootError(error) {
    const boot = $('#boot-screen');
    if (!boot) return;
    boot.innerHTML = '';
    const box = document.createElement('div');
    box.style.cssText = 'max-width:420px;text-align:center;display:flex;flex-direction:column;align-items:center;gap:10px;padding:24px;';
    const img = document.createElement('img');
    img.src = 'assets/logo.svg'; img.alt = ''; img.width = 56; img.height = 56;
    const h = document.createElement('p');
    h.style.cssText = 'margin:0;font-size:18px;font-weight:750;color:#EEF4FF;';
    h.textContent = 'Glint could not load its settings.';
    const p = document.createElement('p');
    p.style.cssText = 'margin:0;font-size:13px;line-height:1.6;color:#BCCAE2;';
    p.textContent = `${errorMessage(error)} Close Glint from the tray and open it again. If this keeps happening, check the log in %APPDATA%\\Glint.`;
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'btn btn-primary';
    button.textContent = 'Try again';
    button.addEventListener('click', () => window.location.reload());
    box.append(img, h, p, button);
    boot.appendChild(box);
    boot.style.opacity = '1';
  }

  function applyBootstrap(data) {
    state.cfg = data.config;
    state.status = data.status;
    state.library = (data.library && data.library.clips) || [];
    state.system = data.system || { displays: [], audio: { render: [], capture: [] } };
    state.tools = data.tools || {};
    state.paths = data.paths || null;
    state.disk = data.disk || null;
    state.version = data.version || '1.0.0';
    state.repoUrl = data.repoUrl || state.repoUrl;
    state.latestUpdate = data.latestUpdate || null;
    setText($('#sidebar-version'), `v${state.version} · MIT`);
    applyAppearance();
    renderConfigUI();
    renderStatus(state.status);
    renderLibrary();
    renderUpdates();
    go('studio');
  }

  async function boot() {
    bindSettings();
    state.notifiedUpdateVersion = loadNotifiedVersion();
    await registerEvents();
    try {
      const data = await invoke('get_bootstrap');
      applyBootstrap(data);
      state.booted = true;
      await refreshStatus();
      refreshDisk();
      if (state.cfg.updateCheckOnLaunch) setTimeout(() => { if (state.booted) checkUpdates(false); }, 900);
      // Re-check every 6 hours while Glint runs, including when the window is closed to the tray.
      setInterval(() => {
        if (!state.booted || !state.cfg || !state.cfg.updateCheckOnLaunch) return;
        const ui = state.updateUi;
        if (ui.checking || installInFlight(ui)) return;
        if (Date.now() - state.lastUpdateCheckAt >= AUTO_CHECK_INTERVAL_MS) checkUpdates(false);
      }, 60 * 1000);
      setInterval(() => { if (!document.hidden) refreshStatus(); }, 700);
      setInterval(() => { if (!document.hidden && state.route === 'settings' && state.settingsTab === 'advanced') loadDiagnostics(false); }, 4000);
      hideBootScreen();
    } catch (error) {
      console.error('Glint boot failed', error);
      showBootError(error);
    }
  }

  if (document.readyState === 'loading') document.addEventListener('DOMContentLoaded', boot);
  else boot();
})();
