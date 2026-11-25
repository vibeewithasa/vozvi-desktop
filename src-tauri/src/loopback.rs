//! WASAPI Loopback acquisition (F1-02) feeding the audio pipeline (F1-03).
//!
//! This module is the **segment engine**: it owns at most one native capture worker (one
//! *capture segment*) and everything that segment creates. A segment opens a loopback stream
//! on one `eRender` endpoint in shared mode; each packet goes through the native pipeline
//! (decode, downmix, resample to 16 kHz mono, 20 ms chunks, bounded queue, diagnostic
//! consumer) and is discarded. Only counters leave the native layer.
//!
//! The logical capture session (start, pause, resume, stop across several segments) lives in
//! `crate::session`, which drives this engine; this module knows nothing about pausing.
//!
//! Privacy contract: audio is never stored, logged, uploaded or sent through IPC, no
//! microphone endpoint is ever opened, and capture only runs between an explicit start
//! and stop.
//!
//! Ownership chain: controller -> worker thread -> consumer thread. Each thread is joined by
//! its owner and never detached or terminated; the only exception is `Drop` of a controller
//! whose worker is still stuck, which records the abandonment explicitly (see `Drop`).
//! Device change recovery is deferred to F1-05.

use crate::audio_devices::DeviceSelection;
use crate::pipeline::consumer::{ChunkConsumer, ConsumerRunner, DiscardConsumer, DiscardStats};
use crate::pipeline::format::SourceFormat;
use crate::pipeline::queue::ChunkQueue;
use crate::pipeline::{
    FLAG_DISCONTINUITY, FLAG_SILENT, Pipeline, PipelineCounters, QUEUE_CAPACITY_CHUNKS, StagePeaks,
};
use serde::Serialize;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Source mix format as shown to the frontend.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct StreamFormat {
    pub sample_rate: u32,
    pub channels: u16,
    /// For example `float32`, `pcm16`, `pcm24` or `pcm24/32` (valid bits over container bits).
    pub sample_format: String,
}

impl From<&SourceFormat> for StreamFormat {
    fn from(f: &SourceFormat) -> Self {
        StreamFormat {
            sample_rate: f.sample_rate,
            channels: f.channels,
            sample_format: f.label(),
        }
    }
}

/// One WASAPI packet, borrowed only for the duration of the callback.
pub struct Packet<'a> {
    /// Interleaved frames in the source format; not read when `flags` has the silent bit.
    pub data: &'a [u8],
    pub frames: u32,
    /// `AUDCLNT_BUFFERFLAGS_*` bits (`FLAG_SILENT`, `FLAG_DISCONTINUITY`).
    pub flags: u32,
}

/// Bounded operational statistics about the source packets. Counters only; no audio.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStats {
    pub frames_captured: u64,
    pub buffers: u64,
    pub silent_buffers: u64,
    pub discontinuities: u64,
    /// Peak level (0.0..=1.0) of the mono mix since the previous status read; `None` until
    /// a packet has arrived.
    pub level: Option<f32>,
    /// Diagnostic peaks (same "since the previous read" rule) of the decoded source samples
    /// before the downmix, and of the 16 kHz output. Scalars only.
    pub raw_level: Option<f32>,
    pub out_level: Option<f32>,
}

#[derive(Default)]
struct StatsAccumulator {
    stats: CaptureStats,
    peak_since_read: Option<f32>,
    raw_since_read: Option<f32>,
    out_since_read: Option<f32>,
}

impl StatsAccumulator {
    fn record(&mut self, frames: u32, silent: bool, discontinuity: bool, peak: f32) {
        let s = &mut self.stats;
        s.frames_captured = s.frames_captured.saturating_add(u64::from(frames));
        s.buffers = s.buffers.saturating_add(1);
        if silent {
            s.silent_buffers = s.silent_buffers.saturating_add(1);
        }
        if discontinuity {
            s.discontinuities = s.discontinuities.saturating_add(1);
        }
        self.peak_since_read = Some(self.peak_since_read.map_or(peak, |q| q.max(peak)));
    }

    fn record_stage(&mut self, p: StagePeaks) {
        let max = |old: Option<f32>, v: f32| Some(old.map_or(v, |q| q.max(v)));
        self.raw_since_read = max(self.raw_since_read, p.raw);
        self.out_since_read = max(self.out_since_read, p.out);
    }

    /// Returns the counters with the peaks since the last call, then resets them.
    fn read(&mut self) -> CaptureStats {
        let mut out = self.stats;
        out.level = self.peak_since_read.take();
        out.raw_level = self.raw_since_read.take();
        out.out_level = self.out_since_read.take();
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
    /// The endpoint mix format is unsupported or its metadata is inconsistent.
    UnsupportedFormat,
    /// A previous worker has not released the device yet; a new capture cannot start.
    ShutdownIncomplete,
    /// The requested lifecycle operation is not allowed in the current session state.
    InvalidState,
    /// The selected endpoint ID is malformed or is not an output (render) endpoint. Never
    /// retried and never replaced by another device.
    InvalidEndpoint,
    /// WASAPI reported that the device was invalidated (unplugged, disabled, reconfigured or
    /// the audio service restarted). The one capture failure that automatic recovery handles.
    DeviceLost,
    /// Only constructed on non-Windows builds, but part of the frontend contract.
    #[cfg_attr(windows, allow(dead_code))]
    UnsupportedPlatform,
}

impl ErrorCode {
    /// Whether automatic recovery may retry after this error: only conditions that are about
    /// the device being temporarily absent or invalidated. Unsupported formats, invalid
    /// endpoints, unclassified failures, incomplete cleanup and everything else are never
    /// retried automatically.
    pub fn is_device_related(self) -> bool {
        matches!(
            self,
            ErrorCode::DeviceLost | ErrorCode::EndpointUnavailable | ErrorCode::NoDefaultDevice
        )
    }
}

// HRESULTs from audioclient.h, compared by value (never by message text).
const AUDCLNT_E_UNSUPPORTED_FORMAT: i32 = 0x8889_0008_u32 as i32;
const AUDCLNT_E_DEVICE_INVALIDATED: i32 = 0x8889_0004_u32 as i32;
const AUDCLNT_E_RESOURCES_INVALIDATED: i32 = 0x8889_0026_u32 as i32;
const AUDCLNT_E_SERVICE_NOT_RUNNING: i32 = 0x8889_0010_u32 as i32;

/// Maps a WASAPI failure to an error code by its HRESULT. The documented device-invalidation
/// conditions (device invalidated, resources invalidated, audio service not running) become
/// `DeviceLost`; an unsupported format stays one; everything else uses `fallback`.
pub(crate) fn classify_hresult(hr: i32, fallback: ErrorCode) -> ErrorCode {
    match hr {
        AUDCLNT_E_DEVICE_INVALIDATED
        | AUDCLNT_E_RESOURCES_INVALIDATED
        | AUDCLNT_E_SERVICE_NOT_RUNNING => ErrorCode::DeviceLost,
        AUDCLNT_E_UNSUPPORTED_FORMAT => ErrorCode::UnsupportedFormat,
        _ => fallback,
    }
}

/// Error code for a failed endpoint resolution.
pub(crate) fn resolve_error_code(e: &crate::audio_devices::ResolveError) -> ErrorCode {
    use crate::audio_devices::ResolveError;
    match e {
        ResolveError::NoDefault => ErrorCode::NoDefaultDevice,
        ResolveError::EndpointNotFound | ResolveError::EndpointInactive => {
            ErrorCode::EndpointUnavailable
        }
        ResolveError::MalformedId | ResolveError::NotRenderEndpoint => ErrorCode::InvalidEndpoint,
        ResolveError::Api(_) => ErrorCode::StartFailed,
    }
}

/// The render endpoint a segment actually opened. `id` stays inside the native layer: it is
/// never serialized and never shown; `name` is the friendly name the device list already shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedOutput {
    pub id: String,
    /// Optional display metadata: a failed or blank friendly-name read never affects identity.
    pub name: Option<String>,
}

