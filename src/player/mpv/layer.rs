//! Chromium-style video layer for Windows (see docs/windows-video-layer-power-model.md).
//!
//! The video gets its own DirectComposition visual beneath the window's UI and its
//! own flip-model swap chain, which the render thread presents once per new picture.
//! The UI only cuts a transparent hole (`Window::paint_video_hole`) and is not redrawn
//! for video frames. DWM composes the two layers or, where the hardware allows,
//! scans the video out of an overlay plane.
//!
//!     window root
//!     ├── container   clip: visible part of the player
//!     │   └── position    offset: picture origin
//!     │       └── video       scale: picture size / swap chain size, content: swap chain
//!     └── UI swap chain (premultiplied alpha, hole over the picture)
use anyhow::Result;
use gpui_kit::DirectCompositionHost;
use parking_lot::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use windows::{
    Win32::Graphics::{
        Direct2D::Common::D2D_RECT_F,
        DirectComposition::{
            DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR, IDCompositionScaleTransform,
            IDCompositionVisual,
        },
        Dxgi::IDXGISwapChain1,
    },
    core::IUnknown,
};

/// Where the picture appears, in physical pixels of the window's client area.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Placement {
    /// The whole picture as `[x, y, width, height]`; it can extend past `clip`
    /// when an aspect mode crops it.
    pub image: [f32; 4],
    /// The visible part as `[x, y, width, height]`.
    pub clip: [f32; 4],
}

struct State {
    host: DirectCompositionHost,
    container: IDCompositionVisual,
    position: IDCompositionVisual,
    video: IDCompositionVisual,
    scale: IDCompositionScaleTransform,
    attached: bool,
    placement: Option<Placement>,
    /// identity (raw pointer) and size of the swap chain shown
    content: Option<(usize, (u32, u32))>,
}

pub struct VideoLayer {
    id: u64,
    state: Mutex<State>,
}

// SAFETY: DirectComposition objects are free-threaded; every call goes through
// `state`'s mutex, so the UI thread and the render thread never use them at once.
unsafe impl Send for VideoLayer {}
unsafe impl Sync for VideoLayer {}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl VideoLayer {
    pub fn new(host: DirectCompositionHost) -> Result<Self> {
        unsafe {
            let device = &host.device;
            let container = device.CreateVisual()?;
            let position = device.CreateVisual()?;
            let video = device.CreateVisual()?;
            let scale = device.CreateScaleTransform()?;
            video.SetTransform(&scale)?;
            // DirectComposition samples nearest-neighbour by default.
            video.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
            position.AddVisual(&video, true, None::<&IDCompositionVisual>)?;
            container.AddVisual(&position, true, None::<&IDCompositionVisual>)?;
            Ok(Self {
                id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
                state: Mutex::new(State {
                    host,
                    container,
                    position,
                    video,
                    scale,
                    attached: false,
                    placement: None,
                    content: None,
                }),
            })
        }
    }

    /// Unique for the life of the process, unlike the layer's address.
    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn same_host(&self, host: &DirectCompositionHost) -> bool {
        let s = self.state.lock();
        s.host.device == host.device && s.host.root == host.root
    }

    /// UI thread: show the picture at `placement`, or take the layer out of the
    /// window with `None`. Commits only when something changed.
    pub fn place(&self, placement: Option<Placement>) -> Result<()> {
        let mut s = self.state.lock();
        if s.placement == placement && s.attached == placement.is_some() {
            return Ok(());
        }
        s.placement = placement;
        unsafe {
            match placement {
                None if s.attached => {
                    s.host.root.RemoveVisual(&s.container)?;
                    s.attached = false;
                }
                None => {}
                Some(_) => {
                    if !s.attached {
                        // directly beneath the UI, above layers of other players
                        s.host.root.AddVisual(&s.container, false, &s.host.content)?;
                        s.attached = true;
                    }
                    apply(&s)?;
                }
            }
            s.host.device.Commit()?;
        }
        Ok(())
    }

    /// Render thread: show `swap_chain`, whose buffers are `size`, as the content.
    pub fn set_content(&self, swap_chain: &IDXGISwapChain1, size: (u32, u32)) -> Result<()> {
        let mut s = self.state.lock();
        let key = windows::core::Interface::as_raw(swap_chain) as usize;
        unsafe {
            if s.content.map(|(k, _)| k) != Some(key) {
                s.video.SetContent(swap_chain)?;
            }
            s.content = Some((key, size));
            apply(&s)?;
            s.host.device.Commit()?;
        }
        Ok(())
    }
}

/// Clip, origin and scale from the placement and the swap chain size.
unsafe fn apply(s: &State) -> Result<()> {
    let Some(p) = s.placement else { return Ok(()) };
    unsafe {
        s.container.SetClip2(&D2D_RECT_F {
            left: p.clip[0],
            top: p.clip[1],
            right: p.clip[0] + p.clip[2],
            bottom: p.clip[1] + p.clip[3],
        })?;
        s.position.SetOffsetX2(p.image[0])?;
        s.position.SetOffsetY2(p.image[1])?;
        if let Some((_, (w, h))) = s.content {
            s.scale.SetScaleX2(p.image[2] / w.max(1) as f32)?;
            s.scale.SetScaleY2(p.image[3] / h.max(1) as f32)?;
        }
    }
    Ok(())
}

impl Drop for VideoLayer {
    fn drop(&mut self) {
        let s = self.state.get_mut();
        unsafe {
            if s.attached {
                let _ = s.host.root.RemoveVisual(&s.container);
            }
            let _ = s.video.SetContent(None::<&IUnknown>);
            let _ = s.host.device.Commit();
        }
    }
}
