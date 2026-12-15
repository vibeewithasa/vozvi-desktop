//! Logical capture session lifecycle (F1-04) with device-change recovery (F1-05).
//!
//! One *session* is what the user perceives as a single capture run. It is made of one or
//! more *segments*: the first segment starts with `start`, every `resume` or automatic
//! recovery creates a new one, and `pause` ends the current one. A segment is one native
//! capture (see `loopback`): one worker thread, one audio client, one pipeline and one
//! consumer. Pausing releases all of it, keeps only non-sensitive counters, and never inserts
//! silence for the paused interval.
//!
//! This controller is the single source of truth for the session state. The frontend only
//! displays what it reports.
//!
//! # State machine
//!
//! ```text
//! idle --start--> starting --ok--> capturing --pause--> pausing --ok--> paused
//!                    |              ^  |  |                |              |
//!                    |              |  |  +--worker dies-> error <--+     +--resume--> resuming
//!                    |              |  |       (not device-related)             |
//!                    |              |  +-device lost / default role moved       |
//!                    |              |              v                            |
//!                    |              +-- ok --- recovering --attempts used--> error
//!                    +-- failed --> idle   (pause or stop cancel it)    (resume = manual retry)
//! any state except idle --stop--> stopping --released--> idle
//!                                          \-not released--> error (cleanup pending)
//! ```
//!
//! Rules (everything else is rejected with `invalidState`, without side effects):
//!
//! | Request | Allowed in | Result elsewhere |
//! |---|---|---|
//! | `start` | idle | `alreadyRunning` |
//! | `pause` | capturing; recovering (cancels it); paused (idempotent Ok); pausing (waits for that pause) | `invalidState` |
//! | `resume` | paused; error after a failure with clean cleanup (manual retry); capturing (idempotent Ok); resuming (waits) | `invalidState`, or `shutdownIncomplete` while cleanup is pending |
//! | `stop` | every state; idle and stopping are idempotent | never fails |
//!
//! `stop` always wins: it bumps an epoch so that the result of an operation still running in
//! another thread is discarded, and it waits (bounded) for that operation before reporting
//! idle. At most one native worker exists at any time because every engine call is made by
//! the single operation that owns the transition, or by `stop` once it has superseded it.
//!
//! # Device-change recovery
//!
//! A supervisor thread, woken by device notifications (see `device_events`) and by a short
//! timer, re-evaluates an **active** session (one the user explicitly started or resumed):
//!
//! * A capture that fails with a device-related error (`deviceLost`, from the documented
//!   WASAPI invalidation HRESULTs) starts a *recovery episode*.
//! * For a default-role selection, the selection is re-resolved and compared with the
//!   endpoint the running segment actually opened; if the role moved, an episode starts.
//!   An explicit endpoint never follows defaults and is only ever recovered as itself.
//! * An episode makes at most `max_attempts` attempts with bounded backoff. Each attempt
//!   first stops and releases the old segment, and starts the new one only after cleanup is
//!   verified. Anything not device-related is never retried.
//! * `pause` and `stop` cancel an episode (epoch bump) and take priority over events;
//!   recovery never starts from idle, paused or after shutdown began.
//!
//! No lock is held across a blocking engine call. The lock order is session core, then
//! engine; the engine never calls back into this module.

use crate::audio_devices::DeviceSelection;
use crate::device_events::{
    BoundedThread, DeviceMonitor, DeviceProbe, SystemProbe, ThreadCleanup, Wake,
};
use crate::loopback::{
    CaptureController, CaptureError, CaptureState, CaptureStats, CaptureStatus, Cleanup, ErrorCode,
    PipelineStatus, SegmentSpec, SegmentTotals, StreamFormat,
};
use serde::Serialize;
use std::collections::VecDeque;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, Weak};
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
    /// The output device was lost or its default role moved and the controller is
    /// re-establishing the capture automatically (bounded). `pause` and `stop` cancel it.
    Recovering,
    /// A worker failed, automatic recovery gave up, or cleanup is incomplete. `stop` always
    /// leaves this state once the native resources are verified released; `resume` is the
    /// manual retry when cleanup is clean.
    Error,
}

/// Why a recovery episode started. Labels only.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum RecoveryReason {
    /// The capture failed because the device was invalidated or disappeared.
    DeviceLost,
    /// The Windows default for the selected role now points at another output.
    DefaultChanged,
}

/// Progress of the running recovery episode. Non-sensitive.
#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RecoveryStatus {
    /// The attempt that is running or ran last (0 while the first one is pending).
    pub attempt: u32,
    pub max_attempts: u32,
    pub reason: RecoveryReason,
}

/// Retry limits for automatic recovery.
///
/// Defaults: three attempts per episode, the first immediately, the second 3 s after the first
/// failed and the third 7 s after the second (10 s after the loss: a USB endpoint takes several
/// seconds to register again); no new attempt starts later than 20 s after the episode began; at most
/// four recoveries within 60 s (a device that keeps flapping stops being followed). An
/// attempt that is already running is bounded by the engine timeouts (start 10 s, stop 3 s),
/// so an episode can overrun the deadline by that much; if a driver blocks, shutdown is
/// reported incomplete and no replacement worker is started.
#[derive(Clone, Copy, Debug)]
pub struct RecoveryPolicy {
    pub max_attempts: u32,
    /// Wait before attempt 1, 2, 3 (the last entry is reused beyond that).
    pub delays: [Duration; 3],
    pub deadline: Duration,
    pub storm_limit: usize,
    pub storm_window: Duration,
    /// At application exit: how long to wait for the supervisor and for the device monitor to
    /// end. After that the threads are detached (never terminated) and reported as not
    /// confirmed.
    pub shutdown_wait: Duration,
}

impl Default for RecoveryPolicy {
    fn default() -> Self {
        RecoveryPolicy {
            max_attempts: 3,
            delays: [
                Duration::ZERO,
                Duration::from_secs(3),
                Duration::from_secs(7),
            ],
            deadline: Duration::from_secs(20),
            storm_limit: 4,
            storm_window: Duration::from_secs(60),
            shutdown_wait: Duration::from_secs(2),
        }
    }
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
    /// increase; a failed resume or recovery attempt consumes a number.
    pub segment: u32,
    pub pauses: u32,
    pub resumes: u32,
    /// Successful automatic recoveries.
    pub recoveries: u32,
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
    /// Friendly name of the output the running segment opened (never its ID).
    pub output_name: Option<String>,
    /// The last recoverable error, kept until the next successful operation.
    pub error: Option<CaptureError>,
    /// Present while the state is `recovering`.
    pub recovery: Option<RecoveryStatus>,
    /// Whether native resources are verified released.
    pub cleanup: Cleanup,
    /// Increases whenever Windows reports an output-device change (also while idle or
    /// paused), so a device list can refresh itself.
    pub devices_revision: u64,
    /// Whether the endpoint notification callback is registered.
    pub device_monitor: bool,
}

/// What application shutdown achieved. `*_cleanup` says whether the helper thread really ended
/// (`Confirmed`), only had its stop requested (`Requested`), or ended with its callback kept
/// alive on purpose (`Retained`); `session.cleanup` says whether the audio worker is released.
#[derive(Clone, Debug, PartialEq)]
pub struct ShutdownReport {
    pub session: SessionStatus,
    pub monitor: ThreadCleanup,
    pub supervisor: ThreadCleanup,
}

impl ShutdownReport {
    pub fn is_confirmed(&self) -> bool {
        self.session.cleanup == Cleanup::Clean
            && self.monitor == ThreadCleanup::Confirmed
            && self.supervisor == ThreadCleanup::Confirmed
    }
}

/// What a session settles into once a pending worker shutdown finally completes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Settle {
    Idle,
    /// A pause whose worker was slow to end: it counts as a pause once verified released.
    PausedAfterPause,
    /// A resume whose worker was slow to end: the session is paused again.
    PausedAfterFailedResume,
    /// A recovery attempt whose old worker was slow to end: an error the user can resume.
    ErrorAfterRecovery,
}

struct Logical {
    id: u64,
    /// Kept privately and never serialized: it can hold an endpoint ID.
    selection: DeviceSelection,
    /// ID of the endpoint the running (or last) segment really opened. Private to the native
    /// layer: never serialized, never logged.
    endpoint: Option<String>,
    /// Segment that is capturing or captured last.
    last_segment: u32,
    /// Number given to the next segment attempt. Never reused, even after a failed attempt.
    next_segment: u32,
    pauses: u32,
    resumes: u32,
    recoveries: u32,
    /// When recent recoveries succeeded (storm guard).
    recent_recoveries: VecDeque<Instant>,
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
            endpoint: None,
            last_segment: 0,
            next_segment: 1,
            pauses: 0,
            resumes: 0,
            recoveries: 0,
            recent_recoveries: VecDeque::new(),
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

    /// Default-role selections follow their Windows role; an explicit endpoint never does.
    fn follows_default_role(&self) -> bool {
        matches!(
            self.selection,
            DeviceSelection::SystemDefault | DeviceSelection::CommunicationsDefault
        )
    }
}

/// One recovery episode: a bounded series of attempts after a device change or loss.
struct Episode {
    /// Distinguishes episodes, so a late completion cannot be applied to a newer one.
    id: u64,
    reason: RecoveryReason,
    /// Attempts started so far.
    attempt: u32,
    started: Instant,
    /// When the next attempt may start; `None` while one is running.
    next_at: Option<Instant>,
}

