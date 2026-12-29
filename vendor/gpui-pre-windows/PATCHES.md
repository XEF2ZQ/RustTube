# gpui-pre-windows 0.3.12, patched

Copy of [gpui-pre-windows 0.3.12](https://crates.io/crates/gpui-pre-windows)
(Zed's `gpui_windows` crate, Apache-2.0) with one fix in `src/direct_write.rs`:
right-to-left text (Arabic, Hebrew, ...) needs visual glyph ordering.

- `DrawGlyphRun`: DirectWrite returns a right-to-left run (odd `bidiLevel`) in
  logical order. The patch reverses it before assigning its left-to-right visual
  positions. This keeps Arabic and Hebrew inside their layout bounds instead of
  placing the full run offscreen to the left.
- Tabs are placed where the layout's hit test puts them.
- `StringIndexConverter::advance_to_utf16_ix` can move backwards.
- Tests: `rtl_runs_are_laid_out_right_to_left` is new; the caret checks in
  `tabs_preserve_native_advances_and_cursor` skip right-to-left strings, since they
  assumed the old left-to-right layout.

The Windows event handler also translates native touchscreen pans into pixel scroll events. It keeps the pan attached to the control where the gesture started.

Windows with an explicit display are created on that display to keep restore sizes correct across monitors with different DPI.

The DirectX atlas keeps one emptied image texture as a spare instead of
releasing it, so a playing video (a new image every frame) reuses two textures
instead of creating and releasing one per frame.

`start_window_move` is implemented (upstream leaves it empty on Windows), so the
top bar can be dragged from its buttons and search field. It posts
`SC_MOVE | HTCAPTION` and, when that move loop ends, reports the left-button
release the loop consumed as a GPUI mouse up.

Every change is marked with "Stream Tube patch". Drop this folder and the
`[patch.crates-io]` entry in `Cargo.toml` once upstream handles bidi text and touchscreen scrolling.

Windows GPU-resident video composition (Stream Tube patch): platform.rs
exposes the compositor device, and directx_renderer.rs samples shared
D3D11 images in normal scene order through the existing polychrome sprite
shader. Keyed mutex ownership is held during drawing and released after
unbinding the texture. No video image enters the sprite atlas in this path.

Frames on demand (Stream Tube patch, `src/vsync.rs`): the `VSyncProvider` thread
sleeps until a window asks for a frame. Upstream's calls `DwmFlush` and invalidates
every window on every refresh for as long as the app runs. That woke the app a few
hundred times a second and kept the desktop compositor running at the full refresh
rate, with nothing to draw and even while minimized.

- `FrameDemand` implements `PlatformWindow::frame_waker`, `schedule_frame` and
  `defer_frame`. A request is served by the window drawing, not by asking it to, so a
  dropped `WM_PAINT` cannot freeze an animation. `draw_window` validates the window
  before it draws, because the next frame can be asked for in the meantime.
- A hidden or minimized window's request waits until the window is shown.
- After a pause the first frame is drawn at once; `DwmFlush` only paces what follows.
- Windows signals a lost D3D11 device (`RegisterDeviceRemovedEvent`), so nothing
  polls for it.
- A touchpad gesture advances only when Direct Manipulation is polled, so it asks for
  frames from the first contact until its inertia is over (`OnInteraction`, as in
  Chromium).
- Tests: `src/vsync.rs`, `a_gesture_is_polled_until_it_settles_and_no_longer`
  (ignored: it injects touch input) and the app's `src/ui/frames_test.rs` (ignored:
  it opens a window). Run the first two with `cargo test -p gpui-pre-windows --lib`.

Hover ends with the pointer: `is_pointer_elsewhere` answers whether the pointer is over
another window, from `WM_MOUSELEAVE` and, because that also comes when the pointer goes from
the title bar into the content, from the window that is really under it. See the
corresponding patch in gpui-pre.
