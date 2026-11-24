//! Output-device change detection (F1-05).
//!
//! Native Core Audio endpoint notifications (`IMMNotificationClient`) are used as **wake-up
//! hints only**. A callback sets one atomic flag and unparks the monitor thread: it never
//! blocks, never waits on a lock, never calls back into Core Audio and never starts or stops
//! anything. Repeated notifications coalesce into that single flag, so a burst of events
//! costs one wake-up and the memory used is constant. The monitor thread then calls the
//! `on_change` hook, which only tells the session controller "something changed".
//!
//! No event data is transported. What a change means is decided by re-resolving the user's
//! selection (see `DeviceProbe`), so a stale or out-of-order notification can at worst cause
//! one harmless re-evaluation. That also means microphone notifications can never cause a
//! capture action: `OnDefaultDeviceChanged` is filtered to render endpoints, and the
//! add/remove/state callbacks (which carry no direction) only trigger a re-evaluation of the
//! render selection, which finds nothing to do.
//!
//! One mechanism only: notifications are not combined with polling of the device list.
//! (The session controller separately re-reads its own capture state; that is not device
//! polling.)

use crate::audio_devices::DeviceSelection;
use crate::loopback::{ErrorCode, ResolvedOutput};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

/// Resolves a selection to the render endpoint it would open right now, without opening it.
/// The real implementation reads Core Audio; tests use a fake device world.
pub trait DeviceProbe: Send + Sync + 'static {
    fn resolve(&self, selection: &DeviceSelection) -> Result<ResolvedOutput, ErrorCode>;
}

/// Wake-up signal for the session supervisor: coalescing, bounded and non-blocking for the
/// signaller (a short mutex around a flag; never called from a Core Audio callback).
#[derive(Default)]
pub struct Wake {
    state: Mutex<WakeState>,
    cv: Condvar,
}

#[derive(Default)]
struct WakeState {
    dirty: bool,
    closing: bool,
}

impl Wake {
    /// Marks "something may have changed". Any number of calls before the supervisor runs
    /// collapse into one pass.
    pub fn signal(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).dirty = true;
        self.cv.notify_all();
    }

    pub fn close(&self) {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).closing = true;
        self.cv.notify_all();
    }

    /// Waits until signalled, closed or `timeout` passes. Returns `false` once closed.
    pub fn wait(&self, timeout: std::time::Duration) -> bool {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !s.dirty && !s.closing {
            s = self
                .cv
                .wait_timeout_while(s, timeout, |s| !s.dirty && !s.closing)
                .unwrap_or_else(|e| e.into_inner())
                .0;
        }
        s.dirty = false;
        !s.closing
    }
}

/// How far a requested thread cleanup got. A request is not a confirmation: the owner of a
/// native resource only reports `Confirmed` once the thread that owns it has really ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThreadCleanup {
    /// The thread ended and released everything it owned.
    Confirmed,
    /// Stop was requested but the thread has not ended yet (for example a native call that has
    /// not returned). It keeps ownership of its resources and releases them when it ends; it is
    /// never force-terminated.
    Requested,
    /// The thread ended but the callback registration could not be removed, so the callback
    /// object was intentionally kept alive (leaked) because the system may still call it.
    Retained,
}