struct Core {
    life: SessionState,
    logical: Option<Logical>,
    error: Option<CaptureError>,
    /// Bumped by `stop` and by a pause that cancels recovery; an operation that started under
    /// an older epoch is superseded.
    epoch: u64,
    /// An operation is inside a blocking engine call.
    in_flight: bool,
    next_session: u64,
    settle: Settle,
    /// Source of `SessionStatus::revision`.
    revision: u64,
    recovery: Option<Episode>,
    episode_counter: u64,
    devices_revision: u64,
    /// The devices_revision last evaluated for a default-role selection: a running capture is
    /// only re-resolved after Windows reported a change, never on a timer.
    probed_revision: u64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Op {
    Start,
    Pause,
    Resume,
}

/// A recovery attempt decided under the lock and executed outside it.
struct AttemptPlan {
    epoch: u64,
    episode: u64,
    spec: SegmentSpec,
}

/// What one supervisor pass decided to do.
enum Todo {
    Nothing,
    Probe {
        session: u64,
        epoch: u64,
        selection: DeviceSelection,
        current: Option<String>,
    },
    Attempt(AttemptPlan),
}

pub struct SessionController {
    engine: CaptureController,
    core: Mutex<Core>,
    changed: Condvar,
    /// Upper bound for waiting on another caller's transition.
    bound: Duration,
    probe: Arc<dyn DeviceProbe>,
    policy: RecoveryPolicy,
    /// Automatic recovery is only available on a controller built by `with_recovery`.
    recovery_enabled: bool,
    wake: Arc<Wake>,
    /// Set when the application starts closing: no recovery attempt may start any more.
    closing: AtomicBool,
    monitor: Mutex<Option<DeviceMonitor>>,
    supervisor: Mutex<Option<BoundedThread>>,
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

fn closing_error() -> CaptureError {
    CaptureError::new(ErrorCode::InvalidState, "the application is closing")
}

fn cancelled(by: &str) -> CaptureError {
    CaptureError::new(
        ErrorCode::InvalidState,
        format!("the operation was cancelled by {by}"),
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
    /// Controller without automatic recovery (device failures end in `error`).
    #[cfg(test)]
    pub fn new(engine: CaptureController) -> Self {
        Self::build(
            engine,
            Arc::new(SystemProbe),
            RecoveryPolicy::default(),
            false,
        )
    }

    /// Controller with automatic device-change recovery: starts the supervisor thread.
    pub fn with_recovery(
        engine: CaptureController,
        probe: Arc<dyn DeviceProbe>,
        policy: RecoveryPolicy,
    ) -> Arc<Self> {
        let sc = Arc::new(Self::build(engine, probe, policy, true));
        let (weak, wake) = (Arc::downgrade(&sc), Arc::clone(&sc.wake));
        let thread = BoundedThread::spawn("vozvi-session-supervisor", move || {
            supervisor_loop(weak, wake)
        });
        *lock(&sc.supervisor) = thread;
        sc
    }

    fn build(
        engine: CaptureController,
        probe: Arc<dyn DeviceProbe>,
        policy: RecoveryPolicy,
        recovery_enabled: bool,
    ) -> Self {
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
                recovery: None,
                episode_counter: 0,
                devices_revision: 0,
                probed_revision: 0,
            }),
            changed: Condvar::new(),
            bound,
            probe,
            policy,
            recovery_enabled,
            wake: Arc::new(Wake::default()),
            closing: AtomicBool::new(false),
            monitor: Mutex::new(None),
            supervisor: Mutex::new(None),
        }
    }

    /// Keeps the Core Audio notification registration alive for the life of the controller.
    pub fn attach_monitor(&self, monitor: DeviceMonitor) {
        *lock(&self.monitor) = Some(monitor);
    }

    /// Called (from the monitor thread, never from a Core Audio callback) when Windows reported
    /// an output-device change. Cheap: bumps a counter and wakes the supervisor, which
    /// coalesces any number of calls into one pass.
    pub fn notify_device_change(&self) {
        lock(&self.core).devices_revision += 1;
        self.wake.signal();
    }

    // ---- public operations ----

    /// Creates a new session and starts its first segment. Only allowed from idle.
    #[cfg(test)]
    pub fn start(&self, selection: DeviceSelection) -> Result<SessionStatus, CaptureError> {
        self.start_with(selection, |_| Ok(()), |_| {})
    }

    pub fn start_with(
        &self,
        selection: DeviceSelection,
        prepare: impl FnOnce(u64) -> Result<(), CaptureError>,
        commit: impl FnOnce(u64),
    ) -> Result<SessionStatus, CaptureError> {
        let (epoch, spec) = {
            let mut c = lock(&self.core);
            self.refresh(&mut c);
            if self.closing.load(Ordering::SeqCst) {
                return Err(closing_error());
            }
            if c.life != SessionState::Idle {
                return Err(CaptureError::new(
                    ErrorCode::AlreadyRunning,
                    "a capture session already exists",
                ));
            }
            prepare(c.next_session + 1)?;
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
            c.recovery = None;
            (c.epoch, spec)
        };
        let session = spec.session;
        let segment = spec.segment;
        let res = self.engine.start_segment(spec).map(|_| segment);
        self.finish(epoch, Op::Start, res, || commit(session))
    }

