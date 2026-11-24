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

/// Keeps the Core Audio notification registration alive. Dropping it unregisters.
pub struct DeviceMonitor {
    stop: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl DeviceMonitor {
    /// Whether the endpoint notification callback is registered.
    pub fn is_active(&self) -> bool {
        self.active.load(Ordering::SeqCst)
    }
}

#[cfg(windows)]
impl DeviceMonitor {
    /// Starts the monitor thread. `on_change` runs on that thread (never inside a callback)
    /// at most once per coalesced burst of notifications.
    pub fn start(on_change: Arc<dyn Fn() + Send + Sync>) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let active = Arc::new(AtomicBool::new(false));
        let (s, a) = (Arc::clone(&stop), Arc::clone(&active));
        let thread = std::thread::Builder::new()
            .name("vozvi-device-monitor".into())
            .spawn(move || native::run(&s, &a, &*on_change))
            .ok();
        DeviceMonitor {
            stop,
            active,
            thread,
        }
    }
}

#[cfg(not(windows))]
impl DeviceMonitor {
    pub fn start(_on_change: Arc<dyn Fn() + Send + Sync>) -> Self {
        DeviceMonitor {
            stop: Arc::new(AtomicBool::new(false)),
            active: Arc::new(AtomicBool::new(false)),
            thread: None,
        }
    }
}

impl Drop for DeviceMonitor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            // The thread unregisters its callback and releases its COM objects before it ends.
            let _ = t.join();
        }
    }
}

#[cfg(windows)]
mod native {
    use super::*;
    use crate::audio_devices::native::{ComGuard, endpoint_id, friendly_name, resolve_device};
    use crate::loopback::resolve_error_code;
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

    pub(super) fn run(
        stop: &AtomicBool,
        active: &AtomicBool,
        on_change: &(dyn Fn() + Send + Sync),
    ) {
        let Ok(_com) = ComGuard::init() else { return };
        // Declared after `_com`, so these are released first, still inside COM.
        // SAFETY: COM is initialized on this thread; every interface below is created, used and
        // dropped on it.
        let enumerator: IMMDeviceEnumerator =
            match unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL) } {
                Ok(e) => e,
                Err(_) => return,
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
            return;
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
        let _ = unsafe { enumerator.UnregisterEndpointNotificationCallback(&client) };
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
            let id = endpoint_id(&device).map_err(|_| ErrorCode::StartFailed)?;
            let name = friendly_name(&device).unwrap_or_else(|_| id.clone());
            Ok(ResolvedOutput { id, name })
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