/// A thread whose end can be awaited with a bound but never forced. Dropping it detaches the
/// thread, which then keeps running (and keeps owning whatever it owns) until it finishes.
pub struct BoundedThread {
    done: Arc<(Mutex<bool>, Condvar)>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl BoundedThread {
    pub fn spawn(name: &str, body: impl FnOnce() + Send + 'static) -> Option<Self> {
        let done = Arc::new((Mutex::new(false), Condvar::new()));
        let signal = Arc::clone(&done);
        let handle = std::thread::Builder::new()
            .name(name.into())
            .spawn(move || {
                // Set on every exit path, including a panic.
                struct Ended(Arc<(Mutex<bool>, Condvar)>);
                impl Drop for Ended {
                    fn drop(&mut self) {
                        *self.0.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
                        self.0.1.notify_all();
                    }
                }
                let _ended = Ended(signal);
                body();
            })
            .ok()?;
        Some(BoundedThread {
            done,
            handle: Some(handle),
        })
    }

    pub fn unpark(&self) {
        if let Some(h) = &self.handle {
            h.thread().unpark();
        }
    }

    /// Waits up to `timeout` for the thread to end; `true` means it ended (and is joined).
    /// Called from the thread itself it never waits and reports `false`.
    pub fn wait_ended(&mut self, timeout: Duration) -> bool {
        let Some(handle) = self.handle.as_ref() else {
            return true;
        };
        if handle.thread().id() == std::thread::current().id() {
            return false;
        }
        let ended = {
            let (flag, cv) = &*self.done;
            let g = flag.lock().unwrap_or_else(|e| e.into_inner());
            *cv.wait_timeout_while(g, timeout, |ended| !*ended)
                .unwrap_or_else(|e| e.into_inner())
                .0
        };
        if ended && let Some(h) = self.handle.take() {
            let _ = h.join(); // already ended: returns immediately
        }
        ended
    }
}

/// How long dropping a monitor waits for its thread before detaching it.
const MONITOR_DROP_WAIT: Duration = Duration::from_secs(2);

/// State shared between a monitor and its thread.
#[derive(Default)]
pub struct MonitorShared {
    pub stop: AtomicBool,
    pub active: AtomicBool,
    /// Set by the thread when it ended without being able to remove its callback.
    retained: AtomicBool,
}

/// Keeps the Core Audio notification registration alive. The thread that registered the
/// callback owns it, unregisters it and releases it; the owner of this value only asks it to
/// stop and waits a bounded time.
pub struct DeviceMonitor {
    shared: Arc<MonitorShared>,
    thread: Option<BoundedThread>,
}

impl DeviceMonitor {
    /// Starts a monitor thread running `body`. `body` returns `false` when it ended without
    /// removing its callback registration (the callback object must then stay alive).
    pub fn spawn(body: impl FnOnce(&MonitorShared) -> bool + Send + 'static) -> Self {
        let shared = Arc::new(MonitorShared::default());
        let s = Arc::clone(&shared);
        let thread = BoundedThread::spawn("vozvi-device-monitor", move || {
            if !body(&s) {
                s.retained.store(true, Ordering::SeqCst);
            }
            s.active.store(false, Ordering::SeqCst);
        });
        DeviceMonitor { shared, thread }
    }

    /// Whether the endpoint notification callback is registered.
    pub fn is_active(&self) -> bool {
        self.shared.active.load(Ordering::SeqCst)
    }

    /// Asks the thread to stop without waiting. Safe to call repeatedly.
    pub fn request_stop(&self) {
        self.shared.stop.store(true, Ordering::SeqCst);
        if let Some(t) = &self.thread {
            t.unpark();
        }
    }

