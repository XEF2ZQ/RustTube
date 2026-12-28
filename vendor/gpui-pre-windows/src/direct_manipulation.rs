use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use anyhow::Result;
use gpui::*;
use gpui_util::ResultExt;
use windows::Win32::{
    Foundation::*,
    Graphics::{DirectManipulation::*, Gdi::*},
    System::Com::*,
    UI::{Input::Pointer::*, WindowsAndMessaging::*},
};

use crate::*;

/// Default viewport size in pixels. The actual content size doesn't matter
/// because we're using the viewport only for gesture recognition, not for
/// visual output.
const DEFAULT_VIEWPORT_SIZE: i32 = 1000;

/// Polling goes on this long after the last sign of a touchpad gesture, for the
/// updates that settle the viewport.
const SETTLE_TIME: Duration = Duration::from_millis(300);

pub(crate) struct DirectManipulationHandler {
    manager: IDirectManipulationManager,
    update_manager: IDirectManipulationUpdateManager,
    viewport: IDirectManipulationViewport,
    _handler_cookie: u32,
    window: HWND,
    scale_factor: Rc<Cell<f32>>,
    pending_events: Rc<RefCell<Vec<PlatformInput>>>,
    /// A touchpad contact is down, or its inertia is still running.
    interacting: Rc<Cell<bool>>,
    settle_until: Cell<Instant>,
}

impl DirectManipulationHandler {
    pub fn new(window: HWND, scale_factor: f32) -> Result<Self> {
        unsafe {
            let manager: IDirectManipulationManager =
                CoCreateInstance(&DirectManipulationManager, None, CLSCTX_INPROC_SERVER)?;

            let update_manager: IDirectManipulationUpdateManager = manager.GetUpdateManager()?;

            let viewport: IDirectManipulationViewport = manager.CreateViewport(None, window)?;

            let configuration = DIRECTMANIPULATION_CONFIGURATION_INTERACTION
                | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_X
                | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_Y
                | DIRECTMANIPULATION_CONFIGURATION_TRANSLATION_INERTIA
                | DIRECTMANIPULATION_CONFIGURATION_RAILS_X
                | DIRECTMANIPULATION_CONFIGURATION_RAILS_Y
                | DIRECTMANIPULATION_CONFIGURATION_SCALING;
            viewport.ActivateConfiguration(configuration)?;

            viewport.SetViewportOptions(
                DIRECTMANIPULATION_VIEWPORT_OPTIONS_MANUALUPDATE
                    | DIRECTMANIPULATION_VIEWPORT_OPTIONS_DISABLEPIXELSNAPPING,
            )?;

            let mut rect = RECT {
                left: 0,
                top: 0,
                right: DEFAULT_VIEWPORT_SIZE,
                bottom: DEFAULT_VIEWPORT_SIZE,
            };
            viewport.SetViewportRect(&mut rect)?;

            manager.Activate(window)?;
            viewport.Enable()?;

            let scale_factor = Rc::new(Cell::new(scale_factor));
            let pending_events = Rc::new(RefCell::new(Vec::new()));

            let interacting = Rc::new(Cell::new(false));

            let event_handler: IDirectManipulationViewportEventHandler =
                DirectManipulationEventHandler::new(
                    window,
                    Rc::clone(&scale_factor),
                    Rc::clone(&pending_events),
                    Rc::clone(&interacting),
                )
                .into();

            let handler_cookie = viewport.AddEventHandler(Some(window), &event_handler)?;

            update_manager.Update(None)?;

            Ok(Self {
                manager,
                update_manager,
                viewport,
                _handler_cookie: handler_cookie,
                window,
                scale_factor,
                pending_events,
                interacting,
                settle_until: Cell::new(Instant::now()),
            })
        }
    }

    pub fn set_scale_factor(&self, scale_factor: f32) {
        self.scale_factor.set(scale_factor);
    }

    fn begin_contact(&self, pointer_id: u32) {
        unsafe { self.viewport.SetContact(pointer_id) }.log_err();
        self.settle_until.set(Instant::now() + SETTLE_TIME);
    }