    /// Ends the current segment and releases its native resources. Audio still queued is
    /// discarded. The session stays alive and can be resumed. During a recovery episode it
    /// cancels the episode and settles into `paused` only after verified cleanup.
    pub fn pause(&self) -> Result<SessionStatus, CaptureError> {
        let (epoch, from_recovery) = {
            let mut c = lock(&self.core);
            self.refresh(&mut c);
            match c.life {
                SessionState::Capturing => {}
                SessionState::Recovering => {
                    // Pause has priority over recovery: supersede any attempt in flight.
                    c.life = SessionState::Pausing;
                    c.epoch += 1;
                    c.recovery = None;
                    if let Some(l) = c.logical.as_mut() {
                        l.stop_active_clock();
                    }
                    let epoch = c.epoch;
                    drop(c);
                    return self.pause_after_recovery(epoch);
                }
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
            (c.epoch, false)
        };
        debug_assert!(!from_recovery);
        let st = self.engine.stop();
        let res = if st.state == CaptureState::Idle && st.cleanup == Cleanup::Clean {
            Ok(0)
        } else {
            Err(shutdown_incomplete())
        };
        self.finish(epoch, Op::Pause, res, || {})
    }

    /// The second half of a pause that cancelled a recovery episode. The supervisor may still
    /// be inside an attempt: wait for it, make sure the engine is stopped and verified, and
    /// only then report `paused`.
    fn pause_after_recovery(&self, epoch: u64) -> Result<SessionStatus, CaptureError> {
        let released = self.quiesce();
        let mut c = lock(&self.core);
        self.refresh(&mut c);
        if c.epoch != epoch || c.life != SessionState::Pausing {
            drop(c);
            self.changed.notify_all();
            return Err(cancelled("stop"));
        }
        let outcome = if released {
            if let Some(l) = c.logical.as_mut() {
                l.pauses += 1;
                l.paused_since = Some(Instant::now());
            }
            c.life = SessionState::Paused;
            c.error = None;
            Ok(())
        } else {
            c.life = SessionState::Error;
            c.error = Some(shutdown_incomplete());
            c.settle = Settle::PausedAfterPause;
            Err(shutdown_incomplete())
        };
        let status = self.status_locked(&mut c);
        drop(c);
        self.changed.notify_all();
        self.wake.signal();
        outcome.map(|()| status)
    }

    /// Starts a new segment of the paused session on the originally selected output. It is
    /// also the manual retry after a failure or after automatic recovery gave up.
    pub fn resume(&self) -> Result<SessionStatus, CaptureError> {
        let (epoch, spec) = {
            let mut c = lock(&self.core);
            self.refresh(&mut c);
            if self.closing.load(Ordering::SeqCst) {
                return Err(closing_error());
            }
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
                    // A failure can be retried by hand; pending cleanup cannot.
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
            c.recovery = None;
            (c.epoch, spec)
        };
        let segment = spec.segment;
        let res = self.engine.start_segment(spec).map(|_| segment);
        self.finish(epoch, Op::Resume, res, || {})
    }

    /// Ends the session from any state. Waits (bounded) for native cleanup and only reports
    /// idle once it is verified; otherwise the state is `error` with cleanup pending.
    pub fn stop(&self) -> SessionStatus {
        self.stop_with_session().0
    }

    /// Also returns the ID of the session being stopped for session-scoped assistance cleanup.
    pub fn stop_with_session(&self) -> (SessionStatus, Option<u64>) {
        let session = {
            let mut c = lock(&self.core);
            let session = c.logical.as_ref().map(|logical| logical.id);
            match c.life {
                SessionState::Idle => return (self.status_locked(&mut c), session),
                SessionState::Stopping => {
                    let mut c = self.wait_while(c, SessionState::Stopping);
                    return (self.status_locked(&mut c), session);
                }
                _ => {}
            }
            c.life = SessionState::Stopping;
            c.epoch += 1; // supersedes any operation still running in another thread
            c.recovery = None;
            if let Some(l) = c.logical.as_mut() {
                l.stop_active_clock();
            }
            session
        };
        let released = self.quiesce();

        let mut c = lock(&self.core);
        self.refresh(&mut c);
        if released {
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
        self.wake.signal();
        (status, session)
    }

    /// First half of application exit, cheap and non-blocking: from now on nothing may start
    /// (no start, resume or recovery attempt), the supervisor is told to end, and the device
    /// monitor is asked to stop. Idempotent.
    pub fn begin_shutdown(&self) {
        self.closing.store(true, Ordering::SeqCst);
        self.wake.close();
        if let Some(m) = lock(&self.monitor).as_ref() {
            m.request_stop();
        }
    }

    /// Application exit: disables recovery at once, stops the session with the usual bounded
    /// wait, then waits a bounded time for the supervisor and the device monitor. Threads that
    /// have not ended are detached, never terminated, and the report says so.
    pub fn shutdown(&self) -> ShutdownReport {
        self.begin_shutdown();
        let session = self.stop();
        let wait = self.policy.shutdown_wait;
        // Taken out first: no lock is held while waiting.
        let monitor = lock(&self.monitor).take();
        let monitor = monitor.map_or(ThreadCleanup::Confirmed, |mut m| m.shutdown(wait));
        let supervisor = lock(&self.supervisor).take();
        let supervisor = supervisor.map_or(ThreadCleanup::Confirmed, |mut t| {
            if t.wait_ended(wait) {
                ThreadCleanup::Confirmed
            } else {
                ThreadCleanup::Requested
            }
        });
        ShutdownReport {
            session,
            monitor,
            supervisor,
        }
    }

    /// Reads lifecycle metadata without consuming the diagnostic peak readings.
    pub fn with_assistance_state<T>(
        &self,
        inspect: impl FnOnce(SessionState, Option<(u64, u32)>) -> T,
    ) -> T {
        let c = lock(&self.core);
        inspect(
            c.life,
            c.logical
                .as_ref()
                .map(|session| (session.id, session.last_segment)),
        )
    }

    /// Current state and counters. Also reconciles with the engine, so a worker that ended
    /// on its own or finished a pending shutdown is noticed here.
    pub fn status(&self) -> SessionStatus {
        let mut c = lock(&self.core);
        self.status_locked(&mut c)
    }

    // ---- internals ----

    /// Makes sure no engine work of this controller is running or left behind: stops the
    /// engine repeatedly until the operation that may still be inside an engine call has
    /// returned (bounded), then once more. Returns whether the worker and consumer are
    /// verified released.
    fn quiesce(&self) -> bool {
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
        let c = lock(&self.core);
        st.state == CaptureState::Idle && st.cleanup == Cleanup::Clean && !c.in_flight
    }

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
        commit_start: impl FnOnce(),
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
            self.wake.signal();
            return Err(cancelled("stop"));
        }
        let outcome = match (op, res) {
            (Op::Start, Ok(segment)) => {
                // The conversation must belong to this session before polling or Stop can see it.
                commit_start();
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
        // The supervisor re-evaluates after every operation: a device change that arrived
        // while the operation ran is picked up now.
        self.wake.signal();
        outcome.map(|()| status)
    }

    // ---- recovery ----

    /// Starts a recovery episode for an active session, unless the storm guard says the
    /// device keeps changing. Call with the core lock held.
    fn begin_episode(&self, c: &mut Core, reason: RecoveryReason) {
        let now = Instant::now();
        if let Some(l) = c.logical.as_mut() {
            l.stop_active_clock();
            let window = self.policy.storm_window;
            l.recent_recoveries
                .retain(|t| now.duration_since(*t) < window);
            if l.recent_recoveries.len() >= self.policy.storm_limit {
                c.life = SessionState::Error;
                c.recovery = None;
                c.error = Some(CaptureError::new(
                    ErrorCode::DeviceLost,
                    "automatic recovery paused: the output device keeps changing",
                ));
                return;
            }
        }
        c.episode_counter += 1;
        c.recovery = Some(Episode {
            id: c.episode_counter,
            reason,
            attempt: 0,
            started: now,
            next_at: Some(now + self.policy.delays[0]),
        });
        c.life = SessionState::Recovering;
        self.wake.signal();
    }

    /// Ends automatic attempts: the session stays in `error` with its logical session and
    /// selection, and only an explicit Retry (`resume`) starts another capture attempt. Later
    /// device events update availability but never re-arm an exhausted episode.
    fn exhaust(&self, c: &mut Core) {
        c.recovery = None;
        c.life = SessionState::Error;
        c.error.get_or_insert_with(|| {
            CaptureError::new(
                ErrorCode::DeviceLost,
                "the output device could not be recovered",
            )
        });
    }

    /// One supervisor pass. Decides under the lock, does anything blocking outside it.
    fn supervise(&self) {
        let todo = {
            let mut c = lock(&self.core);
            self.refresh(&mut c);
            if self.closing.load(Ordering::SeqCst) || c.in_flight {
                Todo::Nothing
            } else {
                match c.life {
                    SessionState::Capturing => {
                        let changed = c.devices_revision != c.probed_revision;
                        let todo = match c.logical.as_ref() {
                            Some(l)
                                if changed && l.follows_default_role() && l.endpoint.is_some() =>
                            {
                                Todo::Probe {
                                    session: l.id,
                                    epoch: c.epoch,
                                    selection: l.selection.clone(),
                                    current: l.endpoint.clone(),
                                }
                            }
                            _ => Todo::Nothing,
                        };
                        if matches!(todo, Todo::Probe { .. }) {
                            c.probed_revision = c.devices_revision;
                        }
                        todo
                    }
                    SessionState::Recovering => self.plan_attempt(&mut c),
                    _ => Todo::Nothing,
                }
            }
        };
        match todo {
            Todo::Nothing => {}
            Todo::Probe {
                session,
                epoch,
                selection,
                current,
            } => {
                // Reads Core Audio without opening anything, outside every lock.
                let resolved = self.probe.resolve(&selection);
                let mut c = lock(&self.core);
                self.refresh(&mut c);
                let same = c.logical.as_ref().is_some_and(|l| l.id == session)
                    && c.epoch == epoch
                    && !c.in_flight
                    && !self.closing.load(Ordering::SeqCst);
                if !same {
                    return; // the session moved on: this decision is stale
                }
                if c.life == SessionState::Capturing {
                    match resolved {
                        Ok(out) if Some(&out.id) != current.as_ref() => {
                            self.begin_episode(&mut c, RecoveryReason::DefaultChanged);
                        }
                        // The followed default is gone (for example no output left) while
                        // the opened endpoint has not failed yet: do not wait for WASAPI.
                        Err(code) if code.is_device_related() => {
                            self.begin_episode(&mut c, RecoveryReason::DeviceLost);
                        }
                        _ => {}
                    }
                }
                drop(c);
                self.changed.notify_all();
            }
            Todo::Attempt(plan) => self.run_attempt(plan),
        }
    }

    /// Decides whether the next attempt of the running episode is due, and prepares it.
    fn plan_attempt(&self, c: &mut Core) -> Todo {
        let now = Instant::now();
        let Some(ep) = c.recovery.as_mut() else {
            return Todo::Nothing;
        };
        if !ep.next_at.is_some_and(|t| t <= now) {
            return Todo::Nothing;
        }
        if ep.attempt >= self.policy.max_attempts
            || (ep.attempt > 0 && ep.started.elapsed() > self.policy.deadline)
        {
            self.exhaust(c);
            return Todo::Nothing;
        }
        ep.attempt += 1;
        ep.next_at = None;
        let episode = ep.id;
        let Some(l) = c.logical.as_mut() else {
            return Todo::Nothing;
        };
        let segment = l.attempt();
        let spec = SegmentSpec {
            session: l.id,
            segment,
            // Always the original logical selection: a default role follows its role, an
            // explicit endpoint is recovered only as itself. Never another device.
            selection: l.selection.clone(),
            after_gap: true,
        };
        c.in_flight = true;
        Todo::Attempt(AttemptPlan {
            epoch: c.epoch,
            episode,
            spec,
        })
    }

    /// Releases the old segment, and only after that is verified starts the new one.
    fn run_attempt(&self, plan: AttemptPlan) {
        let st = self.engine.stop();
        let released = st.state == CaptureState::Idle && st.cleanup == Cleanup::Clean;
        let segment = plan.spec.segment;
        let live = {
            let c = lock(&self.core);
            c.epoch == plan.epoch
                && c.life == SessionState::Recovering
                && !self.closing.load(Ordering::SeqCst)
        };
        let res = if !released {
            // Incomplete cleanup: never start a replacement worker.
            Err(shutdown_incomplete())
        } else if !live {
            Err(cancelled("a newer request"))
        } else {
            self.engine.start_segment(plan.spec).map(|_| segment)
        };
        self.finish_attempt(plan.epoch, plan.episode, res);
    }

    fn finish_attempt(&self, epoch: u64, episode: u64, res: Result<u32, CaptureError>) {
        let mut c = lock(&self.core);
        self.refresh(&mut c);
        c.in_flight = false;
        let valid = c.epoch == epoch
            && c.life == SessionState::Recovering
            && c.recovery.as_ref().is_some_and(|e| e.id == episode);
        if valid {
            let now = Instant::now();
            match res {
                Ok(segment) => {
                    if let Some(l) = c.logical.as_mut() {
                        l.last_segment = segment;
                        l.recoveries += 1;
                        l.recent_recoveries.push_back(now);
                        l.active_since = Some(now);
                    }
                    c.life = SessionState::Capturing;
                    c.recovery = None;
                    c.error = None;
                }
                Err(e) if e.code == ErrorCode::ShutdownIncomplete => {
                    c.life = SessionState::Error;
                    c.recovery = None;
                    c.error = Some(e);
                    c.settle = Settle::ErrorAfterRecovery;
                }
                Err(e) if e.code.is_device_related() => {
                    c.error = Some(e);
                    let (attempt, started) = c
                        .recovery
                        .as_ref()
                        .map_or((u32::MAX, now), |ep| (ep.attempt, ep.started));
                    if attempt < self.policy.max_attempts
                        && now.duration_since(started) < self.policy.deadline
                    {
                        let idx = (attempt as usize).min(self.policy.delays.len() - 1);
                        if let Some(ep) = c.recovery.as_mut() {
                            ep.next_at = Some(now + self.policy.delays[idx]);
                        }
                    } else {
                        self.exhaust(&mut c);
                    }
                }
                Err(e) => {
                    // Unsupported format, invalid endpoint, unclassified failure: not retried.
                    c.life = SessionState::Error;
                    c.recovery = None;
                    c.error = Some(e);
                }
            }
        }
        drop(c);
        self.changed.notify_all();
        self.wake.signal();
    }

    /// How long the supervisor may sleep: until the next due attempt, a short interval while
    /// capturing (the capture state is re-read without relying on notifications), else long.
    fn next_wake(&self) -> Duration {
        let c = lock(&self.core);
        match c.life {
            SessionState::Recovering => c
                .recovery
                .as_ref()
                .and_then(|e| e.next_at)
                .map_or(Duration::from_millis(100), |t| {
                    t.saturating_duration_since(Instant::now())
                }),
            SessionState::Capturing => Duration::from_millis(500),
            _ => Duration::from_secs(5),
        }
    }

    /// Reads the engine once, banks the totals of segments it released and reconciles the
    /// session with it. Engine snapshot and released totals are taken atomically.
    fn refresh(&self, c: &mut Core) -> CaptureStatus {
        let (eng, released) = self.engine.snapshot();
        if let Some(l) = c.logical.as_mut() {
            l.completed.add(&released);
            if let Some(out) = &eng.endpoint {
                l.endpoint = Some(out.id.clone());
            }
        }
        if c.in_flight {
            return eng; // the running operation owns every transition
        }
        match c.life {
            SessionState::Capturing if eng.state != CaptureState::Capturing => {
                // The worker ended on its own (for example the device failed).
                let err = eng.error.clone().unwrap_or_else(|| {
                    CaptureError::new(ErrorCode::CaptureFailed, "the capture ended unexpectedly")
                });
                let recover = self.recovery_enabled
                    && !self.closing.load(Ordering::SeqCst)
                    && err.code.is_device_related();
                c.error = Some(err);
                if recover {
                    self.begin_episode(c, RecoveryReason::DeviceLost);
                } else {
                    c.life = SessionState::Error;
                    if let Some(l) = c.logical.as_mut() {
                        l.stop_active_clock();
                    }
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
                    Settle::ErrorAfterRecovery => {
                        // Cleanup is verified; automatic attempts ended, the user can retry.
                        c.error = Some(CaptureError::new(
                            ErrorCode::DeviceLost,
                            "the output device could not be recovered",
                        ));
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
                recoveries: l.recoveries,
                active_ms: ms(l.active + l.active_since.map_or(Duration::ZERO, |t| t.elapsed())),
                paused_ms: ms(l.paused + l.paused_since.map_or(Duration::ZERO, |t| t.elapsed())),
                totals,
            }
        });
        let recovery = c.recovery.as_ref().map(|e| RecoveryStatus {
            attempt: e.attempt,
            max_attempts: self.policy.max_attempts,
            reason: e.reason,
        });
        let output_name = eng
            .endpoint
            .as_ref()
            .filter(|_| eng.state == CaptureState::Capturing)
            .and_then(|o| o.name.clone());
        let device_monitor = lock(&self.monitor)
            .as_ref()
            .is_some_and(DeviceMonitor::is_active);
        c.revision += 1;
        SessionStatus {
            revision: c.revision,
            state: c.life,
            session,
            format: eng.format,
            stats: eng.stats,
            pipeline: eng.pipeline,
            output_name,
            error: c.error.clone(),
            recovery,
            cleanup: eng.cleanup,
            devices_revision: c.devices_revision,
            device_monitor,
        }
    }
}

impl Drop for SessionController {
    fn drop(&mut self) {
        self.closing.store(true, Ordering::SeqCst);
        self.wake.close();
        let thread = self
            .supervisor
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if let Some(mut t) = thread {
            // Bounded: a supervisor inside a blocking native call is detached, not waited for
            // forever (and never from its own thread, which `wait_ended` refuses to do).
            let _ = t.wait_ended(self.policy.shutdown_wait);
        }
    }
}

/// The supervisor holds only a weak reference between passes, so it never keeps a controller
/// alive.
fn supervisor_loop(weak: Weak<SessionController>, wake: Arc<Wake>) {
    loop {
        let timeout = match weak.upgrade() {
            Some(sc) => sc.next_wake(),
            None => return,
        };
        if !wake.wait(timeout) {
            return;
        }
        let Some(sc) = weak.upgrade() else { return };
        sc.supervise();
    }
}

/// Session controller wired to the real WASAPI backend and Core Audio probe (Windows only for
/// real use). Start the notification monitor and attach it with `attach_monitor`.
pub fn system_controller(
    consumers: Arc<crate::loopback::ConsumerFactory>,
) -> Arc<SessionController> {
    SessionController::with_recovery(
        crate::loopback::system_controller().with_consumers(consumers),
        Arc::new(SystemProbe),
        RecoveryPolicy::default(),
    )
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
        let starter = spawn(&h, |sc| {
            sc.start_with(sel(), |_| Ok(()), |_| panic!("cancelled start committed"))
        });
        assert!(wait_until(|| state(&h) == SessionState::Starting));
        let began = Instant::now();
        let (s, stopped) = h.sc.stop_with_session();
        assert!(began.elapsed() < Duration::from_secs(2));
        assert!(stopped.is_some());
        assert_eq!(s.state, SessionState::Idle);
        assert!(s.session.is_none());
        assert!(starter.join().unwrap().is_err());
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
        assert_eq!(h.sc.status().state, SessionState::Idle);
    }

    #[test]
    fn start_commits_assistance_before_stop_can_take_the_session() {
        let h = harness(vec![Behavior::Tick]);
        let mut committed = None;
        let start =
            h.sc.start_with(
                sel(),
                |_| Ok(()),
                |id| {
                    assert!(matches!(
                        h.sc.core.try_lock(),
                        Err(std::sync::TryLockError::WouldBlock)
                    ));
                    committed = Some(id);
                },
            )
            .unwrap();
        assert_eq!(start.state, SessionState::Capturing);
        assert_eq!(committed, start.session.map(|session| session.id));

        let (stopped, session) = h.sc.stop_with_session();
        assert_eq!(stopped.state, SessionState::Idle);
        assert_eq!(session, committed);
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
                        "revision",
                        "state",
                        "session",
                        "format",
                        "stats",
                        "pipeline",
                        "outputName",
                        "error",
                        "recovery",
                        "cleanup",
                        "devicesRevision",
                        "deviceMonitor"
                    ]
                    .contains(&k.as_str()),
                    "unexpected top-level field {k}"
                );
            }
            for k in v["session"].as_object().unwrap().keys() {
                assert!(
                    [
                        "id",
                        "segment",
                        "pauses",
                        "resumes",
                        "recoveries",
                        "activeMs",
                        "pausedMs",
                        "totals"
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

/// Device-change recovery, driven by a controllable fake Windows device world. No physical
/// hotplug is involved: the world changes, then the controller is told, exactly like the
/// monitor thread does after a native notification.
#[cfg(test)]
mod recovery_tests {
    use super::*;
    use crate::loopback::tests::{loud_packet, src_format, wait_until};
    use crate::loopback::{CaptureSource, ResolvedOutput, SourceEvents, abandoned_workers};
    use crate::pipeline::consumer::{CancelToken, ChunkConsumer, DiscardConsumer};
    use crate::pipeline::queue::AudioChunk;
    use std::collections::{HashMap, HashSet};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    const LONG: Duration = Duration::from_secs(5);
    const SHORT: Duration = Duration::from_millis(120);

    /// The fake Windows audio world shared by the probe and every fake capture source.
    #[derive(Default)]
    struct World {
        s: Mutex<WorldState>,
        /// Source ignores a stop request while true (an unresponsive driver call).
        stuck: AtomicBool,
        /// Source blocks before becoming ready while true (honours stop).
        hold: AtomicBool,
        probe_calls: AtomicUsize,
        /// Milliseconds each probe call takes (the real one reads Core Audio).
        probe_delay_ms: std::sync::atomic::AtomicU64,
        /// A probe blocks while true (a native call that does not return).
        probe_gate: AtomicBool,
        /// The running source never notices that its device went away (no WASAPI failure yet).
        blind: AtomicBool,
    }

    #[derive(Default)]
    struct WorldState {
        /// Active render endpoints: id to friendly name.
        render: HashMap<String, String>,
        /// Active capture (input) endpoints.
        inputs: HashSet<String>,
        /// Endpoints whose friendly name cannot be read.
        unnamed: HashSet<String>,
        console: Option<String>,
        comms: Option<String>,
        /// The next N source opens fail with this code.
        fail_opens: Option<(usize, ErrorCode)>,
        /// The running source ends with this error (taken once).
        kill: Option<ErrorCode>,
        /// "open A", "close A" in the order they happened.
        log: Vec<String>,
    }

    impl World {
        fn with(devices: &[&str], console: &str, comms: &str) -> Arc<World> {
            let w = World::default();
            {
                let mut s = w.s.lock().unwrap();
                for d in devices {
                    s.render.insert((*d).into(), format!("Name {d}"));
                }
                s.console = Some(console.into());
                s.comms = Some(comms.into());
            }
            Arc::new(w)
        }

        fn resolve(&self, sel: &DeviceSelection) -> Result<ResolvedOutput, ErrorCode> {
            let s = self.s.lock().unwrap();
            let id = match sel {
                DeviceSelection::SystemDefault => {
                    s.console.clone().ok_or(ErrorCode::NoDefaultDevice)?
                }
                DeviceSelection::CommunicationsDefault => {
                    s.comms.clone().ok_or(ErrorCode::NoDefaultDevice)?
                }
                DeviceSelection::Endpoint { id } => {
                    if s.inputs.contains(id) {
                        return Err(ErrorCode::InvalidEndpoint);
                    }
                    id.clone()
                }
            };
            match s.render.get(&id) {
                Some(name) => Ok(ResolvedOutput {
                    name: (!s.unnamed.contains(&id)).then(|| name.clone()),
                    id,
                }),
                None => Err(match sel {
                    DeviceSelection::Endpoint { .. } => ErrorCode::EndpointUnavailable,
                    _ => ErrorCode::NoDefaultDevice,
                }),
            }
        }

        fn is_active(&self, id: &str) -> bool {
            self.s.lock().unwrap().render.contains_key(id)
        }
        fn remove(&self, id: &str) {
            self.s.lock().unwrap().render.remove(id);
        }
        fn add(&self, id: &str) {
            self.s
                .lock()
                .unwrap()
                .render
                .insert(id.into(), format!("Name {id}"));
        }
        fn set_console(&self, id: Option<&str>) {
            self.s.lock().unwrap().console = id.map(Into::into);
        }
        fn set_comms(&self, id: Option<&str>) {
            self.s.lock().unwrap().comms = id.map(Into::into);
        }
        fn fail_opens(&self, n: usize, code: ErrorCode) {
            self.s.lock().unwrap().fail_opens = Some((n, code));
        }
        fn kill_running(&self, code: ErrorCode) {
            self.s.lock().unwrap().kill = Some(code);
        }
        fn log(&self) -> Vec<String> {
            self.s.lock().unwrap().log.clone()
        }
        fn opens(&self) -> Vec<String> {
            self.log()
                .iter()
                .filter_map(|l| l.strip_prefix("open ").map(String::from))
                .collect()
        }
    }

    struct WorldProbe(Arc<World>);
    impl DeviceProbe for WorldProbe {
        fn resolve(&self, selection: &DeviceSelection) -> Result<ResolvedOutput, ErrorCode> {
            self.0.probe_calls.fetch_add(1, Ordering::SeqCst);
            let delay = self.0.probe_delay_ms.load(Ordering::SeqCst);
            if delay > 0 {
                std::thread::sleep(Duration::from_millis(delay));
            }
            let gate_until = Instant::now() + Duration::from_secs(10);
            while self.0.probe_gate.load(Ordering::SeqCst) && Instant::now() < gate_until {
                std::thread::sleep(Duration::from_millis(2));
            }
            self.0.resolve(selection)
        }
    }

    struct WorldSource {
        world: Arc<World>,
        selection: DeviceSelection,
        live: Arc<AtomicUsize>,
        max_live: Arc<AtomicUsize>,
        factory_calls: Arc<AtomicUsize>,
    }

    struct Closer<'a>(&'a WorldSource, String);
    impl Drop for Closer<'_> {
        fn drop(&mut self) {
            self.0
                .world
                .s
                .lock()
                .unwrap()
                .log
                .push(format!("close {}", self.1));
            self.0.live.fetch_sub(1, Ordering::SeqCst);
        }
    }

    impl CaptureSource for WorldSource {
        fn run(
            &mut self,
            stop: &AtomicBool,
            events: &mut dyn SourceEvents,
        ) -> Result<(), CaptureError> {
            self.factory_calls.fetch_add(1, Ordering::SeqCst);
            {
                let mut s = self.world.s.lock().unwrap();
                if let Some((n, code)) = s.fail_opens
                    && n > 0
                {
                    s.fail_opens = Some((n - 1, code));
                    return Err(CaptureError::new(code, "simulated failure"));
                }
            }
            let out = self
                .world
                .resolve(&self.selection)
                .map_err(|c| CaptureError::new(c, "simulated resolution failure"))?;
            let now = self.live.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_live.fetch_max(now, Ordering::SeqCst);
            self.world
                .s
                .lock()
                .unwrap()
                .log
                .push(format!("open {}", out.id));
            let _closer = Closer(self, out.id.clone());
            events.resolved(out.clone());
            events.prepare(&src_format())?;
            while self.world.hold.load(Ordering::SeqCst) {
                if stop.load(Ordering::SeqCst) {
                    return Ok(());
                }
                std::thread::sleep(Duration::from_millis(2));
            }
            events.ready();
            let packet = loud_packet();
            while !stop.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(2));
                if let Some(code) = self.world.s.lock().unwrap().kill.take() {
                    return Err(CaptureError::new(code, "simulated capture failure"));
                }
                if !self.world.blind.load(Ordering::SeqCst) && !self.world.is_active(&out.id) {
                    return Err(CaptureError::new(
                        ErrorCode::DeviceLost,
                        "simulated device invalidation",
                    ));
                }
                events.packet(crate::loopback::Packet {
                    data: &packet,
                    frames: 480,
                    flags: 0,
                });
            }
            while self.world.stuck.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(2));
            }
            Ok(())
        }
    }

    type ChunkLog = Arc<Mutex<Vec<(u32, u64, bool)>>>;

    struct RecConsumer {
        log: ChunkLog,
        inner: DiscardConsumer,
    }
    impl ChunkConsumer for RecConsumer {
        fn consume(&mut self, chunk: AudioChunk, cancel: &CancelToken) {
            lock(&self.log).push((chunk.segment, chunk.seq, chunk.discontinuity));
            self.inner.consume(chunk, cancel);
        }
    }

    struct Rh {
        sc: Arc<SessionController>,
        world: Arc<World>,
        live: Arc<AtomicUsize>,
        max_live: Arc<AtomicUsize>,
        factory_calls: Arc<AtomicUsize>,
        log: ChunkLog,
    }

    fn fast_policy() -> RecoveryPolicy {
        RecoveryPolicy {
            max_attempts: 3,
            delays: [
                Duration::ZERO,
                Duration::from_millis(30),
                Duration::from_millis(60),
            ],
            deadline: Duration::from_secs(5),
            storm_limit: 100,
            storm_window: Duration::from_secs(60),
            shutdown_wait: Duration::from_millis(500),
        }
    }

    fn rh_with(world: Arc<World>, policy: RecoveryPolicy, stop: Duration) -> Rh {
        let live = Arc::new(AtomicUsize::new(0));
        let max_live = Arc::new(AtomicUsize::new(0));
        let factory_calls = Arc::new(AtomicUsize::new(0));
        let log: ChunkLog = Arc::new(Mutex::new(Vec::new()));
        let (w, l, m, f) = (
            Arc::clone(&world),
            Arc::clone(&live),
            Arc::clone(&max_live),
            Arc::clone(&factory_calls),
        );
        let factory = Arc::new(move |selection: DeviceSelection| {
            Box::new(WorldSource {
                world: Arc::clone(&w),
                selection,
                live: Arc::clone(&l),
                max_live: Arc::clone(&m),
                factory_calls: Arc::clone(&f),
            }) as Box<dyn CaptureSource>
        });
        let lg = Arc::clone(&log);
        let engine = CaptureController::with_timeouts(factory, LONG, stop).with_consumers(
            Arc::new(move || {
                let (inner, stats) = DiscardConsumer::new();
                let boxed: Box<dyn ChunkConsumer> = Box::new(RecConsumer {
                    log: Arc::clone(&lg),
                    inner,
                });
                (boxed, stats)
            }),
        );
        let sc = SessionController::with_recovery(
            engine,
            Arc::new(WorldProbe(Arc::clone(&world))),
            policy,
        );
        Rh {
            sc,
            world,
            live,
            max_live,
            factory_calls,
            log,
        }
    }

    fn rh(world: Arc<World>) -> Rh {
        rh_with(world, fast_policy(), LONG)
    }

    fn two_devices() -> Arc<World> {
        World::with(&["A", "B"], "A", "A")
    }

    fn info(s: &SessionStatus) -> &SessionInfo {
        s.session.as_ref().expect("a session exists")
    }

    fn state(h: &Rh) -> SessionState {
        h.sc.status().state
    }

    fn changed(h: &Rh) {
        h.sc.notify_device_change();
    }

    fn capturing_on(h: &Rh, name: &str) -> bool {
        let s = h.sc.status();
        s.state == SessionState::Capturing && s.output_name.as_deref() == Some(name)
    }

    fn start_default(h: &Rh) -> SessionStatus {
        let s = h.sc.start(DeviceSelection::SystemDefault).expect("start");
        assert!(wait_until(|| h
            .sc
            .status()
            .session
            .is_some_and(|i| i.totals.source_frames > 500)));
        s
    }

    // ---- error classification ----

    #[test]
    fn only_device_related_errors_are_candidates_for_automatic_recovery() {
        for code in [
            ErrorCode::DeviceLost,
            ErrorCode::EndpointUnavailable,
            ErrorCode::NoDefaultDevice,
        ] {
            assert!(code.is_device_related(), "{code:?}");
        }
        for code in [
            ErrorCode::UnsupportedFormat,
            ErrorCode::InvalidEndpoint,
            ErrorCode::InvalidState,
            ErrorCode::StartFailed,
            ErrorCode::CaptureFailed,
            ErrorCode::ShutdownIncomplete,
            ErrorCode::AlreadyRunning,
            ErrorCode::UnsupportedPlatform,
        ] {
            assert!(!code.is_device_related(), "{code:?}");
        }
    }

    #[test]
    fn hresults_are_classified_by_value_not_by_text() {
        use crate::loopback::classify_hresult as c;
        assert_eq!(
            c(0x8889_0004_u32 as i32, ErrorCode::CaptureFailed),
            ErrorCode::DeviceLost
        );
        assert_eq!(
            c(0x8889_0026_u32 as i32, ErrorCode::CaptureFailed),
            ErrorCode::DeviceLost
        );
        assert_eq!(
            c(0x8889_0010_u32 as i32, ErrorCode::StartFailed),
            ErrorCode::DeviceLost
        );
        assert_eq!(
            c(0x8889_0008_u32 as i32, ErrorCode::StartFailed),
            ErrorCode::UnsupportedFormat
        );
        // Anything else keeps the caller's (non-recoverable) fallback.
        assert_eq!(
            c(0x8000_4005_u32 as i32, ErrorCode::CaptureFailed),
            ErrorCode::CaptureFailed
        );
        assert_eq!(c(0, ErrorCode::StartFailed), ErrorCode::StartFailed);
    }

    // ---- default roles ----

    #[test]
    fn a_console_default_change_moves_the_session_to_the_new_endpoint() {
        let h = rh(two_devices());
        let first = start_default(&h);
        assert_eq!(first.output_name.as_deref(), Some("Name A"));
        assert!(wait_until(|| lock(&h.log).iter().any(|c| c.0 == 1)));
        h.world.set_console(Some("B"));
        changed(&h);
        assert!(wait_until(|| capturing_on(&h, "Name B")));
        let s = h.sc.status();
        assert_eq!(info(&s).id, info(&first).id, "same logical session");
        assert_eq!(info(&s).segment, 2, "a new segment");
        assert_eq!(info(&s).recoveries, 1);
        assert_eq!((info(&s).pauses, info(&s).resumes), (0, 0));
        // The old segment was released before the new one opened, and the two never overlapped.
        assert_eq!(h.world.log()[..3], ["open A", "close A", "open B"]);
        assert_eq!(h.max_live.load(Ordering::SeqCst), 1);
        assert!(s.recovery.is_none());
        // The first chunk of the new segment follows a discontinuity; sequences restart.
        assert!(wait_until(|| lock(&h.log).iter().any(|c| c.0 == 2)));
        let log = lock(&h.log).clone();
        let seg2 = log.iter().find(|c| c.0 == 2).copied().unwrap();
        assert_eq!((seg2.1, seg2.2), (0, true));
        assert!(!log.iter().find(|c| c.0 == 1).unwrap().2);
        // Counters stay coherent and old queued audio is accounted as discarded, not replayed.
        let paused = h.sc.pause().unwrap();
        let t = info(&paused).totals;
        assert_eq!(
            t.chunks_produced,
            t.chunks_consumed + t.chunks_dropped + t.chunks_discarded
        );
        assert!(t.source_frames > 0);
        h.sc.stop();
    }

    #[test]
    fn the_status_never_exposes_the_endpoint_id_while_capturing_or_recovering() {
        let w = World::with(&["secret-endpoint-id-A", "B"], "secret-endpoint-id-A", "B");
        w.s.lock()
            .unwrap()
            .render
            .insert("secret-endpoint-id-A".into(), "Speakers".into());
        let h = rh(w);
        start_default(&h);
        let json = serde_json::to_string(&h.sc.status()).unwrap();
        assert!(!json.contains("secret-endpoint-id"), "{json}");
        assert!(json.contains("Speakers"), "the friendly name is shown");
        h.world.fail_opens(100, ErrorCode::EndpointUnavailable);
        h.world.remove("secret-endpoint-id-A");
        assert!(wait_until(
            || state(&h) == SessionState::Recovering || state(&h) == SessionState::Error
        ));
        let json = serde_json::to_string(&h.sc.status()).unwrap();
        assert!(!json.contains("secret-endpoint-id"), "{json}");
        h.sc.stop();
    }

    #[test]
    fn a_communications_default_session_follows_only_its_own_role() {
        let h = rh(two_devices());
        h.sc.start(DeviceSelection::CommunicationsDefault).unwrap();
        assert!(wait_until(|| capturing_on(&h, "Name A")));
        h.world.set_console(Some("B")); // unrelated role
        changed(&h);
        std::thread::sleep(Duration::from_millis(150));
        let s = h.sc.status();
        assert_eq!(
            (s.state, info(&s).segment, info(&s).recoveries),
            (SessionState::Capturing, 1, 0)
        );
        h.world.set_comms(Some("B"));
        changed(&h);
        assert!(wait_until(|| capturing_on(&h, "Name B")));
        assert_eq!(h.world.opens(), ["A", "B"]);
        h.sc.stop();
    }

    #[test]
    fn a_system_default_session_ignores_communications_changes() {
        let h = rh(two_devices());
        start_default(&h);
        h.world.set_comms(Some("B"));
        changed(&h);
        std::thread::sleep(Duration::from_millis(150));
        let s = h.sc.status();
        assert_eq!((info(&s).segment, info(&s).recoveries), (1, 0));
        assert_eq!(h.world.opens(), ["A"]);
        h.sc.stop();
    }

    #[test]
    fn several_roles_changing_together_recover_exactly_once() {
        let h = rh(two_devices());
        start_default(&h);
        h.world.set_console(Some("B"));
        h.world.set_comms(Some("B"));
        for _ in 0..50 {
            changed(&h);
        }
        assert!(wait_until(|| capturing_on(&h, "Name B")));
        std::thread::sleep(Duration::from_millis(100));
        let s = h.sc.status();
        assert_eq!((info(&s).recoveries, info(&s).segment), (1, 2));
        assert_eq!(h.world.opens(), ["A", "B"]);
        h.sc.stop();
    }

    #[test]
    fn with_no_available_default_recovery_ends_in_an_error_and_resumes_when_one_returns() {
        let h = rh(two_devices());
        start_default(&h);
        h.world.set_console(None);
        h.world.remove("A");
        // The running segment fails, three attempts find no default, the session reports it.
        assert!(wait_until(|| state(&h) == SessionState::Error));
        let s = h.sc.status();
        assert_eq!(
            s.error.as_ref().map(|e| e.code),
            Some(ErrorCode::NoDefaultDevice)
        );
        assert!(s.recovery.is_none());
        assert_eq!(h.live.load(Ordering::SeqCst), 0, "nothing is capturing");
        assert_eq!(
            h.factory_calls.load(Ordering::SeqCst),
            1 + 3,
            "exactly three attempts"
        );
        // No fallback to the device that is still around.
        assert_eq!(h.world.opens(), ["A"]);
        // A default becomes available again: it is shown, but only an explicit Retry resumes.
        h.world.set_console(Some("B"));
        changed(&h);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(state(&h), SessionState::Error, "no automatic restart");
        assert_eq!(h.world.opens(), ["A"]);
        let r = h.sc.resume().expect("manual retry");
        assert_eq!(r.state, SessionState::Capturing);
        assert_eq!(info(&r).id, 1);
        assert_eq!(h.world.opens(), ["A", "B"]);
        h.sc.stop();
    }

    // ---- explicit endpoints ----

    #[test]
    fn an_explicit_endpoint_never_falls_back_and_returns_only_as_itself() {
        let h = rh(two_devices());
        h.sc.start(DeviceSelection::Endpoint { id: "A".into() })
            .unwrap();
        assert!(wait_until(|| capturing_on(&h, "Name A")));
        // B is the Windows default and is available, but the user chose A.
        h.world.set_console(Some("B"));
        h.world.remove("A");
        assert!(wait_until(|| state(&h) == SessionState::Error));
        let s = h.sc.status();
        assert_eq!(
            s.error.as_ref().map(|e| e.code),
            Some(ErrorCode::EndpointUnavailable)
        );
        assert_eq!(h.world.opens(), ["A"], "B was never opened");
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
        // The same device reconnects after the episode was exhausted: it is not restarted
        // by itself, the user must press Retry, which resumes the original endpoint.
        h.world.add("A");
        changed(&h);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(state(&h), SessionState::Error, "no automatic restart");
        assert_eq!(h.world.opens(), ["A"]);
        h.sc.resume().expect("manual retry");
        assert!(wait_until(|| capturing_on(&h, "Name A")));
        assert_eq!(h.world.opens(), ["A", "A"]);
        assert_eq!(info(&h.sc.status()).id, 1);
        h.sc.stop();
    }

    #[test]
    fn an_explicit_endpoint_ignores_default_role_changes() {
        let h = rh(two_devices());
        h.sc.start(DeviceSelection::Endpoint { id: "A".into() })
            .unwrap();
        assert!(wait_until(|| capturing_on(&h, "Name A")));
        h.world.set_console(Some("B"));
        h.world.set_comms(Some("B"));
        changed(&h);
        std::thread::sleep(Duration::from_millis(150));
        let s = h.sc.status();
        assert_eq!(
            (s.state, info(&s).segment, info(&s).recoveries),
            (SessionState::Capturing, 1, 0)
        );
        h.sc.stop();
    }

    #[test]
    fn a_different_device_becoming_available_is_never_adopted_by_an_explicit_selection() {
        let h = rh(World::with(&["A"], "A", "A"));
        h.sc.start(DeviceSelection::Endpoint { id: "A".into() })
            .unwrap();
        assert!(wait_until(|| capturing_on(&h, "Name A")));
        h.world.remove("A");
        assert!(wait_until(|| state(&h) == SessionState::Error));
        h.world.add("C");
        h.world.set_console(Some("C"));
        changed(&h);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(state(&h), SessionState::Error);
        assert_eq!(h.world.opens(), ["A"]);
        h.sc.stop();
    }

    #[test]
    fn an_input_endpoint_is_rejected_and_never_retried() {
        let w = two_devices();
        w.s.lock().unwrap().inputs.insert("mic".into());
        let h = rh(w);
        let err =
            h.sc.start(DeviceSelection::Endpoint { id: "mic".into() })
                .unwrap_err();
        assert_eq!(err.code, ErrorCode::InvalidEndpoint);
        assert_eq!(h.sc.status().state, SessionState::Idle);
        changed(&h);
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(
            h.factory_calls.load(Ordering::SeqCst),
            1,
            "one rejected open, no retries"
        );
        assert!(h.world.opens().is_empty());
    }

    // ---- retry policy ----

    #[test]
    fn recovery_succeeds_after_a_bounded_retry() {
        let h = rh(two_devices());
        start_default(&h);
        h.world.fail_opens(2, ErrorCode::EndpointUnavailable); // attempts 1 and 2 fail
        h.world.set_console(Some("B"));
        changed(&h);
        assert!(wait_until(|| capturing_on(&h, "Name B")));
        let s = h.sc.status();
        assert_eq!(info(&s).recoveries, 1);
        assert_eq!(
            h.factory_calls.load(Ordering::SeqCst),
            1 + 3,
            "third attempt succeeded"
        );
        assert!(
            s.error.is_none(),
            "the transient errors are cleared by success"
        );
        h.sc.stop();
    }

    /// Hardware finding (F1-06): a USB endpoint that was unplugged for about 5 s had not been
    /// retried yet because all three attempts fit in 4 s. The default schedule must reach well
    /// past the time a USB device needs to register again, and stay bounded by the deadline.
    #[test]
    fn the_default_schedule_outlasts_a_usb_reconnect_and_stays_bounded() {
        let p = RecoveryPolicy::default();
        let mut at = Duration::ZERO;
        for i in 1..p.max_attempts as usize {
            at += p.delays[i.min(p.delays.len() - 1)];
        }
        assert!(
            at >= Duration::from_secs(8),
            "last attempt starts {at:?} after the loss"
        );
        assert!(at < p.deadline, "every attempt starts before the deadline");
        assert_eq!(p.max_attempts, 3, "still a bounded number of attempts");
    }

    #[test]
    fn progress_is_visible_while_recovering_and_stop_cancels_it_for_good() {
        let policy = RecoveryPolicy {
            delays: [
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(400),
            ],
            ..fast_policy()
        };
        let h = rh_with(two_devices(), policy, LONG);
        start_default(&h);
        h.world.fail_opens(100, ErrorCode::EndpointUnavailable);
        h.world.set_console(Some("B"));
        changed(&h);
        assert!(wait_until(|| {
            let s = h.sc.status();
            s.state == SessionState::Recovering
                && s.recovery.is_some_and(|r| r.attempt >= 1)
                && s.error.is_some()
        }));
        let s = h.sc.status();
        let r = s.recovery.expect("recovery status");
        assert_eq!(
            (r.max_attempts, r.reason),
            (3, RecoveryReason::DefaultChanged)
        );
        assert_eq!(
            s.error.as_ref().map(|e| e.code),
            Some(ErrorCode::EndpointUnavailable)
        );
        // Stop wins and no attempt starts afterwards.
        let stopped = h.sc.stop();
        assert_eq!(stopped.state, SessionState::Idle);
        let calls = h.factory_calls.load(Ordering::SeqCst);
        h.world.fail_opens(0, ErrorCode::EndpointUnavailable);
        changed(&h);
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(
            h.factory_calls.load(Ordering::SeqCst),
            calls,
            "no capture resurrection"
        );
        assert_eq!(h.sc.status().state, SessionState::Idle);
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn attempts_are_exhausted_after_exactly_the_maximum_then_resume_is_the_manual_retry() {
        let h = rh(two_devices());
        start_default(&h);
        h.world.fail_opens(1000, ErrorCode::EndpointUnavailable);
        h.world.set_console(Some("B"));
        changed(&h);
        assert!(wait_until(|| state(&h) == SessionState::Error));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(
            h.factory_calls.load(Ordering::SeqCst),
            1 + 3,
            "no fourth attempt"
        );
        let s = h.sc.status();
        assert_eq!(
            s.error.as_ref().map(|e| e.code),
            Some(ErrorCode::EndpointUnavailable)
        );
        assert!(s.recovery.is_none());
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
        // The device works again; the user retries with Resume (same session, new segment).
        h.world.fail_opens(0, ErrorCode::EndpointUnavailable);
        let r = h.sc.resume().expect("manual retry");
        assert_eq!(r.state, SessionState::Capturing);
        assert_eq!(info(&r).id, 1);
        assert!(info(&r).segment >= 5);
        assert_eq!(r.output_name.as_deref(), Some("Name B"));
        h.sc.stop();
    }

    #[test]
    fn errors_that_are_not_device_related_are_never_retried() {
        for code in [
            ErrorCode::UnsupportedFormat,
            ErrorCode::StartFailed,
            ErrorCode::InvalidEndpoint,
            ErrorCode::CaptureFailed,
        ] {
            let h = rh(two_devices());
            start_default(&h);
            h.world.fail_opens(1000, code);
            h.world.set_console(Some("B"));
            changed(&h);
            assert!(wait_until(|| state(&h) == SessionState::Error), "{code:?}");
            std::thread::sleep(Duration::from_millis(150));
            let s = h.sc.status();
            assert_eq!(s.error.as_ref().map(|e| e.code), Some(code));
            assert_eq!(
                h.factory_calls.load(Ordering::SeqCst),
                2,
                "{code:?}: one attempt, never retried"
            );
            // A new notification does not retry it either.
            changed(&h);
            std::thread::sleep(Duration::from_millis(100));
            assert_eq!(h.factory_calls.load(Ordering::SeqCst), 2, "{code:?}");
            h.sc.stop();
        }
    }

    #[test]
    fn a_running_capture_that_fails_for_another_reason_is_not_recovered() {
        let h = rh(two_devices());
        start_default(&h);
        h.world.kill_running(ErrorCode::CaptureFailed);
        assert!(wait_until(|| state(&h) == SessionState::Error));
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(
            h.factory_calls.load(Ordering::SeqCst),
            1,
            "no recovery attempt"
        );
        assert_eq!(
            h.sc.status().error.map(|e| e.code),
            Some(ErrorCode::CaptureFailed)
        );
        h.sc.stop();
    }

    #[test]
    fn a_device_lost_failure_recovers_the_same_selection() {
        let h = rh(two_devices());
        start_default(&h);
        h.world.kill_running(ErrorCode::DeviceLost);
        assert!(wait_until(|| h
            .sc
            .status()
            .session
            .is_some_and(|i| i.recoveries == 1)));
        assert!(wait_until(|| capturing_on(&h, "Name A")));
        assert_eq!(h.world.opens(), ["A", "A"]);
        h.sc.stop();
    }

    #[test]
    fn a_device_that_keeps_flapping_stops_being_followed() {
        let policy = RecoveryPolicy {
            storm_limit: 2,
            ..fast_policy()
        };
        let h = rh_with(two_devices(), policy, LONG);
        start_default(&h);
        for target in ["B", "A"] {
            h.world.set_console(Some(target));
            changed(&h);
            assert!(wait_until(|| capturing_on(&h, &format!("Name {target}"))));
        }
        h.world.set_console(Some("B"));
        changed(&h);
        assert!(wait_until(|| state(&h) == SessionState::Error));
        let s = h.sc.status();
        assert_eq!(
            s.error.as_ref().map(|e| e.code),
            Some(ErrorCode::DeviceLost)
        );
        assert!(s.error.unwrap().detail.contains("keeps changing"));
        assert_eq!(info(&h.sc.status()).recoveries, 2);
        // A storm-limit failure never restarts by itself, whatever the devices do.
        let opens = h.world.opens().len();
        h.world.set_console(Some("A"));
        for _ in 0..5 {
            changed(&h);
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(state(&h), SessionState::Error);
        assert_eq!(h.world.opens().len(), opens);
        h.sc.stop();
    }

    // ---- cleanup safety ----

    #[test]
    fn incomplete_cleanup_never_lets_a_replacement_worker_start() {
        let h = rh_with(two_devices(), fast_policy(), SHORT);
        start_default(&h);
        h.world.stuck.store(true, Ordering::SeqCst); // the old worker will ignore stop
        h.world.set_console(Some("B"));
        changed(&h);
        assert!(wait_until(|| state(&h) == SessionState::Error));
        let s = h.sc.status();
        assert_eq!(s.cleanup, Cleanup::WorkerPending);
        assert_eq!(
            s.error.as_ref().map(|e| e.code),
            Some(ErrorCode::ShutdownIncomplete)
        );
        assert_eq!(
            h.factory_calls.load(Ordering::SeqCst),
            1,
            "no replacement was started"
        );
        assert_eq!(
            h.live.load(Ordering::SeqCst),
            1,
            "the old worker still owns the device"
        );
        // Releasing the driver call lets ownership be verified. The episode was over, so
        // nothing restarts by itself: the user retries.
        h.world.stuck.store(false, Ordering::SeqCst);
        assert!(wait_until(|| h.sc.status().cleanup == Cleanup::Clean));
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(state(&h), SessionState::Error);
        assert_eq!(h.factory_calls.load(Ordering::SeqCst), 1);
        h.sc.resume().expect("manual retry");
        assert!(wait_until(|| capturing_on(&h, "Name B")));
        assert_eq!(h.max_live.load(Ordering::SeqCst), 1, "never two workers");
        assert_eq!(h.world.opens(), ["A", "B"]);
        h.sc.stop();
    }

    // ---- notification handling ----

    #[test]
    fn event_bursts_are_coalesced_and_cause_no_recovery_when_nothing_changed() {
        let h = rh(two_devices());
        h.world.probe_delay_ms.store(1, Ordering::SeqCst); // like a real Core Audio read
        start_default(&h);
        for _ in 0..10_000 {
            changed(&h);
        }
        std::thread::sleep(Duration::from_millis(200));
        let s = h.sc.status();
        assert_eq!(
            (s.state, info(&s).segment, info(&s).recoveries),
            (SessionState::Capturing, 1, 0)
        );
        assert!(s.devices_revision >= 10_000, "every event is counted");
        let probes = h.world.probe_calls.load(Ordering::SeqCst);
        assert!(probes < 400, "10,000 events cost {probes} evaluations");
        // Once the burst is over nothing keeps running.
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(h.world.probe_calls.load(Ordering::SeqCst), probes);
        h.sc.stop();
    }

    #[test]
    fn out_of_order_or_reverted_changes_are_judged_by_the_current_state_only() {
        let h = rh(two_devices());
        start_default(&h);
        // The default moved to B and back to A before anyone looked; the late events find
        // nothing to do, whatever order they arrive in.
        h.world.set_console(Some("B"));
        h.world.set_console(Some("A"));
        changed(&h);
        changed(&h);
        std::thread::sleep(Duration::from_millis(150));
        let s = h.sc.status();
        assert_eq!((s.state, info(&s).segment), (SessionState::Capturing, 1));
        assert_eq!(h.world.opens(), ["A"]);
        h.sc.stop();
    }

    #[test]
    fn late_notifications_cannot_revive_an_ended_session() {
        let h = rh(two_devices());
        let first = start_default(&h);
        h.sc.stop();
        let calls = h.factory_calls.load(Ordering::SeqCst);
        h.world.set_console(Some("B"));
        for _ in 0..20 {
            changed(&h);
        }
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(h.sc.status().state, SessionState::Idle);
        assert_eq!(h.factory_calls.load(Ordering::SeqCst), calls);
        // A later explicit start is a new session and resolves the current default.
        let second = h.sc.start(DeviceSelection::SystemDefault).unwrap();
        assert_ne!(info(&second).id, info(&first).id);
        assert!(wait_until(|| capturing_on(&h, "Name B")));
        h.sc.stop();
    }

    #[test]
    fn device_changes_while_idle_update_availability_but_never_start_a_capture() {
        let h = rh(two_devices());
        let before = h.sc.status().devices_revision;
        h.world.set_console(Some("B"));
        changed(&h);
        h.world.add("C");
        changed(&h);
        std::thread::sleep(Duration::from_millis(150));
        let s = h.sc.status();
        assert_eq!(s.state, SessionState::Idle);
        assert_eq!(s.devices_revision, before + 2);
        assert_eq!(h.factory_calls.load(Ordering::SeqCst), 0);
    }

    // ---- user intent and concurrency ----

    #[test]
    fn pause_cancels_a_recovery_and_nothing_restarts_while_paused() {
        let policy = RecoveryPolicy {
            delays: [
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(400),
            ],
            ..fast_policy()
        };
        let h = rh_with(two_devices(), policy, LONG);
        start_default(&h);
        h.world.fail_opens(1000, ErrorCode::EndpointUnavailable);
        h.world.set_console(Some("B"));
        changed(&h);
        assert!(wait_until(|| state(&h) == SessionState::Recovering));
        let p = h.sc.pause().expect("pause during recovery");
        assert_eq!(p.state, SessionState::Paused);
        assert_eq!(info(&p).pauses, 1);
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
        let calls = h.factory_calls.load(Ordering::SeqCst);
        h.world.fail_opens(0, ErrorCode::EndpointUnavailable);
        changed(&h);
        std::thread::sleep(Duration::from_millis(700));
        assert_eq!(
            h.sc.status().state,
            SessionState::Paused,
            "no automatic restart while paused"
        );
        assert_eq!(h.factory_calls.load(Ordering::SeqCst), calls);
        // Resume stays an explicit action and revalidates the selection.
        let r = h.sc.resume().unwrap();
        assert_eq!(r.output_name.as_deref(), Some("Name B"));
        h.sc.stop();
    }

    #[test]
    fn a_device_change_while_paused_is_only_recorded_and_resume_re_resolves() {
        let h = rh(two_devices());
        start_default(&h);
        h.sc.pause().unwrap();
        let calls = h.factory_calls.load(Ordering::SeqCst);
        let before = h.sc.status().devices_revision;
        h.world.set_console(Some("B"));
        changed(&h);
        std::thread::sleep(Duration::from_millis(150));
        let s = h.sc.status();
        assert_eq!(s.state, SessionState::Paused);
        assert_eq!(s.devices_revision, before + 1);
        assert_eq!(
            h.factory_calls.load(Ordering::SeqCst),
            calls,
            "no audio client started"
        );
        let r = h.sc.resume().unwrap();
        assert_eq!(
            r.output_name.as_deref(),
            Some("Name B"),
            "resolved when Resume was requested"
        );
        assert_eq!(info(&r).recoveries, 0);
        h.sc.stop();
    }

    #[test]
    fn a_missing_explicit_endpoint_stays_missing_on_resume() {
        let h = rh(two_devices());
        h.sc.start(DeviceSelection::Endpoint { id: "A".into() })
            .unwrap();
        assert!(wait_until(|| capturing_on(&h, "Name A")));
        h.sc.pause().unwrap();
        h.world.remove("A");
        changed(&h);
        let err = h.sc.resume().unwrap_err();
        assert_eq!(err.code, ErrorCode::EndpointUnavailable);
        assert_eq!(state(&h), SessionState::Paused);
        assert_eq!(h.world.opens(), ["A"]);
        h.sc.stop();
    }

    #[test]
    fn a_device_change_during_startup_is_applied_once_the_start_completes() {
        let h = rh(two_devices());
        h.world.hold.store(true, Ordering::SeqCst);
        let sc = Arc::clone(&h.sc);
        let starter = std::thread::spawn(move || sc.start(DeviceSelection::SystemDefault));
        assert!(wait_until(|| state(&h) == SessionState::Starting));
        // The worker has resolved and opened A (and is held before becoming ready).
        assert!(wait_until(|| h.world.opens() == ["A"]));
        h.world.set_console(Some("B"));
        changed(&h);
        std::thread::sleep(Duration::from_millis(60));
        assert_eq!(
            state(&h),
            SessionState::Starting,
            "nothing interferes with the start"
        );
        h.world.hold.store(false, Ordering::SeqCst);
        assert_eq!(
            starter.join().unwrap().unwrap().state,
            SessionState::Capturing
        );
        assert!(wait_until(|| capturing_on(&h, "Name B")));
        assert_eq!(h.max_live.load(Ordering::SeqCst), 1);
        assert_eq!(h.world.opens(), ["A", "B"]);
        h.sc.stop();
    }

    #[test]
    fn a_device_change_during_resume_is_applied_once_the_resume_completes() {
        let h = rh(two_devices());
        start_default(&h);
        h.sc.pause().unwrap();
        h.world.hold.store(true, Ordering::SeqCst);
        let sc = Arc::clone(&h.sc);
        let resumer = std::thread::spawn(move || sc.resume());
        assert!(wait_until(|| state(&h) == SessionState::Resuming));
        h.world.set_console(Some("B"));
        changed(&h);
        h.world.hold.store(false, Ordering::SeqCst);
        assert!(resumer.join().unwrap().is_ok());
        assert!(wait_until(|| capturing_on(&h, "Name B")));
        assert_eq!(h.max_live.load(Ordering::SeqCst), 1);
        h.sc.stop();
    }

    #[test]
    fn a_device_change_during_pause_cannot_restart_the_capture() {
        for _ in 0..20 {
            let h = rh(two_devices());
            start_default(&h);
            h.world.set_console(Some("B"));
            let sc = Arc::clone(&h.sc);
            let pauser = std::thread::spawn(move || sc.pause());
            changed(&h);
            let _ = pauser.join().unwrap();
            std::thread::sleep(Duration::from_millis(80));
            // Either the pause won (paused, nothing running) or the change was handled first and
            // the pause then paused the new segment. Never both capturing and paused.
            let s = h.sc.status();
            assert!(
                matches!(
                    s.state,
                    SessionState::Paused | SessionState::Capturing | SessionState::Recovering
                ),
                "{:?}",
                s.state
            );
            if s.state == SessionState::Paused {
                assert_eq!(h.live.load(Ordering::SeqCst), 0);
            }
            assert_eq!(h.max_live.load(Ordering::SeqCst), 1);
            h.sc.stop();
            assert_eq!(h.live.load(Ordering::SeqCst), 0);
        }
    }

    #[test]
    fn stop_racing_with_a_device_change_always_ends_idle_with_nothing_left_running() {
        for i in 0..30 {
            let h = rh(two_devices());
            start_default(&h);
            h.world.set_console(Some("B"));
            changed(&h);
            let stop = h.sc.stop();
            assert_eq!(stop.state, SessionState::Idle, "iteration {i}");
            std::thread::sleep(Duration::from_millis(30));
            assert_eq!(h.sc.status().state, SessionState::Idle, "iteration {i}");
            assert_eq!(h.live.load(Ordering::SeqCst), 0, "iteration {i}");
            assert_eq!(h.max_live.load(Ordering::SeqCst), 1);
        }
    }

    #[test]
    fn duplicate_triggers_from_many_threads_never_overlap_workers() {
        let h = rh(two_devices());
        start_default(&h);
        h.world.set_console(Some("B"));
        let threads: Vec<_> = (0..6)
            .map(|_| {
                let sc = Arc::clone(&h.sc);
                std::thread::spawn(move || {
                    for _ in 0..200 {
                        sc.notify_device_change();
                        let _ = sc.status();
                    }
                })
            })
            .collect();
        for t in threads {
            t.join().unwrap();
        }
        assert!(wait_until(|| capturing_on(&h, "Name B")));
        assert_eq!(h.max_live.load(Ordering::SeqCst), 1);
        assert_eq!(h.world.opens(), ["A", "B"], "one recovery");
        h.sc.stop();
    }

    #[test]
    fn application_shutdown_during_recovery_cancels_it_and_blocks_new_attempts() {
        let policy = RecoveryPolicy {
            delays: [
                Duration::ZERO,
                Duration::from_millis(400),
                Duration::from_millis(400),
            ],
            ..fast_policy()
        };
        let h = rh_with(two_devices(), policy, LONG);
        start_default(&h);
        h.world.fail_opens(1000, ErrorCode::EndpointUnavailable);
        h.world.set_console(Some("B"));
        changed(&h);
        assert!(wait_until(|| state(&h) == SessionState::Recovering));
        let s = h.sc.shutdown();
        assert_eq!(s.session.state, SessionState::Idle);
        let calls = h.factory_calls.load(Ordering::SeqCst);
        h.world.fail_opens(0, ErrorCode::EndpointUnavailable);
        changed(&h);
        std::thread::sleep(Duration::from_millis(600));
        assert_eq!(
            h.factory_calls.load(Ordering::SeqCst),
            calls,
            "nothing restarts after exit began"
        );
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
        assert_eq!(
            h.sc.start(DeviceSelection::SystemDefault).unwrap_err().code,
            ErrorCode::InvalidState,
            "no new session once the application is closing"
        );
    }

    #[test]
    fn dropping_the_controller_stops_the_supervisor() {
        let h = rh(two_devices());
        start_default(&h);
        let live = Arc::clone(&h.live);
        let before = abandoned_workers();
        drop(h);
        assert_eq!(live.load(Ordering::SeqCst), 0);
        assert_eq!(abandoned_workers(), before, "a clean drop abandons nothing");
    }

    // ---- exhaustion policy, lost defaults, endpoint identity ----

    #[test]
    fn device_events_after_exhaustion_update_availability_but_never_restart_or_probe() {
        let h = rh(two_devices());
        start_default(&h);
        h.world.fail_opens(1000, ErrorCode::EndpointUnavailable);
        h.world.set_console(Some("B"));
        changed(&h);
        assert!(wait_until(|| state(&h) == SessionState::Error));
        std::thread::sleep(Duration::from_millis(150));
        let (factory, probes) = (
            h.factory_calls.load(Ordering::SeqCst),
            h.world.probe_calls.load(Ordering::SeqCst),
        );
        let revision = h.sc.status().devices_revision;
        // The device works again and Windows keeps reporting changes.
        h.world.fail_opens(0, ErrorCode::EndpointUnavailable);
        h.world.add("C");
        for _ in 0..200 {
            changed(&h);
        }
        std::thread::sleep(Duration::from_millis(250));
        let s = h.sc.status();
        assert_eq!(s.state, SessionState::Error, "still waiting for Retry");
        assert_eq!(
            s.devices_revision,
            revision + 200,
            "availability keeps updating"
        );
        assert_eq!(
            h.factory_calls.load(Ordering::SeqCst),
            factory,
            "no capture attempt"
        );
        assert_eq!(
            h.world.probe_calls.load(Ordering::SeqCst),
            probes,
            "no probe loop"
        );
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
        // Explicit Retry resumes the same logical session on the originally selected role.
        let r = h.sc.resume().expect("manual retry");
        assert_eq!((r.state, info(&r).id), (SessionState::Capturing, 1));
        assert_eq!(r.output_name.as_deref(), Some("Name B"));
        h.sc.stop();
    }

    #[test]
    fn a_followed_default_that_disappears_is_recovered_before_wasapi_reports_a_failure() {
        let h = rh(two_devices());
        h.world.blind.store(true, Ordering::SeqCst); // the open endpoint raises no error
        start_default(&h);
        h.world.set_console(None); // no default output left, A itself is still "active"
        changed(&h);
        assert!(wait_until(|| state(&h) == SessionState::Error));
        let s = h.sc.status();
        assert_eq!(
            s.error.as_ref().map(|e| e.code),
            Some(ErrorCode::NoDefaultDevice)
        );
        assert_eq!(
            h.live.load(Ordering::SeqCst),
            0,
            "the old segment was released"
        );
        assert_eq!(h.world.opens(), ["A"], "no fallback to another output");
        // The default returns: no automatic restart, Retry follows the role again.
        h.world.set_console(Some("B"));
        changed(&h);
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(state(&h), SessionState::Error);
        h.sc.resume().expect("manual retry");
        assert!(wait_until(|| capturing_on(&h, "Name B")));
        assert_eq!(info(&h.sc.status()).id, 1);
        h.sc.stop();
    }

    #[test]
    fn a_failed_friendly_name_read_does_not_hide_the_running_endpoint() {
        let w = World::with(&["secret-A", "secret-B"], "secret-A", "secret-A");
        {
            let mut st = w.s.lock().unwrap();
            st.unnamed.insert("secret-A".into());
            st.render.insert("secret-B".into(), "Headset".into());
        }
        let h = rh(w);
        start_default(&h);
        let s = h.sc.status();
        assert_eq!(s.state, SessionState::Capturing);
        assert_eq!(s.output_name, None, "the name is optional display metadata");
        // The identity is known privately, so a default-role change is still detected.
        h.world.set_console(Some("secret-B"));
        changed(&h);
        assert!(wait_until(|| capturing_on(&h, "Headset")));
        assert_eq!(h.world.opens(), ["secret-A", "secret-B"]);
        assert_eq!(info(&h.sc.status()).recoveries, 1);
        // No endpoint ID or ID-derived text leaks through any diagnostic field.
        let json = serde_json::to_string(&h.sc.status()).unwrap();
        assert!(!json.contains("secret-"), "{json}");
        h.sc.stop();
    }

    // ---- shutdown contract ----

    #[test]
    fn shutdown_reports_a_blocked_probe_without_waiting_for_it() {
        let h = rh(two_devices()); // shutdown_wait: 500 ms
        start_default(&h);
        h.world.probe_gate.store(true, Ordering::SeqCst);
        h.world.set_console(Some("B"));
        changed(&h);
        assert!(wait_until(
            || h.world.probe_calls.load(Ordering::SeqCst) >= 1
        ));
        let began = Instant::now();
        let report = h.sc.shutdown();
        assert!(began.elapsed() < Duration::from_secs(3), "bounded wait");
        assert_eq!(report.session.state, SessionState::Idle);
        assert_eq!(
            report.supervisor,
            ThreadCleanup::Requested,
            "requested, not confirmed"
        );
        assert!(!report.is_confirmed());
        // The native call finally returns: its stale result must not start anything.
        h.world.probe_gate.store(false, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(h.world.opens(), ["A"]);
        assert_eq!(h.live.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn shutdown_confirms_a_supervisor_whose_native_call_completes_in_time() {
        let h = rh(two_devices());
        start_default(&h);
        h.world.probe_delay_ms.store(120, Ordering::SeqCst);
        h.world.set_console(Some("B"));
        changed(&h);
        assert!(wait_until(
            || h.world.probe_calls.load(Ordering::SeqCst) >= 1
        ));
        let report = h.sc.shutdown();
        assert_eq!(report.supervisor, ThreadCleanup::Confirmed);
        assert!(report.is_confirmed());
        assert_eq!(h.world.opens(), ["A"], "the late result was discarded");
    }

    #[test]
    fn nothing_starts_once_shutdown_has_begun() {
        let h = rh(two_devices());
        start_default(&h);
        h.sc.pause().unwrap();
        h.sc.begin_shutdown();
        assert_eq!(h.sc.resume().unwrap_err().code, ErrorCode::InvalidState);
        assert_eq!(
            h.sc.start(DeviceSelection::SystemDefault).unwrap_err().code,
            ErrorCode::InvalidState
        );
        assert_eq!(state(&h), SessionState::Paused);
        assert_eq!(h.world.opens(), ["A"]);
        let report = h.sc.shutdown();
        assert!(report.is_confirmed(), "{report:?}");
    }

    #[test]
    fn begin_shutdown_stops_recovery_before_the_session_is_stopped() {
        let h = rh(two_devices());
        start_default(&h);
        h.sc.begin_shutdown();
        h.world.set_console(Some("B"));
        changed(&h);
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(h.world.opens(), ["A"], "no recovery after shutdown began");
        assert!(h.sc.shutdown().is_confirmed());
    }
}
