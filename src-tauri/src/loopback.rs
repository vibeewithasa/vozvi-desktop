//! Minimal WASAPI Loopback acquisition (F1-02): a diagnostic capture of the full
//! output mix of one render endpoint, in shared mode.
//!
//! Privacy contract: audio is read into a native buffer, reduced to a few counters
//! and a peak level, and discarded. It is never stored, logged, uploaded or sent
//! through IPC. Capture only runs after an explicit `start` and ends on `stop`.
//! The microphone is never opened: only `eRender` endpoints are used, with the
//! loopback flag.
//!
//! Deferred on purpose: resampling and buffering (F1-03), full session lifecycle
//! with pause/resume (F1-04), device-change recovery (F1-05).

use crate::audio_devices::DeviceSelection;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Sample layout of the endpoint mix, as reported by Windows.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SampleFormat {
    Float32,
    Pcm16,
    Pcm24,
    Pcm32,
    /// A layout this increment does not interpret: frames are counted but no level is computed.
    Unsupported,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StreamFormat {
    pub sample_rate: u32,
    pub channels: u16,
    pub sample_format: SampleFormat,
    /// Bytes per frame (`nBlockAlign`).
    #[serde(skip)]
    pub block_align: u16,
}

impl StreamFormat {
    /// Checks that the metadata is self-consistent before any byte is interpreted.
    pub fn validate(&self) -> Result<(), String> {
        if self.sample_rate == 0 || self.channels == 0 || self.block_align == 0 {
            return Err(
                "the mix format has a zero sample rate, channel count or block size".into(),
            );
        }
        let container_bytes = match self.sample_format {
            SampleFormat::Float32 | SampleFormat::Pcm32 => Some(4),
            SampleFormat::Pcm16 => Some(2),
            SampleFormat::Pcm24 => Some(3),
            SampleFormat::Unsupported => None,
        };
        if let Some(bytes) = container_bytes
            && usize::from(self.block_align) != usize::from(self.channels) * bytes
        {
            return Err(
                "the mix format block size does not match its channels and sample size".into(),
            );
        }
        Ok(())
    }
}

/// What one captured buffer contributed. Contains no audio.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BufferInfo {
    pub frames: u32,
    pub silent: bool,
    pub discontinuity: bool,
    /// Peak absolute amplitude in 0.0..=1.0, when the sample format is understood.
    pub peak: Option<f32>,
}

const FLAG_DISCONTINUITY: u32 = 0x1;
const FLAG_SILENT: u32 = 0x2;

/// Reduces one raw buffer to its statistics. `data` is not read when the buffer is flagged silent.
pub fn analyze_buffer(format: &StreamFormat, data: &[u8], frames: u32, flags: u32) -> BufferInfo {
    let silent = flags & FLAG_SILENT != 0;
    let discontinuity = flags & FLAG_DISCONTINUITY != 0;
    let peak = if silent {
        Some(0.0)
    } else {
        let usable = (frames as usize)
            .saturating_mul(format.block_align as usize)
            .min(data.len());
        peak_of(format.sample_format, &data[..usable])
    };
    BufferInfo {
        frames,
        silent,
        discontinuity,
        peak,
    }
}

fn peak_of(format: SampleFormat, data: &[u8]) -> Option<f32> {
    let peak = match format {
        SampleFormat::Float32 => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]).abs())
            .filter(|v| v.is_finite())
            .fold(0.0_f32, f32::max),
        SampleFormat::Pcm16 => {
            data.as_chunks::<2>()
                .0
                .iter()
                .map(|b| i16::from_le_bytes([b[0], b[1]]).unsigned_abs() as f32)
                .fold(0.0_f32, f32::max)
                / 32768.0
        }
        SampleFormat::Pcm24 => {
            data.as_chunks::<3>()
                .0
                .iter()
                .map(|b| {
                    // Sign-extend the 24-bit little-endian sample.
                    let v = i32::from_le_bytes([0, b[0], b[1], b[2]]) >> 8;
                    v.unsigned_abs() as f32
                })
                .fold(0.0_f32, f32::max)
                / 8_388_608.0
        }
        SampleFormat::Pcm32 => {
            data.as_chunks::<4>()
                .0
                .iter()
                .map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]).unsigned_abs() as f32)
                .fold(0.0_f32, f32::max)
                / 2_147_483_648.0
        }
        SampleFormat::Unsupported => return None,
    };
    Some(peak.min(1.0))
}

/// Bounded operational statistics. Counters only; no audio.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStats {
    pub frames_captured: u64,
    pub buffers: u64,
    pub silent_buffers: u64,
    pub discontinuities: u64,
    /// Peak level (0.0..=1.0) seen since the previous status read; `None` when the
    /// sample format is not interpreted or nothing arrived yet.
    pub level: Option<f32>,
}

#[derive(Default)]
struct StatsAccumulator {
    stats: CaptureStats,
    peak_since_read: Option<f32>,
}

impl StatsAccumulator {
    fn record(&mut self, b: BufferInfo) {
        let s = &mut self.stats;
        s.frames_captured = s.frames_captured.saturating_add(u64::from(b.frames));
        s.buffers = s.buffers.saturating_add(1);
        if b.silent {
            s.silent_buffers = s.silent_buffers.saturating_add(1);
        }
        if b.discontinuity {
            s.discontinuities = s.discontinuities.saturating_add(1);
        }
        if let Some(p) = b.peak {
            self.peak_since_read = Some(self.peak_since_read.map_or(p, |q| q.max(p)));
        }
    }

    /// Returns the counters with the peak since the last call, then resets the peak.
    fn read(&mut self) -> CaptureStats {
        let mut out = self.stats;
        out.level = self.peak_since_read.take();
        out
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum CaptureState {
    Idle,
    Capturing,
    /// The capture ended unexpectedly; call `stop` (or `start`) to leave this state.
    Error,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum ErrorCode {
    AlreadyRunning,
    NoDefaultDevice,
    EndpointUnavailable,
    StartFailed,
    CaptureFailed,
    /// A previous worker has not released the device yet; a new capture cannot start.
    ShutdownIncomplete,
    /// Only constructed on non-Windows builds, but part of the frontend contract.
    #[cfg_attr(windows, allow(dead_code))]
    UnsupportedPlatform,
}

/// Recoverable capture error. `detail` is English, developer-facing and holds no audio or device IDs.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct CaptureError {
    pub code: ErrorCode,
    pub detail: String,
}

impl CaptureError {
    pub fn new(code: ErrorCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }
}

/// Everything the frontend may see about a capture.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStatus {
    pub state: CaptureState,
    pub format: Option<StreamFormat>,
    pub stats: CaptureStats,
    pub error: Option<CaptureError>,
}

/// A capture backend. The real one talks to WASAPI; tests use fakes.
/// It runs entirely on the worker thread that calls `run`, so it may own non-`Send` COM objects.
pub trait CaptureSource: Send + 'static {
    /// Acquires the device, calls `ready` once the stream is running (or returns an
    /// error before that), then delivers buffers to `on_buffer` until `stop` is set.
    fn run(
        &mut self,
        stop: &AtomicBool,
        ready: &dyn Fn(StreamFormat),
        on_buffer: &mut dyn FnMut(BufferInfo),
    ) -> Result<(), CaptureError>;
}

