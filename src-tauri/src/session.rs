//! Logical capture session lifecycle (F1-04): start, pause, resume, stop.
//!
//! One *session* is what the user perceives as a single capture run. It is made of one or
//! more *segments*: the first segment starts with `start`, every `resume` creates a new one,
//! and `pause` ends the current one. A segment is one native capture (see `loopback`): one
//! worker thread, one audio client, one pipeline and one consumer. Pausing releases all of
//! it, keeps only non-sensitive counters, and never inserts silence for the paused interval.
//!
//! This controller is the single source of truth for the session state. The frontend only
//! displays what it reports.
//!
//! # State machine
//!
//! ```text
//! idle --start--> starting --ok--> capturing --pause--> pausing --ok--> paused
//!                    |                 ^  |                |              |
//!                    |                 |  +--worker dies-> error <--+     +--resume--> resuming
//!                    |                 +------------ ok -----------------------------------+
//!                    +-- failed --> idle        resume failed (recoverable) --> paused + error
//! any state except idle --stop--> stopping --released--> idle
//!                                          \-not released--> error (cleanup pending)
//! ```
//!
//! Rules (everything else is rejected with `invalidState`, without side effects):
//!
//! | Request | Allowed in | Result elsewhere |
//! |---|---|---|
//! | `start` | idle | `alreadyRunning` |
//! | `pause` | capturing; paused (idempotent Ok); pausing (waits for that pause) | `invalidState` |
//! | `resume` | paused; error after a worker failure; capturing (idempotent Ok); resuming (waits) | `invalidState`, or `shutdownIncomplete` while cleanup is pending |
//! | `stop` | every state; idle and stopping are idempotent | never fails |
//!
//! `stop` always wins: it bumps an epoch so that the result of an operation still running in
//! another thread is discarded, and it waits (bounded) for that operation before reporting
//! idle. At most one native worker exists at any time because every engine call is made by
//! the single operation that owns the transition, or by `stop` once it has superseded it.
//!
//! No lock is held across a blocking engine call. The lock order is session core, then
//! engine; the engine never calls back into this module.

use crate::audio_devices::DeviceSelection;
use crate::loopback::{
    CaptureController, CaptureError, CaptureState, CaptureStats, CaptureStatus, Cleanup, ErrorCode,
    PipelineStatus, SegmentSpec, SegmentTotals, StreamFormat,
};
use serde::Serialize;
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum SessionState {
    Idle,
    Starting,
    Capturing,
    Pausing,
    Paused,
    Resuming,
    Stopping,
    /// A worker failed or cleanup is incomplete. `stop` always leaves this state once the
    /// native resources are verified released; `resume` leaves it after a worker failure.
    Error,
}

/// Non-sensitive metadata of the logical session. Session totals include every finished
/// segment plus the live one; `status.stats` and `status.pipeline` describe only the
/// current segment.
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    /// Never reused within a run of the application.
    pub id: u64,
    /// Number of the segment that is capturing, or that captured last. Segment numbers only
    /// increase; a failed resume attempt consumes a number.
    pub segment: u32,
    pub pauses: u32,
    pub resumes: u32,
    /// Time spent capturing (monotonic clock, approximate).
    pub active_ms: u64,
    /// Time spent paused (monotonic clock, approximate).
    pub paused_ms: u64,
    pub totals: SegmentTotals,
}

/// Everything the frontend may see. Counters and labels only: no samples, no device IDs.
#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SessionStatus {
    /// Strictly increases with every status the controller builds, in the order they were
    /// built under its lock. A client applies a status only if its revision is newer than the
    /// last one it applied, so replies that arrive out of order cannot roll the state back.
    pub revision: u64,
    pub state: SessionState,
    pub session: Option<SessionInfo>,
    /// Current segment only; empty while no segment runs.
    pub format: Option<StreamFormat>,
    pub stats: CaptureStats,
    pub pipeline: Option<PipelineStatus>,
    /// The last recoverable error, kept until the next successful operation.
    pub error: Option<CaptureError>,
    /// Whether native resources are verified released.
    pub cleanup: Cleanup,
}

/// What a session settles into once a pending worker shutdown finally completes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Settle {
    Idle,
    /// A pause whose worker was slow to end: it counts as a pause once verified released.
    PausedAfterPause,
    /// A resume whose worker was slow to end: the session is paused again.
    PausedAfterFailedResume,
}

struct Logical {
    id: u64,
    /// Kept privately and never serialized: it can hold an endpoint ID.
    selection: DeviceSelection,
    /// Segment that is capturing or captured last.
    last_segment: u32,
    /// Number given to the next segment attempt. Never reused, even after a failed attempt.
    next_segment: u32,
    pauses: u32,
    resumes: u32,
    completed: SegmentTotals,
    active: Duration,
    active_since: Option<Instant>,
    paused: Duration,
    paused_since: Option<Instant>,
}

impl Logical {
    fn new(id: u64, selection: DeviceSelection) -> Self {
        Logical {
            id,
            selection,
            last_segment: 0,
            next_segment: 1,
            pauses: 0,
            resumes: 0,
            completed: SegmentTotals::default(),
            active: Duration::ZERO,
            active_since: None,
            paused: Duration::ZERO,
            paused_since: None,
        }
    }

    fn stop_active_clock(&mut self) {
        if let Some(since) = self.active_since.take() {
            self.active += since.elapsed();
        }
    }

    fn stop_paused_clock(&mut self) {
        if let Some(since) = self.paused_since.take() {
            self.paused += since.elapsed();
        }
    }

    fn attempt(&mut self) -> u32 {
        let n = self.next_segment;
        self.next_segment += 1;
        n
    }
}

struct Core {
    life: SessionState,
    logical: Option<Logical>,
    error: Option<CaptureError>,
    /// Bumped by `stop`; an operation that started under an older epoch is superseded.
    epoch: u64,
    /// An operation is inside a blocking engine call.
    in_flight: bool,
    next_session: u64,
    settle: Settle,
    /// Source of `SessionStatus::revision`.
    revision: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Start,
    Pause,
    Resume,
}

pub struct SessionController {
    engine: CaptureController,
    core: Mutex<Core>,
    changed: Condvar,
    /// Upper bound for waiting on another caller's transition.
    bound: Duration,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // Plain bookkeeping: a poisoned lock only means another thread panicked.
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn invalid_state(action: &str, state: SessionState) -> CaptureError {
    CaptureError::new(
        ErrorCode::InvalidState,
        format!("cannot {action} while the session is {state:?}"),
    )
}

fn shutdown_incomplete() -> CaptureError {
    CaptureError::new(
        ErrorCode::ShutdownIncomplete,
        "the previous capture has not released the audio device yet",
    )
}

fn live_totals(eng: &CaptureStatus) -> SegmentTotals {
    let mut t = SegmentTotals {
        source_frames: eng.stats.frames_captured,
        discontinuities: eng.stats.discontinuities,
        ..SegmentTotals::default()
    };
    if let Some(p) = &eng.pipeline {
        t.chunks_produced = p.chunks_produced;
        t.chunks_consumed = p.chunks_consumed;
        t.chunks_dropped = p.chunks_dropped;
        t.loss_markers = p.loss_markers;
    }
    t
}

impl SessionController {
    pub fn new(engine: CaptureController) -> Self {
        let bound = engine.transition_bound();
        SessionController {
            engine,
            core: Mutex::new(Core {
                life: SessionState::Idle,
                logical: None,
                error: None,
                epoch: 0,
                in_flight: false,
                next_session: 0,
                settle: Settle::Idle,
                revision: 0,
            }),
            changed: Condvar::new(),
            bound,
        }
    }