/// Builds the identity of an opened endpoint from the two separate reads. The ID is required
/// (the segment identity and the default-role comparison depend on it), so a failed ID read
/// fails safely instead of opening a device nobody can recognise later. The friendly name is
/// display metadata only: a failed or blank read becomes `None`, never the raw ID.
pub(crate) fn identify_output<E>(
    id: Result<String, E>,
    name: Result<String, E>,
) -> Result<ResolvedOutput, CaptureError> {
    let id = id.ok().filter(|id| !id.is_empty()).ok_or_else(|| {
        CaptureError::new(
            ErrorCode::StartFailed,
            "the identity of the output endpoint could not be determined",
        )
    })?;
    let name = name.ok().filter(|n| !n.trim().is_empty());
    Ok(ResolvedOutput { id, name })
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

/// Pipeline diagnostics for the UI. Counters only; never samples.
#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct PipelineStatus {
    pub input_sample_rate: u32,
    pub output_sample_rate: u32,
    pub chunks_produced: u64,
    pub chunks_consumed: u64,
    /// Chunks discarded because the consumer fell behind.
    pub chunks_dropped: u64,
    pub queue_depth: usize,
    pub queue_high_water: usize,
    pub queue_capacity: usize,
    /// Consumed chunks that were announced as following dropped audio.
    pub loss_markers: u64,
    pub discontinuity_markers: u64,
    /// Must stay 0: chunks that arrived out of order.
    pub order_violations: u64,
    pub resets: u64,
    pub sanitized_samples: u64,
    pub resampler_latency_ms: f32,
    /// The consumer has taken at least one chunk.
    pub consumer_active: bool,
}

/// What a segment still holds that has not been verified as released.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub enum Cleanup {
    /// Nothing is pending: no worker, no consumer and no device handle remain.
    #[default]
    Clean,
    /// The capture worker has not ended (for example it is inside a driver call).
    WorkerPending,
    /// The device is released but the audio consumer has not returned yet.
    ConsumerPending,
}

/// Non-sensitive counters of one capture segment (or the sum of several). No audio.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "camelCase")]
pub struct SegmentTotals {
    /// Source frames acquired from the device.
    pub source_frames: u64,
    /// Chunks produced by the pipeline.
    pub chunks_produced: u64,
    /// Chunks the consumer received.
    pub chunks_consumed: u64,
    /// Chunks dropped because the consumer fell behind.
    pub chunks_dropped: u64,
    /// Chunks still queued when the segment ended; discarded, never processed afterwards.
    /// Always 0 while the segment is running.
    pub chunks_discarded: u64,
    /// Source-reported discontinuities.
    pub discontinuities: u64,
    /// Consumed chunks announced as following dropped audio.
    pub loss_markers: u64,
}

impl SegmentTotals {
    pub fn add(&mut self, o: &SegmentTotals) {
        self.source_frames = self.source_frames.saturating_add(o.source_frames);
        self.chunks_produced = self.chunks_produced.saturating_add(o.chunks_produced);
        self.chunks_consumed = self.chunks_consumed.saturating_add(o.chunks_consumed);
        self.chunks_dropped = self.chunks_dropped.saturating_add(o.chunks_dropped);
        self.chunks_discarded = self.chunks_discarded.saturating_add(o.chunks_discarded);
        self.discontinuities = self.discontinuities.saturating_add(o.discontinuities);
        self.loss_markers = self.loss_markers.saturating_add(o.loss_markers);
    }
}

/// Everything the engine reports about its current segment.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CaptureStatus {
    pub state: CaptureState,
    pub format: Option<StreamFormat>,
    pub stats: CaptureStats,
    pub pipeline: Option<PipelineStatus>,
    pub error: Option<CaptureError>,
    pub cleanup: Cleanup,
    /// The endpoint the segment opened. Private to the native layer: skipped by serde.
    #[serde(skip)]
    pub endpoint: Option<ResolvedOutput>,
}

/// Identity of the segment to start. The engine never reuses or invents these.
#[derive(Clone, Debug)]
pub struct SegmentSpec {
    /// Logical session this segment belongs to.
    pub session: u64,
    /// 1 for the first capture of a session, plus one for every resume.
    pub segment: u32,
    pub selection: DeviceSelection,
    /// The segment follows an interval in which nothing was captured: its first chunk is
    /// flagged as a discontinuity.
    pub after_gap: bool,
}