type SourceFactory = dyn Fn(DeviceSelection) -> Box<dyn CaptureSource> + Send + Sync;

/// Data of one capture session. A worker only ever writes to its own `Session`, so a
/// stale worker can never overwrite the state of a newer session.
struct Session {
    data: Mutex<SessionData>,
}

struct SessionData {
    state: CaptureState,
    format: Option<StreamFormat>,
    error: Option<CaptureError>,
    acc: StatsAccumulator,
}

impl Session {
    fn new() -> Arc<Self> {
        Arc::new(Session {
            data: Mutex::new(SessionData {
                state: CaptureState::Idle,
                format: None,
                error: None,
                acc: StatsAccumulator::default(),
            }),
        })
    }
}

/// Handle to a native worker. It is joined, never detached: the worker thread owns the
/// COM objects and must be the one to release them.
struct Worker {
    stop: Arc<AtomicBool>,
    join: JoinHandle<()>,
}

/// Lifecycle phase. Ownership of the worker moves between phases under the lock; long
/// waits (readiness, joining) happen outside the lock.
enum Phase {
    Idle,
    /// A worker was spawned and the stream is not ready yet.
    Starting {
        id: u64,
        worker: Worker,
    },
    Active(Worker),
    /// One caller owns the worker and is shutting it down.
    Stopping,
    /// Shutdown did not finish in time. The worker still owns native resources, so no new
    /// capture may start until it ends. It is never detached or force-terminated.
    Lingering(Worker),
}

struct Inner {
    phase: Phase,
    session: Arc<Session>,
    next_id: u64,
}

#[derive(Clone, Copy)]
struct Timeouts {
    /// How long `start` waits for the stream to become ready.
    start: Duration,
    /// How long a shutdown waits for the worker to finish.
    stop: Duration,
}

/// Owns at most one capture worker. Dropping it stops the worker (bounded wait).
pub struct CaptureController {
    factory: Arc<SourceFactory>,
    inner: Mutex<Inner>,
    changed: Condvar,
    timeouts: Timeouts,
}

impl CaptureController {
    pub fn new(factory: Arc<SourceFactory>) -> Self {
        Self::with_timeouts(factory, Duration::from_secs(10), Duration::from_secs(3))
    }

    fn with_timeouts(factory: Arc<SourceFactory>, start: Duration, stop: Duration) -> Self {
        Self {
            factory,
            inner: Mutex::new(Inner {
                phase: Phase::Idle,
                session: Session::new(),
                next_id: 0,
            }),
            changed: Condvar::new(),
            timeouts: Timeouts { start, stop },
        }
    }

    /// Starts a capture from the selection. Fails (without falling back to another
    /// device) if one is already starting, running or still shutting down.
    pub fn start(&self, selection: DeviceSelection) -> Result<CaptureStatus, CaptureError> {
        let (id, rx) = {
            let mut inner = lock(&self.inner);
            reap_lingering(&mut inner);
            reap_finished_active(&mut inner);
            match inner.phase {
                Phase::Idle => {}
                Phase::Lingering(_) => return Err(shutdown_incomplete()),
                _ => {
                    return Err(CaptureError::new(
                        ErrorCode::AlreadyRunning,
                        "a capture is already starting, running or stopping",
                    ));
                }
            }
            inner.next_id += 1;
            let id = inner.next_id;
            let session = Session::new();
            inner.session = Arc::clone(&session);
            let stop = Arc::new(AtomicBool::new(false));
            let (tx, rx) = sync_channel::<Result<(), CaptureError>>(1);
            let join = spawn_worker(
                Arc::clone(&self.factory),
                selection,
                session,
                Arc::clone(&stop),
                tx,
            )?;
            inner.phase = Phase::Starting {
                id,
                worker: Worker { stop, join },
            };
            (id, rx)
        };

        // The lock is not held while waiting, so `stop` is never blocked by initialization.
        match rx.recv_timeout(self.timeouts.start) {
            Ok(Ok(())) => {
                let mut inner = lock(&self.inner);
                match std::mem::replace(&mut inner.phase, Phase::Idle) {
                    Phase::Starting {
                        id: current,
                        worker,
                    } if current == id => {
                        inner.phase = Phase::Active(worker);
                        drop(inner);
                        Ok(self.status())
                    }
                    other => {
                        // A concurrent stop took ownership while the stream was starting.
                        inner.phase = other;
                        Err(CaptureError::new(
                            ErrorCode::StartFailed,
                            "the capture was stopped while it was starting",
                        ))
                    }
                }
            }
            Ok(Err(e)) => {
                // The worker reported a failure and is exiting.
                self.shutdown_starting(id);
                Err(e)
            }
            Err(_) => {
                let released = self.shutdown_starting(id);
                Err(if released {
                    CaptureError::new(ErrorCode::StartFailed, "the capture did not start in time")
                } else {
                    shutdown_incomplete()
                })
            }
        }
    }

    /// Stops the capture and waits (bounded) for the worker to release native resources.
    /// Safe to call at any time, repeatedly and concurrently. If the worker does not finish
    /// in time the status reports `shutdownIncomplete` instead of claiming it is released.
    pub fn stop(&self) -> CaptureStatus {
        let worker = {
            let mut inner = lock(&self.inner);
            reap_lingering(&mut inner);
            reap_finished_active(&mut inner);
            match std::mem::replace(&mut inner.phase, Phase::Stopping) {
                Phase::Idle => {
                    inner.phase = Phase::Idle;
                    drop(inner);
                    return self.status();
                }
                Phase::Starting { worker, .. }
                | Phase::Active(worker)
                | Phase::Lingering(worker) => worker,
                Phase::Stopping => {
                    // Another caller is shutting the worker down: wait for its outcome.
                    let _ = self
                        .changed
                        .wait_timeout_while(inner, self.timeouts.stop, |i| {
                            matches!(i.phase, Phase::Stopping)
                        })
                        .unwrap_or_else(|e| e.into_inner());
                    return self.status();
                }
            }
        };
        self.shutdown(worker);
        self.status()
    }