    // ---- public operations ----

    /// Creates a new session and starts its first segment. Only allowed from idle.
    pub fn start(&self, selection: DeviceSelection) -> Result<SessionStatus, CaptureError> {
        let (epoch, spec) = {
            let mut c = lock(&self.core);
            self.refresh(&mut c);
            if c.life != SessionState::Idle {
                return Err(CaptureError::new(
                    ErrorCode::AlreadyRunning,
                    "a capture session already exists",
                ));
            }
            c.next_session += 1;
            let mut logical = Logical::new(c.next_session, selection.clone());
            let segment = logical.attempt();
            let spec = SegmentSpec {
                session: logical.id,
                segment,
                selection,
                after_gap: false,
            };
            c.logical = Some(logical);
            c.life = SessionState::Starting;
            c.in_flight = true;
            c.error = None;
            (c.epoch, spec)
        };
        let segment = spec.segment;
        let res = self.engine.start_segment(spec).map(|_| segment);
        self.finish(epoch, Op::Start, res)
    }

    /// Ends the current segment and releases its native resources. Audio still queued is
    /// discarded. The session stays alive and can be resumed.
    pub fn pause(&self) -> Result<SessionStatus, CaptureError> {
        let epoch = {
            let mut c = lock(&self.core);
            self.refresh(&mut c);
            match c.life {
                SessionState::Capturing => {}
                SessionState::Paused => return Ok(self.status_locked(&mut c)),
                SessionState::Pausing => {
                    let mut c = self.wait_while(c, SessionState::Pausing);
                    return match c.life {
                        SessionState::Paused => Ok(self.status_locked(&mut c)),
                        other => Err(c
                            .error
                            .clone()
                            .unwrap_or_else(|| invalid_state("pause", other))),
                    };
                }
                other => return Err(invalid_state("pause", other)),
            }
            c.life = SessionState::Pausing;
            c.in_flight = true;
            if let Some(l) = c.logical.as_mut() {
                l.stop_active_clock();
            }
            c.epoch
        };
        let st = self.engine.stop();
        let res = if st.state == CaptureState::Idle && st.cleanup == Cleanup::Clean {
            Ok(0)
        } else {
            Err(shutdown_incomplete())
        };
        self.finish(epoch, Op::Pause, res)
    }

    /// Starts a new segment of the paused session on the originally selected output.
    pub fn resume(&self) -> Result<SessionStatus, CaptureError> {
        let (epoch, spec) = {
            let mut c = lock(&self.core);
            self.refresh(&mut c);
            match c.life {
                SessionState::Paused => {}
                SessionState::Capturing => return Ok(self.status_locked(&mut c)),
                SessionState::Resuming => {
                    let mut c = self.wait_while(c, SessionState::Resuming);
                    return match c.life {
                        SessionState::Capturing => Ok(self.status_locked(&mut c)),
                        other => Err(c
                            .error
                            .clone()
                            .unwrap_or_else(|| invalid_state("resume", other))),
                    };
                }
                SessionState::Error => {
                    // A worker failure can be recovered by hand; pending cleanup cannot.
                    let pending = c.in_flight
                        || c.error
                            .as_ref()
                            .is_some_and(|e| e.code == ErrorCode::ShutdownIncomplete);
                    if pending {
                        return Err(shutdown_incomplete());
                    }
                }
                other => return Err(invalid_state("resume", other)),
            }
            let Some(l) = c.logical.as_mut() else {
                return Err(invalid_state("resume", c.life));
            };
            let segment = l.attempt();
            let spec = SegmentSpec {
                session: l.id,
                segment,
                // The device is re-resolved from the original selection, never swapped.
                selection: l.selection.clone(),
                after_gap: true,
            };
            c.life = SessionState::Resuming;
            c.in_flight = true;
            c.error = None;
            (c.epoch, spec)
        };
        let segment = spec.segment;
        let res = self.engine.start_segment(spec).map(|_| segment);
        self.finish(epoch, Op::Resume, res)
    }

    /// Ends the session from any state. Waits (bounded) for native cleanup and only reports
    /// idle once it is verified; otherwise the state is `error` with cleanup pending.
    pub fn stop(&self) -> SessionStatus {
        {
            let mut c = lock(&self.core);
            match c.life {
                SessionState::Idle => return self.status_locked(&mut c),
                SessionState::Stopping => {
                    let mut c = self.wait_while(c, SessionState::Stopping);
                    return self.status_locked(&mut c);
                }
                _ => {}
            }
            c.life = SessionState::Stopping;
            c.epoch += 1; // supersedes any operation still running in another thread
            if let Some(l) = c.logical.as_mut() {
                l.stop_active_clock();
            }
        }

        // The engine call interrupts a start in progress. An operation that is still inside
        // its own engine call is waited for, so no worker can appear after idle is reported.
        let deadline = Instant::now() + self.bound;
        loop {
            self.engine.stop();
            let c = lock(&self.core);
            if !c.in_flight || Instant::now() >= deadline {
                break;
            }
            let _ = self
                .changed
                .wait_timeout(c, Duration::from_millis(20))
                .unwrap_or_else(|e| e.into_inner());
        }
        let st = self.engine.stop();

        let mut c = lock(&self.core);
        self.refresh(&mut c);
        let clean = st.state == CaptureState::Idle && st.cleanup == Cleanup::Clean && !c.in_flight;
        if clean {
            c.life = SessionState::Idle;
            c.logical = None;
            c.error = None;
        } else {
            c.life = SessionState::Error;
            c.error = Some(shutdown_incomplete());
            c.settle = Settle::Idle;
        }
        let status = self.status_locked(&mut c);
        drop(c);
        self.changed.notify_all();
        status
    }

    /// Current state and counters. Also reconciles with the engine, so a worker that ended
    /// on its own or finished a pending shutdown is noticed here.
    pub fn status(&self) -> SessionStatus {
        let mut c = lock(&self.core);
        self.status_locked(&mut c)
    }

    // ---- internals ----