/// What the worker thread reports while a source runs.
pub trait SourceEvents {
    /// Called once with the render endpoint the source resolved and opened, before `prepare`.
    fn resolved(&mut self, output: ResolvedOutput);
    /// Called once with the endpoint mix format, before the stream starts. An error (for
    /// example an unsupported format) must make the source stop and return it.
    fn prepare(&mut self, format: &SourceFormat) -> Result<(), CaptureError>;
    /// The stream is running.
    fn ready(&mut self);
    /// One packet of audio.
    fn packet(&mut self, packet: Packet<'_>);
}

/// A capture backend. The real one talks to WASAPI; tests use fakes.
/// It runs entirely on the worker thread that calls `run`, so it may own non-`Send` COM objects.
pub trait CaptureSource: Send + 'static {
    /// Acquires the device, reports through `events`, and delivers packets until `stop` is set.
    fn run(&mut self, stop: &AtomicBool, events: &mut dyn SourceEvents)
    -> Result<(), CaptureError>;
}
pub(crate) type SourceFactory = dyn Fn(DeviceSelection) -> Box<dyn CaptureSource> + Send + Sync;

/// Data of one capture segment. A worker only ever writes to its own `Segment`, so a stale
/// worker can never overwrite the state of a newer segment.
struct Segment {
    data: Mutex<SegmentData>,
}

/// Read-only views of a segment's pipeline, kept for status reports.
struct PipelineHandles {
    queue: Arc<ChunkQueue>,
    consumer: DiscardStats,
    counters: PipelineCounters,
}

impl PipelineHandles {
    fn status(&self) -> PipelineStatus {
        let q = self.queue.stats();
        let c = self.consumer.snapshot();
        PipelineStatus {
            input_sample_rate: self.counters.input_sample_rate,
            output_sample_rate: self.counters.output_sample_rate,
            chunks_produced: self.counters.chunks_produced,
            chunks_consumed: c.chunks,
            chunks_dropped: q.dropped,
            queue_depth: q.depth,
            queue_high_water: q.high_water,
            queue_capacity: q.capacity,
            loss_markers: c.loss_markers,
            discontinuity_markers: c.discontinuity_markers,
            order_violations: c.order_violations,
            resets: self.counters.resets,
            sanitized_samples: self.counters.sanitized_samples,
            resampler_latency_ms: self.counters.resampler_latency_ms,
            consumer_active: c.chunks > 0,
        }
    }
}

struct SegmentData {
    state: CaptureState,
    format: Option<StreamFormat>,
    error: Option<CaptureError>,
    acc: StatsAccumulator,
    pipeline: Option<PipelineHandles>,
    /// The device is released but the consumer thread has not returned yet.
    consumer_pending: bool,
    /// The endpoint this segment opened (private).
    endpoint: Option<ResolvedOutput>,
}

impl SegmentData {
    /// Counters of this segment. With `ended` the worker and consumer are gone, so whatever
    /// was still queued is counted as discarded.
    fn totals(&self, ended: bool) -> SegmentTotals {
        let mut t = SegmentTotals {
            source_frames: self.acc.stats.frames_captured,
            discontinuities: self.acc.stats.discontinuities,
            ..SegmentTotals::default()
        };
        if let Some(h) = &self.pipeline {
            let p = h.status();
            t.chunks_produced = p.chunks_produced;
            t.chunks_consumed = p.chunks_consumed;
            t.chunks_dropped = p.chunks_dropped;
            t.loss_markers = p.loss_markers;
            if ended {
                t.chunks_discarded = p
                    .chunks_produced
                    .saturating_sub(p.chunks_consumed.saturating_add(p.chunks_dropped));
            }
        }
        t
    }
}