    /// Current state and bounded statistics. The reported level resets on every read.
    pub fn status(&self) -> CaptureStatus {
        let mut inner = lock(&self.inner);
        reap_lingering(&mut inner);
        let lingering = matches!(inner.phase, Phase::Lingering(_));
        let mut data = lock(&inner.session.data);
        let (state, error) = if lingering {
            (CaptureState::Error, Some(shutdown_incomplete()))
        } else {
            (data.state, data.error.clone())
        };
        CaptureStatus {
            state,
            format: data.format,
            stats: data.acc.read(),
            error,
        }
    }

    /// Takes the starting worker (if `id` is still the current start) and shuts it down.
    /// Returns whether native resources were released.
    fn shutdown_starting(&self, id: u64) -> bool {
        let worker = {
            let mut inner = lock(&self.inner);
            match std::mem::replace(&mut inner.phase, Phase::Stopping) {
                Phase::Starting {
                    id: current,
                    worker,
                } if current == id => worker,
                other => {
                    // A concurrent stop already owns the shutdown.
                    inner.phase = other;
                    return true;
                }
            }
        };
        self.shutdown(worker)
    }

    /// Signals the worker and waits up to the stop timeout. On success the controller returns
    /// to idle with a fresh session; otherwise it stays in `Lingering`, still owning the handle.
    fn shutdown(&self, worker: Worker) -> bool {
        worker.stop.store(true, Ordering::SeqCst);
        let deadline = Instant::now() + self.timeouts.stop;
        while !worker.join.is_finished() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(2));
        }
        let finished = worker.join.is_finished();
        let mut inner = lock(&self.inner);
        if finished {
            let _ = worker.join.join();
            inner.phase = Phase::Idle;
            inner.session = Session::new();
        } else {
            inner.phase = Phase::Lingering(worker);
        }
        drop(inner);
        self.changed.notify_all();
        finished
    }
}

impl Drop for CaptureController {
    fn drop(&mut self) {
        // Bounded: a worker stuck in a driver call cannot be joined safely. It is left to the
        // process exit instead of being terminated unsafely.
        let _ = self.stop();
    }
}

fn shutdown_incomplete() -> CaptureError {
    CaptureError::new(
        ErrorCode::ShutdownIncomplete,
        "the previous capture has not released the audio device yet",
    )
}

/// A lingering worker that has since finished is joined and forgotten.
fn reap_lingering(inner: &mut Inner) {
    if matches!(&inner.phase, Phase::Lingering(w) if w.join.is_finished())
        && let Phase::Lingering(w) = std::mem::replace(&mut inner.phase, Phase::Idle)
    {
        let _ = w.join.join();
        inner.session = Session::new();
    }
}

/// An active worker that ended on its own (device failure) is joined before a new start/stop.
fn reap_finished_active(inner: &mut Inner) {
    if matches!(&inner.phase, Phase::Active(w) if w.join.is_finished())
        && let Phase::Active(w) = std::mem::replace(&mut inner.phase, Phase::Idle)
    {
        let _ = w.join.join();
        inner.session = Session::new();
    }
}

fn spawn_worker(
    factory: Arc<SourceFactory>,
    selection: DeviceSelection,
    session: Arc<Session>,
    stop: Arc<AtomicBool>,
    tx: SyncSender<Result<(), CaptureError>>,
) -> Result<JoinHandle<()>, CaptureError> {
    std::thread::Builder::new()
        .name("vozvi-loopback".into())
        .spawn(move || {
            let mut source = factory(selection);
            let ready_sent = AtomicBool::new(false);
            let ready = |format: StreamFormat| {
                {
                    let mut d = lock(&session.data);
                    d.state = CaptureState::Capturing;
                    d.format = Some(format);
                }
                ready_sent.store(true, Ordering::SeqCst);
                let _ = tx.send(Ok(()));
            };
            let mut on_buffer = |b: BufferInfo| lock(&session.data).acc.record(b);
            let result = source.run(&stop, &ready, &mut on_buffer);
            let mut d = lock(&session.data);
            match result {
                Ok(()) => {
                    d.state = CaptureState::Idle;
                    if !ready_sent.load(Ordering::SeqCst) {
                        let _ = tx.send(Err(CaptureError::new(
                            ErrorCode::StartFailed,
                            "the capture stopped before the stream was ready",
                        )));
                    }
                }
                Err(e) => {
                    if !ready_sent.load(Ordering::SeqCst) {
                        let _ = tx.send(Err(e.clone()));
                    }
                    d.state = CaptureState::Error;
                    d.error = Some(e);
                }
            }
        })
        .map_err(|e| CaptureError::new(ErrorCode::StartFailed, format!("cannot spawn worker: {e}")))
}
/// A poisoned lock only means a worker panicked; the data is plain counters, so keep going.
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Controller wired to the real WASAPI backend (Windows only).
pub fn system_controller() -> CaptureController {
    CaptureController::new(Arc::new(|selection| {
        #[cfg(windows)]
        {
            Box::new(wasapi::WasapiLoopbackSource { selection })
        }
        #[cfg(not(windows))]
        {
            let _ = selection;
            Box::new(UnsupportedSource)
        }
    }))
}

#[cfg(not(windows))]
struct UnsupportedSource;

#[cfg(not(windows))]
impl CaptureSource for UnsupportedSource {
    fn run(
        &mut self,
        _stop: &AtomicBool,
        _ready: &dyn Fn(StreamFormat),
        _on_buffer: &mut dyn FnMut(BufferInfo),
    ) -> Result<(), CaptureError> {
        Err(CaptureError::new(
            ErrorCode::UnsupportedPlatform,
            "loopback capture is only implemented for Windows",
        ))
    }
}