    fn wait_while<'a>(
        &self,
        guard: MutexGuard<'a, Core>,
        state: SessionState,
    ) -> MutexGuard<'a, Core> {
        self.changed
            .wait_timeout_while(guard, self.bound, |c| c.life == state)
            .unwrap_or_else(|e| e.into_inner())
            .0
    }

    /// Completes an operation started by this thread, unless `stop` superseded it.
    fn finish(
        &self,
        epoch: u64,
        op: Op,
        res: Result<u32, CaptureError>,
    ) -> Result<SessionStatus, CaptureError> {
        let mut c = lock(&self.core);
        self.refresh(&mut c);
        c.in_flight = false;
        let expected = match op {
            Op::Start => SessionState::Starting,
            Op::Pause => SessionState::Pausing,
            Op::Resume => SessionState::Resuming,
        };
        if c.epoch != epoch || c.life != expected {
            // `stop` owns the final state; it waits for this operation and cleans up.
            drop(c);
            self.changed.notify_all();
            return Err(CaptureError::new(
                ErrorCode::InvalidState,
                "the operation was cancelled by stop",
            ));
        }
        let outcome = match (op, res) {
            (Op::Start, Ok(segment)) => {
                if let Some(l) = c.logical.as_mut() {
                    l.last_segment = segment;
                    l.active_since = Some(Instant::now());
                }
                c.life = SessionState::Capturing;
                c.error = None;
                Ok(())
            }
            (Op::Start, Err(e)) => {
                if e.code == ErrorCode::ShutdownIncomplete {
                    c.life = SessionState::Error;
                    c.error = Some(e.clone());
                    c.settle = Settle::Idle;
                } else {
                    c.life = SessionState::Idle;
                    c.logical = None;
                    c.error = None;
                }
                Err(e)
            }
            (Op::Resume, Ok(segment)) => {
                if let Some(l) = c.logical.as_mut() {
                    l.last_segment = segment;
                    l.resumes += 1;
                    l.stop_paused_clock();
                    l.active_since = Some(Instant::now());
                }
                c.life = SessionState::Capturing;
                c.error = None;
                Ok(())
            }
            (Op::Resume, Err(e)) => {
                if let Some(l) = c.logical.as_mut()
                    && l.paused_since.is_none()
                {
                    l.paused_since = Some(Instant::now());
                }
                if e.code == ErrorCode::ShutdownIncomplete {
                    c.life = SessionState::Error;
                    c.settle = Settle::PausedAfterFailedResume;
                } else {
                    // Recoverable: stay paused and let the user retry or stop.
                    c.life = SessionState::Paused;
                }
                c.error = Some(e.clone());
                Err(e)
            }
            (Op::Pause, Ok(_)) => {
                if let Some(l) = c.logical.as_mut() {
                    l.pauses += 1;
                    l.paused_since = Some(Instant::now());
                }
                c.life = SessionState::Paused;
                c.error = None;
                Ok(())
            }
            (Op::Pause, Err(e)) => {
                c.life = SessionState::Error;
                c.error = Some(e.clone());
                c.settle = Settle::PausedAfterPause;
                Err(e)
            }
        };
        let status = self.status_locked(&mut c);
        drop(c);
        self.changed.notify_all();
        outcome.map(|()| status)
    }

    /// Reads the engine once, banks the totals of segments it released and reconciles the
    /// session with it. Engine snapshot and released totals are taken atomically.
    fn refresh(&self, c: &mut Core) -> CaptureStatus {
        let (eng, released) = self.engine.snapshot();
        if let Some(l) = c.logical.as_mut() {
            l.completed.add(&released);
        }
        if c.in_flight {
            return eng; // the running operation owns every transition
        }
        match c.life {
            SessionState::Capturing if eng.state != CaptureState::Capturing => {
                // The worker ended on its own (for example the device failed).
                c.error = Some(eng.error.clone().unwrap_or_else(|| {
                    CaptureError::new(ErrorCode::CaptureFailed, "the capture ended unexpectedly")
                }));
                c.life = SessionState::Error;
                if let Some(l) = c.logical.as_mut() {
                    l.stop_active_clock();
                }
            }
            SessionState::Error
                if c.error
                    .as_ref()
                    .is_some_and(|e| e.code == ErrorCode::ShutdownIncomplete)
                    && eng.state == CaptureState::Idle
                    && eng.cleanup == Cleanup::Clean =>
            {
                // A worker that was slow to end has finished: the resources are verified
                // released, so the session can settle into what the operation intended.
                c.error = None;
                match c.settle {
                    Settle::Idle => {
                        c.life = SessionState::Idle;
                        c.logical = None;
                    }
                    Settle::PausedAfterPause | Settle::PausedAfterFailedResume => {
                        c.life = SessionState::Paused;
                        if let Some(l) = c.logical.as_mut() {
                            if c.settle == Settle::PausedAfterPause {
                                l.pauses += 1;
                            }
                            if l.paused_since.is_none() {
                                l.paused_since = Some(Instant::now());
                            }
                        }
                    }
                }
                c.settle = Settle::Idle;
            }
            _ => {}
        }
        eng
    }

    fn status_locked(&self, c: &mut Core) -> SessionStatus {
        let eng = self.refresh(c);
        let session = c.logical.as_ref().map(|l| {
            let mut totals = l.completed;
            totals.add(&live_totals(&eng));
            let ms = |d: Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
            SessionInfo {
                id: l.id,
                segment: l.last_segment,
                pauses: l.pauses,
                resumes: l.resumes,
                active_ms: ms(l.active + l.active_since.map_or(Duration::ZERO, |t| t.elapsed())),
                paused_ms: ms(l.paused + l.paused_since.map_or(Duration::ZERO, |t| t.elapsed())),
                totals,
            }
        });
        c.revision += 1;
        SessionStatus {
            revision: c.revision,
            state: c.life,
            session,
            format: eng.format,
            stats: eng.stats,
            pipeline: eng.pipeline,
            error: c.error.clone(),
            cleanup: eng.cleanup,
        }
    }
}

