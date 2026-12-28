use std::{
    cell::Cell,
    sync::{
        Arc, LazyLock,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use gpui::FrameRequestSource;
use gpui_util::ResultExt;
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE, HWND},
        Graphics::{
            Direct3D11::{ID3D11Device, ID3D11Device4},
            Dwm::{DWM_TIMING_INFO, DwmFlush, DwmGetCompositionTimingInfo},
        },
        System::{
            Performance::QueryPerformanceFrequency,
            Threading::{
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, CreateEventW, CreateWaitableTimerExW,
                INFINITE, SetEvent, SetWaitableTimer, TIMER_ALL_ACCESS, WaitForMultipleObjects,
            },
        },
    },
    core::{Interface, PCWSTR},
};

static QPC_TICKS_PER_SECOND: LazyLock<u64> = LazyLock::new(|| {
    let mut frequency = 0;
    // On systems that run Windows XP or later, the function will always succeed and
    // will thus never return zero.
    unsafe { QueryPerformanceFrequency(&mut frequency).unwrap() };
    frequency as u64
});

const VSYNC_INTERVAL_THRESHOLD: Duration = Duration::from_millis(1);
const DEFAULT_VSYNC_INTERVAL: Duration = Duration::from_micros(16_666); // ~60Hz

/// After this long without a frame, the next one is drawn right away instead of
/// waiting for the compositor first: there is no cadence to keep, waiting would
/// only add latency, and `DwmFlush` makes the compositor run for nothing.
pub(crate) const IDLE_GAP: Duration = Duration::from_millis(50);

/// A window that was asked to paint and has not is asked again after this long, in
/// case the paint was dropped, as it is when the window is minimized in between.
const PAINT_RETRY: Duration = Duration::from_secs(1);

/// How often a lost device is looked for when Windows cannot signal it.
const DEVICE_POLL_INTERVAL: Duration = Duration::from_secs(1);

/// Wakes the `VSyncProvider` thread, which sleeps while no window wants a frame.
///
/// Stream Tube patch: the thread used to call `DwmFlush` and invalidate every
/// window on every refresh for as long as the app ran, minimized or not. That
/// kept the desktop compositor running at the full refresh rate as well.
pub(crate) struct VSyncSignal {
    wake: HANDLE,
    stop: AtomicBool,
    invalidate_devices: AtomicBool,
}

// SAFETY: event handles may be used from any thread.
unsafe impl Send for VSyncSignal {}
unsafe impl Sync for VSyncSignal {}

impl VSyncSignal {
    pub(crate) fn new() -> Result<Arc<Self>> {
        let wake = unsafe { CreateEventW(None, false, false, PCWSTR::null()) }
            .context("creating the vsync wake event")?;
        Ok(Arc::new(Self {
            wake,
            stop: AtomicBool::new(false),
            invalidate_devices: AtomicBool::new(false),
        }))
    }

    pub(crate) fn wake(&self) {
        unsafe { SetEvent(self.wake) }.log_err();
    }

    /// Ends the thread. Not joined: it can be sending the main thread a message.
    pub(crate) fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        self.wake();
    }

    pub(crate) fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    /// Asks the thread to recreate the DirectX devices, as resizing them has
    /// failed, causing us to have lost at least the render target.
    pub(crate) fn invalidate_devices(&self) {
        self.invalidate_devices.store(true, Ordering::Release);
        self.wake();
    }

    pub(crate) fn take_invalidate_devices(&self) -> bool {
        self.invalidate_devices.swap(false, Ordering::AcqRel)
    }
}

impl Drop for VSyncSignal {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.wake) }.log_err();
    }
}

/// Whether one window wants a frame, and from when. A request is served by the
/// window drawing ([`Self::take`]), not by asking it to.
pub(crate) struct FrameDemand {
    signal: Arc<VSyncSignal>,
    wanted: AtomicBool,
    /// Microseconds since `origin` before which the window is left alone: the frame
    /// would be throttled, or the window was just asked to paint.
    not_before: AtomicU64,
    origin: Instant,
}

impl FrameDemand {
    pub(crate) fn new(signal: Arc<VSyncSignal>) -> Self {
        Self {
            signal,
            wanted: AtomicBool::new(false),
            not_before: AtomicU64::new(0),
            origin: Instant::now(),
        }
    }