#[cfg(windows)]
mod wasapi {
    use super::{
        BufferInfo, CaptureError, CaptureSource, ErrorCode, SampleFormat, StreamFormat,
        analyze_buffer,
    };
    use crate::audio_devices::DeviceSelection;
    use crate::audio_devices::native::{ComGuard, ResolveError, resolve_device};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    use windows::Win32::Media::Audio::{
        AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_LOOPBACK, IAudioCaptureClient, IAudioClient,
        IMMDeviceEnumerator, MMDeviceEnumerator, WAVEFORMATEX, WAVEFORMATEXTENSIBLE,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance, CoTaskMemFree};
    use windows::core::GUID;

    const WAVE_FORMAT_PCM: u16 = 1;
    const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
    const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
    const SUBTYPE_PCM: GUID = GUID::from_u128(0x00000001_0000_0010_8000_00aa00389b71);
    const SUBTYPE_FLOAT: GUID = GUID::from_u128(0x00000003_0000_0010_8000_00aa00389b71);
    /// Requested shared-mode buffer: 200 ms in 100 ns units.
    const BUFFER_DURATION_100NS: i64 = 2_000_000;
    /// Polling interval; also the worst-case latency to notice a stop request.
    const POLL: Duration = Duration::from_millis(10);

    pub struct WasapiLoopbackSource {
        pub selection: DeviceSelection,
    }

    fn start_error(e: windows::core::Error) -> CaptureError {
        CaptureError::new(
            ErrorCode::StartFailed,
            format!("audio client setup failed: {e}"),
        )
    }

    fn resolve_error(e: ResolveError) -> CaptureError {
        let code = match e {
            ResolveError::NoDefault => ErrorCode::NoDefaultDevice,
            ResolveError::EndpointNotFound | ResolveError::EndpointInactive => {
                ErrorCode::EndpointUnavailable
            }
            ResolveError::Api(_) => ErrorCode::StartFailed,
        };
        CaptureError::new(code, e.to_string())
    }

    /// Reads the mix format Windows reports. `p` must point to a valid WAVEFORMATEX.
    ///
    /// # Safety
    /// The pointer must be valid for the duration of the call. Fields are read
    /// unaligned because the structures are packed.
    unsafe fn read_format(p: *const WAVEFORMATEX) -> StreamFormat {
        let tag = unsafe { std::ptr::addr_of!((*p).wFormatTag).read_unaligned() };
        let channels = unsafe { std::ptr::addr_of!((*p).nChannels).read_unaligned() };
        let rate = unsafe { std::ptr::addr_of!((*p).nSamplesPerSec).read_unaligned() };
        let block_align = unsafe { std::ptr::addr_of!((*p).nBlockAlign).read_unaligned() };
        let bits = unsafe { std::ptr::addr_of!((*p).wBitsPerSample).read_unaligned() };
        let (is_float, is_pcm) = match tag {
            WAVE_FORMAT_IEEE_FLOAT => (true, false),
            WAVE_FORMAT_PCM => (false, true),
            WAVE_FORMAT_EXTENSIBLE => {
                let ext = p.cast::<WAVEFORMATEXTENSIBLE>();
                let sub = unsafe { std::ptr::addr_of!((*ext).SubFormat).read_unaligned() };
                (sub == SUBTYPE_FLOAT, sub == SUBTYPE_PCM)
            }
            _ => (false, false),
        };
        let sample_format = match (is_float, is_pcm, bits) {
            (true, _, 32) => SampleFormat::Float32,
            (_, true, 16) => SampleFormat::Pcm16,
            (_, true, 24) => SampleFormat::Pcm24,
            (_, true, 32) => SampleFormat::Pcm32,
            _ => SampleFormat::Unsupported,
        };
        StreamFormat {
            sample_rate: rate,
            channels,
            sample_format,
            block_align,
        }
    }

    impl CaptureSource for WasapiLoopbackSource {
        fn run(
            &mut self,
            stop: &AtomicBool,
            ready: &dyn Fn(StreamFormat),
            on_buffer: &mut dyn FnMut(BufferInfo),
        ) -> Result<(), CaptureError> {
            // COM is initialized on this worker thread and every COM object below is
            // created, used and dropped on it. `_com` is declared first so it is
            // released last, after `capture_loop` has dropped all interfaces.
            let _com =
                ComGuard::init().map_err(|e| CaptureError::new(ErrorCode::StartFailed, e))?;
            capture_loop(&self.selection, stop, ready, on_buffer)
        }
    }

    fn capture_loop(
        selection: &DeviceSelection,
        stop: &AtomicBool,
        ready: &dyn Fn(StreamFormat),
        on_buffer: &mut dyn FnMut(BufferInfo),
    ) -> Result<(), CaptureError> {
        // SAFETY (whole function): all calls are Core Audio COM calls on interfaces
        // created on this thread; buffer pointers are used only between GetBuffer and
        // ReleaseBuffer and are never retained.
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(start_error)?;
            // Never falls back to a different device.
            let device = resolve_device(&enumerator, selection).map_err(resolve_error)?;
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(start_error)?;

            let mix = client.GetMixFormat().map_err(start_error)?;
            let format = read_format(mix);
            // Never interpret bytes under metadata that is not self-consistent.
            let checked = format.validate();
            let init = checked.is_ok().then(|| {
                client.Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK,
                    BUFFER_DURATION_100NS,
                    0,
                    mix,
                    None,
                )
            });
            // `mix` is CoTaskMem-allocated by GetMixFormat and freed exactly once, on this thread.
            CoTaskMemFree(Some(mix.cast()));
            checked.map_err(|e| CaptureError::new(ErrorCode::StartFailed, e))?;
            if let Some(result) = init {
                result.map_err(start_error)?;
            }

            let capture: IAudioCaptureClient = client.GetService().map_err(start_error)?;
            client.Start().map_err(start_error)?;
            ready(format);