/// Session controller wired to the real WASAPI backend (Windows only).
pub fn system_controller() -> SessionController {
    SessionController::new(crate::loopback::system_controller())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::loopback::tests::{Behavior, Fake, gated, wait_until};
    use crate::loopback::{CaptureSource, abandoned_workers};
    use crate::pipeline::consumer::{CancelToken, ChunkConsumer, DiscardConsumer};
    use crate::pipeline::queue::AudioChunk;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    const LONG: Duration = Duration::from_secs(5);
    const SHORT: Duration = Duration::from_millis(120);

    /// (segment, seq, discontinuity) of every chunk the consumer received.
    type ChunkLog = Arc<Mutex<Vec<(u32, u64, bool)>>>;

    /// What the fake consumer does with each chunk.
    #[derive(Clone)]
    enum ConsumerKind {
        Fast,
        /// Slower than the producer, so audio piles up in the queue.
        Slow,
        /// Ignores cancellation until the flag is raised (an unresponsive STT consumer).
        Stuck(Arc<AtomicBool>),
    }

    struct TestConsumer {
        kind: ConsumerKind,
        log: ChunkLog,
        inner: DiscardConsumer,
        alive: Arc<AtomicUsize>,
    }

    impl Drop for TestConsumer {
        fn drop(&mut self) {
            self.alive.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl ChunkConsumer for TestConsumer {
        fn consume(&mut self, chunk: AudioChunk, cancel: &CancelToken) {
            lock(&self.log).push((chunk.segment, chunk.seq, chunk.discontinuity));
            match &self.kind {
                ConsumerKind::Fast => {}
                ConsumerKind::Slow => std::thread::sleep(Duration::from_millis(15)),
                ConsumerKind::Stuck(release) => {
                    while !release.load(Ordering::SeqCst) {
                        std::thread::sleep(Duration::from_millis(2));
                    }
                }
            }
            self.inner.consume(chunk, cancel);
        }
    }

    struct Harness {
        sc: Arc<SessionController>,
        /// Capture workers currently holding the (fake) device.
        live: Arc<AtomicUsize>,
        max_live: Arc<AtomicUsize>,
        /// Consumers currently alive.
        consumers: Arc<AtomicUsize>,
        /// The selection every native start was given, in order.
        selections: Arc<Mutex<Vec<DeviceSelection>>>,
        log: ChunkLog,
    }

    fn harness_with(
        behaviors: Vec<Behavior>,
        consumer: ConsumerKind,
        start: Duration,
        stop: Duration,
    ) -> Harness {
        let live = Arc::new(AtomicUsize::new(0));
        let max_live = Arc::new(AtomicUsize::new(0));
        let consumers = Arc::new(AtomicUsize::new(0));
        let selections = Arc::new(Mutex::new(Vec::new()));
        let log: ChunkLog = Arc::new(Mutex::new(Vec::new()));
        let calls = Arc::new(AtomicUsize::new(0));
        let (l, m, s) = (
            Arc::clone(&live),
            Arc::clone(&max_live),
            Arc::clone(&selections),
        );
        let factory = Arc::new(move |sel: DeviceSelection| {
            lock(&s).push(sel);
            let n = calls
                .fetch_add(1, Ordering::SeqCst)
                .min(behaviors.len() - 1);
            Box::new(Fake {
                behavior: behaviors[n].clone(),
                live: Arc::clone(&l),
                max_live: Arc::clone(&m),
            }) as Box<dyn CaptureSource>
        });
        let (c, lg) = (Arc::clone(&consumers), Arc::clone(&log));
        let engine = CaptureController::with_timeouts(factory, start, stop).with_consumers(
            Arc::new(move || {
                c.fetch_add(1, Ordering::SeqCst);
                let (inner, stats) = DiscardConsumer::new();
                let boxed: Box<dyn ChunkConsumer> = Box::new(TestConsumer {
                    kind: consumer.clone(),
                    log: Arc::clone(&lg),
                    inner,
                    alive: Arc::clone(&c),
                });
                (boxed, stats)
            }),
        );
        Harness {
            sc: Arc::new(SessionController::new(engine)),
            live,
            max_live,
            consumers,
            selections,
            log,
        }
    }

    fn harness(behaviors: Vec<Behavior>) -> Harness {
        harness_with(behaviors, ConsumerKind::Fast, LONG, LONG)
    }

    fn sel() -> DeviceSelection {
        DeviceSelection::SystemDefault
    }

    fn info(s: &SessionStatus) -> &SessionInfo {
        s.session.as_ref().expect("a session exists")
    }

    fn state(h: &Harness) -> SessionState {
        lock(&h.sc.core).life
    }

    fn frames(h: &Harness) -> u64 {
        h.sc.status().session.map_or(0, |s| s.totals.source_frames)
    }

    /// Starts a ticking session and waits until audio flows.
    fn capturing(h: &Harness) -> SessionStatus {
        let s = h.sc.start(sel()).expect("start");
        assert!(wait_until(|| frames(h) > 1000), "audio should flow");
        s
    }

    fn spawn<T: Send + 'static>(
        h: &Harness,
        f: impl FnOnce(Arc<SessionController>) -> T + Send + 'static,
    ) -> std::thread::JoinHandle<T> {
        let sc = Arc::clone(&h.sc);
        std::thread::spawn(move || f(sc))
    }

    // ---- the happy path and the state machine ----

    #[test]
    fn idle_to_starting_to_capturing_creates_a_session() {
        let (b, gate) = gated(true, false);
        let h = harness(vec![b]);
        assert_eq!(h.sc.status().state, SessionState::Idle);
        assert!(h.sc.status().session.is_none());
        let starter = spawn(&h, |sc| sc.start(sel()));
        assert!(wait_until(|| state(&h) == SessionState::Starting));
        assert_eq!(h.sc.status().state, SessionState::Starting);
        gate.store(true, Ordering::SeqCst);
        let s = starter.join().unwrap().unwrap();
        assert_eq!(s.state, SessionState::Capturing);
        assert_eq!(info(&s).id, 1);
        assert_eq!(info(&s).segment, 1);
        assert!(s.format.is_some() && s.pipeline.is_some());
        assert_eq!(h.live.load(Ordering::SeqCst), 1);
        h.sc.stop();
    }

    #[test]
    fn capturing_to_pausing_to_paused_releases_the_native_capture() {
        let h = harness(vec![Behavior::Tick]);
        capturing(&h);
        let before = frames(&h);
        assert!(before > 0);

        let s = h.sc.pause().expect("pause");
        assert_eq!(s.state, SessionState::Paused);
        assert_eq!(info(&s).pauses, 1);
        // Nothing of the paused segment remains running.
        assert_eq!(
            h.live.load(Ordering::SeqCst),
            0,
            "worker released the device"
        );
        assert_eq!(
            h.consumers.load(Ordering::SeqCst),
            0,
            "consumer thread ended"
        );
        assert!(
            s.format.is_none() && s.pipeline.is_none(),
            "no live segment"
        );
        assert_eq!(s.cleanup, Cleanup::Clean);
        assert_eq!(s.stats, CaptureStats::default());
        // The paused session keeps its counters, and they do not advance.
        let kept = info(&s).totals.source_frames;
        assert!(kept >= before);
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(frames(&h), kept, "no frames are acquired while paused");
    }

    #[test]
    fn paused_to_resuming_to_capturing_starts_a_new_segment_of_the_same_session() {
        let h = harness(vec![Behavior::Tick]);
        let first = capturing(&h);
        h.sc.pause().unwrap();
        let resumed = h.sc.resume().expect("resume");
        assert_eq!(resumed.state, SessionState::Capturing);
        assert_eq!(info(&resumed).id, info(&first).id, "same logical session");
        assert_eq!(info(&resumed).segment, 2, "new capture segment");
        assert_eq!((info(&resumed).pauses, info(&resumed).resumes), (1, 1));
        assert!(resumed.format.is_some() && resumed.pipeline.is_some());
        assert_eq!(h.live.load(Ordering::SeqCst), 1);
        assert_eq!(h.max_live.load(Ordering::SeqCst), 1, "never two workers");
        h.sc.stop();
    }

    #[test]
    fn resume_reuses_the_original_selection_and_never_swaps_the_device() {
        let h = harness(vec![Behavior::Tick]);
        let chosen = DeviceSelection::Endpoint {
            id: "endpoint-chosen-by-the-user".into(),
        };
        h.sc.start(chosen.clone()).unwrap();
        h.sc.pause().unwrap();
        h.sc.resume().unwrap();
        h.sc.pause().unwrap();
        h.sc.resume().unwrap();
        let used = lock(&h.selections).clone();
        assert_eq!(used.len(), 3);
        assert!(used.iter().all(|s| *s == chosen));
        h.sc.stop();
    }

    #[test]
    fn default_role_selection_is_re_resolved_on_every_resume() {
        let h = harness(vec![Behavior::Tick]);
        h.sc.start(DeviceSelection::CommunicationsDefault).unwrap();
        h.sc.pause().unwrap();
        h.sc.resume().unwrap();
        // The role is passed again; the engine resolves it to whatever is current then.
        assert!(
            lock(&h.selections)
                .iter()
                .all(|s| *s == DeviceSelection::CommunicationsDefault)
        );
        assert_eq!(lock(&h.selections).len(), 2);
        h.sc.stop();
    }

    #[test]
    fn capturing_to_stopping_to_idle_releases_everything_and_drops_the_session() {
        let h = harness(vec![Behavior::Tick]);
        capturing(&h);
        let s = h.sc.stop();
        assert_eq!(s.state, SessionState::Idle);
        assert!(s.session.is_none() && s.error.is_none());
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
        assert_eq!(h.consumers.load(Ordering::SeqCst), 0);
        assert_eq!(s.cleanup, Cleanup::Clean);
    }

    #[test]
    fn stop_from_paused_does_not_reopen_the_device() {
        let h = harness(vec![Behavior::Tick]);
        capturing(&h);
        h.sc.pause().unwrap();
        let native_starts = lock(&h.selections).len();
        let s = h.sc.stop();
        assert_eq!(s.state, SessionState::Idle);
        assert_eq!(lock(&h.selections).len(), native_starts, "no native start");
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
        assert!(s.session.is_none());
    }

    #[test]
    fn stop_is_idempotent_in_every_state() {
        let h = harness(vec![Behavior::Tick]);
        assert_eq!(h.sc.stop().state, SessionState::Idle);
        capturing(&h);
        assert_eq!(h.sc.stop().state, SessionState::Idle);
        assert_eq!(h.sc.stop().state, SessionState::Idle);
        capturing(&h);
        h.sc.pause().unwrap();
        assert_eq!(h.sc.stop().state, SessionState::Idle);
        assert_eq!(h.sc.stop().state, SessionState::Idle);
    }

    #[test]
    fn restart_after_a_complete_stop_creates_a_new_independent_session() {
        let h = harness(vec![Behavior::Tick]);
        let first = capturing(&h);
        h.sc.pause().unwrap();
        h.sc.resume().unwrap();
        h.sc.stop();
        let second = capturing(&h);
        assert_ne!(info(&second).id, info(&first).id, "ids are never reused");
        assert!(info(&second).id > info(&first).id);
        assert_eq!(info(&second).segment, 1);
        assert_eq!((info(&second).pauses, info(&second).resumes), (0, 0));
        assert!(
            info(&h.sc.status()).totals.source_frames < 200_000,
            "counters of the old session are gone"
        );
        h.sc.stop();
    }

    // ---- invalid and duplicate requests ----

    #[test]
    fn invalid_transitions_are_rejected_without_side_effects() {
        let h = harness(vec![Behavior::Tick]);
        // Idle: nothing to pause or resume.
        assert_eq!(h.sc.pause().unwrap_err().code, ErrorCode::InvalidState);
        assert_eq!(h.sc.resume().unwrap_err().code, ErrorCode::InvalidState);
        assert_eq!(h.sc.status().state, SessionState::Idle);
        assert!(lock(&h.selections).is_empty(), "no native start happened");

        capturing(&h);
        // Capturing: a second start is a duplicate session.
        assert_eq!(
            h.sc.start(sel()).unwrap_err().code,
            ErrorCode::AlreadyRunning
        );
        h.sc.pause().unwrap();
        assert_eq!(
            h.sc.start(sel()).unwrap_err().code,
            ErrorCode::AlreadyRunning,
            "a paused session cannot be replaced by a new start"
        );
        assert_eq!(state(&h), SessionState::Paused);
        assert_eq!(lock(&h.selections).len(), 1);
        h.sc.stop();
    }

    #[test]
    fn resume_without_a_paused_session_is_rejected() {
        let h = harness(vec![Behavior::Tick]);
        let err = h.sc.resume().unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidState);
        // After a stop there is no paused session either.
        capturing(&h);
        h.sc.pause().unwrap();
        h.sc.stop();
        assert_eq!(h.sc.resume().unwrap_err().code, ErrorCode::InvalidState);
        assert_eq!(lock(&h.selections).len(), 1);
    }

    #[test]
    fn a_repeated_pause_or_resume_is_idempotent() {
        let h = harness(vec![Behavior::Tick]);
        capturing(&h);
        h.sc.pause().unwrap();
        let again = h.sc.pause().expect("pause while paused is a no-op");
        assert_eq!(again.state, SessionState::Paused);
        assert_eq!(info(&again).pauses, 1, "counted once");
        h.sc.resume().unwrap();
        let again = h.sc.resume().expect("resume while capturing is a no-op");
        assert_eq!(again.state, SessionState::Capturing);
        assert_eq!(info(&again).resumes, 1);
        assert_eq!(lock(&h.selections).len(), 2, "no extra native start");
        h.sc.stop();
    }

    #[test]
    fn concurrent_duplicate_pauses_pause_exactly_once() {
        for _ in 0..10 {
            let h = harness(vec![Behavior::Tick]);
            capturing(&h);
            let a = spawn(&h, |sc| sc.pause());
            let b = spawn(&h, |sc| sc.pause());
            let (a, b) = (a.join().unwrap(), b.join().unwrap());
            assert!(a.is_ok() && b.is_ok(), "{a:?} {b:?}");
            let s = h.sc.status();
            assert_eq!(s.state, SessionState::Paused);
            assert_eq!(info(&s).pauses, 1);
            assert_eq!(h.live.load(Ordering::SeqCst), 0);
            h.sc.stop();
        }
    }

    #[test]
    fn concurrent_duplicate_resumes_resume_exactly_once() {
        for _ in 0..10 {
            let h = harness(vec![Behavior::Tick]);
            capturing(&h);
            h.sc.pause().unwrap();
            let a = spawn(&h, |sc| sc.resume());
            let b = spawn(&h, |sc| sc.resume());
            let (a, b) = (a.join().unwrap(), b.join().unwrap());
            assert!(a.is_ok() && b.is_ok(), "{a:?} {b:?}");
            let s = h.sc.status();
            assert_eq!(s.state, SessionState::Capturing);
            assert_eq!((info(&s).segment, info(&s).resumes), (2, 1));
            assert_eq!(h.max_live.load(Ordering::SeqCst), 1);
            h.sc.stop();
        }
    }

    // ---- pause, resume and stop racing with initialization ----

    #[test]
    fn pause_during_startup_is_rejected_and_the_start_completes() {
        let (b, gate) = gated(true, false);
        let h = harness(vec![b]);
        let starter = spawn(&h, |sc| sc.start(sel()));
        assert!(wait_until(|| state(&h) == SessionState::Starting));
        let err = h.sc.pause().unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidState);
        assert_eq!(h.sc.resume().unwrap_err().code, ErrorCode::InvalidState);
        assert_eq!(state(&h), SessionState::Starting, "no side effects");
        gate.store(true, Ordering::SeqCst);
        assert_eq!(
            starter.join().unwrap().unwrap().state,
            SessionState::Capturing
        );
        assert_eq!(h.max_live.load(Ordering::SeqCst), 1);
        h.sc.stop();
    }

    #[test]
    fn stop_during_startup_cancels_it_without_waiting_for_the_timeout() {
        let (b, _gate) = gated(true, false);
        let h = harness(vec![b]);
        let starter = spawn(&h, |sc| sc.start(sel()));
        assert!(wait_until(|| state(&h) == SessionState::Starting));
        let began = Instant::now();
        let s = h.sc.stop();
        assert!(began.elapsed() < Duration::from_secs(2));
        assert_eq!(s.state, SessionState::Idle);
        assert!(s.session.is_none());
        assert!(starter.join().unwrap().is_err());
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
        assert_eq!(h.sc.status().state, SessionState::Idle);
    }

    #[test]
    fn stop_during_resume_cancels_it_and_ends_the_session() {
        let (b, _gate) = gated(true, false);
        let h = harness(vec![Behavior::Tick, b]);
        capturing(&h);
        h.sc.pause().unwrap();
        let resumer = spawn(&h, |sc| sc.resume());
        assert!(wait_until(|| state(&h) == SessionState::Resuming));
        let s = h.sc.stop();
        assert_eq!(s.state, SessionState::Idle);
        assert!(s.session.is_none(), "the session ended");
        assert!(resumer.join().unwrap().is_err());
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
        assert_eq!(h.consumers.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_stale_resume_result_cannot_overwrite_a_newer_session() {
        let (b, gate) = gated(true, true);
        let h = harness(vec![Behavior::Tick, b, Behavior::Tick]);
        let first = capturing(&h);
        h.sc.pause().unwrap();
        let resumer = spawn(&h, |sc| sc.resume());
        assert!(wait_until(|| state(&h) == SessionState::Resuming));
        h.sc.stop();
        gate.store(true, Ordering::SeqCst);
        assert!(resumer.join().unwrap().is_err());
        let second = h.sc.start(sel()).unwrap();
        assert_ne!(info(&second).id, info(&first).id);
        assert_eq!(info(&second).segment, 1);
        assert_eq!(second.state, SessionState::Capturing);
        assert_eq!(h.max_live.load(Ordering::SeqCst), 1);
        h.sc.stop();
    }

    #[test]
    fn concurrent_pause_and_stop_always_end_idle_with_everything_released() {
        for i in 0..30 {
            let h = harness(vec![Behavior::Tick]);
            capturing(&h);
            let p = spawn(&h, |sc| sc.pause());
            let s = spawn(&h, |sc| sc.stop());
            let pause = p.join().unwrap();
            let stop = s.join().unwrap();
            assert_eq!(stop.state, SessionState::Idle, "iteration {i}");
            if let Err(e) = pause {
                assert_eq!(e.code, ErrorCode::InvalidState, "iteration {i}");
            }
            let final_state = h.sc.stop();
            assert_eq!(final_state.state, SessionState::Idle);
            assert_eq!(h.live.load(Ordering::SeqCst), 0, "iteration {i}");
            assert_eq!(h.consumers.load(Ordering::SeqCst), 0, "iteration {i}");
            assert_eq!(h.max_live.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn concurrent_resume_and_stop_always_end_idle_with_everything_released() {
        for i in 0..30 {
            let h = harness(vec![Behavior::Tick]);
            capturing(&h);
            h.sc.pause().unwrap();
            let r = spawn(&h, |sc| sc.resume());
            let s = spawn(&h, |sc| sc.stop());
            let _ = r.join().unwrap();
            assert_eq!(s.join().unwrap().state, SessionState::Idle, "iteration {i}");
            assert_eq!(h.sc.stop().state, SessionState::Idle);
            assert_eq!(h.live.load(Ordering::SeqCst), 0, "iteration {i}");
            assert_eq!(h.max_live.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn many_threads_hammering_every_operation_never_overlap_workers() {
        let h = harness(vec![Behavior::Tick]);
        let threads: Vec<_> = (0..8)
            .map(|n| {
                spawn(&h, move |sc| {
                    for i in 0..15 {
                        match (n + i) % 4 {
                            0 => drop(sc.start(sel())),
                            1 => drop(sc.pause()),
                            2 => drop(sc.resume()),
                            _ => drop(sc.stop()),
                        }
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert_eq!(h.sc.stop().state, SessionState::Idle);
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
        assert_eq!(h.consumers.load(Ordering::SeqCst), 0);
        assert_eq!(h.max_live.load(Ordering::SeqCst), 1, "never two workers");
    }

    // ---- recoverable resume failures ----

    #[test]
    fn a_native_failure_during_resume_keeps_the_session_paused_and_retryable() {
        let h = harness(vec![
            Behavior::Tick,
            Behavior::FailToStart(ErrorCode::StartFailed),
            Behavior::Tick,
        ]);
        let first = capturing(&h);
        h.sc.pause().unwrap();
        let err = h.sc.resume().unwrap_err();
        assert_eq!(err.code, ErrorCode::StartFailed);
        let s = h.sc.status();
        assert_eq!(s.state, SessionState::Paused, "still paused, not capturing");
        assert_eq!(
            s.error.as_ref().map(|e| e.code),
            Some(ErrorCode::StartFailed)
        );
        assert_eq!(
            info(&s).id,
            info(&first).id,
            "no second session was created"
        );
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
        // The user can try again; the failed attempt consumed its segment number.
        let ok = h.sc.resume().expect("retry");
        assert_eq!(ok.state, SessionState::Capturing);
        assert_eq!(info(&ok).segment, 3);
        assert!(ok.error.is_none(), "the error is cleared by success");
        assert_eq!(info(&ok).resumes, 1);
        h.sc.stop();
    }

    #[test]
    fn an_unavailable_default_on_resume_is_an_error_not_a_different_device() {
        let h = harness(vec![
            Behavior::Tick,
            Behavior::FailToStart(ErrorCode::NoDefaultDevice),
        ]);
        h.sc.start(DeviceSelection::SystemDefault).unwrap();
        h.sc.pause().unwrap();
        let err = h.sc.resume().unwrap_err();
        assert_eq!(err.code, ErrorCode::NoDefaultDevice);
        assert_eq!(state(&h), SessionState::Paused);
        assert_eq!(
            h.live.load(Ordering::SeqCst),
            0,
            "nothing records elsewhere"
        );
        assert_eq!(
            *lock(&h.selections),
            vec![DeviceSelection::SystemDefault; 2],
            "only the original selection was ever asked for"
        );
        assert_eq!(h.sc.stop().state, SessionState::Idle);
    }

    #[test]
    fn an_invalid_explicit_endpoint_on_resume_is_a_recoverable_error() {
        let h = harness(vec![
            Behavior::Tick,
            Behavior::FailToStart(ErrorCode::EndpointUnavailable),
        ]);
        let chosen = DeviceSelection::Endpoint {
            id: "removed-device".into(),
        };
        h.sc.start(chosen.clone()).unwrap();
        h.sc.pause().unwrap();
        let err = h.sc.resume().unwrap_err();
        assert_eq!(err.code, ErrorCode::EndpointUnavailable);
        let s = h.sc.status();
        assert_eq!(s.state, SessionState::Paused);
        assert_eq!(
            s.error.as_ref().map(|e| e.code),
            Some(ErrorCode::EndpointUnavailable)
        );
        assert!(lock(&h.selections).iter().all(|x| *x == chosen));
        h.sc.stop();
    }

    #[test]
    fn an_unsupported_format_on_resume_is_a_recoverable_error() {
        let h = harness(vec![Behavior::Tick, Behavior::BadFormat]);
        capturing(&h);
        h.sc.pause().unwrap();
        let err = h.sc.resume().unwrap_err();
        assert_eq!(err.code, ErrorCode::UnsupportedFormat);
        assert_eq!(state(&h), SessionState::Paused);
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
        h.sc.stop();
    }

    #[test]
    fn a_failed_first_start_leaves_no_session_behind() {
        let h = harness(vec![Behavior::FailToStart(ErrorCode::EndpointUnavailable)]);
        let err = h.sc.start(sel()).unwrap_err();
        assert_eq!(err.code, ErrorCode::EndpointUnavailable);
        let s = h.sc.status();
        assert_eq!(s.state, SessionState::Idle);
        assert!(s.session.is_none());
        assert_eq!(h.sc.stop().state, SessionState::Idle);
    }

    #[test]
    fn a_worker_failure_while_capturing_is_an_error_that_resume_can_recover() {
        let h = harness(vec![Behavior::FailWhileRunning, Behavior::Tick]);
        let first = h.sc.start(sel()).unwrap();
        assert!(wait_until(|| h.sc.status().state == SessionState::Error));
        let s = h.sc.status();
        assert_eq!(
            s.error.as_ref().map(|e| e.code),
            Some(ErrorCode::CaptureFailed)
        );
        assert_eq!(h.live.load(Ordering::SeqCst), 0, "device already released");
        assert_eq!(info(&s).id, info(&first).id);
        assert!(
            info(&s).totals.source_frames > 0,
            "the failed segment is kept"
        );
        // Pause makes no sense in error; resume rebinds the same selection.
        assert_eq!(h.sc.pause().unwrap_err().code, ErrorCode::InvalidState);
        let r = h.sc.resume().expect("recover");
        assert_eq!(r.state, SessionState::Capturing);
        assert_eq!(info(&r).segment, 2);
        assert_eq!(info(&r).id, info(&first).id);
        assert!(info(&r).totals.source_frames > 0);
        h.sc.stop();
    }

    #[test]
    fn stop_clears_an_error_state() {
        let h = harness(vec![Behavior::FailWhileRunning]);
        h.sc.start(sel()).unwrap();
        assert!(wait_until(|| h.sc.status().state == SessionState::Error));
        let s = h.sc.stop();
        assert_eq!(s.state, SessionState::Idle);
        assert!(s.error.is_none() && s.session.is_none());
    }

    // ---- identity, markers and counters ----

    #[test]
    fn the_first_chunk_of_a_resumed_segment_follows_a_discontinuity() {
        let h = harness(vec![Behavior::Tick]);
        capturing(&h);
        assert!(wait_until(|| lock(&h.log).iter().any(|c| c.0 == 1)));
        h.sc.pause().unwrap();
        h.sc.resume().unwrap();
        assert!(wait_until(|| lock(&h.log).iter().any(|c| c.0 == 2)));
        h.sc.stop();
        let log = lock(&h.log).clone();
        let first_of = |segment: u32| log.iter().find(|c| c.0 == segment).copied();
        let seg1 = first_of(1).expect("segment 1 produced audio");
        let seg2 = first_of(2).expect("segment 2 produced audio");
        assert_eq!(seg1.1, 0);
        assert!(!seg1.2, "the first segment is not preceded by a gap");
        assert_eq!(seg2.1, 0, "sequence restarts in a new segment");
        assert!(
            seg2.2,
            "the first resumed chunk is flagged as a discontinuity"
        );
        // Only the first chunk of each resumed segment carries it.
        assert_eq!(log.iter().filter(|c| c.0 == 2 && c.2).count(), 1);
        // A consumer never sees two segments interleaved.
        let segments: Vec<u32> = log.iter().map(|c| c.0).collect();
        assert!(segments.windows(2).all(|w| w[0] <= w[1]));
    }

    #[test]
    fn counters_stay_coherent_across_several_segments() {
        let h = harness(vec![Behavior::Tick]);
        capturing(&h);
        let mut previous = 0;
        for round in 0..3u32 {
            let live = h.sc.status();
            assert_eq!(live.state, SessionState::Capturing);
            // Session totals = finished segments + the live one.
            assert!(info(&live).totals.source_frames >= live.stats.frames_captured);
            let paused = h.sc.pause().unwrap();
            let t = info(&paused).totals;
            assert!(
                t.source_frames >= previous,
                "totals never go backwards (round {round})"
            );
            assert!(t.source_frames > previous, "each segment captured audio");
            previous = t.source_frames;
            // Everything produced was consumed, dropped or discarded: nothing vanished.
            assert_eq!(
                t.chunks_produced,
                t.chunks_consumed + t.chunks_dropped + t.chunks_discarded,
                "round {round}: {t:?}"
            );
            assert_eq!(info(&paused).segment, round + 1);
            h.sc.resume().unwrap();
            assert!(wait_until(|| frames(&h) > previous + 1000));
        }
        let live = h.sc.status();
        // While live, the segment values are a subset of the session totals.
        assert_eq!(
            info(&live).totals.source_frames,
            previous + live.stats.frames_captured
        );
        assert_eq!(info(&live).segment, 4);
        assert_eq!((info(&live).pauses, info(&live).resumes), (3, 3));
        h.sc.stop();
    }

    #[test]
    fn audio_still_queued_at_pause_is_discarded_never_processed_afterwards() {
        let h = harness_with(vec![Behavior::Tick], ConsumerKind::Slow, LONG, LONG);
        h.sc.start(sel()).unwrap();
        // The consumer is slower than the producer, so audio piles up.
        assert!(wait_until(|| {
            let t = info(&h.sc.status()).totals;
            t.chunks_produced > t.chunks_consumed + t.chunks_dropped + 5
        }));
        let paused = h.sc.pause().unwrap();
        let t = info(&paused).totals;
        assert!(t.chunks_discarded > 0, "queued audio was discarded: {t:?}");
        assert_eq!(
            t.chunks_produced,
            t.chunks_consumed + t.chunks_dropped + t.chunks_discarded
        );
        let consumed_log = lock(&h.log).len();
        std::thread::sleep(Duration::from_millis(80));
        assert_eq!(
            lock(&h.log).len(),
            consumed_log,
            "nothing is processed while paused"
        );
        assert_eq!(
            info(&h.sc.status()).totals.chunks_consumed,
            t.chunks_consumed
        );
        h.sc.stop();
    }

    #[test]
    fn active_and_paused_durations_are_tracked_separately() {
        let h = harness(vec![Behavior::Tick]);
        capturing(&h);
        std::thread::sleep(Duration::from_millis(60));
        let p = h.sc.pause().unwrap();
        let active = info(&p).active_ms;
        assert!(active >= 50, "active {active}");
        std::thread::sleep(Duration::from_millis(80));
        let p2 = h.sc.status();
        assert_eq!(
            info(&p2).active_ms,
            active,
            "the active clock stopped at pause"
        );
        assert!(info(&p2).paused_ms >= 70);
        h.sc.resume().unwrap();
        let paused_total = info(&h.sc.status()).paused_ms;
        std::thread::sleep(Duration::from_millis(40));
        assert_eq!(
            info(&h.sc.status()).paused_ms,
            paused_total,
            "the paused clock stopped at resume"
        );
        h.sc.stop();
    }

    #[test]
    fn status_revisions_strictly_increase_across_every_operation_and_thread() {
        let h = harness(vec![Behavior::Tick]);
        let mut seen = vec![h.sc.status().revision];
        seen.push(h.sc.start(sel()).unwrap().revision);
        seen.push(h.sc.status().revision);
        seen.push(h.sc.pause().unwrap().revision);
        seen.push(h.sc.resume().unwrap().revision);
        seen.push(h.sc.stop().revision);
        assert!(seen.windows(2).all(|w| w[0] < w[1]), "{seen:?}");
        // Concurrent readers never receive the same revision twice.
        let readers: Vec<_> = (0..8)
            .map(|_| {
                spawn(&h, |sc| {
                    (0..50).map(|_| sc.status().revision).collect::<Vec<_>>()
                })
            })
            .collect();
        let mut all: Vec<u64> = readers
            .into_iter()
            .flat_map(|r| r.join().unwrap())
            .collect();
        let total = all.len();
        all.sort_unstable();
        all.dedup();
        assert_eq!(all.len(), total, "revisions are unique");
    }

    #[test]
    fn the_status_contract_holds_counters_only_and_no_device_identifier() {
        let h = harness(vec![Behavior::Tick]);
        let secret = "{0.0.0.00000000}.{secret-endpoint-guid}";
        h.sc.start(DeviceSelection::Endpoint { id: secret.into() })
            .unwrap();
        assert!(wait_until(|| frames(&h) > 0));
        for status in [h.sc.status(), h.sc.pause().unwrap()] {
            let json = serde_json::to_string(&status).unwrap();
            assert!(!json.contains("secret-endpoint-guid"), "{json}");
            assert!(!json.contains("selection"));
            let v = serde_json::to_value(&status).unwrap();
            for k in v.as_object().unwrap().keys() {
                assert!(
                    [
                        "revision", "state", "session", "format", "stats", "pipeline", "error",
                        "cleanup"
                    ]
                    .contains(&k.as_str()),
                    "unexpected top-level field {k}"
                );
            }
            for k in v["session"].as_object().unwrap().keys() {
                assert!(
                    [
                        "id", "segment", "pauses", "resumes", "activeMs", "pausedMs", "totals"
                    ]
                    .contains(&k.as_str()),
                    "unexpected session field {k}"
                );
            }
        }
        assert_eq!(
            serde_json::to_value(h.sc.status()).unwrap()["state"],
            "paused"
        );
        h.sc.resume().unwrap();
        h.sc.stop();
    }

    // ---- unresponsive workers and consumers ----

    #[test]
    fn a_consumer_that_will_not_stop_makes_pause_report_incomplete_cleanup() {
        let release = Arc::new(AtomicBool::new(false));
        let h = harness_with(
            vec![Behavior::Tick],
            ConsumerKind::Stuck(Arc::clone(&release)),
            LONG,
            SHORT,
        );
        h.sc.start(sel()).unwrap();
        assert!(wait_until(|| !lock(&h.log).is_empty()), "consumer is busy");

        let err = h.sc.pause().unwrap_err();
        assert_eq!(err.code, ErrorCode::ShutdownIncomplete);
        let s = h.sc.status();
        assert_eq!(s.state, SessionState::Error, "never claims Paused");
        assert_eq!(s.cleanup, Cleanup::ConsumerPending);
        assert_eq!(
            h.consumers.load(Ordering::SeqCst),
            1,
            "the consumer still lives"
        );
        // No unsafe concurrent restart while something is still owned.
        assert_eq!(
            h.sc.resume().unwrap_err().code,
            ErrorCode::ShutdownIncomplete
        );
        assert_eq!(
            h.sc.start(sel()).unwrap_err().code,
            ErrorCode::AlreadyRunning
        );
        assert_eq!(h.sc.pause().unwrap_err().code, ErrorCode::InvalidState);
        // A stop retry cannot release it either, and says so.
        let again = h.sc.stop();
        assert_eq!(again.state, SessionState::Error);
        assert_eq!(again.cleanup, Cleanup::ConsumerPending);

        // The consumer finally returns: ownership is verified and the pause completes.
        release.store(true, Ordering::SeqCst);
        assert!(wait_until(|| h.sc.status().state == SessionState::Idle));
        assert_eq!(h.consumers.load(Ordering::SeqCst), 0);
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn a_pause_whose_cleanup_finishes_late_settles_into_paused() {
        let release = Arc::new(AtomicBool::new(false));
        let h = harness_with(
            vec![Behavior::Tick],
            ConsumerKind::Stuck(Arc::clone(&release)),
            LONG,
            SHORT,
        );
        h.sc.start(sel()).unwrap();
        assert!(wait_until(|| !lock(&h.log).is_empty()));
        assert!(h.sc.pause().is_err());
        // Pause was the intent; once the resources are verified released it is Paused.
        release.store(true, Ordering::SeqCst);
        assert!(wait_until(|| h.sc.status().state == SessionState::Paused));
        let s = h.sc.status();
        assert_eq!(info(&s).pauses, 1);
        assert_eq!(s.cleanup, Cleanup::Clean);
        assert!(s.error.is_none());
        h.sc.stop();
    }

    #[test]
    fn stop_of_a_stuck_consumer_ends_idle_only_after_it_is_released() {
        let release = Arc::new(AtomicBool::new(false));
        let h = harness_with(
            vec![Behavior::Tick],
            ConsumerKind::Stuck(Arc::clone(&release)),
            LONG,
            SHORT,
        );
        h.sc.start(sel()).unwrap();
        assert!(wait_until(|| !lock(&h.log).is_empty()));
        let s = h.sc.stop();
        assert_eq!(s.state, SessionState::Error);
        assert_eq!(s.cleanup, Cleanup::ConsumerPending);
        assert!(s.session.is_some(), "ownership information is preserved");
        release.store(true, Ordering::SeqCst);
        assert!(wait_until(|| h.sc.status().state == SessionState::Idle));
        assert!(h.sc.status().session.is_none());
        assert_eq!(h.sc.start(sel()).unwrap().state, SessionState::Capturing);
        h.sc.stop();
    }

    #[test]
    fn an_unresponsive_worker_at_start_is_reported_and_blocks_a_new_session() {
        let (b, gate) = gated(false, false);
        let h = harness_with(vec![b, Behavior::Tick], ConsumerKind::Fast, SHORT, SHORT);
        let err = h.sc.start(sel()).unwrap_err();
        assert_eq!(err.code, ErrorCode::ShutdownIncomplete);
        let s = h.sc.status();
        assert_eq!(s.state, SessionState::Error);
        assert_eq!(s.cleanup, Cleanup::WorkerPending);
        assert_eq!(
            h.live.load(Ordering::SeqCst),
            1,
            "the stuck worker owns the device"
        );
        assert_eq!(
            h.sc.start(sel()).unwrap_err().code,
            ErrorCode::AlreadyRunning
        );
        assert_eq!(h.sc.stop().state, SessionState::Error);
        // The driver returns: verified released, back to idle, a new session can start.
        gate.store(true, Ordering::SeqCst);
        assert!(wait_until(|| h.sc.status().state == SessionState::Idle));
        let mut started = None;
        for _ in 0..200 {
            match h.sc.start(sel()) {
                Ok(s) => {
                    started = Some(s);
                    break;
                }
                Err(_) => std::thread::sleep(Duration::from_millis(5)),
            }
        }
        assert_eq!(started.expect("restart").state, SessionState::Capturing);
        assert_eq!(h.max_live.load(Ordering::SeqCst), 1);
        h.sc.stop();
    }

    #[test]
    fn an_unresponsive_worker_on_resume_leaves_the_session_to_settle_back_to_paused() {
        let (b, gate) = gated(false, false);
        let h = harness_with(vec![Behavior::Tick, b], ConsumerKind::Fast, SHORT, SHORT);
        h.sc.start(sel()).unwrap();
        assert!(wait_until(|| frames(&h) > 0));
        h.sc.pause().unwrap();
        let err = h.sc.resume().unwrap_err();
        assert_eq!(err.code, ErrorCode::ShutdownIncomplete);
        let s = h.sc.status();
        assert_eq!(s.state, SessionState::Error);
        assert_eq!(
            h.sc.resume().unwrap_err().code,
            ErrorCode::ShutdownIncomplete
        );
        gate.store(true, Ordering::SeqCst);
        assert!(wait_until(|| h.sc.status().state == SessionState::Paused));
        let s = h.sc.status();
        assert_eq!((info(&s).pauses, info(&s).resumes), (1, 0));
        assert_eq!(h.sc.stop().state, SessionState::Idle);
        assert_eq!(h.max_live.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn dropping_the_controller_with_a_stuck_worker_abandons_it_explicitly_and_does_not_hang() {
        let (b, gate) = gated(false, false);
        let h = harness_with(vec![b], ConsumerKind::Fast, SHORT, SHORT);
        assert!(h.sc.start(sel()).is_err());
        assert_eq!(h.live.load(Ordering::SeqCst), 1);
        let before = abandoned_workers();
        let live = Arc::clone(&h.live);
        let began = Instant::now();
        drop(h);
        assert!(began.elapsed() < Duration::from_secs(3), "drop is bounded");
        assert_eq!(abandoned_workers(), before + 1, "recorded, not silent");
        // The thread was neither killed nor joined: it ends once the driver call returns.
        assert_eq!(live.load(Ordering::SeqCst), 1);
        gate.store(true, Ordering::SeqCst);
        assert!(wait_until(|| live.load(Ordering::SeqCst) == 0));
    }
}
