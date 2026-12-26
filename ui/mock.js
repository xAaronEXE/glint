/* Browser preview layer for the Glint UI. The real Windows app never loads this. */
(() => {
  'use strict';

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

  const GB = 1024 * 1024 * 1024;
  const MB = 1024 * 1024;
  const clone = (value) => JSON.parse(JSON.stringify(value));
  const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
  const listeners = new Map();

  function emit(event, payload) {
    for (const cb of listeners.get(event) || []) {
      try { cb({ event, id: 0, payload }); } catch (error) { console.error(error); }
    }
  }

  function listen(event, cb) {
    const list = listeners.get(event) || [];
    list.push(cb);
    listeners.set(event, list);
    return Promise.resolve(() => {
      const current = listeners.get(event) || [];
      listeners.set(event, current.filter((fn) => fn !== cb));
    });
  }

  function normalize(input) {
    const c = { ...DEFAULTS, ...input };
    if (![30, 60, 120, 144].includes(Number(c.fps))) c.fps = 60;
    c.bitrateMbps = Math.min(60, Math.max(4, Math.round(Number(c.bitrateMbps) || 16)));
    c.bufferSeconds = Math.min(600, Math.max(15, Math.round(Number(c.bufferSeconds) || 120)));
    c.clipSeconds = Math.min(300, Math.max(5, Math.round(Number(c.clipSeconds) || 30)));
    if (c.clipSeconds > c.bufferSeconds) c.bufferSeconds = c.clipSeconds;
    c.systemAudioGain = Math.min(1, Math.max(0, Number(c.systemAudioGain) || 0));
    c.micGain = Math.min(1, Math.max(0, Number(c.micGain) || 0));
    c.storageCapGb = Math.min(500, Math.max(1, Math.round(Number(c.storageCapGb) || 25)));
    if (!c.saveHotkey) c.saveHotkey = 'F8';
    if (c.saveHotkey === c.toggleHotkey) c.toggleHotkey = '';
    return c;
  }

  function engineSignature(c) {
    return JSON.stringify([c.bufferSeconds, c.fps, c.bitrateMbps, c.codec, c.encoder, c.resolution, c.displayIndex, c.drawCursor, c.captureBackend, c.systemAudio, c.systemAudioDevice, c.systemAudioGain, c.micEnabled, c.micDevice, c.micGain, c.appMixer]);
  }

  function mockThumb(index) {
    const sets = [
      ['#0A1B33', '#86F7D4', '#2A5B88', '#0B1220'],
      ['#1C1530', '#FFB38A', '#6E3A5A', '#0A0D18'],
      ['#071F2C', '#7DC4FF', '#176A76', '#061018'],
    ];
    const [a, b, c, d] = sets[index % sets.length];
    const svg = `<svg xmlns="http://www.w3.org/2000/svg" width="640" height="360" viewBox="0 0 640 360"><defs><linearGradient id="g" x1="0" y1="0" x2="1" y2="1"><stop stop-color="${a}"/><stop offset="1" stop-color="${d}"/></linearGradient><radialGradient id="h" cx=".72" cy=".28" r=".62"><stop stop-color="${b}" stop-opacity=".92"/><stop offset="1" stop-color="${b}" stop-opacity="0"/></radialGradient></defs><rect width="640" height="360" fill="url(#g)"/><rect width="640" height="360" fill="url(#h)"/><path d="M0 262 C120 204 210 306 326 248 S530 198 640 250 V360 H0Z" fill="${c}" opacity=".76"/><path d="M0 310 C150 270 260 330 390 296 S560 270 640 300 V360 H0Z" fill="${d}" opacity=".66"/><circle cx="468" cy="116" r="50" fill="none" stroke="${b}" stroke-width="6" opacity=".88"/><circle cx="468" cy="116" r="11" fill="${b}"/><path d="M78 88h128M78 110h76" stroke="#EAF6FF" stroke-width="8" stroke-linecap="round" opacity=".82"/></svg>`;
    return 'data:image/svg+xml;charset=utf-8,' + encodeURIComponent(svg);
  }

  const SYSTEM = {
    displays: [
      { index: 0, label: 'Display 1 · 2560 × 1440', deviceName: '\\\\.\\DISPLAY1', width: 2560, height: 1440, x: 0, y: 0, primary: true },
      { index: 1, label: 'Display 2 · 1920 × 1080', deviceName: '\\\\.\\DISPLAY2', width: 1920, height: 1080, x: 2560, y: 0, primary: false },
    ],
    audio: {
      render: [
        { id: 'render-default', name: 'Speakers (Realtek Audio)', isDefault: true },
        { id: 'render-hdmi', name: 'NVIDIA High Definition Audio', isDefault: false },
      ],
      capture: [
        { id: 'capture-default', name: 'Microphone (USB Headset)', isDefault: true },
      ],
    },
  };

  const TOOLS = {
    found: true,
    ffmpegPath: 'C:\\Program Files\\Glint\\bin\\ffmpeg.exe',
    version: 'FFmpeg 7.1 essentials',
    encoders: ['h264_nvenc', 'hevc_nvenc', 'av1_nvenc', 'h264_amf', 'hevc_amf', 'av1_amf', 'h264_qsv', 'hevc_qsv', 'av1_qsv', 'libx264', 'libx265', 'aac', 'libopus'],
    hasDdagrab: true,
    hasGdigrab: true,
  };

  function create() {
    let cfg = normalize({});
    let phase = 'live';
    let liveSince = Date.now();
    let baseAvailable = 87.4;
    let startToken = 0;
    let memoryJitter = 0;
    const paths = {
      dataDir: 'C:\\Users\\Demo\\AppData\\Roaming\\Glint',
      clipsDir: 'C:\\Users\\Demo\\Videos\\Glint',
      defaultClipsDir: 'C:\\Users\\Demo\\Videos\\Glint',
      bufferDir: 'C:\\Users\\Demo\\AppData\\Local\\Glint\\buffer',
      logFile: 'C:\\Users\\Demo\\AppData\\Roaming\\Glint\\glint.log',
    };
    const version = '1.2.1';
    const repoUrl = 'https://github.com/xAaronEXE/glint';
    const now = Date.now();

    let lib = [
      {
        id: 'Glint_2026-12-24_21-14-08', path: 'C:\\Users\\Demo\\Videos\\Glint\\Glint_2026-12-24_21-14-08.mp4',
        fileName: 'Glint_2026-12-24_21-14-08.mp4', title: 'Glint_2026-12-24_21-14-08', createdAt: now - 12 * 60 * 1000,
        durationMs: 30000, sizeBytes: Math.round(58.6 * MB), width: 2560, height: 1440, fps: 60, codec: 'h264', encoder: 'h264',
        pinned: false, thumbnail: mockThumb(0), source: 'buffer',
        stems: [
          { name: 'Discord', track: 1, startMs: 0, endMs: 30000 },
          { name: 'YouTube', track: 2, startMs: 0, endMs: 30000 },
          { name: 'Spotify', track: 3, startMs: 0, endMs: 30000 },
          { name: 'GloryToTheHeroes', track: 4, startMs: 0, endMs: 30000 },
        ],
      },
      {
        id: 'Glint_2026-12-24_19-02-41', path: 'C:\\Users\\Demo\\Videos\\Glint\\Glint_2026-12-24_19-02-41.mp4',
        fileName: 'Glint_2026-12-24_19-02-41.mp4', title: 'Glint_2026-12-24_19-02-41', createdAt: now - 2.4 * 3600 * 1000,
        durationMs: 60000, sizeBytes: Math.round(119.3 * MB), width: 2560, height: 1440, fps: 60, codec: 'h264', encoder: 'h264',
        pinned: true, thumbnail: mockThumb(1), source: 'buffer', stems: [],
      },
      {
        id: 'Glint_2026-12-23_16-48-05_edit', path: 'C:\\Users\\Demo\\Videos\\Glint\\Glint_2026-12-23_16-48-05_edit.mp4',
        fileName: 'Glint_2026-12-23_16-48-05_edit.mp4', title: 'Glint_2026-12-23_16-48-05_edit', createdAt: now - 26 * 3600 * 1000,
        durationMs: 18400, sizeBytes: Math.round(34.1 * MB), width: 2560, height: 1440, fps: 60, codec: 'h264', encoder: 'libx264',
        pinned: false, thumbnail: mockThumb(2), source: 'edit', stems: [],
      },
    ];

    const logs = [
      '[21:10:02] Glint 1.2.1 started. Engine: FFmpeg 7.1 essentials.',
      '[21:10:02] Buffer start requested.',
      '[21:10:03] Starting buffer: NVIDIA NVENC · H.264 / Desktop Duplication / 60 fps / 16 Mbps / 120s replay / audio on',
      '[21:10:04] Buffer is live with NVIDIA NVENC and Desktop Duplication. First frames are in the ring.',
      '[21:14:06] Clip saved: Glint_2026-12-24_21-14-08.mp4 (30.0s, 58.6 MB)',
      '[21:15:20] Storage cap: removed 0.0 MB of old clips.',
      '[21:22:40] Saved an edited copy: Glint_2026-12-23_16-48-05_edit.mp4',
    ];

    function startBuffer() {
      if (phase === 'live' || phase === 'starting') return;
      phase = 'starting';
      baseAvailable = 0;
      const token = ++startToken;
      setTimeout(() => {
        if (token !== startToken) return;
        phase = 'live';
        liveSince = Date.now();
        baseAvailable = 0;
      }, 1000);
    }

    function stopBuffer() {
      startToken++;
      phase = 'off';
    }

    function bufferEstimateBytes() {
      const audioOn = cfg.systemAudio || cfg.micEnabled;
      const rawStems = audioOn && cfg.appMixer !== false ? 7 * 192000 : 0;
      const bytesPerSecond = (cfg.bitrateMbps * 1e6) / 8 + (audioOn ? 24000 : 0) + rawStems;
      return Math.round(bytesPerSecond * (Math.max(cfg.bufferSeconds, cfg.clipSeconds) + 8));
    }

    function diskInfo() {
      const libraryBytes = lib.reduce((sum, clip) => sum + clip.sizeBytes, 0);
      return {
        clipsDir: paths.clipsDir,
        freeBytes: 412 * GB,
        totalBytes: 1000 * GB,
        libraryBytes,
        libraryCount: lib.length,
        bufferEstimateBytes: bufferEstimateBytes(),
        capBytes: cfg.storageCapEnabled ? cfg.storageCapGb * GB : 0,
      };
    }

    function statusSnapshot() {
      const live = phase === 'live';
      const avail = live ? Math.min(cfg.bufferSeconds, baseAvailable + (Date.now() - liveSince) / 1000) : 0;
      const t = Date.now() / 1000;
      return {
        phase,
        detail: live ? 'Capturing your display with NVIDIA NVENC at ' + cfg.fps + ' fps.'
          : phase === 'starting' ? 'Opening NVIDIA NVENC with Desktop Duplication…'
          : phase === 'recovering' ? 'Capture stopped. Reconnecting with the next safe option…'
          : phase === 'error' ? 'The capture engine stopped. Auto-recover is off, so start the buffer again when you are ready.'
          : 'Buffer is stopped.',
        encoder: live || phase === 'starting' || phase === 'recovering' ? 'NVIDIA NVENC · ' + ({ h264: 'H.264', hevc: 'HEVC', av1: 'AV1' }[cfg.codec] || 'H.264') : '',
        capture: live || phase === 'starting' || phase === 'recovering' ? 'Desktop Duplication' : '',
        fps: live ? 59.8 + Math.sin(t / 3) * 0.15 : 0,
        targetFps: cfg.fps,
        bitrateMbps: live ? 15.7 + Math.sin(t / 2.2) * 0.25 : 0,
        bufferFillPercent: live ? Math.min(100, (avail / Math.max(1, cfg.bufferSeconds)) * 100) : 0,
        bufferAvailableSeconds: live ? avail : 0,
        uptimeSeconds: live ? Math.max(0, (Date.now() - liveSince) / 1000) : 0,
        droppedFrames: 0,
        restarts: 0,
        totalClips: lib.length,
        lastError: phase === 'error' ? 'No video frames arrived. The display capture path did not start.' : null,
        audio: live ? (cfg.systemAudio && cfg.micEnabled ? 'Desktop audio + microphone' : cfg.systemAudio ? 'Desktop audio' : cfg.micEnabled ? 'Microphone' : 'Off') : 'Off',
        sessionId: 1,
        enginePid: null,
        keptRing: false,
        appMemoryMb: 46.2 + Math.sin(t / 5) * 0.8,
        engineMemoryMb: live ? 112.4 + Math.sin(t / 4) * 1.6 : 0,
      };
    }

    function friendly(kind) {
      return ({
        h264: [{ kind: 'nvenc', label: 'NVIDIA NVENC' }, { kind: 'amf', label: 'AMD AMF' }, { kind: 'qsv', label: 'Intel Quick Sync' }],
        hevc: [{ kind: 'nvenc', label: 'NVIDIA NVENC' }, { kind: 'amf', label: 'AMD AMF' }, { kind: 'qsv', label: 'Intel Quick Sync' }],
        av1: [{ kind: 'nvenc', label: 'NVIDIA NVENC' }, { kind: 'amf', label: 'AMD AMF' }, { kind: 'qsv', label: 'Intel Quick Sync' }],
      }[cfg.codec] || []).find((item) => item.kind === kind)?.label || kind;
    }

    async function invoke(command, args = {}) {
      switch (command) {
        case 'get_bootstrap':
          return {
            config: clone(cfg), status: statusSnapshot(), library: { version: 1, clips: clone(lib) },
            system: clone(SYSTEM), tools: clone(TOOLS), paths: clone(paths), disk: diskInfo(), version, latestUpdate: null,
            repoUrl, startedMinimized: false,
          };
        case 'get_status': return statusSnapshot();
        case 'get_disk_info': return diskInfo();
        case 'refresh_system': return clone(SYSTEM);
        case 'start_buffer': startBuffer(); return null;
        case 'stop_buffer': stopBuffer(); return null;
        case 'toggle_buffer': if (phase === 'off' || phase === 'error') startBuffer(); else stopBuffer(); return null;
        case 'save_clip': {
          if (phase !== 'live') {
            const message = phase === 'starting' || phase === 'recovering' ? 'The buffer is still getting ready. Try again in a moment.' : 'The buffer is stopped. Start it before saving a clip.';
            emit('clip-failed', { error: message });
            throw new Error(message);
          }
          emit('clip-saving', { seconds: cfg.clipSeconds });
          await sleep(900);
          const created = Date.now();
          const bytesPerSecond = (cfg.bitrateMbps * 1e6) / 8 + (cfg.systemAudio || cfg.micEnabled ? 24000 : 0);
          const stem = 'Glint_' + new Date(created).toISOString().slice(0, 19).replace('T', '_').replace(/:/g, '-');
          const clip = {
            id: stem, path: paths.clipsDir + '\\' + stem + '.mp4', fileName: stem + '.mp4', title: stem, createdAt: created,
            durationMs: cfg.clipSeconds * 1000, sizeBytes: Math.round(bytesPerSecond * cfg.clipSeconds),
            width: 2560, height: 1440, fps: cfg.fps, codec: cfg.codec === 'hevc' ? 'hevc' : cfg.codec === 'av1' ? 'av1' : 'h264', encoder: cfg.codec,
            pinned: false, thumbnail: mockThumb(lib.length), source: 'buffer',
            stems: cfg.appMixer !== false && (cfg.systemAudio || cfg.micEnabled) ? [
              { name: 'Discord', track: 1, startMs: 0, endMs: cfg.clipSeconds * 1000 },
              { name: 'YouTube', track: 2, startMs: 0, endMs: cfg.clipSeconds * 1000 },
              { name: 'Game', track: 3, startMs: 0, endMs: cfg.clipSeconds * 1000 },
            ] : [],
          };
          lib.unshift(clip);
          emit('clip-saved', clone(clip));
          return clone(clip);
        }
        case 'save_config': {
          const next = normalize(args.new || {});
          const oldSig = engineSignature(cfg);
          cfg = next;
          paths.clipsDir = cfg.saveFolder || paths.defaultClipsDir;
          if (engineSignature(cfg) !== oldSig && phase !== 'off' && phase !== 'error') {
            phase = 'starting';
            baseAvailable = 0;
            const token = ++startToken;
            setTimeout(() => { if (token === startToken) { phase = 'live'; liveSince = Date.now(); baseAvailable = 0; } }, 1100);
          }
          emit('config-changed', clone(cfg));
          return clone(cfg);
        }
        case 'pick_folder': return 'C:\\Users\\Demo\\Videos\\Glint';
        case 'delete_clip': lib = lib.filter((clip) => clip.id !== args.id); emit('library-changed', clone(lib)); return { version: 1, clips: clone(lib) };
        case 'set_pinned': {
          const clip = lib.find((item) => item.id === args.id);
          if (clip) clip.pinned = !!args.pinned;
          emit('library-changed', clone(lib));
          return { version: 1, clips: clone(lib) };
        }
        case 'rename_clip': {
          const clip = lib.find((item) => item.id === args.id);
          if (!clip) throw new Error('That clip is no longer in the library.');
          const name = String(args.name || '').trim().replace(/[<>:"/\\|?*]/g, ' ').replace(/\s+/g, ' ').slice(0, 80);
          if (!name) throw new Error('Enter a name for the clip.');
          clip.title = name;
          clip.fileName = name + '.mp4';
          clip.path = paths.clipsDir + '\\' + clip.fileName;
          emit('library-changed', clone(lib));
          return { version: 1, clips: clone(lib) };
        }
        case 'preview_stems': {
          const clip = lib.find((item) => item.id === args.id);
          if (!clip) throw new Error('That clip is no longer in the library.');
          // Browser preview has no WAV files: the mixer rows still work.
          return (clip.stems || []).map((s) => ({ track: s.track, name: s.name, path: '' }));
        }
        case 'edit_clip': {
          const clip = lib.find((item) => item.id === args.id);
          if (!clip) throw new Error('That clip is no longer in the library.');
          const o = args.options || {};
          const rawSegments = Array.isArray(o.segments) && o.segments.length
            ? o.segments.map((s) => ({
              start: Math.max(0, Math.min(clip.durationMs, Number(s.startMs) || 0)),
              end: Number(s.endMs) > 0 ? Math.min(clip.durationMs, Number(s.endMs)) : clip.durationMs,
            })).filter((s) => s.end - s.start >= 50).sort((a, b) => a.start - b.start)
            : [{
              start: Math.max(0, Number(o.startMs) || 0),
              end: Number(o.endMs) > 0 ? Math.min(Number(o.endMs), clip.durationMs) : clip.durationMs,
            }];
          for (let i = 1; i < rawSegments.length; i += 1) {
            if (rawSegments[i].start < rawSegments[i - 1].end) throw new Error('Pieces cannot overlap. Move one of them first.');
          }
          const kept = rawSegments.reduce((sum, s) => sum + Math.max(0, s.end - s.start), 0);
          if (kept < 500) throw new Error('Keep at least half a second of video.');
          await sleep(1100);
          const created = Date.now();
          const stamp = new Date(created).toISOString().slice(0, 19).replace('T', '_').replace(/:/g, '-');
          const stem = 'Glint_' + stamp + '_edit';
          const speed = [0.5, 1, 1.5, 2].includes(Number(o.speed)) ? Number(o.speed) : 1;
          const durationMs = Math.max(1, Math.round(kept / speed));
          const ratio = { '16:9': 16 / 9, '1:1': 1, '9:16': 9 / 16, '4:5': 4 / 5 }[o.aspect];
          let width = clip.width, height = clip.height;
          if (ratio && width > 0 && height > 0) {
            if (width / height > ratio) width = Math.max(2, Math.round((height * ratio) / 2) * 2);
            else height = Math.max(2, Math.round((width / ratio) / 2) * 2);
          }
          const gain = (value) => (Number.isFinite(Number(value)) ? Math.min(2, Math.max(0, Number(value))) : 1);
          const volume = gain(o.volume);
          const left = gain(o.left);
          const right = gain(o.right);
          const sourceStems = Array.isArray(clip.stems) ? clip.stems : [];
          const stemMode = sourceStems.length > 0;
          const tracks = stemMode ? sourceStems.map((s) => ({
            track: s.track,
            gain: gain((Array.isArray(o.tracks) ? o.tracks : []).find((t) => Number(t.track) === Number(s.track))?.gain ?? 1),
          })) : [];
          const overlapKeep = (list) => {
            const out = [];
            for (const bleep of list) {
              const startB = Math.max(0, Math.min(clip.durationMs, Number(bleep.startMs) || 0));
              const endB = Number(bleep.endMs) > 0 ? Math.min(clip.durationMs, Number(bleep.endMs)) : clip.durationMs;
              for (const seg of rawSegments) {
                const from = Math.max(startB, seg.start);
                const to = Math.min(endB, seg.end);
                if (to - from >= 50) out.push([from, to]);
              }
            }
            return out;
          };
          const bleeps = o.muted ? [] : overlapKeep(Array.isArray(o.bleeps) ? o.bleeps : []);
          const silent = stemMode ? !!o.muted : (!!o.muted || (volume * left <= 0.0001 && volume * right <= 0.0001));
          const trackBytes = stemMode ? Math.round(((sourceStems.length * 16000) * durationMs) / 1000) : 0;
          const audioBytes = (silent && !bleeps.length ? 0 : Math.round((24000 * durationMs) / 1000)) + trackBytes;
          const copy = {
            ...clone(clip), id: stem, title: stem, fileName: stem + '.mp4', path: paths.clipsDir + '\\' + stem + '.mp4', createdAt: created,
            durationMs, width, height, sizeBytes: Math.round((cfg.bitrateMbps * 1e6 / 8) * (durationMs / 1000)) + audioBytes, source: 'edit', encoder: 'libx264',
            stems: stemMode ? sourceStems.map((s) => ({ name: s.name, track: s.track, startMs: 0, endMs: durationMs })) : [],
          };
          lib.unshift(copy);
          emit('library-changed', clone(lib));
          return clone(copy);
        }
        case 'reveal_clip': case 'open_clips_folder': case 'open_data_folder': case 'open_repo_url': case 'quit_app': return null;
        case 'check_update': {
          await sleep(650);
          const channel = args.channel || cfg.updateChannel;
          if (channel !== 'beta') {
            return {
              channel: 'stable', currentVersion: version, latestVersion: version, available: false, status: 'current',
              title: `Glint ${version}`, notes: '', publishedAt: new Date().toISOString(),
              htmlUrl: `https://github.com/xAaronEXE/glint/releases/tag/v${version}`,
              assetName: '', assetUrl: '', assetSize: 0, checksumUrl: null, preview: true,
            };
          }
          return {
            channel: 'beta', currentVersion: version, latestVersion: '1.3.0-beta.1', available: true, status: 'available',
            title: 'Glint 1.3.0-beta.1', publishedAt: new Date().toISOString(), htmlUrl: 'https://github.com/xAaronEXE/glint/releases/tag/v1.3.0-beta.1',
            notes: "## What's new\n\n- Preview: the next set of Glint editor improvements.\n- Improved: timeline scrubbing and faster preview seeking.\n\nBeta builds may change before the next stable release. Every installer is published with a SHA-256 checksum.",
            assetName: 'Glint_1.3.0-beta.1_x64-setup.exe',
            assetUrl: 'https://github.com/xAaronEXE/glint/releases/download/v1.3.0-beta.1/Glint_1.3.0-beta.1_x64-setup.exe',
            assetSize: 52400000, checksumUrl: 'https://github.com/xAaronEXE/glint/releases/download/v1.3.0-beta.1/SHA256SUMS.txt',
            preview: true,
          };
        }
        case 'install_update': {
          (async () => {
            emit('update-progress', { phase: 'checking', received: 0, total: 0, percent: null, message: 'Checking GitHub Releases…' });
            await sleep(420);
            const total = 52400000;
            for (const percent of [6, 19, 38, 57, 76, 92, 100]) {
              emit('update-progress', { phase: 'downloading', received: Math.round((total * percent) / 100), total, percent, message: null });
              await sleep(240);
            }
            emit('update-progress', { phase: 'verifying', received: total, total, percent: 100, message: 'Verifying the download…' });
            await sleep(520);
            emit('update-progress', { phase: 'installing', received: total, total, percent: 100, message: 'Installing the update. Glint closes, replaces the old version, and reopens when it is ready.' });
          })();
          return null;
        }
        case 'get_diagnostics':
          return {
            logs: logs.slice(-40), tools: clone(TOOLS), paths: clone(paths), version,
            statusLine: `phase=${phase} encoder=${statusSnapshot().encoder} capture=Desktop Duplication fps=${statusSnapshot().fps.toFixed(1)} bitrate=${statusSnapshot().bitrateMbps.toFixed(1)}Mbps restarts=0 last_error=${phase === 'error' ? 'No video frames arrived.' : ''}`,
            hotkeys: `save=${cfg.saveHotkey} toggle=${cfg.toggleHotkey || '(none)'}`,
          };
        case 'clear_mock_log': logs.length = 0; return null;
        default:
          throw new Error('Unknown preview command: ' + command);
      }
    }

    return { invoke, listen, friendly };
  }

  window.__GLINT_MOCK__ = { create };
})();
