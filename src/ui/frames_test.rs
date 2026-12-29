//! Windows are drawn only when something asks for a frame (see
//! `vendor/gpui-pre-windows/src/vsync.rs`): an idle or minimized window gets none,
//! and no request is lost, which would freeze an animation.
use gpui_kit::*;
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

#[derive(Default)]
struct Log {
    frames: Cell<u32>,
    last: Cell<Option<Instant>>,
    longest_gap: Cell<Duration>,
}

impl Log {
    /// Frames drawn since the last call, and the longest wait for one, counting the
    /// time before the first and after the last.
    fn take(&self) -> (u32, Duration) {
        let now = Instant::now();
        let gap = self.last.replace(Some(now)).map_or(Duration::ZERO, |last| now - last);
        (self.frames.replace(0), self.longest_gap.replace(Duration::ZERO).max(gap))
    }
}

struct Probe {
    log: Rc<Log>,
    animate: bool,
    /// how long each frame takes to draw
    work: Duration,
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let now = Instant::now();
        if let Some(last) = self.log.last.replace(Some(now)) {
            self.log.longest_gap.set(self.log.longest_gap.get().max(now - last));
        }
        self.log.frames.set(self.log.frames.get() + 1);
        std::thread::sleep(self.work);
        if self.animate {
            window.request_animation_frame();
        }
        div().size_full().bg(black())
    }
}

/// Something to point at, which writes down what it is told.
struct Target(Rc<RefCell<Vec<bool>>>);

impl Render for Target {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let told = self.0.clone();
        div().id("target").size_full().bg(black()).on_hover(move |hovered, _, _| told.borrow_mut().push(*hovered))
    }
}

/// The window as Windows knows it.
fn native(window: &Window) -> isize {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    match HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Win32(handle)) => handle.hwnd.get(),
        _ => 0,
    }
}

/// Restores a minimized window without activating it.
fn restore(window: &Window) {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn ShowWindowAsync(hwnd: isize, command: i32) -> i32;
    }
    const SW_SHOWNOACTIVATE: i32 = 4;
    unsafe { ShowWindowAsync(native(window), SW_SHOWNOACTIVATE) };
}

/// How often the desktop is refreshed, by counting.
fn refreshes_per_second() -> f64 {
    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmFlush() -> i32;
    }
    let start = Instant::now();
    let mut refreshes = 0;
    while start.elapsed() < Duration::from_millis(500) {
        unsafe { DwmFlush() };
        refreshes += 1;
    }
    refreshes as f64 / start.elapsed().as_secs_f64()
}

/// The pointer stays where it is: a window opens there behind another one, which goes away
/// and comes back. Only in between does the pointer rest on something in the window.
#[::core::prelude::v1::test]
#[ignore = "starts native windows under the pointer"]
fn hover_needs_the_pointer_in_this_window() {
    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(point: *mut [i32; 2]) -> i32;
        fn SetProcessDpiAwarenessContext(context: isize) -> i32;
        fn CreateWindowExW(ex: u32, class: *const u16, title: *const u16, style: u32, x: i32, y: i32, w: i32, h: i32, parent: isize, menu: isize, module: isize, param: isize) -> isize;
        fn ShowWindow(hwnd: isize, command: i32) -> i32;
        fn SetWindowPos(hwnd: isize, after: isize, x: i32, y: i32, w: i32, h: i32, flags: u32) -> i32;
        fn GetDpiForSystem() -> u32;
    }
    const HIDE: i32 = 0;
    const SHOW_NOT_ACTIVE: i32 = 4;
    const ORDER_ONLY: u32 = 0x13; // neither moved, resized nor activated
    let mut at = [0; 2];
    // a plain window above all others which never takes the focus
    let cover = unsafe {
        SetProcessDpiAwarenessContext(-4);
        GetCursorPos(&mut at);
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        CreateWindowExW(0x0800_0088, class.as_ptr(), class.as_ptr(), 0x8000_0100, at[0] - 60, at[1] - 60, 120, 120, 0, 0, 0, 0)
    };
    assert_ne!(cover, 0);
    unsafe { ShowWindow(cover, SHOW_NOT_ACTIVE) };
    let result = Rc::new(RefCell::new(Err(anyhow::anyhow!("test did not finish"))));
    let finished = result.clone();
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        let told = Rc::new(RefCell::new(Vec::new()));
        let target = Target(told.clone());
        cx.spawn(async move |cx| {
            let outcome = async {
                let scale = unsafe { GetDpiForSystem() } as f32 / 96.;
                let corner = point(px(at[0] as f32 / scale - 200.), px(at[1] as f32 / scale - 150.));
                let window = cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(corner, size(px(400.), px(300.))))),
                        show: true,
                        focus: false,
                        ..Default::default()
                    },
                    |_, cx| cx.new(|_| target),
                )?;
                // right behind the plain window, and in front of whatever else is on the screen
                window.update(cx, |_, window, _| unsafe { SetWindowPos(native(window), cover, 0, 0, 0, 0, ORDER_ONLY) })?;
                let mut check = async |what: &str, expected: &[bool], cx: &mut AsyncApp| {
                    cx.background_executor().timer(Duration::from_millis(500)).await;
                    eprintln!("{what}: {:?}", told.borrow());
                    anyhow::ensure!(*told.borrow() == expected, "{what}: {:?} instead of {expected:?}", told.borrow());
                    Ok(())
                };
                check("opened behind another window", &[], cx).await?;
                unsafe { ShowWindow(cover, HIDE) };
                check("the other window is gone", &[true], cx).await?;
                unsafe { ShowWindow(cover, SHOW_NOT_ACTIVE) };
                check("the other window is back", &[true, false], cx).await?;
                unsafe { ShowWindow(cover, HIDE) };
                check("and gone again", &[true, false, true], cx).await
            }
            .await;
            unsafe { ShowWindow(cover, HIDE) };
            let _ = cx.update(|cx| {
                *finished.borrow_mut() = outcome;
                cx.quit();
            });
        })
        .detach();
    });
    result.borrow_mut().as_mut().unwrap();
}