    /// Asks for one frame. Cheap when one is already on its way.
    pub(crate) fn request(&self) {
        if !self.wanted.swap(true, Ordering::AcqRel) {
            self.signal.wake();
        }
    }

    /// Asks for a frame even if one was asked for before: that request can have
    /// been made while the window was hidden, when the thread does not wait on it.
    pub(crate) fn request_again(&self) {
        self.not_before.store(0, Ordering::Release);
        self.wanted.store(true, Ordering::Release);
        self.signal.wake();
    }

    /// Has the thread look at a pending request again, if there is one.
    pub(crate) fn retry(&self) {
        if self.wanted.load(Ordering::Acquire) {
            self.request_again();
        }
    }

    /// The next frame would be throttled until `delay` has passed.
    pub(crate) fn defer(&self, delay: Duration) {
        let at = (self.origin.elapsed() + delay).as_micros() as u64;
        self.not_before.store(at, Ordering::Release);
    }

    /// The window is about to be asked to paint. The request stays pending until it
    /// does.
    pub(crate) fn asked(&self) {
        self.defer(PAINT_RETRY);
    }

    /// How long until the wanted frame is due, or `None` when none is wanted.
    pub(crate) fn due_in(&self) -> Option<Duration> {
        self.wanted.load(Ordering::Acquire).then(|| {
            Duration::from_micros(self.not_before.load(Ordering::Acquire))
                .saturating_sub(self.origin.elapsed())
        })
    }

    /// The window is drawing: requests from now on are for the next frame. Call this
    /// after validating the window, so that a paint asked for in between survives.
    pub(crate) fn take(&self) {
        self.wanted.store(false, Ordering::Release);
        self.not_before.store(0, Ordering::Release);
    }
}

/// Has Windows set the wake event when the DirectX device is lost, so that an
/// idle app does not have to poll for it.
pub(crate) struct DeviceRemovedWatch {
    registration: Option<(ID3D11Device4, u32)>,
}

impl DeviceRemovedWatch {
    pub(crate) fn new(device: &ID3D11Device, signal: &VSyncSignal) -> Self {
        let registration = device
            .cast::<ID3D11Device4>()
            .and_then(|device| {
                let cookie = unsafe { device.RegisterDeviceRemovedEvent(signal.wake) }?;
                Ok((device, cookie))
            })
            .log_err();
        Self { registration }
    }

    fn poll_interval(&self) -> Option<Duration> {
        self.registration.is_none().then_some(DEVICE_POLL_INTERVAL)
    }
}

impl Drop for DeviceRemovedWatch {
    fn drop(&mut self) {
        if let Some((device, cookie)) = self.registration.take() {
            unsafe { device.UnregisterDeviceRemoved(cookie) };
        }
    }
}

/// Lets the `VSyncProvider` thread sleep until it is woken or a frame is due.
pub(crate) struct FrameWaiter {
    signal: Arc<VSyncSignal>,
    /// For waits of a few frames: ordinary timeouts are rounded to the 15.6 ms
    /// system tick, which is fine, and cheaper, for longer ones.
    timer: Option<HANDLE>,
}

impl FrameWaiter {
    pub(crate) fn new(signal: Arc<VSyncSignal>) -> Self {
        let timer = unsafe {
            CreateWaitableTimerExW(
                None,
                PCWSTR::null(),
                CREATE_WAITABLE_TIMER_HIGH_RESOLUTION,
                TIMER_ALL_ACCESS.0,
            )
        }
        .log_err();
        Self { signal, timer }
    }

    /// Sleeps until woken, or until `due` has passed.
    pub(crate) fn wait(&self, due: Option<Duration>, watch: &DeviceRemovedWatch) {
        let mut timeout = watch
            .poll_interval()
            .map_or(INFINITE, |interval| interval.as_millis() as u32);
        let mut handles = [self.signal.wake; 2];
        let mut count = 1;
        if let Some(due) = due {
            // Negative: relative, in 100 ns ticks.
            let ticks = -((due.as_nanos() / 100).clamp(1, i64::MAX as u128) as i64);
            let short = due < Duration::from_millis(100);
            let armed = self.timer.filter(|&timer| {
                short && unsafe { SetWaitableTimer(timer, &ticks, 0, None, None, false) }.is_ok()
            });
            if let Some(timer) = armed {
                handles[1] = timer;
                count = 2;
            } else {
                timeout = timeout.min(due.as_millis().max(1) as u32);
            }
        }
        unsafe { WaitForMultipleObjects(&handles[..count], false, timeout) };
    }
}