    /// Requests the stop and waits up to `timeout` for the thread to end.
    pub fn shutdown(&mut self, timeout: Duration) -> ThreadCleanup {
        self.request_stop();
        let ended = self.thread.as_mut().is_none_or(|t| t.wait_ended(timeout));
        if !ended {
            ThreadCleanup::Requested
        } else if self.shared.retained.load(Ordering::SeqCst) {
            ThreadCleanup::Retained
        } else {
            ThreadCleanup::Confirmed
        }
    }
}

#[cfg(windows)]
impl DeviceMonitor {
    /// Starts the monitor thread. `on_change` runs on that thread (never inside a callback)
    /// at most once per coalesced burst of notifications.
    pub fn start(on_change: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::spawn(move |shared| native::run(shared, &*on_change))
    }
}

#[cfg(not(windows))]
impl DeviceMonitor {
    pub fn start(_on_change: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self::spawn(|_| true)
    }
}

impl Drop for DeviceMonitor {
    fn drop(&mut self) {
        // Bounded: if the thread is stuck in a native call it is detached and keeps owning
        // (and later releases) its resources; nothing is released from this thread. A stop that
        // was already requested (and awaited) by the owner is not waited for a second time.
        if !self.shared.stop.load(Ordering::SeqCst) {
            let _ = self.shutdown(MONITOR_DROP_WAIT);
        }
    }
}

/// Releases `owned` only after the endpoint-notification callback was really unregistered.
/// The registration API does not manage the callback's reference count, so after a failed
/// unregister the system may still call it: the objects are then leaked on purpose. Returns
/// whether it is safe to say the callback is gone.
#[cfg_attr(not(windows), allow(dead_code))]
pub(crate) fn release_after_unregister<E, T>(unregistered: Result<(), E>, owned: T) -> bool {
    if unregistered.is_ok() {
        drop(owned);
        true
    } else {
        std::mem::forget(owned);
        false
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use crate::audio_devices::native::{ComGuard, endpoint_id, friendly_name, resolve_device};
    use crate::loopback::{identify_output, resolve_error_code};
    use std::sync::atomic::AtomicBool;
    use std::time::Duration;
    use windows::Win32::Foundation::PROPERTYKEY;
    use windows::Win32::Media::Audio::{
        DEVICE_STATE, EDataFlow, ERole, IMMDeviceEnumerator, IMMNotificationClient,
        IMMNotificationClient_Impl, MMDeviceEnumerator, eRender,
    };
    use windows::Win32::System::Com::{CLSCTX_ALL, CoCreateInstance};
    use windows::core::{PCWSTR, implement};

    /// How often the monitor thread looks at its stop flag when nothing happens.
    const IDLE_WAKE: Duration = Duration::from_millis(500);

    /// The COM callback object. Its methods only touch an atomic flag and unpark a thread.
    #[implement(IMMNotificationClient)]
    struct Callback {
        pending: Arc<AtomicBool>,
        waker: std::thread::Thread,
    }

    impl Callback {
        fn poke(&self) -> windows::core::Result<()> {
            self.pending.store(true, Ordering::SeqCst);
            self.waker.unpark();
            Ok(())
        }
    }

    // Endpoint ID arguments are never read: they are opaque and not needed.
    impl IMMNotificationClient_Impl for Callback_Impl {
        fn OnDeviceStateChanged(
            &self,
            _id: &PCWSTR,
            _state: DEVICE_STATE,
        ) -> windows::core::Result<()> {
            self.poke()
        }
        fn OnDeviceAdded(&self, _id: &PCWSTR) -> windows::core::Result<()> {
            self.poke()
        }
        fn OnDeviceRemoved(&self, _id: &PCWSTR) -> windows::core::Result<()> {
            self.poke()
        }
        fn OnDefaultDeviceChanged(
            &self,
            flow: EDataFlow,
            _role: ERole,
            _id: &PCWSTR,
        ) -> windows::core::Result<()> {
            // Capture-side defaults (microphones) never matter here.
            if flow == eRender { self.poke() } else { Ok(()) }
        }
        fn OnPropertyValueChanged(
            &self,
            _id: &PCWSTR,
            _key: &PROPERTYKEY,
        ) -> windows::core::Result<()> {
            Ok(()) // volume, names and the like: not relevant
        }
    }

    /// Runs on the monitor thread, which owns COM, the enumerator and the callback. Returns
    /// `false` when the callback could not be unregistered and was therefore kept alive.
    pub(super) fn run(shared: &MonitorShared, on_change: &(dyn Fn() + Send + Sync)) -> bool {
        let (stop, active) = (&shared.stop, &shared.active);
        let Ok(com) = ComGuard::init() else {
            return true;
        };
        // SAFETY: COM is initialized on this thread; every interface below is created, used and
        // dropped on it.
        let enumerator: IMMDeviceEnumerator =
            match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
                Ok(e) => e,
                Err(_) => return true,
            };
        let pending = Arc::new(AtomicBool::new(false));
        let client: IMMNotificationClient = Callback {
            pending: Arc::clone(&pending),
            waker: std::thread::current(),
        }
        .into();
        // The system does not AddRef the client: `client` is kept alive until after the
        // matching unregister below.
        // SAFETY: valid enumerator and client.
        if unsafe { enumerator.RegisterEndpointNotificationCallback(&client) }.is_err() {
            return true;
        }
        active.store(true, Ordering::SeqCst);
        while !stop.load(Ordering::SeqCst) {
            std::thread::park_timeout(IDLE_WAKE);
            if pending.swap(false, Ordering::SeqCst) {
                on_change();
            }
        }
        active.store(false, Ordering::SeqCst);
        // Never called from inside a callback (that could deadlock); here we are on our own thread.
        // SAFETY: same enumerator and client that were registered.
        let unregistered = unsafe { enumerator.UnregisterEndpointNotificationCallback(&client) };
        // On failure the system may still hold the callback: keep it, the enumerator and COM
        // alive instead of releasing objects that can still be called.
        release_after_unregister(unregistered, (client, enumerator, com))
    }

    /// Reads the real Core Audio state.
    pub struct SystemProbe;

    impl DeviceProbe for SystemProbe {
        fn resolve(&self, selection: &DeviceSelection) -> Result<ResolvedOutput, ErrorCode> {
            let _com = ComGuard::init().map_err(|_| ErrorCode::StartFailed)?;
            // SAFETY: COM is initialized for this call; interfaces are dropped before `_com`.
            let enumerator: IMMDeviceEnumerator =
                unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) }
                    .map_err(|_| ErrorCode::StartFailed)?;
            let device =
                resolve_device(&enumerator, selection).map_err(|e| resolve_error_code(&e))?;
            identify_output(endpoint_id(&device), friendly_name(&device)).map_err(|e| e.code)
        }
    }
}