            let result = pump(&capture, &format, stop, on_buffer);
            // Always release the stream, whatever ended the loop.
            let _ = client.Stop();
            result
        }
    }

    /// Upper bound for one packet; a larger claimed size means corrupt metadata, not audio.
    const MAX_PACKET_BYTES: usize = 16 * 1024 * 1024;

    /// Releases an acquired packet exactly once when dropped (pairs with `GetBuffer`).
    struct PacketGuard<'a> {
        capture: &'a IAudioCaptureClient,
        frames: u32,
    }

    impl Drop for PacketGuard<'_> {
        fn drop(&mut self) {
            // SAFETY: a packet was acquired with GetBuffer and not yet released.
            let _ = unsafe { self.capture.ReleaseBuffer(self.frames) };
        }
    }

    /// Reads packets until `stop` is set. Loopback delivers nothing while the device
    /// is silent, so the stop flag is polled on a timer rather than waiting on data.
    unsafe fn pump(
        capture: &IAudioCaptureClient,
        format: &StreamFormat,
        stop: &AtomicBool,
        on_buffer: &mut dyn FnMut(BufferInfo),
    ) -> Result<(), CaptureError> {
        let failed = |e: windows::core::Error| {
            CaptureError::new(
                ErrorCode::CaptureFailed,
                format!("capture read failed: {e}"),
            )
        };
        while !stop.load(Ordering::SeqCst) {
            std::thread::sleep(POLL);
            let mut packet = unsafe { capture.GetNextPacketSize() }.map_err(failed)?;
            while packet != 0 {
                let mut data: *mut u8 = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }
                    .map_err(failed)?;
                {
                    // From here the packet is always released, even on early return or panic.
                    let _packet = PacketGuard { capture, frames };
                    let size = (frames as usize).checked_mul(usize::from(format.block_align));
                    let Some(size) = size.filter(|s| *s <= MAX_PACKET_BYTES) else {
                        return Err(CaptureError::new(
                            ErrorCode::CaptureFailed,
                            "a packet had an implausible size",
                        ));
                    };
                    let bytes = if data.is_null() || flags & 0x2 != 0 {
                        &[][..]
                    } else {
                        // SAFETY: WASAPI guarantees `frames * nBlockAlign` readable bytes until
                        // ReleaseBuffer; the slice is dropped before `_packet` releases it.
                        unsafe { std::slice::from_raw_parts(data, size) }
                    };
                    on_buffer(analyze_buffer(format, bytes, frames, flags));
                }
                packet = unsafe { capture.GetNextPacketSize() }.map_err(failed)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    fn fmt(sample_format: SampleFormat, block_align: u16) -> StreamFormat {
        StreamFormat {
            sample_rate: 48_000,
            channels: 2,
            sample_format,
            block_align,
        }
    }

    // ---- buffer analysis (deterministic) ----

    #[test]
    fn float32_peak_is_the_largest_absolute_sample() {
        let samples: Vec<u8> = [0.1_f32, -0.5, 0.25, 0.0]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let info = analyze_buffer(&fmt(SampleFormat::Float32, 8), &samples, 2, 0);
        assert_eq!(info.frames, 2);
        assert!(!info.silent && !info.discontinuity);
        assert!((info.peak.unwrap() - 0.5).abs() < 1e-6);
    }

    #[test]
    fn pcm16_pcm24_pcm32_are_normalized_to_unit_range() {
        let p16: Vec<u8> = [16384_i16, -32768]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        assert_eq!(
            analyze_buffer(&fmt(SampleFormat::Pcm16, 4), &p16, 1, 0).peak,
            Some(1.0)
        );

        // 24-bit: 0x400000 = half scale, negative full scale = 0x800000.
        let p24 = [0x00, 0x00, 0x40, 0x00, 0x00, 0x80];
        let peak24 = analyze_buffer(&fmt(SampleFormat::Pcm24, 6), &p24, 1, 0)
            .peak
            .unwrap();
        assert!((peak24 - 1.0).abs() < 1e-6);
        let half24 = [0x00, 0x00, 0x40, 0x00, 0x00, 0x00];
        let h = analyze_buffer(&fmt(SampleFormat::Pcm24, 6), &half24, 1, 0)
            .peak
            .unwrap();
        assert!((h - 0.5).abs() < 1e-6);

        let p32: Vec<u8> = [i32::MAX / 2, 0]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let peak32 = analyze_buffer(&fmt(SampleFormat::Pcm32, 8), &p32, 1, 0)
            .peak
            .unwrap();
        assert!((peak32 - 0.5).abs() < 1e-3);
    }

    #[test]
    fn silent_flag_skips_the_data_and_reports_zero_level() {
        // The data would be loud, but a silent buffer must be treated as zeros.
        let loud: Vec<u8> = [1.0_f32, 1.0]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let info = analyze_buffer(&fmt(SampleFormat::Float32, 8), &loud, 1, FLAG_SILENT);
        assert!(info.silent);
        assert_eq!(info.peak, Some(0.0));
    }

    #[test]
    fn discontinuity_flag_is_reported() {
        let info = analyze_buffer(&fmt(SampleFormat::Pcm16, 4), &[0; 4], 1, FLAG_DISCONTINUITY);
        assert!(info.discontinuity && !info.silent);
    }

    #[test]
    fn unsupported_format_counts_frames_but_has_no_level() {
        let info = analyze_buffer(&fmt(SampleFormat::Unsupported, 8), &[1; 8], 1, 0);
        assert_eq!(info.frames, 1);
        assert_eq!(info.peak, None);
    }

    #[test]
    fn inconsistent_format_metadata_is_rejected() {
        assert!(fmt(SampleFormat::Float32, 8).validate().is_ok());
        assert!(
            fmt(SampleFormat::Float32, 6).validate().is_err(),
            "block size too small"
        );
        assert!(
            fmt(SampleFormat::Pcm24, 8).validate().is_err(),
            "24-bit stereo is 6 bytes"
        );
        assert!(fmt(SampleFormat::Pcm16, 0).validate().is_err());
        let mut zero_rate = fmt(SampleFormat::Pcm16, 4);
        zero_rate.sample_rate = 0;
        assert!(zero_rate.validate().is_err());
        let mut zero_ch = fmt(SampleFormat::Pcm16, 4);
        zero_ch.channels = 0;
        assert!(zero_ch.validate().is_err());
        // Unsupported layouts only need a non-zero block size to count frames safely.
        assert!(fmt(SampleFormat::Unsupported, 12).validate().is_ok());
    }

    #[test]
    fn short_or_empty_data_never_reads_out_of_bounds() {
        // More frames claimed than bytes provided, and no bytes at all.
        let info = analyze_buffer(&fmt(SampleFormat::Float32, 8), &[0; 4], 100, 0);
        assert!(info.peak.is_some());
        assert_eq!(
            analyze_buffer(&fmt(SampleFormat::Pcm16, 4), &[], 0, 0).peak,
            Some(0.0)
        );
    }

    #[test]
    fn non_finite_float_samples_are_ignored() {
        let data: Vec<u8> = [f32::NAN, f32::INFINITY, 0.25, 0.0]
            .iter()
            .flat_map(|s| s.to_le_bytes())
            .collect();
        let info = analyze_buffer(&fmt(SampleFormat::Float32, 8), &data, 2, 0);
        assert!((info.peak.unwrap() - 0.25).abs() < 1e-6);
    }

    // ---- statistics accounting ----

    fn buffer(frames: u32, silent: bool, discontinuity: bool, peak: Option<f32>) -> BufferInfo {
        BufferInfo {
            frames,
            silent,
            discontinuity,
            peak,
        }
    }

    #[test]
    fn accumulator_counts_frames_silent_and_discontinuous_buffers() {
        let mut acc = StatsAccumulator::default();
        acc.record(buffer(480, false, false, Some(0.3)));
        acc.record(buffer(480, true, false, Some(0.0)));
        acc.record(buffer(480, false, true, Some(0.7)));
        let s = acc.read();
        assert_eq!(s.frames_captured, 1440);
        assert_eq!(s.buffers, 3);
        assert_eq!(s.silent_buffers, 1);
        assert_eq!(s.discontinuities, 1);
        assert_eq!(s.level, Some(0.7));
    }

    #[test]
    fn level_is_the_peak_since_the_last_read_and_resets() {
        let mut acc = StatsAccumulator::default();
        acc.record(buffer(1, false, false, Some(0.9)));
        assert_eq!(acc.read().level, Some(0.9));
        assert_eq!(acc.read().level, None);
        acc.record(buffer(1, false, false, Some(0.1)));
        assert_eq!(acc.read().level, Some(0.1));
    }

    #[test]
    fn counters_saturate_instead_of_overflowing() {
        let mut acc = StatsAccumulator::default();
        acc.stats.frames_captured = u64::MAX - 1;
        acc.record(buffer(u32::MAX, false, false, None));
        assert_eq!(acc.read().frames_captured, u64::MAX);
    }

    #[test]
    fn stats_serialize_without_any_audio_field() {
        let json = serde_json::to_value(CaptureStatus {
            state: CaptureState::Capturing,
            format: Some(fmt(SampleFormat::Float32, 8)),
            stats: CaptureStats::default(),
            error: None,
        })
        .unwrap();
        assert_eq!(json["state"], "capturing");
        assert_eq!(json["format"]["sampleFormat"], "float32");
        assert!(json["format"].get("blockAlign").is_none());
        let keys: Vec<_> = json["stats"].as_object().unwrap().keys().cloned().collect();
        for k in &keys {
            assert!(
                [
                    "framesCaptured",
                    "buffers",
                    "silentBuffers",
                    "discontinuities",
                    "level"
                ]
                .contains(&k.as_str()),
                "unexpected stats field {k}"
            );
        }
    }

    // ---- lifecycle with fake sources (no hardware) ----

    #[derive(Clone)]
    enum Behavior {
        /// Delivers one loud buffer per tick until stopped.
        Tick,
        /// Starts, then delivers nothing (a silent device) until stopped.
        Quiet,
        /// Fails before the stream is ready.
        FailToStart(ErrorCode),
        /// Becomes ready, delivers one buffer, then fails.
        FailWhileRunning,
        /// Blocks before becoming ready until `gate` is released. With `honor_stop` a stop
        /// request ends it early; without it, it behaves like an unresponsive driver call that
        /// ignores stop until released. `late_buffer` delivers one buffer right after the gate.
        Gated {
            gate: Arc<AtomicBool>,
            honor_stop: bool,
            late_buffer: bool,
        },
    }

    struct Fake {
        behavior: Behavior,
        live: Arc<AtomicUsize>,
        max_live: Arc<AtomicUsize>,
    }

    struct LiveGuard(Arc<AtomicUsize>);
    impl Drop for LiveGuard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl CaptureSource for Fake {
        fn run(
            &mut self,
            stop: &AtomicBool,
            ready: &dyn Fn(StreamFormat),
            on_buffer: &mut dyn FnMut(BufferInfo),
        ) -> Result<(), CaptureError> {
            if let Behavior::FailToStart(code) = &self.behavior {
                return Err(CaptureError::new(*code, "simulated start failure"));
            }
            let now = self.live.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_live.fetch_max(now, Ordering::SeqCst);
            let _guard = LiveGuard(Arc::clone(&self.live));
            if let Behavior::Gated {
                gate,
                honor_stop,
                late_buffer,
            } = &self.behavior
            {
                while !gate.load(Ordering::SeqCst) {
                    if *honor_stop && stop.load(Ordering::SeqCst) {
                        return Ok(());
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
                if *late_buffer {
                    on_buffer(buffer(7777, false, false, Some(0.9)));
                }
            }
            ready(fmt(SampleFormat::Float32, 8));
            if matches!(self.behavior, Behavior::FailWhileRunning) {
                on_buffer(buffer(480, false, false, Some(0.5)));
                return Err(CaptureError::new(
                    ErrorCode::CaptureFailed,
                    "simulated device loss",
                ));
            }
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(2));
                if matches!(self.behavior, Behavior::Tick) {
                    on_buffer(buffer(480, false, false, Some(0.8)));
                }
            }
            Ok(())
        }
    }

    fn controller(behavior: Behavior) -> (CaptureController, Arc<AtomicUsize>) {
        let live = Arc::new(AtomicUsize::new(0));
        let l = Arc::clone(&live);
        let c = CaptureController::new(Arc::new(move |_sel| {
            Box::new(Fake {
                behavior: behavior.clone(),
                live: Arc::clone(&l),
                max_live: Arc::new(AtomicUsize::new(0)),
            })
        }));
        (c, live)
    }

    /// Controller whose n-th worker uses `behaviors[n]` (the last one repeats), with short
    /// timeouts. Also returns the live-worker gauge and its high-water mark.
    fn timed_controller(
        behaviors: Vec<Behavior>,
        start: Duration,
        stop: Duration,
    ) -> (Arc<CaptureController>, Arc<AtomicUsize>, Arc<AtomicUsize>) {
        let live = Arc::new(AtomicUsize::new(0));
        let max_live = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(AtomicUsize::new(0));
        let (l, m) = (Arc::clone(&live), Arc::clone(&max_live));
        let c = CaptureController::with_timeouts(
            Arc::new(move |_sel| {
                let n = calls
                    .fetch_add(1, Ordering::SeqCst)
                    .min(behaviors.len() - 1);
                Box::new(Fake {
                    behavior: behaviors[n].clone(),
                    live: Arc::clone(&l),
                    max_live: Arc::clone(&m),
                })
            }),
            start,
            stop,
        );
        (Arc::new(c), live, max_live)
    }

    fn gated(honor_stop: bool, late_buffer: bool) -> (Behavior, Arc<AtomicBool>) {
        let gate = Arc::new(AtomicBool::new(false));
        (
            Behavior::Gated {
                gate: Arc::clone(&gate),
                honor_stop,
                late_buffer,
            },
            gate,
        )
    }

    fn phase_is_starting(c: &CaptureController) -> bool {
        matches!(lock(&c.inner).phase, Phase::Starting { .. })
    }

    const LONG: Duration = Duration::from_secs(5);
    const SHORT: Duration = Duration::from_millis(120);

    fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
        for _ in 0..500 {
            if cond() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        false
    }

    #[test]
    fn start_reports_capturing_and_stats_grow_until_stop() {
        let (c, live) = controller(Behavior::Tick);
        let started = c.start(DeviceSelection::SystemDefault).unwrap();
        assert_eq!(started.state, CaptureState::Capturing);
        assert!(started.format.is_some());
        assert!(wait_until(|| c.status().stats.frames_captured > 0));
        assert_eq!(live.load(Ordering::SeqCst), 1);

        let stopped = c.stop();
        assert_eq!(stopped.state, CaptureState::Idle);
        assert_eq!(
            live.load(Ordering::SeqCst),
            0,
            "worker must have released its resources"
        );
        assert_eq!(c.status().stats.frames_captured, 0);
    }

    #[test]
    fn duplicate_start_is_rejected_and_does_not_disturb_the_running_capture() {
        let (c, live) = controller(Behavior::Tick);
        c.start(DeviceSelection::SystemDefault).unwrap();
        let err = c.start(DeviceSelection::CommunicationsDefault).unwrap_err();
        assert_eq!(err.code, ErrorCode::AlreadyRunning);
        assert_eq!(c.status().state, CaptureState::Capturing);
        assert_eq!(live.load(Ordering::SeqCst), 1, "no second worker");
        c.stop();
    }

    #[test]
    fn stop_is_idempotent_and_safe_before_any_start() {
        let (c, _live) = controller(Behavior::Tick);
        assert_eq!(c.stop().state, CaptureState::Idle);
        c.start(DeviceSelection::SystemDefault).unwrap();
        assert_eq!(c.stop().state, CaptureState::Idle);
        assert_eq!(c.stop().state, CaptureState::Idle);
    }

    #[test]
    fn stop_works_while_the_device_is_silent() {
        let (c, live) = controller(Behavior::Quiet);
        c.start(DeviceSelection::SystemDefault).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        assert_eq!(c.status().stats.buffers, 0);
        c.stop();
        assert_eq!(live.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn restart_after_stop_works() {
        let (c, live) = controller(Behavior::Tick);
        c.start(DeviceSelection::SystemDefault).unwrap();
        c.stop();
        let again = c
            .start(DeviceSelection::Endpoint { id: "x".into() })
            .unwrap();
        assert_eq!(again.state, CaptureState::Capturing);
        c.stop();
        assert_eq!(live.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn start_failure_is_a_recoverable_error_and_leaves_the_controller_idle() {
        for code in [
            ErrorCode::NoDefaultDevice,
            ErrorCode::EndpointUnavailable,
            ErrorCode::StartFailed,
        ] {
            let (c, _live) = controller(Behavior::FailToStart(code));
            let err = c.start(DeviceSelection::SystemDefault).unwrap_err();
            assert_eq!(err.code, code);
            assert_eq!(c.status().state, CaptureState::Idle);
            assert_eq!(c.stop().state, CaptureState::Idle);
        }
    }

    #[test]
    fn failure_while_running_surfaces_as_error_state_and_can_be_cleared() {
        let (c, live) = controller(Behavior::FailWhileRunning);
        c.start(DeviceSelection::SystemDefault).unwrap();
        assert!(wait_until(|| c.status().state == CaptureState::Error));
        let st = c.status();
        assert_eq!(
            st.error.as_ref().map(|e| e.code),
            Some(ErrorCode::CaptureFailed)
        );
        assert_eq!(
            live.load(Ordering::SeqCst),
            0,
            "resources released after the failure"
        );
        // Stop clears the error; a new start is then allowed.
        assert_eq!(c.stop().state, CaptureState::Idle);
        assert!(c.status().error.is_none());
    }

    #[test]
    fn start_after_a_runtime_failure_replaces_the_finished_worker() {
        let (c, _live) = controller(Behavior::FailWhileRunning);
        c.start(DeviceSelection::SystemDefault).unwrap();
        assert!(wait_until(|| c.status().state == CaptureState::Error));
        // The previous worker is finished, so this is not a duplicate start.
        let again = c.start(DeviceSelection::SystemDefault);
        assert!(again.is_ok());
        c.stop();
    }

    #[test]
    fn dropping_the_controller_stops_and_joins_the_worker() {
        let (c, live) = controller(Behavior::Tick);
        c.start(DeviceSelection::SystemDefault).unwrap();
        drop(c);
        assert_eq!(live.load(Ordering::SeqCst), 0);
    }

    // ---- concurrency and shutdown hardening (deterministic, no hardware) ----

    #[test]
    fn a_second_start_while_the_first_is_still_starting_is_rejected() {
        let (b, gate) = gated(true, false);
        let (c, live, max_live) = timed_controller(vec![b], LONG, LONG);
        let first = {
            let c = Arc::clone(&c);
            std::thread::spawn(move || c.start(DeviceSelection::SystemDefault))
        };
        assert!(wait_until(|| phase_is_starting(&c)));
        let err = c.start(DeviceSelection::SystemDefault).unwrap_err();
        assert_eq!(err.code, ErrorCode::AlreadyRunning);
        gate.store(true, Ordering::SeqCst);
        assert_eq!(
            first.join().unwrap().unwrap().state,
            CaptureState::Capturing
        );
        assert_eq!(max_live.load(Ordering::SeqCst), 1, "never two workers");
        c.stop();
        assert_eq!(live.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn stop_during_initialization_is_not_blocked_and_cancels_the_start() {
        let (b, _gate) = gated(true, false);
        let (c, live, _max) = timed_controller(vec![b], LONG, LONG);
        let starter = {
            let c = Arc::clone(&c);
            std::thread::spawn(move || c.start(DeviceSelection::SystemDefault))
        };
        assert!(wait_until(|| phase_is_starting(&c)));
        let began = Instant::now();
        let status = c.stop();
        assert!(
            began.elapsed() < Duration::from_secs(2),
            "stop must not wait for the start timeout"
        );
        assert_eq!(status.state, CaptureState::Idle);
        let err = starter.join().unwrap().unwrap_err();
        assert_eq!(err.code, ErrorCode::StartFailed);
        assert_eq!(live.load(Ordering::SeqCst), 0);
        assert_eq!(c.status().state, CaptureState::Idle);
    }

    #[test]
    fn concurrent_starts_produce_exactly_one_capture() {
        let (c, live, max_live) = timed_controller(vec![Behavior::Tick], LONG, LONG);
        let results: Vec<_> = (0..8)
            .map(|_| {
                let c = Arc::clone(&c);
                std::thread::spawn(move || c.start(DeviceSelection::SystemDefault))
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect();
        assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1);
        assert!(
            results
                .iter()
                .filter_map(|r| r.as_ref().err())
                .all(|e| e.code == ErrorCode::AlreadyRunning)
        );
        assert_eq!(max_live.load(Ordering::SeqCst), 1);
        c.stop();
        assert_eq!(live.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn concurrent_stops_are_safe_and_all_report_idle() {
        let (c, live, _max) = timed_controller(vec![Behavior::Tick], LONG, LONG);
        c.start(DeviceSelection::SystemDefault).unwrap();
        let states: Vec<_> = (0..8)
            .map(|_| {
                let c = Arc::clone(&c);
                std::thread::spawn(move || c.stop().state)
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|h| h.join().unwrap())
            .collect();
        assert!(states.iter().all(|s| *s == CaptureState::Idle));
        assert_eq!(live.load(Ordering::SeqCst), 0);
        assert_eq!(c.stop().state, CaptureState::Idle);
    }

    #[test]
    fn start_timeout_with_an_unresponsive_worker_reports_incomplete_shutdown() {
        let (b, gate) = gated(false, false);
        let (c, live, _max) = timed_controller(vec![b, Behavior::Tick], SHORT, SHORT);
        let err = c.start(DeviceSelection::SystemDefault).unwrap_err();
        // The worker ignores stop, so resources are NOT released and that must be said.
        assert_eq!(err.code, ErrorCode::ShutdownIncomplete);
        assert_eq!(
            live.load(Ordering::SeqCst),
            1,
            "the worker still owns the device"
        );
        let st = c.status();
        assert_eq!(st.state, CaptureState::Error);
        assert_eq!(
            st.error.map(|e| e.code),
            Some(ErrorCode::ShutdownIncomplete)
        );
        // No new capture may start while the old worker owns the resources.
        assert_eq!(
            c.start(DeviceSelection::SystemDefault).unwrap_err().code,
            ErrorCode::ShutdownIncomplete
        );
        assert_eq!(
            c.stop().state,
            CaptureState::Error,
            "stop cannot release a stuck worker"
        );
        // The driver finally returns: the worker ends, is reaped, and a new capture works.
        gate.store(true, Ordering::SeqCst);
        assert!(wait_until(|| live.load(Ordering::SeqCst) == 0));
        let again = c.start(DeviceSelection::SystemDefault).unwrap();
        assert_eq!(again.state, CaptureState::Capturing);
        c.stop();
    }

    #[test]
    fn a_stale_worker_cannot_write_into_a_newer_session() {
        // Session 1 gets stuck, is told to stop, and then delivers a buffer after it was abandoned.
        let (b, gate) = gated(false, true);
        let (c, live, max_live) = timed_controller(vec![b, Behavior::Quiet], SHORT, SHORT);
        assert!(c.start(DeviceSelection::SystemDefault).is_err());
        gate.store(true, Ordering::SeqCst);
        assert!(wait_until(|| live.load(Ordering::SeqCst) == 0));
        c.start(DeviceSelection::SystemDefault).unwrap();
        std::thread::sleep(Duration::from_millis(30));
        let st = c.status();
        assert_eq!(
            st.stats.frames_captured, 0,
            "stale frames must not appear in the new session"
        );
        assert_eq!(st.state, CaptureState::Capturing);
        assert_eq!(
            max_live.load(Ordering::SeqCst),
            1,
            "workers never overlapped"
        );
        c.stop();
    }

    #[test]
    fn restart_after_clean_shutdown_gets_a_fresh_session() {
        let (c, live, _max) = timed_controller(vec![Behavior::Tick], LONG, LONG);
        c.start(DeviceSelection::SystemDefault).unwrap();
        assert!(wait_until(|| c.status().stats.frames_captured > 0));
        c.stop();
        let second = c.start(DeviceSelection::SystemDefault).unwrap();
        assert!(second.stats.frames_captured < 1_000_000);
        c.stop();
        assert_eq!(live.load(Ordering::SeqCst), 0);
        assert_eq!(c.status().stats.frames_captured, 0);
    }

    #[test]
    fn failure_after_ready_is_reported_and_cleaned_up_without_a_stop_call() {
        let (c, live, _max) =
            timed_controller(vec![Behavior::FailWhileRunning, Behavior::Tick], LONG, LONG);
        c.start(DeviceSelection::SystemDefault).unwrap();
        assert!(wait_until(|| c.status().state == CaptureState::Error));
        assert_eq!(
            live.load(Ordering::SeqCst),
            0,
            "resources released by the worker itself"
        );
        // The error stays visible until the user acts, and never reads as a healthy capture.
        assert_eq!(c.status().state, CaptureState::Error);
        // A new start reaps the finished worker.
        assert_eq!(
            c.start(DeviceSelection::SystemDefault).unwrap().state,
            CaptureState::Capturing
        );
        c.stop();
    }
    // ---- hardware-dependent (ignored by default) ----

    /// Real Windows loopback on the default output for about one second.
    /// Needs a render device; silence is acceptable. Run: `cargo test -- --ignored`.
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn real_loopback_start_and_stop_on_the_default_device() {
        let c = system_controller();
        let started = c
            .start(DeviceSelection::SystemDefault)
            .expect("loopback should start");
        assert_eq!(started.state, CaptureState::Capturing);
        assert!(started.format.unwrap().sample_rate > 0);
        std::thread::sleep(Duration::from_millis(1000));
        let st = c.status();
        assert_eq!(st.state, CaptureState::Capturing);
        assert_eq!(c.stop().state, CaptureState::Idle);
    }
}