impl Drop for FrameWaiter {
    fn drop(&mut self) {
        if let Some(timer) = self.timer.take() {
            unsafe { CloseHandle(timer) }.log_err();
        }
    }
}

pub(crate) struct VSyncProvider {
    interval: Cell<Duration>,
    f: Box<dyn Fn() -> bool>,
}

impl VSyncProvider {
    pub(crate) fn new() -> Self {
        let interval = get_dwm_interval()
            .context("Failed to get DWM interval")
            .log_err()
            .unwrap_or(DEFAULT_VSYNC_INTERVAL);
        let f = Box::new(|| unsafe { DwmFlush().is_ok() });
        Self {
            interval: Cell::new(interval),
            f,
        }
    }

    /// How early to be ready for a frame that is due, so that the wait for vsync
    /// ends on it and not one refresh later.
    pub(crate) fn lead(&self) -> Duration {
        self.interval.get() * 3 / 4
    }

    /// Waits for the refresh that follows the frame asked for at `last_frame`.
    pub(crate) fn wait_for_vsync(&self, last_frame: Instant) -> FrameRequestSource {
        // DwmFlush and DCompositionWaitForCompositorClock returns very early
        // instead of waiting until vblank when the monitor goes to sleep or is
        // unplugged (nothing to present due to desktop occlusion). The wait begins
        // whenever a frame is asked for, so a short one is normal; a frame long
        // before it is due is not, and gets the rest of its time from Sleep().
        let in_time = |interval: Duration| last_frame.elapsed() >= interval / 2;
        let wait_succeeded = (self.f)();
        if wait_succeeded && in_time(self.interval.get()) {
            return FrameRequestSource::NativeCallback;
        }
        // Laptops change the refresh rate with the power source.
        if let Some(interval) = get_dwm_interval().log_err() {
            self.interval.set(interval);
        }
        if wait_succeeded && in_time(self.interval.get()) {
            return FrameRequestSource::NativeCallback;
        }
        log::trace!("VSyncProvider::wait_for_vsync() took less time than expected");
        std::thread::sleep(self.interval.get().saturating_sub(last_frame.elapsed()));
        FrameRequestSource::LocalSchedule
    }
}

fn get_dwm_interval() -> Result<Duration> {
    let mut timing_info = DWM_TIMING_INFO {
        cbSize: std::mem::size_of::<DWM_TIMING_INFO>() as u32,
        ..Default::default()
    };
    unsafe { DwmGetCompositionTimingInfo(HWND::default(), &mut timing_info) }?;
    let interval = retrieve_duration(timing_info.qpcRefreshPeriod, *QPC_TICKS_PER_SECOND);
    // Check for interval values that are impossibly low. A 29 microsecond
    // interval was seen (from a qpcRefreshPeriod of 60).
    if interval < VSYNC_INTERVAL_THRESHOLD {
        Ok(retrieve_duration(
            timing_info.rateRefresh.uiDenominator as u64,
            timing_info.rateRefresh.uiNumerator as u64,
        ))
    } else {
        Ok(interval)
    }
}

