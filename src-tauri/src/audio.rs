use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::Write;
use std::process::ChildStdin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
pub const FRAMES_PER_PACKET: usize = 960; // 20 ms

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct AudioEndpointInfo {
    pub id: String,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct AudioEndpoints {
    pub render: Vec<AudioEndpointInfo>,
    pub capture: Vec<AudioEndpointInfo>,
}

#[derive(Clone, Debug, Default)]
pub struct AudioOptions {
    pub loopback_device: Option<String>,
    pub loopback_gain: f32,
    pub mic_device: Option<String>,
    pub mic_gain: f32,
}

#[derive(Clone, Debug)]
pub struct AudioHealth {
    pub active: bool,
    pub detail: String,
    pub warnings: Vec<String>,
}

impl Default for AudioHealth {
    fn default() -> Self {
        Self {
            active: false,
            detail: "Off".into(),
            warnings: Vec::new(),
        }
    }
}

pub struct AudioHandle {
    stop: Arc<AtomicBool>,
    join: Option<JoinHandle<()>>,
    pub health: Arc<Mutex<AudioHealth>>,
}

impl AudioHandle {
    pub fn stop_and_join(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for AudioHandle {
    fn drop(&mut self) {
        self.stop_and_join();
    }
}

#[cfg(windows)]
mod win {
    use super::*;
    use windows::core::{HSTRING, PWSTR};
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Media::Audio::{
        eCapture, eMultimedia, eRender, IAudioCaptureClient, IAudioClient, IMMDevice,
        IMMDeviceCollection, IMMDeviceEnumerator, MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT,
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
        AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE_ACTIVE, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
        COINIT_MULTITHREADED, STGM_READ,
    };
    use windows::Win32::System::Threading::{CreateEventW, WaitForSingleObject};

    pub struct CaptureStream {
        _client: IAudioClient,
        capture: IAudioCaptureClient,
        event: HANDLE,
    }

    unsafe impl Send for CaptureStream {}

    impl Drop for CaptureStream {
        fn drop(&mut self) {
            let _ = unsafe { self.client_stop() };
            let _ = unsafe { CloseHandle(self.event) };
        }
    }

    impl CaptureStream {
        unsafe fn client_stop(&self) -> windows::core::Result<()> {
            self._client.Stop()
        }
    }

    struct ComGuard;
    impl Drop for ComGuard {
        fn drop(&mut self) {
            unsafe { CoUninitialize() };
        }
    }

    fn com_init() -> ComGuard {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        ComGuard
    }

    unsafe fn take_string(pw: PWSTR) -> String {
        let text = pw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(pw.0 as _));
        text
    }

    unsafe fn endpoint_id(device: &IMMDevice) -> Option<String> {
        let pw = device.GetId().ok()?;
        let text = take_string(pw);
        if text.is_empty() {
            None
        } else {
            Some(text)
        }
    }

    unsafe fn friendly_name(device: &IMMDevice) -> String {
        let fallback = "Audio device".to_string();
        let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
            return fallback;
        };
        let Ok(prop) = store.GetValue(&PKEY_Device_FriendlyName) else {
            return fallback;
        };
        match PropVariantToStringAlloc(&prop) {
            Ok(pw) => {
                let text = take_string(pw);
                if text.trim().is_empty() {
                    fallback
                } else {
                    text
                }
            }
            Err(_) => fallback,
        }
    }

    fn list_flow(
        enumerator: &IMMDeviceEnumerator,
        flow: windows::Win32::Media::Audio::EDataFlow,
        default_id: &Option<String>,
    ) -> Vec<AudioEndpointInfo> {
        let mut out = Vec::new();
        unsafe {
            let Ok(collection): Result<IMMDeviceCollection, _> =
                enumerator.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)
            else {
                return out;
            };
            let count = collection.GetCount().unwrap_or(0);
            for i in 0..count {
                let Ok(device) = collection.Item(i) else {
                    continue;
                };
                let Some(id) = endpoint_id(&device) else {
                    continue;
                };
                let name = friendly_name(&device);
                let is_default = default_id.as_deref() == Some(id.as_str());
                out.push(AudioEndpointInfo { id, name, is_default });
            }
        }
        out.sort_by(|a, b| b.is_default.cmp(&a.is_default).then_with(|| a.name.cmp(&b.name)));
        out
    }

    pub fn list_endpoints() -> AudioEndpoints {
        let _com = com_init();
        unsafe {
            let Ok(enumerator): Result<IMMDeviceEnumerator, _> =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            else {
                return AudioEndpoints::default();
            };
            let default_render = enumerator
                .GetDefaultAudioEndpoint(eRender, eMultimedia)
                .ok()
                .and_then(|d| endpoint_id(&d));
            let default_capture = enumerator
                .GetDefaultAudioEndpoint(eCapture, eMultimedia)
                .ok()
                .and_then(|d| endpoint_id(&d));
            AudioEndpoints {
                render: list_flow(&enumerator, eRender, &default_render),
                capture: list_flow(&enumerator, eCapture, &default_capture),
            }
        }
    }

    fn open_endpoint(
        enumerator: &IMMDeviceEnumerator,
        device_id: Option<&str>,
        loopback: bool,
        warnings: &mut Vec<String>,
    ) -> Result<CaptureStream, String> {
        let label = if loopback { "Desktop audio" } else { "Microphone" };
        let flow = if loopback { eRender } else { eCapture };
        unsafe {
            let device = match device_id.filter(|id| !id.is_empty()) {
                Some(id) => match enumerator.GetDevice(&HSTRING::from(id)) {
                    Ok(d) => d,
                    Err(_) => {
                        warnings.push(format!(
                            "{label}: the saved device is unavailable, so Glint uses the Windows default."
                        ));
                        enumerator
                            .GetDefaultAudioEndpoint(flow, eMultimedia)
                            .map_err(|e| format!("{label} is not available ({e})."))?
                    }
                },
                None => enumerator
                    .GetDefaultAudioEndpoint(flow, eMultimedia)
                    .map_err(|e| format!("{label} is not available ({e})."))?,
            };

            let client: IAudioClient = device
                .Activate(CLSCTX_ALL, None)
                .map_err(|e| format!("{label} could not be opened ({e})."))?;

            let format = WAVEFORMATEX {
                wFormatTag: 1, // PCM
                nChannels: CHANNELS,
                nSamplesPerSec: SAMPLE_RATE,
                nAvgBytesPerSec: SAMPLE_RATE * CHANNELS as u32 * 2,
                nBlockAlign: CHANNELS * 2,
                wBitsPerSample: 16,
                cbSize: 0,
            };

            let mut flags = AUDCLNT_STREAMFLAGS_SHARED_FLAGS;
            if loopback {
                flags |= AUDCLNT_STREAMFLAGS_LOOPBACK;
            }
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    flags,
                    0,
                    0,
                    &format,
                    None,
                )
                .map_err(|e| format!("{label} could not start ({e})."))?;

            let event =
                CreateEventW(None, false, false, None).map_err(|e| format!("{label}: event ({e})."))?;
            if let Err(e) = client.SetEventHandle(event) {
                let _ = CloseHandle(event);
                return Err(format!("{label} could not attach its event ({e})."));
            }
            let capture: IAudioCaptureClient = match client.GetService() {
                Ok(c) => c,
                Err(e) => {
                    let _ = CloseHandle(event);
                    return Err(format!("{label} could not open a capture stream ({e})."));
                }
            };
            if let Err(e) = client.Start() {
                let _ = CloseHandle(event);
                return Err(format!("{label} could not start capturing ({e})."));
            }
            Ok(CaptureStream {
                _client: client,
                capture,
                event,
            })
        }
    }

    // Shared mode with Windows' own format conversion and sample-rate conversion.
    // These three flags are stable across Windows 10 1703 and later.
    const AUDCLNT_STREAMFLAGS_SHARED_FLAGS: u32 = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;

    fn drain(stream: &mut CaptureStream, queue: &mut VecDeque<i16>, max_samples: usize) -> Result<(), String> {
        unsafe {
            loop {
                let packet_frames = stream
                    .capture
                    .GetNextPacketSize()
                    .map_err(|e| format!("{e}"))?;
                if packet_frames == 0 {
                    break;
                }

                let mut data: *mut u8 = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                let mut device_position = 0u64;
                let mut qpc_position = 0u64;
                stream
                    .capture
                    .GetBuffer(
                        &mut data,
                        &mut frames,
                        &mut flags,
                        Some(&mut device_position),
                        Some(&mut qpc_position),
                    )
                    .map_err(|e| format!("{e}"))?;

                let samples = frames as usize * CHANNELS as usize;
                let silent = (flags & AUDCLNT_BUFFERFLAGS_SILENT.0 as u32) != 0 || data.is_null();
                if queue.len() < max_samples {
                    if silent {
                        let room = (max_samples - queue.len()).min(samples);
                        queue.extend(std::iter::repeat_n(0i16, room));
                    } else {
                        let bytes = std::slice::from_raw_parts(data as *const u8, samples * 2);
                        for chunk in bytes.as_chunks::<2>().0 {
                            if queue.len() >= max_samples {
                                break;
                            }
                            queue.push_back(i16::from_le_bytes(*chunk));
                        }
                    }
                }
                stream
                    .capture
                    .ReleaseBuffer(frames)
                    .map_err(|e| format!("{e}"))?;
            }
        }
        Ok(())
    }

    pub fn run_capture(
        mut output: ChildStdin,
        options: AudioOptions,
        stop: Arc<AtomicBool>,
        health: Arc<Mutex<AudioHealth>>,
        log: Box<dyn Fn(String) + Send>,
    ) {
        let _com = com_init();
        let mut warnings: Vec<String> = Vec::new();
        let mut desktop: Option<CaptureStream> = None;
        let mut mic: Option<CaptureStream> = None;
        let mut labels: Vec<&str> = Vec::new();

        let enumerator = unsafe {
            CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
        };

        match enumerator {
            Ok(enumerator) => {
                if options.loopback_device.is_some() {
                    match open_endpoint(
                        &enumerator,
                        options.loopback_device.as_deref(),
                        true,
                        &mut warnings,
                    ) {
                        Ok(stream) => {
                            desktop = Some(stream);
                            labels.push("desktop audio");
                        }
                        Err(e) => warnings.push(e),
                    }
                }
                if options.mic_device.is_some() {
                    match open_endpoint(
                        &enumerator,
                        options.mic_device.as_deref(),
                        false,
                        &mut warnings,
                    ) {
                        Ok(stream) => {
                            mic = Some(stream);
                            labels.push("microphone");
                        }
                        Err(e) => warnings.push(e),
                    }
                }
            }
            Err(e) => warnings.push(format!("Windows audio could not be opened ({e}).")),
        }

        let detail = if labels.is_empty() {
            "Audio unavailable (recording video only)".to_string()
        } else {
            let mut s = labels.join(" + ");
            s[..1].make_ascii_uppercase();
            s
        };
        for warning in &warnings {
            log(warning.clone());
        }
        if let Ok(mut h) = health.lock() {
            h.active = !labels.is_empty();
            h.detail = detail;
            h.warnings = warnings.clone();
        }

        let max_samples = SAMPLE_RATE as usize * CHANNELS as usize; // one second of stereo samples
        let mut desktop_q: VecDeque<i16> = VecDeque::with_capacity(max_samples);
        let mut mic_q: VecDeque<i16> = VecDeque::with_capacity(max_samples);
        let mut next_emit = Instant::now() + Duration::from_millis(20);
        let packet_bytes = FRAMES_PER_PACKET * CHANNELS as usize * 2;
        let mut packet = vec![0u8; packet_bytes];

        while !stop.load(Ordering::SeqCst) {
            // Wake early for new audio, or at most every 8 ms to keep the clock running.
            let wait_handle = desktop
                .as_ref()
                .map(|s| s.event)
                .or_else(|| mic.as_ref().map(|s| s.event));
            if let Some(handle) = wait_handle {
                unsafe {
                    WaitForSingleObject(handle, 8);
                }
            } else {
                thread::sleep(Duration::from_millis(8));
            }

            if let Some(stream) = desktop.as_mut() {
                if let Err(e) = drain(stream, &mut desktop_q, max_samples) {
                    warnings.push(format!("Desktop audio stopped delivering sound ({e})."));
                    desktop = None;
                }
            }
            if let Some(stream) = mic.as_mut() {
                if let Err(e) = drain(stream, &mut mic_q, max_samples) {
                    warnings.push(format!("Microphone stopped delivering sound ({e})."));
                    mic = None;
                }
            }

            let now = Instant::now();
            while now >= next_emit {
                let dg = if desktop.is_some() { options.loopback_gain } else { 0.0 };
                let mg = if mic.is_some() { options.mic_gain } else { 0.0 };
                for frame in 0..FRAMES_PER_PACKET {
                    let d = desktop_q.pop_front().unwrap_or(0) as f32 * dg;
                    let m = mic_q.pop_front().unwrap_or(0) as f32 * mg;
                    let mixed = (d + m).round().clamp(-32768.0, 32767.0) as i16;
                    let bytes = mixed.to_le_bytes();
                    let base = frame * CHANNELS as usize * 2;
                    packet[base] = bytes[0];
                    packet[base + 1] = bytes[1];
                    packet[base + 2] = bytes[0];
                    packet[base + 3] = bytes[1];
                }
                if output.write_all(&packet).is_err() {
                    stop.store(true, Ordering::SeqCst);
                    break;
                }
                next_emit += Duration::from_millis(20);
                if now > next_emit + Duration::from_millis(100) {
                    // Never burst after a long stall; stay in real time.
                    next_emit = now + Duration::from_millis(20);
                    break;
                }
            }
        }
        drop(output);
    }
}

#[cfg(windows)]
pub fn list_audio_endpoints() -> AudioEndpoints {
    win::list_endpoints()
}

#[cfg(not(windows))]
pub fn list_audio_endpoints() -> AudioEndpoints {
    AudioEndpoints::default()
}

pub fn start_audio(
    stdin: ChildStdin,
    options: AudioOptions,
    log: impl Fn(String) + Send + 'static,
) -> AudioHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let health = Arc::new(Mutex::new(AudioHealth::default()));
    let stop_thread = stop.clone();
    let health_thread = health.clone();
    let join = thread::Builder::new()
        .name("glint-audio".into())
        .spawn(move || {
            #[cfg(windows)]
            win::run_capture(stdin, options, stop_thread, health_thread, Box::new(log));
            #[cfg(not(windows))]
            {
                let _ = (stdin, options, stop_thread, health_thread, log);
            }
        })
        .ok();
    AudioHandle { stop, join, health }
}