    /// Returns whether a touchpad gesture may have begun, which must be polled for.
    pub fn on_pointer_hit_test(&self, wparam: WPARAM) -> bool {
        unsafe {
            let pointer_id = wparam.loword() as u32;
            let mut pointer_type = POINTER_INPUT_TYPE::default();
            if GetPointerType(pointer_id, &mut pointer_type).is_ok() && pointer_type == PT_TOUCHPAD
            {
                self.begin_contact(pointer_id);
                return true;
            }
        }
        false
    }

    /// Whether a touchpad gesture is under way, so [`Self::update`] has to be
    /// called on the next frame as well.
    pub fn is_active(&self) -> bool {
        let now = Instant::now();
        let moving = unsafe { self.viewport.GetStatus() }.is_ok_and(|status| {
            status == DIRECTMANIPULATION_RUNNING || status == DIRECTMANIPULATION_INERTIA
        });
        if self.interacting.get() || moving {
            self.settle_until.set(now + SETTLE_TIME);
        }
        now < self.settle_until.get()
    }

    pub fn update(&self) {
        unsafe {
            self.update_manager.Update(None).log_err();
        }
    }

    pub fn drain_events(&self) -> Vec<PlatformInput> {
        std::mem::take(&mut *self.pending_events.borrow_mut())
    }
}

impl Drop for DirectManipulationHandler {
    fn drop(&mut self) {
        unsafe {
            self.viewport.Stop().log_err();
            self.viewport.Abandon().log_err();
            self.manager.Deactivate(self.window).log_err();
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GestureKind {
    None,
    Scroll,
    Pinch,
}

#[windows_core::implement(
    IDirectManipulationViewportEventHandler,
    IDirectManipulationInteractionEventHandler
)]
struct DirectManipulationEventHandler {
    window: HWND,
    scale_factor: Rc<Cell<f32>>,
    gesture_kind: Cell<GestureKind>,
    last_scale: Cell<f32>,
    last_x_offset: Cell<f32>,
    last_y_offset: Cell<f32>,
    scroll_phase: Cell<TouchPhase>,
    pending_events: Rc<RefCell<Vec<PlatformInput>>>,
    interacting: Rc<Cell<bool>>,
}

impl DirectManipulationEventHandler {
    fn new(
        window: HWND,
        scale_factor: Rc<Cell<f32>>,
        pending_events: Rc<RefCell<Vec<PlatformInput>>>,
        interacting: Rc<Cell<bool>>,
    ) -> Self {
        Self {
            window,
            scale_factor,
            gesture_kind: Cell::new(GestureKind::None),
            last_scale: Cell::new(1.0),
            last_x_offset: Cell::new(0.0),
            last_y_offset: Cell::new(0.0),
            scroll_phase: Cell::new(TouchPhase::Started),
            pending_events,
            interacting,
        }
    }

    fn end_gesture(&self) {
        let position = self.mouse_position();
        let modifiers = current_modifiers();
        match self.gesture_kind.get() {
            GestureKind::Scroll => {
                self.pending_events
                    .borrow_mut()
                    .push(PlatformInput::Scroll(ScrollEvent {
                        position,
                        delta: ScrollDelta::Pixels(point(px(0.0), px(0.0))),
                        modifiers,
                        touch_phase: TouchPhase::Ended,
                        source: ScrollSource::Pointer,
                    }));
            }
            GestureKind::Pinch => {
                self.pending_events
                    .borrow_mut()
                    .push(PlatformInput::Pinch(PinchEvent {
                        position,
                        delta: 0.0,
                        modifiers,
                        phase: TouchPhase::Ended,
                    }));
            }
            GestureKind::None => {}
        }
        self.gesture_kind.set(GestureKind::None);
    }