#[::core::prelude::v1::test]
#[ignore = "starts a native window"]
fn windows_draw_on_demand_and_never_lose_a_frame() {
    let display = refreshes_per_second();
    let result = Rc::new(RefCell::new(Err(anyhow::anyhow!("test did not finish"))));
    let finished = result.clone();
    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        let log = Rc::new(Log::default());
        let view_log = log.clone();
        let mut probe = None;
        let window = cx
            .open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(point(px(-10000.), px(-10000.)), size(px(400.), px(300.))))),
                    show: true,
                    focus: false,
                    inactive_frame_interval: None,
                    low_power_frame_interval: None,
                    ..Default::default()
                },
                |_, cx| {
                    let view = cx.new(|_| Probe { log: view_log, animate: true, work: Duration::ZERO });
                    probe = Some(view.clone());
                    view
                },
            )
            .unwrap();
        let probe = probe.unwrap();
        cx.spawn(async move |cx| {
            let outcome = async {
                let wait = |ms, cx: &mut AsyncApp| cx.background_executor().timer(Duration::from_millis(ms));
                let limit = Duration::from_millis(500);
                wait(300, cx).await;

                log.take();
                wait(2000, cx).await;
                let (fast, gap) = log.take();
                eprintln!("animation: {fast} frames in 2 s at {display:.0} Hz, longest gap {gap:?}");
                anyhow::ensure!(gap < limit, "the animation stalled");
                anyhow::ensure!(fast as f64 >= display * 2. * 0.85, "the animation misses refreshes");

                // The next frame is asked for, and granted, while this one is still being drawn.
                probe.update(cx, |p, _| p.work = Duration::from_millis(60));
                wait(100, cx).await;
                log.take();
                wait(3000, cx).await;
                let (slow, gap) = log.take();
                eprintln!("slow animation: {slow} frames in 3 s, longest gap {gap:?}");
                anyhow::ensure!(slow >= 20 && gap < limit, "the slow animation stalled");

                probe.update(cx, |p, _| (p.animate, p.work) = (false, Duration::ZERO));
                wait(500, cx).await;
                log.take();
                wait(1500, cx).await;
                let (idle, _) = log.take();
                eprintln!("idle: {idle} frames in 1.5 s");
                anyhow::ensure!(idle == 0, "an idle window was drawn");

                probe.update(cx, |_, cx| cx.notify());
                wait(300, cx).await;
                let (notified, _) = log.take();
                eprintln!("one change: {notified} frames");
                anyhow::ensure!(notified == 1, "one change must draw one frame");

                window.update(cx, |_, w, _| w.minimize_window())?;
                wait(800, cx).await;
                log.take();
                for _ in 0..5 {
                    probe.update(cx, |_, cx| cx.notify());
                    wait(60, cx).await;
                }
                let (minimized, _) = log.take();
                eprintln!("minimized: {minimized} frames for 5 changes");
                anyhow::ensure!(minimized == 0, "a minimized window was drawn");

                window.update(cx, |_, w, _| restore(w))?;
                wait(800, cx).await;
                let (restored, _) = log.take();
                eprintln!("restored: {restored} frames");
                anyhow::ensure!(restored >= 1, "the restored window did not catch up");
                Ok(())
            }
            .await;
            let _ = cx.update(|cx| {
                *finished.borrow_mut() = outcome;
                cx.quit();
            });
        })
        .detach();
    });
    result.borrow_mut().as_mut().unwrap();
}