#[cfg(windows)]
pub use native::SystemProbe;

/// Probe for builds without Core Audio: nothing ever resolves.
#[cfg(not(windows))]
pub struct SystemProbe;

#[cfg(not(windows))]
impl DeviceProbe for SystemProbe {
    fn resolve(&self, _selection: &DeviceSelection) -> Result<ResolvedOutput, ErrorCode> {
        Err(ErrorCode::UnsupportedPlatform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn many_signals_collapse_into_one_wake_up() {
        let w = Wake::default();
        for _ in 0..10_000 {
            w.signal();
        }
        assert!(w.wait(Duration::from_millis(500)), "wakes immediately");
        let began = Instant::now();
        assert!(
            w.wait(Duration::from_millis(60)),
            "the burst was consumed by one wake"
        );
        assert!(
            began.elapsed() >= Duration::from_millis(50),
            "no second pending wake"
        );
    }

    #[test]
    fn close_wakes_a_waiting_supervisor_and_reports_closed() {
        let w = Arc::new(Wake::default());
        let w2 = Arc::clone(&w);
        let t = std::thread::spawn(move || w2.wait(Duration::from_secs(10)));
        std::thread::sleep(Duration::from_millis(30));
        let began = Instant::now();
        w.close();
        assert!(!t.join().unwrap());
        assert!(began.elapsed() < Duration::from_secs(2));
        assert!(!w.wait(Duration::from_millis(1)), "stays closed");
    }

    use std::sync::atomic::AtomicUsize;

    /// Counts how many times it was dropped.
    struct Tracked(Arc<AtomicUsize>);
    impl Drop for Tracked {
        fn drop(&mut self) {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn wait_for(mut cond: impl FnMut() -> bool) -> bool {
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            if cond() {
                return true;
            }
            std::thread::sleep(Duration::from_millis(2));
        }
        false
    }

    #[test]
    fn a_cooperative_monitor_thread_is_confirmed_promptly() {
        let mut m = DeviceMonitor::spawn(|shared| {
            shared.active.store(true, Ordering::SeqCst);
            while !shared.stop.load(Ordering::SeqCst) {
                std::thread::park_timeout(Duration::from_secs(5));
            }
            true
        });
        assert!(wait_for(|| m.is_active()));
        let began = Instant::now();
        assert_eq!(m.shutdown(Duration::from_secs(2)), ThreadCleanup::Confirmed);
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "unparked, not timed out"
        );
        assert!(!m.is_active());
    }

    #[test]
    fn a_monitor_that_ignores_stop_is_only_requested_and_keeps_owning_its_resources() {
        let drops = Arc::new(AtomicUsize::new(0));
        let release = Arc::new(AtomicBool::new(false));
        let (d, r) = (Arc::clone(&drops), Arc::clone(&release));
        let mut m = DeviceMonitor::spawn(move |_| {
            let owned = Tracked(d); // stands for the COM objects of a blocked native call
            while !r.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(2));
            }
            drop(owned);
            true
        });
        let began = Instant::now();
        assert_eq!(
            m.shutdown(Duration::from_millis(60)),
            ThreadCleanup::Requested
        );
        assert!(
            began.elapsed() < Duration::from_secs(1),
            "the wait is bounded"
        );
        assert_eq!(
            drops.load(Ordering::SeqCst),
            0,
            "nothing was released from outside"
        );
        // The delayed completion arrives: ownership is released by its own thread only.
        release.store(true, Ordering::SeqCst);
        assert_eq!(m.shutdown(Duration::from_secs(2)), ThreadCleanup::Confirmed);
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_failed_unregister_keeps_the_callback_alive_and_is_reported() {
        let drops = Arc::new(AtomicUsize::new(0));
        let d = Arc::clone(&drops);
        let mut m =
            DeviceMonitor::spawn(move |_| release_after_unregister(Err::<(), ()>(()), Tracked(d)));
        assert_eq!(m.shutdown(Duration::from_secs(2)), ThreadCleanup::Retained);
        assert_eq!(
            drops.load(Ordering::SeqCst),
            0,
            "the callback object is never released"
        );
    }

    #[test]
    fn a_successful_unregister_releases_the_callback() {
        let drops = Arc::new(AtomicUsize::new(0));
        assert!(release_after_unregister(
            Ok::<(), ()>(()),
            Tracked(Arc::clone(&drops))
        ));
        assert_eq!(drops.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn dropping_a_monitor_never_waits_forever_for_a_stuck_thread() {
        let release = Arc::new(AtomicBool::new(false));
        let r = Arc::clone(&release);
        let m = DeviceMonitor::spawn(move |_| {
            while !r.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(2));
            }
            true
        });
        let t = std::thread::spawn(move || drop(m));
        // MONITOR_DROP_WAIT is two seconds: the drop returns by itself, the thread lives on.
        assert!(wait_for(|| t.is_finished()));
        release.store(true, Ordering::SeqCst);
    }

    #[test]
    fn a_panicking_thread_still_counts_as_ended() {
        let mut t = BoundedThread::spawn("test-panic", || panic!("expected test panic")).unwrap();
        assert!(t.wait_ended(Duration::from_secs(2)));
    }

    #[test]
    fn a_thread_never_waits_for_itself() {
        let slot: Arc<Mutex<Option<BoundedThread>>> = Arc::new(Mutex::new(None));
        let result = Arc::new(Mutex::new(None));
        let (s2, r2) = (Arc::clone(&slot), Arc::clone(&result));
        let t = BoundedThread::spawn("test-self", move || {
            while s2.lock().unwrap().is_none() {
                std::thread::sleep(Duration::from_millis(2));
            }
            let mut me = s2.lock().unwrap().take().unwrap();
            *r2.lock().unwrap() = Some(me.wait_ended(Duration::from_secs(5)));
        })
        .unwrap();
        *slot.lock().unwrap() = Some(t);
        assert!(wait_for(|| result.lock().unwrap().is_some()));
        assert_eq!(*result.lock().unwrap(), Some(false));
    }

    /// Real Windows: the monitor registers, stays active, and unregisters cleanly when
    /// dropped, without any device change. Ignored by default (depends on the machine).
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn real_monitor_registers_and_unregisters_cleanly() {
        let changes = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c = Arc::clone(&changes);
        let monitor = DeviceMonitor::start(Arc::new(move || {
            c.fetch_add(1, Ordering::SeqCst);
        }));
        for _ in 0..100 {
            if monitor.is_active() {
                break;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            monitor.is_active(),
            "the endpoint notification callback registered"
        );
        let began = Instant::now();
        drop(monitor);
        assert!(
            began.elapsed() < Duration::from_secs(3),
            "drop unregisters promptly"
        );
    }
}