    fn mouse_position(&self) -> Point<Pixels> {
        let scale_factor = self.scale_factor.get();
        unsafe {
            let mut point: POINT = std::mem::zeroed();
            let _ = GetCursorPos(&mut point);
            let _ = ScreenToClient(self.window, &mut point);
            logical_point(point.x as f32, point.y as f32, scale_factor)
        }
    }
}

// Queried from the viewport event handler by Direct Manipulation, which reports
// here when a contact goes down and when the last one and its inertia are over.
impl IDirectManipulationInteractionEventHandler_Impl for DirectManipulationEventHandler_Impl {
    fn OnInteraction(
        &self,
        _viewport: windows_core::Ref<'_, IDirectManipulationViewport2>,
        interaction: DIRECTMANIPULATION_INTERACTION_TYPE,
    ) -> windows_core::Result<()> {
        if interaction == DIRECTMANIPULATION_INTERACTION_BEGIN {
            self.interacting.set(true);
            // Polling starts with a frame, and goes on while `is_active`.
            unsafe { InvalidateRect(Some(self.window), None, false) }
                .ok()
                .log_err();
        } else if interaction == DIRECTMANIPULATION_INTERACTION_END {
            self.interacting.set(false);
        }
        Ok(())
    }
}

impl IDirectManipulationViewportEventHandler_Impl for DirectManipulationEventHandler_Impl {
    fn OnViewportStatusChanged(
        &self,
        viewport: windows_core::Ref<'_, IDirectManipulationViewport>,
        current: DIRECTMANIPULATION_STATUS,
        previous: DIRECTMANIPULATION_STATUS,
    ) -> windows_core::Result<()> {
        if current == previous {
            return Ok(());
        }

        // A new gesture interrupted inertia, so end the old sequence.
        if current == DIRECTMANIPULATION_RUNNING && previous == DIRECTMANIPULATION_INERTIA {
            self.end_gesture();
        }

        if current == DIRECTMANIPULATION_READY {
            self.end_gesture();

            // Reset the content transform so the viewport is ready for the next gesture.
            // ZoomToRect triggers a second RUNNING -> READY cycle, so prevent an infinite loop here.
            if self.last_scale.get() != 1.0
                || self.last_x_offset.get() != 0.0
                || self.last_y_offset.get() != 0.0
            {
                if let Some(viewport) = viewport.as_ref() {
                    unsafe {
                        viewport
                            .ZoomToRect(
                                0.0,
                                0.0,
                                DEFAULT_VIEWPORT_SIZE as f32,
                                DEFAULT_VIEWPORT_SIZE as f32,
                                false,
                            )
                            .log_err();
                    }
                }
            }

            self.last_scale.set(1.0);
            self.last_x_offset.set(0.0);
            self.last_y_offset.set(0.0);
        }

        Ok(())
    }

    fn OnViewportUpdated(
        &self,
        _viewport: windows_core::Ref<'_, IDirectManipulationViewport>,
    ) -> windows_core::Result<()> {
        Ok(())
    }