#[inline]
fn retrieve_duration(counts: u64, ticks_per_second: u64) -> Duration {
    let ticks_per_microsecond = ticks_per_second / 1_000_000;
    Duration::from_micros(counts / ticks_per_microsecond)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wakes(signal: &VSyncSignal) -> bool {
        use windows::Win32::{Foundation::WAIT_OBJECT_0, System::Threading::WaitForSingleObject};
        unsafe { WaitForSingleObject(signal.wake, 0) == WAIT_OBJECT_0 }
    }

    #[test]
    fn a_frame_request_wakes_the_thread_once() {
        let signal = VSyncSignal::new().unwrap();
        let demand = FrameDemand::new(signal.clone());
        assert_eq!(demand.due_in(), None);
        assert!(!wakes(&signal), "an idle window must not wake the thread");

        demand.request();
        demand.request();
        assert_eq!(demand.due_in(), Some(Duration::ZERO));
        assert!(wakes(&signal));
        assert!(!wakes(&signal), "one wake covers a pending request");

        demand.take();
        assert_eq!(demand.due_in(), None);
        demand.request();
        assert!(wakes(&signal), "a served window can ask again");
    }

    #[test]
    fn a_request_made_while_hidden_is_served_once_shown() {
        let signal = VSyncSignal::new().unwrap();
        let demand = FrameDemand::new(signal.clone());
        demand.request();
        assert!(wakes(&signal));
        // The thread leaves a hidden window's request pending and goes to sleep.
        demand.request();
        assert!(!wakes(&signal), "a hidden window must not keep the thread awake");
        demand.request_again();
        assert!(wakes(&signal));
        assert_eq!(demand.due_in(), Some(Duration::ZERO));
    }

    #[test]
    fn a_request_is_pending_until_the_window_draws() {
        let signal = VSyncSignal::new().unwrap();
        let demand = FrameDemand::new(signal.clone());
        demand.retry();
        assert!(!wakes(&signal), "nothing to retry");

        demand.request();
        assert!(wakes(&signal));
        demand.asked();
        let due = demand.due_in().expect("not drawn yet");
        assert!(due > PAINT_RETRY / 2 && due <= PAINT_RETRY, "{due:?}");
        demand.retry();
        assert!(wakes(&signal));
        assert_eq!(demand.due_in(), Some(Duration::ZERO));

        demand.asked();
        demand.take();
        assert_eq!(demand.due_in(), None);
        // asked for while drawing: the next frame is due at once
        demand.request();
        assert!(wakes(&signal));
        assert_eq!(demand.due_in(), Some(Duration::ZERO));
    }

    #[test]
    fn a_throttled_frame_is_due_later() {
        let signal = VSyncSignal::new().unwrap();
        let demand = FrameDemand::new(signal);
        demand.defer(Duration::from_secs(60));
        demand.request();
        assert!(demand.due_in().unwrap() > Duration::from_secs(50));
        demand.take();
        demand.request();
        assert_eq!(demand.due_in(), Some(Duration::ZERO));
    }

    #[test]
    fn waiting_ends_when_a_frame_is_due() {
        let signal = VSyncSignal::new().unwrap();
        let waiter = FrameWaiter::new(signal.clone());
        let watch = DeviceRemovedWatch { registration: None };
        let start = Instant::now();
        waiter.wait(Some(Duration::from_millis(20)), &watch);
        let elapsed = start.elapsed();
        assert!(elapsed >= Duration::from_millis(15), "{elapsed:?}");
        assert!(elapsed < DEVICE_POLL_INTERVAL, "{elapsed:?}");

        signal.wake();
        let start = Instant::now();
        waiter.wait(None, &watch);
        assert!(start.elapsed() < DEVICE_POLL_INTERVAL);
    }

    #[test]
    fn successful_compositor_wait_reports_native_callback() {
        let provider = VSyncProvider {
            interval: Cell::new(Duration::ZERO),
            f: Box::new(|| {
                std::thread::sleep(VSYNC_INTERVAL_THRESHOLD * 2);
                true
            }),
        };

        assert_eq!(
            provider.wait_for_vsync(Instant::now()),
            FrameRequestSource::NativeCallback
        );
    }

    #[test]
    fn a_short_wait_is_a_frame_when_one_is_due() {
        let provider = VSyncProvider {
            interval: Cell::new(Duration::from_millis(200)),
            f: Box::new(|| true),
        };
        // Asked for just before the refresh: no extra sleep, or every other frame
        // of an animation would be lost.
        let start = Instant::now();
        assert_eq!(
            provider.wait_for_vsync(start - Duration::from_millis(190)),
            FrameRequestSource::NativeCallback
        );
        assert!(start.elapsed() < Duration::from_millis(50));

        // The monitor sleeps and the wait returns at once: keep to the refresh rate.
        let start = Instant::now();
        assert_eq!(
            provider.wait_for_vsync(start),
            FrameRequestSource::LocalSchedule
        );
        assert!(start.elapsed() >= provider.interval.get() / 2);
        assert!(provider.interval.get() < Duration::from_millis(100), "read again");
    }

    #[test]
    fn failed_compositor_wait_reports_local_schedule_even_after_threshold() {
        let provider = VSyncProvider {
            interval: Cell::new(Duration::ZERO),
            f: Box::new(|| {
                std::thread::sleep(VSYNC_INTERVAL_THRESHOLD * 2);
                false
            }),
        };

        assert_eq!(
            provider.wait_for_vsync(Instant::now()),
            FrameRequestSource::LocalSchedule
        );
    }
}
