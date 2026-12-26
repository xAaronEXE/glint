use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::process::ChildStdin;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u16 = 2;
pub const FRAMES_PER_PACKET: usize = 960; // 20 ms
/// Folder inside a buffer run that holds per-app raw audio chunks.
pub const STEM_DIR: &str = "stems";
/// File inside the stem folder that lists which app owns which stem over time.
pub const STEM_EVENTS: &str = "events.log";
/// File inside the stem folder that tells whether stems are per-app ("apps")
/// or the classic desktop and mic tracks ("mix").
pub const STEM_MODE_FILE: &str = "mode";
/// How many apps can have their own track at the same time.
pub const MAX_APP_STREAMS: usize = 6;
const PACKETS_PER_SEC: u64 = 50;
const PACKET_SECS: f64 = FRAMES_PER_PACKET as f64 / SAMPLE_RATE as f64;
const PACKET_INTERVAL: Duration = Duration::from_millis(20);

/// Number of 20 ms packets the writer still owes at `now` so that its packet
/// clock reaches wall time. Never drops time: see the writer loop in
/// [`win::run_capture`].
fn packets_due(next_emit: Instant, now: Instant) -> u64 {
    if now < next_emit {
        return 0;
    }
    (now.duration_since(next_emit).as_nanos() / PACKET_INTERVAL.as_nanos()) as u64 + 1
}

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
    /// Record per-app audio chunks for the editor mixer.
    pub app_mixer: bool,
    /// How many seconds of app audio chunks the ring keeps.
    pub keep_seconds: u32,
    /// Buffer run folder; app chunks go into `<run_dir>/stems`.
    pub run_dir: Option<PathBuf>,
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
    use std::collections::HashSet;
    use std::ffi::c_void;
    use std::fs::{self, File, OpenOptions};
    use std::io::{BufWriter, Write};
    use std::path::Path;
    use std::sync::atomic::AtomicU32;
    use std::sync::mpsc::Sender;
    use windows::core::{GUID, HRESULT, HSTRING, Interface, IUnknown, PCWSTR, PWSTR};
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Media::Audio::{
        eCapture, eMultimedia, eRender, ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
        IActivateAudioInterfaceCompletionHandler, IAudioCaptureClient, IAudioClient, IAudioSessionControl2,
        IAudioSessionManager2, IMMDevice, IMMDeviceCollection, IMMDeviceEnumerator,
        MMDeviceEnumerator, AUDCLNT_BUFFERFLAGS_SILENT, AUDCLNT_SHAREMODE_SHARED,
        AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, AUDCLNT_STREAMFLAGS_LOOPBACK,
        AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY, DEVICE_STATE_ACTIVE, WAVEFORMATEX,
    };
    use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
        COINIT_MULTITHREADED, STGM_READ,
    };
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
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
            unsafe { CoUninitialize() }
        }
    }

    fn com_init() -> ComGuard {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        }
        ComGuard
    }

    /// ActivateAudioInterfaceAsync must run on a single-threaded apartment
    /// thread. Each app capture thread owns its stream from activation to
    /// stop, so the stream never crosses apartments.
    fn com_init_sta() -> ComGuard {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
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

    fn render_device(
        enumerator: &IMMDeviceEnumerator,
        device_id: Option<&str>,
    ) -> windows::core::Result<IMMDevice> {
        unsafe {
            match device_id.filter(|id| !id.is_empty()) {
                Some(id) => enumerator
                    .GetDevice(&HSTRING::from(id))
                    .or_else(|_| enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia)),
                None => enumerator.GetDefaultAudioEndpoint(eRender, eMultimedia),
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

            let format = pcm_format();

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

            start_stream(client, label)
        }
    }

    fn pcm_format() -> WAVEFORMATEX {
        WAVEFORMATEX {
            wFormatTag: 1, // PCM
            nChannels: CHANNELS,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * CHANNELS as u32 * 2,
            nBlockAlign: CHANNELS * 2,
            wBitsPerSample: 16,
            cbSize: 0,
        }
    }

    unsafe fn start_stream(client: IAudioClient, label: &str) -> Result<CaptureStream, String> {
        let event = CreateEventW(None, false, false, None).map_err(|e| format!("{label}: event ({e})."))?;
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

    // Shared mode with Windows' own format conversion and sample-rate conversion.
    // These three flags are stable across Windows 10 1703 and later.
    const AUDCLNT_STREAMFLAGS_SHARED_FLAGS: u32 = AUDCLNT_STREAMFLAGS_EVENTCALLBACK
        | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM
        | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY;

    // ----- Per-app loopback capture (Windows 10 2004+ / Windows 11) -----

    const AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK: i32 = 1;
    const PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE: i32 = 0;
    const VT_BLOB: u16 = 65;

    #[repr(C)]
    struct ProcessLoopbackParams {
        target_process_id: u32,
        process_loopback_mode: i32,
    }

    #[repr(C)]
    struct ActivationParams {
        activation_type: i32,
        params: ProcessLoopbackParams,
    }

    #[repr(C)]
    struct BlobPropVariant {
        vt: u16,
        reserved1: u16,
        reserved2: u16,
        reserved3: u16,
        cb_size: u32,
        _pad: u32,
        blob_data: *mut u8,
    }

    // Minimal COM object for IActivateAudioInterfaceCompletionHandler. It has
    // no dependencies beyond the windows crate and wakes the waiting thread
    // with the activated audio client.
    #[repr(C)]
    struct HandlerVtbl {
        query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
        add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
        release: unsafe extern "system" fn(*mut c_void) -> u32,
        activate_completed:
            unsafe extern "system" fn(*mut c_void, Option<&IActivateAudioInterfaceAsyncOperation>) -> HRESULT,
    }

    #[repr(C)]
    struct ActivationHandler {
        vtbl: *const HandlerVtbl,
        refs: AtomicU32,
        tx: Mutex<Option<Sender<Result<IAudioClient, String>>>>,
    }

    // IAgileObject: the handler is free-threaded, so Windows may call it from
    // its MTA worker thread without marshaling (required by the docs).
    const IID_IAGILE_OBJECT: GUID = GUID::from_u128(0x94ea2b94_e9cc_49e0_c0ff_ee64ca8f5b90);

    unsafe extern "system" fn handler_query_interface(
        this: *mut c_void,
        iid: *const GUID,
        out: *mut *mut c_void,
    ) -> HRESULT {
        if out.is_null() || iid.is_null() {
            return HRESULT(-2147467261);
        }
        let iid = &*iid;
        if *iid == IActivateAudioInterfaceCompletionHandler::IID
            || *iid == IUnknown::IID
            || *iid == IID_IAGILE_OBJECT
        {
            *out = this;
            handler_add_ref(this);
            HRESULT(0)
        } else {
            *out = std::ptr::null_mut();
            HRESULT(-2147467262)
        }
    }

    unsafe extern "system" fn handler_add_ref(this: *mut c_void) -> u32 {
        let obj = &*(this as *const ActivationHandler);
        obj.refs.fetch_add(1, Ordering::SeqCst) + 1
    }

    unsafe extern "system" fn handler_release(this: *mut c_void) -> u32 {
        let obj = &*(this as *const ActivationHandler);
        let previous = obj.refs.fetch_sub(1, Ordering::SeqCst);
        if previous == 1 {
            drop(Box::from_raw(this as *mut ActivationHandler));
            0
        } else {
            previous - 1
        }
    }

    unsafe extern "system" fn handler_activate_completed(
        this: *mut c_void,
        operation: Option<&IActivateAudioInterfaceAsyncOperation>,
    ) -> HRESULT {
        let obj = &*(this as *const ActivationHandler);
        let mut result: Result<IAudioClient, String> =
            Err("The app audio stream did not start.".to_string());
        if let Some(op) = operation {
            let mut hr = HRESULT(0);
            let mut iface: *mut c_void = std::ptr::null_mut();
            // Call the IActivateAudioInterfaceAsyncOperation vtable slot
            // directly: it hands back the activated interface as a raw
            // pointer, which avoids an Option<IUnknown> out-parameter.
            unsafe {
                let vtbl = *(op as *const IActivateAudioInterfaceAsyncOperation as *const *const c_void);
                let get_result: unsafe extern "system" fn(
                    *mut c_void,
                    *mut HRESULT,
                    *mut *mut c_void,
                ) -> HRESULT = std::mem::transmute(*((vtbl as *const usize).add(3)));
                let rc = get_result(
                    op as *const IActivateAudioInterfaceAsyncOperation as *mut c_void,
                    &mut hr,
                    &mut iface,
                );
                if rc.is_ok() && hr.is_ok() && !iface.is_null() {
                    let unknown = IUnknown::from_raw(iface);
                    result = unknown.cast::<IAudioClient>().map_err(|e| format!("{e}"));
                } else if rc.is_ok() {
                    result = Err(format!("activation error 0x{:08X}", hr.0));
                } else {
                    result = Err(format!("activation call error 0x{:08X}", rc.0));
                }
            }
        }
        if let Ok(mut guard) = obj.tx.lock() {
            if let Some(tx) = guard.take() {
                let _ = tx.send(result);
            }
        }
        HRESULT(0)
    }

    static HANDLER_VTBL: HandlerVtbl = HandlerVtbl {
        query_interface: handler_query_interface,
        add_ref: handler_add_ref,
        release: handler_release,
        activate_completed: handler_activate_completed,
    };

    /// Opens a process loopback stream that captures one app and its child
    /// processes. The stream delivers 48 kHz stereo 16-bit PCM like the other
    /// capture streams. Call this on an STA thread; the stream belongs to it.
    fn activate_process_loopback(pid: u32) -> Result<CaptureStream, String> {
        unsafe {
            let mut params = ActivationParams {
                activation_type: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
                params: ProcessLoopbackParams {
                    target_process_id: pid,
                    process_loopback_mode: PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
                },
            };
            let prop = BlobPropVariant {
                vt: VT_BLOB,
                reserved1: 0,
                reserved2: 0,
                reserved3: 0,
                cb_size: std::mem::size_of::<ActivationParams>() as u32,
                _pad: 0,
                blob_data: &mut params as *mut ActivationParams as *mut u8,
            };
            let (tx, rx) = std::sync::mpsc::channel();
            let raw = Box::into_raw(Box::new(ActivationHandler {
                vtbl: &HANDLER_VTBL,
                refs: AtomicU32::new(1),
                tx: Mutex::new(Some(tx)),
            })) as *mut c_void;
            let path: Vec<u16> = "VAD\\Process_Loopback"
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let iid = IAudioClient::IID;
            // Hand one reference to the interface wrapper and keep one until
            // the activation completes.
            handler_add_ref(raw);
            let wrapper: IActivateAudioInterfaceCompletionHandler =
                IActivateAudioInterfaceCompletionHandler::from_raw(raw);
            let operation = ActivateAudioInterfaceAsync(
                PCWSTR(path.as_ptr()),
                &iid,
                Some(&prop as *const BlobPropVariant as *const _),
                &wrapper,
            );
            drop(wrapper);
            let outcome = operation
                .map_err(|e| format!("{e}"))
                .and_then(|operation| {
                    let result = rx
                        .recv_timeout(Duration::from_millis(2500))
                        .map_err(|_| "Audio activation timed out.".to_string())?;
                    drop(operation);
                    result
                });
            handler_release(raw);
            let client = outcome?;

            let format = pcm_format();
            // Process loopback clients take the format they ask for; event
            // callbacks keep the capture paced like a device loopback.
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_EVENTCALLBACK,
                    0,
                    0,
                    &format,
                    None,
                )
                .map_err(|e| format!("{e}"))?;
            start_stream(client, "App audio")
        }
    }

    struct ProcEntry {
        pid: u32,
        ppid: u32,
        name: String,
    }

    fn process_snapshot() -> Vec<ProcEntry> {
        let mut out = Vec::new();
        unsafe {
            let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return out;
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            if Process32FirstW(snap, &mut entry).is_ok() {
                loop {
                    let name = String::from_utf16_lossy(
                        &entry.szExeFile[..entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len())],
                    );
                    out.push(ProcEntry {
                        pid: entry.th32ProcessID,
                        ppid: entry.th32ParentProcessID,
                        name,
                    });
                    if Process32NextW(snap, &mut entry).is_err() {
                        break;
                    }
                }
            }
            let _ = CloseHandle(snap);
        }
        out
    }

    /// Finds the top of a process family by walking parents with the same
    /// executable name. Chrome's audio helper and game launchers therefore
    /// stay in one track with their browser or game.
    fn family_root(entries: &[ProcEntry], pid: u32) -> (u32, String) {
        let Some(start) = entries.iter().find(|e| e.pid == pid) else {
            return (pid, format!("App {pid}"));
        };
        let mut current = start;
        for _ in 0..16 {
            let Some(parent) = entries.iter().find(|e| e.pid == current.ppid) else {
                break;
            };
            if parent.pid <= 4 || parent.pid == current.pid || !parent.name.eq_ignore_ascii_case(&current.name) {
                break;
            }
            current = parent;
        }
        let stem = current.name.trim_end_matches(".exe").trim_end_matches(".EXE");
        let label = if stem.is_empty() {
            format!("App {}", current.pid)
        } else {
            stem.to_string()
        };
        (current.pid, label)
    }

    /// Lists apps on the render device, grouped by process family so each app
    /// appears once. New apps must be playing sound (Active); apps in `keep`
    /// stay listed through pauses so they keep their track.
    fn list_sessions(
        enumerator: &IMMDeviceEnumerator,
        device_id: Option<&str>,
        keep: &[u32],
    ) -> Vec<(u32, String)> {
        let mut apps: Vec<(u32, String)> = Vec::new();
        unsafe {
            let Ok(device) = render_device(enumerator, device_id) else {
                return apps;
            };
            let Ok(manager): Result<IAudioSessionManager2, _> = device.Activate(CLSCTX_ALL, None) else {
                return apps;
            };
            let Ok(list) = manager.GetSessionEnumerator() else {
                return apps;
            };
            let count = list.GetCount().unwrap_or(0);
            if count == 0 {
                return apps;
            }
            let snapshot = process_snapshot();
            let own = std::process::id();
            for i in 0..count {
                let Ok(control) = list.GetSession(i) else {
                    continue;
                };
                let Ok(control2) = control.cast::<IAudioSessionControl2>() else {
                    continue;
                };
                let pid = control2.GetProcessId().unwrap_or(0);
                if pid <= 4 || pid == own {
                    continue;
                }
                let state = control.GetState().unwrap_or_default();
                let (root, name) = family_root(&snapshot, pid);
                if root <= 4 || root == own || apps.iter().any(|(p, _)| *p == root) {
                    continue;
                }
                // State 1 is Active: apps that are only holding a paused session
                // must not take a track slot from an app that is playing.
                if state.0 != 1 && !keep.contains(&root) {
                    continue;
                }
                apps.push((root, name));
            }
        }
        apps
    }

    // ----- Stem chunk writer -----

    fn append_event(events: &Path, line: &str) {
        if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(events) {
            let _ = writeln!(file, "{line}");
        }
    }

    struct StemWriter {
        id: u32,
        dir: PathBuf,
        events: PathBuf,
        file: Option<BufWriter<File>>,
        file_sec: u64,
        closed: bool,
    }

    impl StemWriter {
        fn new(root: &Path, id: u32, name: &str, start: f64) -> Option<StemWriter> {
            let clean: String = name.chars().map(|c| if c == '\t' || c == '\r' || c == '\n' { ' ' } else { c }).collect();
            let dir = root.join(id.to_string());
            fs::create_dir_all(&dir).ok()?;
            let events = root.join(STEM_EVENTS);
            append_event(&events, &format!("start\t{id}\t{start:.3}\t{clean}"));
            Some(StemWriter {
                id,
                dir,
                events,
                file: None,
                file_sec: u64::MAX,
                closed: false,
            })
        }

        fn write_packet(&mut self, packet: &[u8], packet_index: u64) {
            let sec = packet_index / PACKETS_PER_SEC;
            if self.file.is_none() || self.file_sec != sec {
                // Drop the old writer first so the previous second is flushed.
                self.file = None;
                let path = self.dir.join(format!("{sec:06}.raw"));
                self.file = File::create(&path).ok().map(|f| BufWriter::with_capacity(64 * 1024, f));
                self.file_sec = sec;
                // A track that joins mid-second starts with silence so every
                // chunk lines up with the start of its second.
                let skip = (packet_index % PACKETS_PER_SEC) as usize * packet.len();
                if skip > 0 {
                    if let Some(f) = self.file.as_mut() {
                        let _ = f.write_all(&vec![0u8; skip]);
                    }
                }
            }
            if let Some(f) = self.file.as_mut() {
                let _ = f.write_all(packet);
            }
        }

        fn close(&mut self, time: f64) {
            if self.closed {
                return;
            }
            self.closed = true;
            self.file = None;
            append_event(&self.events, &format!("stop\t{}\t{time:.3}", self.id));
        }
    }

    /// Removes chunk files that fell out of the replay ring.
    fn cleanup_chunks(root: &Path, current_sec: u64, keep_seconds: u32) {
        let min_sec = current_sec.saturating_sub(keep_seconds as u64 + 6);
        let Ok(stems) = fs::read_dir(root) else {
            return;
        };
        for stem in stems.flatten() {
            let dir = stem.path();
            if !dir.is_dir() {
                continue;
            }
            let Ok(files) = fs::read_dir(&dir) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name();
                let name = name.to_string_lossy();
                let Some(stem_name) = name.strip_suffix(".raw") else {
                    continue;
                };
                let Ok(sec) = stem_name.parse::<u64>() else {
                    continue;
                };
                if sec < min_sec {
                    let _ = fs::remove_file(file.path());
                }
            }
        }
    }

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

    struct AppStream {
        pid: u32,
        name: String,
        queue: Arc<Mutex<VecDeque<i16>>>,
        alive: Arc<AtomicBool>,
        reason: Arc<Mutex<Option<String>>>,
        stem: StemWriter,
        misses: u32,
        failed: bool,
    }

    type SharedActivation = (Arc<Mutex<VecDeque<i16>>>, Arc<AtomicBool>, Arc<Mutex<Option<String>>>);

    struct ActivatedApp {
        pid: u32,
        name: String,
        result: Result<SharedActivation, String>,
    }

    /// Runs on the app's own STA thread: activates process loopback for the
    /// process tree, then drains it into the shared queue until stopped.
    fn app_capture_thread(
        pid: u32,
        name: String,
        tx: Sender<ActivatedApp>,
        stop: Arc<AtomicBool>,
    ) {
        let _com = com_init_sta();
        match activate_process_loopback(pid) {
            Ok(stream) => {
                let queue: Arc<Mutex<VecDeque<i16>>> = Arc::new(Mutex::new(VecDeque::new()));
                let alive = Arc::new(AtomicBool::new(true));
                let reason: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));
                let _ = tx.send(ActivatedApp {
                    pid,
                    name,
                    result: Ok((queue.clone(), alive.clone(), reason.clone())),
                });
                let max_samples = SAMPLE_RATE as usize * CHANNELS as usize;
                let mut stream = stream;
                let mut failure: Option<String> = None;
                while !stop.load(Ordering::SeqCst) && alive.load(Ordering::SeqCst) {
                    unsafe {
                        WaitForSingleObject(stream.event, 8);
                    }
                    let mut local: VecDeque<i16> = VecDeque::new();
                    if let Err(e) = drain(&mut stream, &mut local, max_samples) {
                        failure = Some(e);
                        break;
                    }
                    if !local.is_empty() {
                        if let Ok(mut shared) = queue.lock() {
                            let room = max_samples.saturating_sub(shared.len());
                            shared.extend(local.into_iter().take(room));
                        }
                    }
                }
                if let Some(e) = failure {
                    if let Ok(mut slot) = reason.lock() {
                        *slot = Some(e);
                    }
                }
                alive.store(false, Ordering::SeqCst);
            }
            Err(e) => {
                let _ = tx.send(ActivatedApp {
                    pid,
                    name,
                    result: Err(e),
                });
            }
        }
    }

    /// Checks once whether this Windows build supports process loopback.
    fn probe_process_loopback() -> Result<(), String> {
        let (tx, rx) = std::sync::mpsc::channel();
        let own = std::process::id();
        let _ = thread::Builder::new()
            .name("glint-app-probe".into())
            .spawn(move || {
                let _com = com_init_sta();
                let result = activate_process_loopback(own).map(drop);
                let _ = tx.send(result);
            });
        rx.recv_timeout(Duration::from_millis(3000))
            .map_err(|_| "Audio activation timed out.".to_string())?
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

        // App tracks live in the buffer run folder. Probe the Windows process
        // loopback API once with our own process so unsupported builds drop
        // straight to the classic mix without losing sound.
        let stems_dir = options
            .run_dir
            .as_ref()
            .filter(|_| options.app_mixer)
            .map(|dir| dir.join(STEM_DIR));
        let mut app_mode = false;
        if let Some(dir) = &stems_dir {
            if fs::create_dir_all(dir).is_ok() {
                match probe_process_loopback() {
                    Ok(()) => {
                        app_mode = true;
                    }
                    Err(e) => warnings.push(format!(
                        "Per-app audio tracks are not available on this Windows build ({e}). Clips keep the desktop mix."
                    )),
                }
            } else {
                warnings.push("Per-app audio tracks are off because the buffer folder is not writable.".into());
            }
        }

        match enumerator {
            Ok(enumerator) => {
                if options.loopback_device.is_some() {
                    match open_endpoint(&enumerator, options.loopback_device.as_deref(), true, &mut warnings) {
                        Ok(stream) => {
                            desktop = Some(stream);
                            labels.push("desktop audio");
                        }
                        Err(e) => warnings.push(e),
                    }
                }
                if options.mic_device.is_some() {
                    match open_endpoint(&enumerator, options.mic_device.as_deref(), false, &mut warnings) {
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

        let mut detail = if labels.is_empty() {
            "Audio unavailable (recording video only)".to_string()
        } else {
            let mut s = labels.join(" + ");
            s[..1].make_ascii_uppercase();
            s
        };
        if app_mode && !labels.is_empty() {
            detail.push_str(" · app tracks");
        }
        for warning in &warnings {
            log(warning.clone());
        }
        if let Ok(mut h) = health.lock() {
            h.active = !labels.is_empty();
            h.detail = detail;
            h.warnings = warnings.clone();
        }

        // Per-app capture helpers. Stems are only recorded in app mode; without
        // process loopback the clip has no separate tracks.
        let stems_on = stems_dir.is_some() && app_mode;
        if stems_on {
            if let Some(dir) = &stems_dir {
                let _ = fs::write(dir.join(STEM_MODE_FILE), "apps");
            }
        }
        let mut next_stem_id: u32 = 0;
        let stems_root = stems_dir.clone();
        let mut alloc_stem = move |name: &str, start: f64| -> Option<StemWriter> {
            let dir = stems_root.as_ref()?;
            let id = next_stem_id;
            next_stem_id += 1;
            StemWriter::new(dir, id, name, start)
        };
        let mut mic_stem: Option<StemWriter> = None;
        if stems_on && mic.is_some() {
            mic_stem = alloc_stem("Microphone", 0.0);
        }
        let (scan_tx, scan_rx) = std::sync::mpsc::channel::<Vec<(u32, String)>>();
        let (act_tx, act_rx) = std::sync::mpsc::channel::<ActivatedApp>();
        // Process families that already have a track; the scanner keeps them
        // listed even when they go quiet.
        let keep_pids: Arc<Mutex<Vec<u32>>> = Arc::new(Mutex::new(Vec::new()));
        let mut scanner: Option<JoinHandle<()>> = None;
        if app_mode && stems_on {
            let stop_scan = stop.clone();
            let device_id = options.loopback_device.clone();
            let keep_scan = keep_pids.clone();
            scanner = thread::Builder::new()
                .name("glint-app-scan".into())
                .spawn(move || {
                    let _com = com_init();
                    let enumerator = unsafe {
                        CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL)
                    };
                    while !stop_scan.load(Ordering::SeqCst) {
                        let keep = keep_scan.lock().map(|list| list.clone()).unwrap_or_default();
                        let sessions = match &enumerator {
                            Ok(en) => list_sessions(en, device_id.as_deref(), &keep),
                            Err(_) => Vec::new(),
                        };
                        let _ = scan_tx.send(sessions);
                        for _ in 0..10 {
                            if stop_scan.load(Ordering::SeqCst) {
                                break;
                            }
                            thread::sleep(Duration::from_millis(50));
                        }
                    }
                })
                .ok();
        }

        let max_samples = SAMPLE_RATE as usize * CHANNELS as usize; // one second of stereo samples
        let mut desktop_q: VecDeque<i16> = VecDeque::with_capacity(max_samples);
        let mut mic_q: VecDeque<i16> = VecDeque::with_capacity(max_samples);
        let mut next_emit = Instant::now() + PACKET_INTERVAL;
        let packet_bytes = FRAMES_PER_PACKET * CHANNELS as usize * 2;
        let mut packet = vec![0u8; packet_bytes];
        let mut mic_packet = vec![0u8; packet_bytes];
        let mut app_packet = vec![0u8; packet_bytes];
        let mut pending: HashSet<u32> = HashSet::new();
        let mut active: Vec<AppStream> = Vec::new();
        let mut packets_emitted: u64 = 0;
        let mut last_scan = Instant::now() - Duration::from_millis(600);
        let mut warned_limit = false;
        let mut audio_warnings: Vec<String> = Vec::new();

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
            for app in active.iter_mut() {
                if app.failed {
                    continue;
                }
                if !app.alive.load(Ordering::SeqCst) {
                    if stop.load(Ordering::SeqCst) {
                        continue;
                    }
                    app.failed = true;
                    let why = app.reason.lock().ok().and_then(|mut g| g.take());
                    let detail = why.map(|e| format!(" ({e})")).unwrap_or_default();
                    audio_warnings.push(format!("App audio track for {} stopped{detail}.", app.name));
                }
            }

            // Collect finished app activations.
            while let Ok(msg) = act_rx.try_recv() {
                pending.remove(&msg.pid);
                match msg.result {
                    Ok((queue, alive, reason)) => {
                        if active.iter().any(|a| a.pid == msg.pid) || active.len() >= MAX_APP_STREAMS || !stems_on {
                            alive.store(false, Ordering::SeqCst);
                            continue;
                        }
                        let now_t = packets_emitted as f64 * PACKET_SECS;
                        if let Some(stem) = alloc_stem(&msg.name, now_t) {
                            active.push(AppStream {
                                pid: msg.pid,
                                name: msg.name,
                                queue,
                                alive,
                                reason,
                                stem,
                                misses: 0,
                                failed: false,
                            });
                        } else {
                            alive.store(false, Ordering::SeqCst);
                        }
                    }
                    Err(e) => {
                        audio_warnings.push(format!("App audio track for {} could not start ({e}).", msg.name));
                    }
                }
            }

            // Reconcile the app list about twice a second.
            if app_mode && stems_on && last_scan.elapsed() >= Duration::from_millis(500) {
                last_scan = Instant::now();
                let mut latest: Option<Vec<(u32, String)>> = None;
                while let Ok(list) = scan_rx.try_recv() {
                    latest = Some(list);
                }
                if let Some(list) = latest {
                    for (pid, name) in &list {
                        if active.iter().any(|a| a.pid == *pid) {
                            continue;
                        }
                        if pending.contains(pid) {
                            continue;
                        }
                        if active.len() + pending.len() >= MAX_APP_STREAMS {
                            if !warned_limit {
                                warned_limit = true;
                                audio_warnings.push(format!(
                                    "App audio tracks are full ({MAX_APP_STREAMS} apps); extra apps stay only in the main mix."
                                ));
                            }
                            continue;
                        }
                        pending.insert(*pid);
                        let tx = act_tx.clone();
                        let pid = *pid;
                        let name = name.clone();
                        let stop_app = stop.clone();
                        let _ = thread::Builder::new()
                            .name("glint-app-capture".into())
                            .spawn(move || app_capture_thread(pid, name, tx, stop_app));
                    }
                    for app in active.iter_mut() {
                        if !list.iter().any(|(pid, _)| *pid == app.pid) {
                            app.misses += 1;
                        } else {
                            app.misses = 0;
                        }
                    }
                    let stop_t = packets_emitted as f64 * PACKET_SECS;
                    active.retain_mut(|app| {
                        if app.misses >= 2 || app.failed {
                            app.alive.store(false, Ordering::SeqCst);
                            app.stem.close(stop_t);
                            false
                        } else {
                            true
                        }
                    });
                    if let Ok(mut keep) = keep_pids.lock() {
                        keep.clear();
                        keep.extend(active.iter().map(|app| app.pid));
                    }
                }
            }

            // The number of packets written is the audio timeline that the
            // saved clip relies on, so it must stay level with wall time. If
            // FFmpeg stops reading the pipe for a while (a static screen makes
            // the video wait for a new frame), the clock falls behind by that
            // whole span. Send every owed packet, silent where no captured
            // audio is queued, so the audio stays in step with the video
            // instead of dropping that time and leaving later segments with
            // audio far behind their video.
            let now = Instant::now();
            for _ in 0..packets_due(next_emit, now) {
                let dg = if desktop.is_some() { options.loopback_gain } else { 0.0 };
                let mg = if mic.is_some() { options.mic_gain } else { 0.0 };
                let track_mic = mic_stem.is_some();
                for frame in 0..FRAMES_PER_PACKET {
                    let dl = desktop_q.pop_front().unwrap_or(0) as f32 * dg;
                    let dr = desktop_q.pop_front().unwrap_or(0) as f32 * dg;
                    let ml = mic_q.pop_front().unwrap_or(0) as f32 * mg;
                    let mr = mic_q.pop_front().unwrap_or(0) as f32 * mg;
                    let l = (dl + ml).round().clamp(-32768.0, 32767.0) as i16;
                    let r = (dr + mr).round().clamp(-32768.0, 32767.0) as i16;
                    let base = frame * 4;
                    let lb = l.to_le_bytes();
                    let rb = r.to_le_bytes();
                    packet[base] = lb[0];
                    packet[base + 1] = lb[1];
                    packet[base + 2] = rb[0];
                    packet[base + 3] = rb[1];
                    if track_mic {
                        let ml16 = ml.round().clamp(-32768.0, 32767.0) as i16;
                        let mr16 = mr.round().clamp(-32768.0, 32767.0) as i16;
                        let a = ml16.to_le_bytes();
                        let b = mr16.to_le_bytes();
                        mic_packet[base] = a[0];
                        mic_packet[base + 1] = a[1];
                        mic_packet[base + 2] = b[0];
                        mic_packet[base + 3] = b[1];
                    }
                }
                if output.write_all(&packet).is_err() {
                    stop.store(true, Ordering::SeqCst);
                    break;
                }
                if let Some(writer) = mic_stem.as_mut() {
                    if mic.is_some() {
                        writer.write_packet(&mic_packet, packets_emitted);
                    }
                }
                for app in active.iter_mut() {
                    if app.failed {
                        continue;
                    }
                    if let Ok(mut queue) = app.queue.lock() {
                        for k in 0..(FRAMES_PER_PACKET * CHANNELS as usize) {
                            let sample = queue.pop_front().unwrap_or(0);
                            let bytes = sample.to_le_bytes();
                            let index = k * 2;
                            app_packet[index] = bytes[0];
                            app_packet[index + 1] = bytes[1];
                        }
                    }
                    app.stem.write_packet(&app_packet, packets_emitted);
                }
                packets_emitted += 1;
                if stems_on && packets_emitted.is_multiple_of(PACKETS_PER_SEC) {
                    if let Some(dir) = &stems_dir {
                        cleanup_chunks(dir, packets_emitted / PACKETS_PER_SEC, options.keep_seconds);
                    }
                }
                next_emit += PACKET_INTERVAL;
            }

            // Log new audio warnings once each.
            for line in audio_warnings.drain(..) {
                log(line.clone());
                warnings.push(line);
            }
        }

        // Close every open track so its end time lands in the events file.
        let end_t = packets_emitted as f64 * PACKET_SECS;
        for app in active.iter_mut() {
            app.alive.store(false, Ordering::SeqCst);
            app.stem.close(end_t);
        }
        if let Some(writer) = mic_stem.as_mut() {
            writer.close(end_t);
        }
        stop.store(true, Ordering::SeqCst);
        if let Some(handle) = scanner.take() {
            let _ = handle.join();
        }
        if let Ok(mut h) = health.lock() {
            if !warnings.is_empty() {
                h.warnings = warnings;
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_clock_never_drops_time_after_a_blocked_write() {
        let t0 = Instant::now();
        // On time: nothing owed before the next slot, one packet at it.
        assert_eq!(packets_due(t0 + PACKET_INTERVAL, t0), 0);
        assert_eq!(packets_due(t0 + PACKET_INTERVAL, t0 + PACKET_INTERVAL), 1);
        // One slot and a bit late: the missed slot plus the current one.
        assert_eq!(packets_due(t0, t0 + Duration::from_millis(25)), 2);
        // A write that blocked for 12 s leaves the clock 12 s behind; every
        // missed slot is owed so the audio timeline matches wall time again.
        let stalled = t0 + Duration::from_millis(12_000);
        let owed = packets_due(t0, stalled);
        assert_eq!(owed, 601);
        let after = t0 + PACKET_INTERVAL * owed as u32;
        assert!(after > stalled && after - stalled <= PACKET_INTERVAL);
    }
}