    fn OnContentUpdated(
        &self,
        _viewport: windows_core::Ref<'_, IDirectManipulationViewport>,
        content: windows_core::Ref<'_, IDirectManipulationContent>,
    ) -> windows_core::Result<()> {
        let content = content.as_ref().ok_or(E_POINTER)?;

        // Get the 6-element content transform: [scale, 0, 0, scale, tx, ty]
        let mut xform = [0.0f32; 6];
        unsafe {
            content.GetContentTransform(&mut xform)?;
        }

        let scale = xform[0];
        let scale_factor = self.scale_factor.get();
        let x_offset = xform[4] / scale_factor;
        let y_offset = xform[5] / scale_factor;

        if scale == 0.0 {
            return Ok(());
        }

        let last_scale = self.last_scale.get();
        let last_x = self.last_x_offset.get();
        let last_y = self.last_y_offset.get();

        if float_equals(scale, last_scale)
            && float_equals(x_offset, last_x)
            && float_equals(y_offset, last_y)
        {
            return Ok(());
        }

        let position = self.mouse_position();
        let modifiers = current_modifiers();

        // Direct Manipulation reports both translation and scale in every content update.
        // Translation values can shift during a pinch due to the zoom center shifting.
        // We classify each gesture as either scroll or pinch and only emit one type of event.
        // We allow Scroll -> Pinch (a pinch can start with a small pan) but not the reverse.
        if !float_equals(scale, 1.0) {
            if self.gesture_kind.get() != GestureKind::Pinch {
                self.end_gesture();
                self.gesture_kind.set(GestureKind::Pinch);
                self.pending_events
                    .borrow_mut()
                    .push(PlatformInput::Pinch(PinchEvent {
                        position,
                        delta: 0.0,
                        modifiers,
                        phase: TouchPhase::Started,
                    }));
            }
        } else if self.gesture_kind.get() == GestureKind::None {
            self.gesture_kind.set(GestureKind::Scroll);
            self.scroll_phase.set(TouchPhase::Started);
        }

        match self.gesture_kind.get() {
            GestureKind::Scroll => {
                let dx = x_offset - last_x;
                let dy = y_offset - last_y;
                let touch_phase = self.scroll_phase.get();
                self.scroll_phase.set(TouchPhase::Moved);
                self.pending_events
                    .borrow_mut()
                    .push(PlatformInput::Scroll(ScrollEvent {
                        position,
                        delta: ScrollDelta::Pixels(point(px(dx), px(dy))),
                        modifiers,
                        touch_phase,
                        source: ScrollSource::Pointer,
                    }));
            }
            GestureKind::Pinch => {
                let scale_delta = scale / last_scale;
                self.pending_events
                    .borrow_mut()
                    .push(PlatformInput::Pinch(PinchEvent {
                        position,
                        delta: scale_delta - 1.0,
                        modifiers,
                        phase: TouchPhase::Moved,
                    }));
            }
            GestureKind::None => {}
        }

        self.last_scale.set(scale);
        self.last_x_offset.set(x_offset);
        self.last_y_offset.set(y_offset);

        Ok(())
    }
}

fn float_equals(f1: f32, f2: f32) -> bool {
    const EPSILON_SCALE: f32 = 0.00001;
    (f1 - f2).abs() < EPSILON_SCALE * f1.abs().max(f2.abs()).max(EPSILON_SCALE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::{
        System::{LibraryLoader::GetModuleHandleW, Ole::OleInitialize},
        UI::Controls::*,
    };
    use windows::core::w;

    thread_local! {
        static HANDLER: RefCell<Option<Rc<DirectManipulationHandler>>> = const { RefCell::new(None) };
        static POLLING: Cell<bool> = const { Cell::new(false) };
        /// Whether the contact itself asks for a frame, or only the interaction that
        /// Direct Manipulation reports for it.
        static HIT_TEST_POLLS: Cell<bool> = const { Cell::new(true) };
    }

    unsafe extern "system" fn window_proc(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        if message == WM_POINTERDOWN {
            // What a touchpad reports with `DM_POINTERHITTEST`.
            if let Some(handler) = HANDLER.with(|handler| handler.borrow().clone()) {
                handler.begin_contact(wparam.loword() as u32);
                POLLING.set(HIT_TEST_POLLS.get());
            }
            return LRESULT(0);
        }
        if message == WM_PAINT {
            unsafe { ValidateRect(Some(window), None) }.unwrap();
            POLLING.set(true);
            return LRESULT(0);
        }
        unsafe { DefWindowProcW(window, message, wparam, lparam) }
    }

    /// Runs the window for `time` like `draw_window` does: Direct Manipulation is
    /// updated on each frame that was asked for, or on every one with `always`.
    fn run_frames(
        handler: &DirectManipulationHandler,
        time: Duration,
        always: bool,
        events: &mut Vec<PlatformInput>,
    ) -> usize {
        let end = Instant::now() + time;
        let mut updates = 0;
        while Instant::now() < end {
            let mut message = MSG::default();
            while unsafe { PeekMessageW(&mut message, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&message) };
            }
            if always || POLLING.get() {
                updates += 1;
                handler.update();
                POLLING.set(handler.is_active());
                events.append(&mut handler.drain_events());
            }
            std::thread::sleep(Duration::from_millis(4));
        }
        updates
    }

    /// Drags a finger up over the window. Returns the scrolled distance, whether the
    /// gesture was ended, and how many frames it took.
    fn drag(
        handler: &DirectManipulationHandler,
        window: HWND,
        always: bool,
    ) -> (f32, bool, usize) {
        let device = unsafe { CreateSyntheticPointerDevice(PT_TOUCH, 1, POINTER_FEEDBACK_NONE) }
            .expect("a synthetic touch device");
        let mut rect = RECT::default();
        unsafe { GetWindowRect(window, &mut rect) }.unwrap();
        let x = (rect.left + rect.right) / 2;
        let inject = |y: i32, flags: POINTER_FLAGS| {
            let mut info = POINTER_TYPE_INFO {
                r#type: PT_TOUCH,
                ..Default::default()
            };
            info.Anonymous.touchInfo = POINTER_TOUCH_INFO {
                pointerInfo: POINTER_INFO {
                    pointerType: PT_TOUCH,
                    pointerFlags: flags,
                    ptPixelLocation: POINT { x, y },
                    ..Default::default()
                },
                ..Default::default()
            };
            unsafe { InjectSyntheticPointerInput(device, &[info]) }.expect("injected touch");
        };
        let mut events = Vec::new();
        let mut frames = 0;
        let start = rect.bottom - 40;
        inject(
            start,
            POINTER_FLAG_DOWN | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
        );
        // A finger that rests first: the gesture starts later than the contact.
        for _ in 0..10 {
            frames += run_frames(handler, Duration::from_millis(50), always, &mut events);
            inject(
                start,
                POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
            );
        }
        for step in 1..=30 {
            inject(
                start - step * 6,
                POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
            );
            frames += run_frames(handler, Duration::from_millis(8), always, &mut events);
        }
        // Held still before it lifts, so that there is no inertia to compare.
        for _ in 0..10 {
            inject(
                start - 180,
                POINTER_FLAG_UPDATE | POINTER_FLAG_INRANGE | POINTER_FLAG_INCONTACT,
            );
            frames += run_frames(handler, Duration::from_millis(20), always, &mut events);
        }
        inject(start - 180, POINTER_FLAG_UP);
        frames += run_frames(handler, Duration::from_millis(1200), always, &mut events);
        unsafe { DestroySyntheticPointerDevice(device) };

        let mut distance = 0.;
        let mut ended = false;
        for event in &events {
            if let PlatformInput::Scroll(scroll) = event {
                if let ScrollDelta::Pixels(delta) = scroll.delta {
                    distance += delta.y.as_f32();
                }
                ended = scroll.touch_phase == TouchPhase::Ended;
            }
        }
        (distance, ended, frames)
    }

    /// Windows cannot inject touchpad input, so this drags a finger over a touch
    /// screen, which Direct Manipulation handles the same way from the contact on.
    // not gpui's own `test`, which `super::*` brings in
    #[::core::prelude::v1::test]
    #[ignore = "shows a window and injects touch input into it"]
    fn a_gesture_is_polled_until_it_settles_and_no_longer() {
        let window = unsafe {
            OleInitialize(None).unwrap();
            let class = w!("gpui-direct-manipulation-test");
            let instance = GetModuleHandleW(None).unwrap().into();
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(window_proc),
                hInstance: instance,
                lpszClassName: class,
                ..Default::default()
            });
            CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class,
                w!("Direct Manipulation test"),
                WS_POPUP | WS_VISIBLE,
                80,
                80,
                360,
                320,
                None,
                None,
                Some(instance),
                None,
            )
            .unwrap()
        };
        let handler = Rc::new(DirectManipulationHandler::new(window, 1.0).unwrap());
        HANDLER.set(Some(handler.clone()));
        let mut events = Vec::new();
        run_frames(&handler, Duration::from_millis(300), true, &mut events);
        // Never touch anything but the test window.
        for y in [90, 200, 390] {
            assert_eq!(unsafe { WindowFromPoint(POINT { x: 260, y }) }, window);
        }

        let (reference, reference_ended, every_frame) = drag(&handler, window, true);
        POLLING.set(false);
        assert_eq!(
            run_frames(&handler, Duration::from_millis(300), false, &mut events),
            0,
            "nothing is polled without a contact"
        );
        for hit_test_polls in [true, false] {
            HIT_TEST_POLLS.set(hit_test_polls);
            let (distance, ended, frames) = drag(&handler, window, false);
            eprintln!(
                "polled from the {}: {distance} px in {frames} frames, always polled: \
                 {reference} px in {every_frame} frames",
                if hit_test_polls { "contact" } else { "interaction" }
            );
            assert!(reference_ended && ended, "the gesture did not end");
            assert!(distance < -100., "the drag did not scroll");
            assert!((distance - reference).abs() < 8., "part of the drag was lost");
            assert!(!POLLING.get(), "polling did not stop");
            // Stopping early would leave events behind for the next gesture.
            events.clear();
            run_frames(&handler, Duration::from_millis(200), true, &mut events);
            assert!(events.is_empty(), "polling stopped before the gesture settled");
            POLLING.set(false);
        }
        HANDLER.set(None);
        unsafe { DestroyWindow(window) }.unwrap();
    }
}