impl Segment {
    fn new() -> Arc<Self> {
        Arc::new(Segment {
            data: Mutex::new(SegmentData {
                state: CaptureState::Idle,
                format: None,
                error: None,
                acc: StatsAccumulator::default(),
                pipeline: None,
                consumer_pending: false,
                endpoint: None,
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
    segment: Arc<Segment>,
    next_id: u64,
    /// Totals of segments that were released since the last `take_released`.
    released: SegmentTotals,
}

#[derive(Clone, Copy)]
struct Timeouts {
    /// How long `start` waits for the stream to become ready.
    start: Duration,
    /// How long a shutdown waits for the worker to finish.
    stop: Duration,
    /// How long the worker waits for its consumer before reporting it as pending. Shorter
    /// than `stop`, so the pending state is visible before the shutdown wait ends.
    consumer: Duration,
}

pub(crate) type ConsumerFactory = dyn Fn() -> (Box<dyn ChunkConsumer>, DiscardStats) + Send + Sync;

/// Workers that were still stuck when their controller was dropped (see `Drop`).
static ABANDONED_WORKERS: AtomicUsize = AtomicUsize::new(0);

/// Number of workers abandoned by a dropped controller so far (see `Drop`).
#[cfg(test)]
pub(crate) fn abandoned_workers() -> usize {
    ABANDONED_WORKERS.load(Ordering::SeqCst)
}

/// Owns at most one capture worker (one segment). Dropping it stops the worker (bounded wait).
pub struct CaptureController {
    factory: Arc<SourceFactory>,
    consumers: Arc<ConsumerFactory>,
    inner: Mutex<Inner>,
    changed: Condvar,
    timeouts: Timeouts,
}

impl CaptureController {
    pub fn new(factory: Arc<SourceFactory>) -> Self {
        Self::with_timeouts(factory, Duration::from_secs(10), Duration::from_secs(3))
    }

    pub(crate) fn with_timeouts(
        factory: Arc<SourceFactory>,
        start: Duration,
        stop: Duration,
    ) -> Self {
        Self {
            factory,
            consumers: Arc::new(|| {
                let (consumer, stats) = DiscardConsumer::new();
                (Box::new(consumer) as Box<dyn ChunkConsumer>, stats)
            }),
            inner: Mutex::new(Inner {
                phase: Phase::Idle,
                segment: Segment::new(),
                next_id: 0,
                released: SegmentTotals::default(),
            }),
            changed: Condvar::new(),
            timeouts: Timeouts {
                start,
                stop,
                consumer: stop / 2,
            },
        }
    }

    /// Replaces the consumer used by new segments (tests only).
    #[cfg(test)]
    pub(crate) fn with_consumers(mut self, consumers: Arc<ConsumerFactory>) -> Self {
        self.consumers = consumers;
        self
    }

    /// Starts the first segment of an anonymous session (tests only).
    #[cfg(test)]
    pub fn start(&self, selection: DeviceSelection) -> Result<CaptureStatus, CaptureError> {
        self.start_segment(SegmentSpec {
            session: 1,
            segment: 1,
            selection,
            after_gap: false,
        })
    }

    /// Starts a capture segment. Fails (without falling back to another device) if one is
    /// already starting, running or still shutting down.
    pub fn start_segment(&self, spec: SegmentSpec) -> Result<CaptureStatus, CaptureError> {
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
            let segment = Segment::new();
            inner.segment = Arc::clone(&segment);
            let stop = Arc::new(AtomicBool::new(false));
            let (tx, rx) = sync_channel::<Result<(), CaptureError>>(1);
            let join = spawn_worker(WorkerArgs {
                factory: Arc::clone(&self.factory),
                consumers: Arc::clone(&self.consumers),
                spec,
                segment,
                stop: Arc::clone(&stop),
                tx,
                consumer_timeout: self.timeouts.consumer,
            })?;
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
        status_of(&inner)
    }

    /// Status plus the final totals of every segment released since the previous snapshot,
    /// read atomically so a segment is never counted both as live and as released. A segment
    /// is released exactly once, when its worker and consumer are verified to be gone.
    pub fn snapshot(&self) -> (CaptureStatus, SegmentTotals) {
        let mut inner = lock(&self.inner);
        reap_lingering(&mut inner);
        let status = status_of(&inner);
        (status, std::mem::take(&mut inner.released))
    }

    /// Longest time a start or stop can legitimately take, plus a margin.
    pub fn transition_bound(&self) -> Duration {
        self.timeouts.start + self.timeouts.stop + Duration::from_secs(1)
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
    /// to idle with a fresh segment; otherwise it stays in `Lingering`, still owning the handle.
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
            retire_segment(&mut inner);
        } else {
            inner.phase = Phase::Lingering(worker);
        }
        drop(inner);
        self.changed.notify_all();
        finished
    }
}

impl Drop for CaptureController {
    /// Stops the worker with the usual bounded wait. A worker that is still stuck in a driver
    /// call afterwards cannot be joined without risking a hang at exit, and a thread must
    /// never be terminated, so it is **abandoned explicitly**: the handle is dropped (which
    /// detaches the thread), the abandonment is counted and the thread keeps its resources
    /// until the driver call returns or the process exits. That is the one place where this
    /// module gives up the "joined, never detached" rule, and it is not silent.
    fn drop(&mut self) {
        let _ = self.stop();
        let inner = self.inner.get_mut().unwrap_or_else(|e| e.into_inner());
        if let Phase::Lingering(worker) = std::mem::replace(&mut inner.phase, Phase::Idle) {
            ABANDONED_WORKERS.fetch_add(1, Ordering::SeqCst);
            drop(worker);
        }
    }
}

fn shutdown_incomplete() -> CaptureError {
    CaptureError::new(
        ErrorCode::ShutdownIncomplete,
        "the previous capture has not released the audio device yet",
    )
}

fn status_of(inner: &Inner) -> CaptureStatus {
    let lingering = matches!(inner.phase, Phase::Lingering(_));
    let mut data = lock(&inner.segment.data);
    let (state, error, cleanup) = if lingering {
        let cleanup = if data.consumer_pending {
            Cleanup::ConsumerPending
        } else {
            Cleanup::WorkerPending
        };
        (CaptureState::Error, Some(shutdown_incomplete()), cleanup)
    } else {
        (data.state, data.error.clone(), Cleanup::Clean)
    };
    CaptureStatus {
        state,
        format: data.format.clone(),
        stats: data.acc.read(),
        pipeline: data.pipeline.as_ref().map(PipelineHandles::status),
        error,
        cleanup,
        endpoint: data.endpoint.clone(),
    }
}

/// Replaces the segment data of a released segment, banking its final totals first.
fn retire_segment(inner: &mut Inner) {
    let totals = lock(&inner.segment.data).totals(true);
    inner.released.add(&totals);
    inner.segment = Segment::new();
}

/// A lingering worker that has since finished is joined and forgotten.
fn reap_lingering(inner: &mut Inner) {
    if matches!(&inner.phase, Phase::Lingering(w) if w.join.is_finished())
        && let Phase::Lingering(w) = std::mem::replace(&mut inner.phase, Phase::Idle)
    {
        let _ = w.join.join();
        retire_segment(inner);
    }
}

/// An active worker that ended on its own (device failure) is joined before a new start/stop.
fn reap_finished_active(inner: &mut Inner) {
    if matches!(&inner.phase, Phase::Active(w) if w.join.is_finished())
        && let Phase::Active(w) = std::mem::replace(&mut inner.phase, Phase::Idle)
    {
        let _ = w.join.join();
        retire_segment(inner);
    }
}

/// Worker-side receiver of source events: owns this segment's pipeline and consumer thread.
struct SegmentSink {
    segment: Arc<Segment>,
    spec: SegmentSpec,
    consumers: Arc<ConsumerFactory>,
    tx: SyncSender<Result<(), CaptureError>>,
    ready_sent: bool,
    pipeline: Option<Pipeline>,
    consumer: Option<ConsumerRunner>,
}

impl SourceEvents for SegmentSink {
    fn resolved(&mut self, output: ResolvedOutput) {
        lock(&self.segment.data).endpoint = Some(output);
    }

    fn prepare(&mut self, format: &SourceFormat) -> Result<(), CaptureError> {
        let queue = Arc::new(ChunkQueue::new(QUEUE_CAPACITY_CHUNKS));
        // Unsupported or inconsistent formats are rejected here, before any audio is read.
        let pipeline = Pipeline::for_segment(
            *format,
            self.spec.session,
            self.spec.segment,
            Arc::clone(&queue),
            self.spec.after_gap,
        )
        .map_err(|e| CaptureError::new(ErrorCode::UnsupportedFormat, e.to_string()))?;
        let (consumer, stats) = (self.consumers)();
        let runner = ConsumerRunner::spawn(Arc::clone(&queue), consumer).map_err(|e| {
            CaptureError::new(
                ErrorCode::StartFailed,
                format!("cannot start the audio consumer: {e}"),
            )
        })?;
        {
            let mut d = lock(&self.segment.data);
            d.format = Some(StreamFormat::from(format));
            d.pipeline = Some(PipelineHandles {
                queue,
                consumer: stats,
                counters: pipeline.counters(),
            });
        }
        self.pipeline = Some(pipeline);
        self.consumer = Some(runner);
        Ok(())
    }

    fn ready(&mut self) {
        lock(&self.segment.data).state = CaptureState::Capturing;
        self.ready_sent = true;
        let _ = self.tx.send(Ok(()));
    }

    fn packet(&mut self, packet: Packet<'_>) {
        let Some(pipeline) = self.pipeline.as_mut() else {
            return;
        };
        let before = pipeline.counters().source_frames;
        let peak = pipeline.push_packet(packet.data, packet.frames, packet.flags);
        let stage = pipeline.take_stage_peaks();
        let counters = pipeline.counters();
        let mut d = lock(&self.segment.data);
        d.acc.record(
            (counters.source_frames - before) as u32,
            packet.flags & FLAG_SILENT != 0,
            packet.flags & FLAG_DISCONTINUITY != 0,
            peak,
        );
        d.acc.record_stage(stage);
        if let Some(h) = d.pipeline.as_mut() {
            h.counters = counters;
        }
    }
}

struct WorkerArgs {
    factory: Arc<SourceFactory>,
    consumers: Arc<ConsumerFactory>,
    spec: SegmentSpec,
    segment: Arc<Segment>,
    stop: Arc<AtomicBool>,
    tx: SyncSender<Result<(), CaptureError>>,
    consumer_timeout: Duration,
}

fn spawn_worker(args: WorkerArgs) -> Result<JoinHandle<()>, CaptureError> {
    std::thread::Builder::new()
        .name("vozvi-loopback".into())
        .spawn(move || {
            let WorkerArgs {
                factory,
                consumers,
                spec,
                segment,
                stop,
                tx,
                consumer_timeout,
            } = args;
            let mut source = factory(spec.selection.clone());
            let mut sink = SegmentSink {
                segment: Arc::clone(&segment),
                spec,
                consumers,
                tx,
                ready_sent: false,
                pipeline: None,
                consumer: None,
            };
            let result = source.run(&stop, &mut sink);
            // The source has returned: the stream, the audio client and COM are released.
            let SegmentSink {
                tx,
                ready_sent,
                consumer,
                ..
            } = sink;
            // A start failure is reported first, so `start` never waits for consumer cleanup.
            if !ready_sent {
                let _ = tx.send(Err(match &result {
                    Ok(()) => CaptureError::new(
                        ErrorCode::StartFailed,
                        "the capture stopped before the stream was ready",
                    ),
                    Err(e) => e.clone(),
                }));
            }
            // End the consumer and drop whatever is still queued. A consumer that does not
            // return in time is reported as pending and still owned: this worker keeps
            // waiting for it (never detaching it), so the controller sees the worker as not
            // finished and cannot report the segment as released.
            if let Some(mut runner) = consumer
                && !runner.stop_within(consumer_timeout)
            {
                lock(&segment.data).consumer_pending = true;
                while !runner.stop_within(Duration::from_millis(50)) {}
                lock(&segment.data).consumer_pending = false;
            }
            let mut d = lock(&segment.data);
            match result {
                Ok(()) => d.state = CaptureState::Idle,
                Err(e) => {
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
        _events: &mut dyn SourceEvents,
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
        CaptureError, CaptureSource, ErrorCode, Packet, SourceEvents, classify_hresult,
        identify_output, resolve_error_code,
    };
    use crate::audio_devices::DeviceSelection;
    use crate::audio_devices::native::{
        ComGuard, ResolveError, endpoint_id, friendly_name, resolve_device,
    };
    use crate::pipeline::format::{SampleKind, SourceFormat};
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
    /// `cbSize` of a valid `WAVEFORMATEXTENSIBLE` extension.
    const EXTENSIBLE_CB_SIZE: u16 = 22;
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
            classify_hresult(e.code().0, ErrorCode::StartFailed),
            format!("audio client setup failed: {e}"),
        )
    }

    fn resolve_error(e: ResolveError) -> CaptureError {
        CaptureError::new(resolve_error_code(&e), e.to_string())
    }

    fn unsupported(detail: &str) -> CaptureError {
        CaptureError::new(ErrorCode::UnsupportedFormat, detail)
    }

    /// Reads the mix format Windows reports. Anything that is not a plain or extensible
    /// PCM / IEEE-float layout is rejected instead of being guessed.
    ///
    /// # Safety
    /// `p` must point to a valid `WAVEFORMATEX` (and, when `cbSize` says so, to its
    /// extensible extension). Fields are read unaligned because the structures are packed.
    unsafe fn read_format(p: *const WAVEFORMATEX) -> Result<SourceFormat, CaptureError> {
        let tag = unsafe { std::ptr::addr_of!((*p).wFormatTag).read_unaligned() };
        let channels = unsafe { std::ptr::addr_of!((*p).nChannels).read_unaligned() };
        let rate = unsafe { std::ptr::addr_of!((*p).nSamplesPerSec).read_unaligned() };
        let block_align = unsafe { std::ptr::addr_of!((*p).nBlockAlign).read_unaligned() };
        let bits = unsafe { std::ptr::addr_of!((*p).wBitsPerSample).read_unaligned() };
        let cb_size = unsafe { std::ptr::addr_of!((*p).cbSize).read_unaligned() };

        let (kind, valid_bits, channel_mask) = match tag {
            WAVE_FORMAT_IEEE_FLOAT => (SampleKind::Float, bits, None),
            WAVE_FORMAT_PCM => (SampleKind::Pcm, bits, None),
            WAVE_FORMAT_EXTENSIBLE => {
                if cb_size < EXTENSIBLE_CB_SIZE {
                    return Err(unsupported("an extensible format without its extension"));
                }
                let ext = p.cast::<WAVEFORMATEXTENSIBLE>();
                let sub = unsafe { std::ptr::addr_of!((*ext).SubFormat).read_unaligned() };
                let kind = if sub == SUBTYPE_FLOAT {
                    SampleKind::Float
                } else if sub == SUBTYPE_PCM {
                    SampleKind::Pcm
                } else {
                    return Err(unsupported(
                        "an extensible sub-format other than PCM or float",
                    ));
                };
                // `Samples` is a union; its first member is `wValidBitsPerSample`.
                let valid = unsafe {
                    std::ptr::addr_of!((*ext).Samples)
                        .cast::<u16>()
                        .read_unaligned()
                };
                let mask = unsafe { std::ptr::addr_of!((*ext).dwChannelMask).read_unaligned() };
                // Drivers sometimes report 0 valid bits, meaning "all container bits".
                (kind, if valid == 0 { bits } else { valid }, Some(mask))
            }
            _ => {
                return Err(unsupported(
                    "a format tag other than PCM, float or extensible",
                ));
            }
        };
        let format = SourceFormat {
            sample_rate: rate,
            channels,
            kind,
            container_bits: bits,
            valid_bits,
            block_align,
            channel_mask,
        };
        format.validate().map_err(|e| unsupported(&e.to_string()))?;
        Ok(format)
    }

    impl CaptureSource for WasapiLoopbackSource {
        fn run(
            &mut self,
            stop: &AtomicBool,
            events: &mut dyn SourceEvents,
        ) -> Result<(), CaptureError> {
            // COM is initialized on this worker thread and every COM object below is
            // created, used and dropped on it. `_com` is declared first so it is
            // released last, after `capture_loop` has dropped all interfaces.
            let _com =
                ComGuard::init().map_err(|e| CaptureError::new(ErrorCode::StartFailed, e))?;
            capture_loop(&self.selection, stop, events)
        }
    }

    fn capture_loop(
        selection: &DeviceSelection,
        stop: &AtomicBool,
        events: &mut dyn SourceEvents,
    ) -> Result<(), CaptureError> {
        // SAFETY (whole function): all calls are Core Audio COM calls on interfaces
        // created on this thread; buffer pointers are used only between GetBuffer and
        // ReleaseBuffer and are never retained.
        unsafe {
            let enumerator: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(start_error)?;
            // Never falls back to a different device.
            let device = resolve_device(&enumerator, selection).map_err(resolve_error)?;
            // Tell the controller which endpoint this segment really opened (kept private).
            events.resolved(identify_output(
                endpoint_id(&device),
                friendly_name(&device),
            )?);
            let client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(start_error)?;

            let mix = client.GetMixFormat().map_err(start_error)?;
            // Interpret and validate the metadata before the stream is created.
            let format = read_format(mix);
            let init = format.as_ref().ok().map(|_| {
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
            let format = format?;
            if let Some(result) = init {
                result.map_err(start_error)?;
            }
            events.prepare(&format)?;

            let capture: IAudioCaptureClient = client.GetService().map_err(start_error)?;
            client.Start().map_err(start_error)?;
            events.ready();

            let result = pump(&capture, &format, stop, events);
            // Always release the stream, whatever ended the loop.
            let _ = client.Stop();
            result
        }
    }

    /// Upper bound for one packet. 1 MiB is over two seconds of 48 kHz stereo float; a larger
    /// claimed size means corrupt metadata, not audio.
    const MAX_PACKET_BYTES: usize = 1024 * 1024;

    /// Releases an acquired packet exactly once. Normal completion calls `release` so a
    /// `ReleaseBuffer` failure (for example `AUDCLNT_E_DEVICE_INVALIDATED`) is reported instead
    /// of being swallowed; the `Drop` fallback only runs on an early return or a panic, where
    /// the original error (or the panic) is what matters.
    struct PacketGuard<'a> {
        capture: &'a IAudioCaptureClient,
        frames: u32,
        released: bool,
    }

    impl PacketGuard<'_> {
        fn release(mut self) -> windows::core::Result<()> {
            self.released = true;
            // SAFETY: a packet was acquired with GetBuffer and not yet released.
            unsafe { self.capture.ReleaseBuffer(self.frames) }
        }
    }

    impl Drop for PacketGuard<'_> {
        fn drop(&mut self) {
            if !self.released {
                // SAFETY: a packet was acquired with GetBuffer and not yet released.
                let _ = unsafe { self.capture.ReleaseBuffer(self.frames) };
            }
        }
    }

    /// A failed capture-side call, classified by HRESULT: device invalidation is `DeviceLost`
    /// (recoverable), everything else a plain `CaptureFailed`.
    fn read_failed(e: windows::core::Error) -> CaptureError {
        CaptureError::new(
            classify_hresult(e.code().0, ErrorCode::CaptureFailed),
            format!("capture read failed: {e}"),
        )
    }

    /// Reads packets until `stop` is set. Loopback delivers nothing while the device
    /// is silent, so the stop flag is polled on a timer rather than waiting on data.
    unsafe fn pump(
        capture: &IAudioCaptureClient,
        format: &SourceFormat,
        stop: &AtomicBool,
        events: &mut dyn SourceEvents,
    ) -> Result<(), CaptureError> {
        while !stop.load(Ordering::SeqCst) {
            std::thread::sleep(POLL);
            let mut packet = unsafe { capture.GetNextPacketSize() }.map_err(read_failed)?;
            while packet != 0 {
                let mut data: *mut u8 = std::ptr::null_mut();
                let mut frames = 0u32;
                let mut flags = 0u32;
                unsafe { capture.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }
                    .map_err(read_failed)?;
                // From here the packet is always released, even on early return or panic.
                let guard = PacketGuard {
                    capture,
                    frames,
                    released: false,
                };
                let size = (frames as usize).checked_mul(usize::from(format.block_align));
                let Some(size) = size.filter(|s| *s <= MAX_PACKET_BYTES) else {
                    return Err(CaptureError::new(
                        ErrorCode::CaptureFailed,
                        "a packet had an implausible size",
                    ));
                };
                {
                    let bytes = if data.is_null() || flags & crate::pipeline::FLAG_SILENT != 0 {
                        &[][..]
                    } else {
                        // SAFETY: WASAPI guarantees `frames * nBlockAlign` readable bytes until
                        // ReleaseBuffer; the slice is dropped before the guard releases it.
                        unsafe { std::slice::from_raw_parts(data, size) }
                    };
                    events.packet(Packet {
                        data: bytes,
                        frames,
                        flags,
                    });
                }
                guard.release().map_err(read_failed)?;
                packet = unsafe { capture.GetNextPacketSize() }.map_err(read_failed)?;
            }
        }
        Ok(())
    }
}
#[cfg(test)]
pub(crate) mod tests {
    // ---- endpoint identity ----

    #[test]
    fn identity_needs_only_the_endpoint_id_and_keeps_a_valid_name() {
        let out = super::identify_output::<()>(Ok("id-1".into()), Ok("Speakers".into())).unwrap();
        assert_eq!(
            (out.id.as_str(), out.name.as_deref()),
            ("id-1", Some("Speakers"))
        );
    }

    #[test]
    fn a_failed_or_blank_name_read_leaves_the_identity_intact_and_never_falls_back_to_the_id() {
        for name in [Err(()), Ok(String::new()), Ok("   ".into())] {
            let out = super::identify_output(Ok("id-1".into()), name).unwrap();
            assert_eq!(out.id, "id-1");
            assert_eq!(out.name, None, "the raw ID is never used as a display name");
        }
    }

    #[test]
    fn a_failed_id_read_fails_safely_instead_of_opening_an_unidentified_endpoint() {
        for id in [Err(()), Ok(String::new())] {
            let e = super::identify_output(id, Ok("Speakers".into())).unwrap_err();
            assert_eq!(e.code, ErrorCode::StartFailed);
            assert!(!e.code.is_device_related(), "not retried automatically");
            assert!(!e.detail.contains("Speakers"));
        }
    }

    use super::*;
    use crate::pipeline::format::SampleKind;
    use std::f32::consts::PI;
    use std::sync::atomic::AtomicUsize;

    pub(crate) fn src_format() -> SourceFormat {
        SourceFormat {
            sample_rate: 48_000,
            channels: 2,
            kind: SampleKind::Float,
            container_bits: 32,
            valid_bits: 32,
            block_align: 8,
            channel_mask: Some(0b11),
        }
    }

    /// 480 stereo float32 frames (10 ms at 48 kHz) of a loud 1 kHz tone.
    pub(crate) fn loud_packet() -> Vec<u8> {
        (0..480)
            .flat_map(|i| {
                let v = 0.8 * (2.0 * PI * 1_000.0 * i as f32 / 48_000.0).sin();
                [v.to_le_bytes(), v.to_le_bytes()].concat()
            })
            .collect()
    }

    // ---- statistics accounting ----

    #[test]
    fn accumulator_counts_frames_silent_and_discontinuous_buffers() {
        let mut acc = StatsAccumulator::default();
        acc.record(480, false, false, 0.3);
        acc.record(480, true, false, 0.0);
        acc.record(480, false, true, 0.7);
        let s = acc.read();
        assert_eq!(s.frames_captured, 1440);
        assert_eq!(s.buffers, 3);
        assert_eq!(s.silent_buffers, 1);
        assert_eq!(s.discontinuities, 1);
        assert_eq!(s.level, Some(0.7));
    }

    #[test]
    fn stage_peaks_are_scalars_since_the_last_read_and_reset() {
        let mut acc = StatsAccumulator::default();
        assert_eq!(acc.read().raw_level, None);
        acc.record_stage(StagePeaks { raw: 0.8, out: 0.5 });
        acc.record_stage(StagePeaks { raw: 0.2, out: 0.6 });
        let s = acc.read();
        assert_eq!((s.raw_level, s.out_level), (Some(0.8), Some(0.6)));
        let s = acc.read();
        assert_eq!((s.raw_level, s.out_level), (None, None));
    }

    #[test]
    fn level_is_the_peak_since_the_last_read_and_resets() {
        let mut acc = StatsAccumulator::default();
        assert_eq!(acc.read().level, None);
        acc.record(1, false, false, 0.9);
        assert_eq!(acc.read().level, Some(0.9));
        assert_eq!(acc.read().level, None);
        acc.record(1, false, false, 0.1);
        assert_eq!(acc.read().level, Some(0.1));
    }

    #[test]
    fn counters_saturate_instead_of_overflowing() {
        let mut acc = StatsAccumulator::default();
        acc.stats.frames_captured = u64::MAX - 1;
        acc.record(u32::MAX, false, false, 0.0);
        assert_eq!(acc.read().frames_captured, u64::MAX);
    }

    #[test]
    fn the_status_contract_contains_only_counters_and_labels() {
        let st = CaptureStatus {
            state: CaptureState::Capturing,
            format: Some(StreamFormat::from(&src_format())),
            stats: CaptureStats::default(),
            pipeline: None,
            error: None,
            cleanup: Cleanup::Clean,
            endpoint: None,
        };
        let json = serde_json::to_value(&st).unwrap();
        assert_eq!(json["state"], "capturing");
        assert_eq!(json["format"]["sampleFormat"], "float32");
        let top: Vec<_> = json.as_object().unwrap().keys().cloned().collect();
        for k in &top {
            assert!(
                ["state", "format", "stats", "pipeline", "error", "cleanup"].contains(&k.as_str()),
                "{k}"
            );
        }
        for k in json["stats"].as_object().unwrap().keys() {
            assert!(
                [
                    "framesCaptured",
                    "buffers",
                    "silentBuffers",
                    "discontinuities",
                    "level",
                    "rawLevel",
                    "outLevel"
                ]
                .contains(&k.as_str()),
                "unexpected stats field {k}"
            );
        }
    }
    // ---- lifecycle with fake sources (no hardware) ----

    #[derive(Clone)]
    pub(crate) enum Behavior {
        /// Delivers one loud 10 ms packet per tick until stopped.
        Tick,
        /// Starts, then delivers nothing (a silent device) until stopped.
        Quiet,
        /// Fails before the stream is ready.
        FailToStart(ErrorCode),
        /// Reports a format that cannot be interpreted.
        BadFormat,
        /// Becomes ready, delivers one packet, then fails.
        FailWhileRunning,
        /// Blocks before becoming ready until `gate` is released. With `honor_stop` a stop
        /// request ends it early; without it, it behaves like an unresponsive driver call that
        /// ignores stop until released. `late_buffer` delivers one packet right after the gate.
        Gated {
            gate: Arc<AtomicBool>,
            honor_stop: bool,
            late_buffer: bool,
        },
    }

    pub(crate) struct Fake {
        pub(crate) behavior: Behavior,
        pub(crate) live: Arc<AtomicUsize>,
        pub(crate) max_live: Arc<AtomicUsize>,
    }

    struct LiveGuard(Arc<AtomicUsize>);
    impl Drop for LiveGuard {
        fn drop(&mut self) {
            self.0.fetch_sub(1, Ordering::SeqCst);
        }
    }

    fn deliver(events: &mut dyn SourceEvents, data: &[u8]) {
        events.packet(Packet {
            data,
            frames: 480,
            flags: 0,
        });
    }

    impl CaptureSource for Fake {
        fn run(
            &mut self,
            stop: &AtomicBool,
            events: &mut dyn SourceEvents,
        ) -> Result<(), CaptureError> {
            if let Behavior::FailToStart(code) = &self.behavior {
                return Err(CaptureError::new(*code, "simulated start failure"));
            }
            let now = self.live.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_live.fetch_max(now, Ordering::SeqCst);
            let _guard = LiveGuard(Arc::clone(&self.live));
            let mut format = src_format();
            if matches!(self.behavior, Behavior::BadFormat) {
                format.block_align = 6; // inconsistent with 2 x float32
            }
            events.prepare(&format)?;
            let packet = loud_packet();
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
                    deliver(events, &packet);
                }
            }
            events.ready();
            if matches!(self.behavior, Behavior::FailWhileRunning) {
                deliver(events, &packet);
                return Err(CaptureError::new(
                    ErrorCode::CaptureFailed,
                    "simulated device loss",
                ));
            }
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(2));
                if matches!(self.behavior, Behavior::Tick) {
                    deliver(events, &packet);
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

    pub(crate) fn gated(honor_stop: bool, late_buffer: bool) -> (Behavior, Arc<AtomicBool>) {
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

    /// Starts again as soon as a finished previous worker has been reaped. The worker's own
    /// resource gauge drops slightly before its thread is joinable, so retry on
    /// `ShutdownIncomplete` instead of racing it.
    fn start_when_released(c: &CaptureController) -> CaptureStatus {
        let mut last = None;
        for _ in 0..500 {
            match c.start(DeviceSelection::SystemDefault) {
                Ok(s) => return s,
                Err(e) if e.code == ErrorCode::ShutdownIncomplete => {
                    last = Some(e);
                    std::thread::sleep(Duration::from_millis(4));
                }
                Err(e) => panic!("unexpected start error: {e:?}"),
            }
        }
        panic!("the previous worker was never released: {last:?}");
    }

    fn phase_is_starting(c: &CaptureController) -> bool {
        matches!(lock(&c.inner).phase, Phase::Starting { .. })
    }

    const LONG: Duration = Duration::from_secs(5);
    const SHORT: Duration = Duration::from_millis(120);

    pub(crate) fn wait_until(mut cond: impl FnMut() -> bool) -> bool {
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
        let again = start_when_released(&c);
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
        start_when_released(&c);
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
    // ---- pipeline integration through the controller (fake source, no hardware) ----

    #[test]
    fn a_running_capture_reports_pipeline_rates_and_ordered_consumption() {
        let (c, live, _max) = timed_controller(vec![Behavior::Tick], LONG, LONG);
        c.start(DeviceSelection::SystemDefault).unwrap();
        assert!(wait_until(|| c
            .status()
            .pipeline
            .is_some_and(|p| p.chunks_consumed > 5)));
        let p = c.status().pipeline.unwrap();
        assert_eq!(
            (p.input_sample_rate, p.output_sample_rate),
            (48_000, 16_000)
        );
        assert_eq!(p.queue_capacity, 150);
        assert!(p.chunks_produced >= p.chunks_consumed);
        assert_eq!(p.order_violations, 0);
        assert!(p.consumer_active);
        assert!(p.resampler_latency_ms > 0.0);
        let st = c.status();
        assert_eq!(
            st.format.as_ref().map(|f| f.sample_format.as_str()),
            Some("float32")
        );
        // The level is the peak since the previous read, so poll until a read lands on audio.
        assert!(
            wait_until(|| c.status().stats.level.is_some_and(|l| l > 0.5)),
            "the loud tone shows in the level"
        );
        c.stop();
        assert_eq!(live.load(Ordering::SeqCst), 0);
        assert!(
            c.status().pipeline.is_none(),
            "a stopped capture holds no pipeline"
        );
    }

    #[test]
    fn an_unsupported_format_is_rejected_at_start_and_leaves_nothing_running() {
        let (c, live, _max) =
            timed_controller(vec![Behavior::BadFormat, Behavior::Tick], LONG, LONG);
        let err = c.start(DeviceSelection::SystemDefault).unwrap_err();
        assert_eq!(err.code, ErrorCode::UnsupportedFormat);
        assert_eq!(c.status().state, CaptureState::Idle);
        assert_eq!(live.load(Ordering::SeqCst), 0);
        // The controller stays usable.
        assert_eq!(
            c.start(DeviceSelection::SystemDefault).unwrap().state,
            CaptureState::Capturing
        );
        c.stop();
    }

    #[test]
    fn restart_creates_a_fresh_pipeline_and_consumer() {
        let (c, _live, _max) = timed_controller(vec![Behavior::Tick], LONG, LONG);
        c.start(DeviceSelection::SystemDefault).unwrap();
        assert!(wait_until(|| c
            .status()
            .pipeline
            .is_some_and(|p| p.chunks_consumed > 20)));
        c.stop();
        c.start(DeviceSelection::SystemDefault).unwrap();
        let early = c.status().pipeline.unwrap();
        assert!(
            early.chunks_consumed < 20,
            "counters restarted with the new session"
        );
        assert_eq!(early.order_violations, 0);
        c.stop();
    }

    #[test]
    fn a_silent_device_keeps_the_pipeline_idle_without_errors() {
        let (c, _live, _max) = timed_controller(vec![Behavior::Quiet], LONG, LONG);
        c.start(DeviceSelection::SystemDefault).unwrap();
        std::thread::sleep(Duration::from_millis(40));
        let p = c.status().pipeline.unwrap();
        assert_eq!(
            (p.chunks_produced, p.chunks_consumed, p.chunks_dropped),
            (0, 0, 0)
        );
        assert!(!p.consumer_active);
        assert_eq!(c.status().state, CaptureState::Capturing);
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
