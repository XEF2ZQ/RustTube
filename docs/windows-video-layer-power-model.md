# Windows video layer: power model

This is a theoretical model, not a measurement. It explains why the first
GPU-resident path (shared texture drawn by GPUI) was no better than the
software path, and why the Chromium/Thorium presentation model is much cheaper.
The video layer in `src/player/mpv/layer.rs` implements that model.

## What Chromium (and Thorium) do

Thorium doesn't change video presentation; it uses upstream Chromium's
`ui/gl/swap_chain_presenter.cc` and `ui/gl/dc_layer_tree.cc`. The rules that
matter for power are:

1. **Video gets its own DirectComposition layer.** It is a separate visual with
   its own flip-model swap chain (`DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL`, 2 buffers,
   `DXGI_ALPHA_MODE_IGNORE`, `DXGI_SWAP_CHAIN_FLAG_FULLSCREEN_VIDEO`). When the
   page draws on top of the video, the video is an underlay: the page layer has
   a transparent hole where the video shows through.
2. **The page doesn't redraw for video frames.** A new video frame only presents
   the video swap chain. The page composites again only when the page changes.
3. **The swap chain is as small as possible.** Its size is
   `min(on-screen size, source size)`. On battery, when the video is upscaled,
   it stays at the source size and the display hardware scales it
   (`kDisableVPBLTUpscale`, `ShouldUseVideoProcessorScaling() == false`).
4. **One cheap conversion pass.** The decoded frame is written into the swap
   chain once, by `VideoProcessorBlt` (fixed-function) or a single shader pass.
5. **Present at the video rate.** Each new frame gets `Present(1, …)` on the
   video swap chain, and nothing is presented between frames.
6. **The display hardware can take over.** DWM can promote such a swap chain to
   a hardware overlay plane (MPO). The display engine then scans it out and
   scales it, so DWM does no per-frame composition for the video.

libmpv doesn't hand out decoded NV12 surfaces, so step 4 uses mpv's own
single-pass shader with the cheapest settings: bilinear, no dither, no
linear-light, 8-bit FBOs. Every other rule is implemented as Chromium does it.

## Model

For each stage, per video frame:

- `B`: bytes moved through DRAM
- `G`: time the GPU's 3D engine is busy
- `C`: CPU time
- `W`: wake-ups, meaning separate CPU or GPU bursts

Energy per frame is

    E = B·e_B + G·P_gfx + C·P_core + W·E_wake

and dynamic power is `P = E·f + P_res`. The residency term
`P_res = ΔP_pkg · min(1, k · u)` charges for lost deep package C-states.
Here `u` is the busy fraction of each frame interval, and each burst blocks
deep sleep for about `k` times its own length.

| Coefficient | Value | Basis |
|---|---|---|
| `e_B` | 0.12 nJ/byte | LPDDR5X device plus controller and fabric |
| `P_gfx` | 4 W | Radeon 890M 3D engine at mid clocks |
| `P_core` | 3 W | one Zen 5 core plus uncore while busy |
| `E_wake` | 0.4 mJ | clock ramp and idle exit per burst |
| `ΔP_pkg` | 3 W | shallow vs deep package idle |
| `k` | 3 | entry and exit latency around each burst |

The scenario is a 1080p30 source on a 2560×1600, 60 Hz panel, with the player
at about 1680×945 physical pixels on the watch page. VCN decoding (about 9 MB a
frame) and panel scanout (983 MB/s) are the same in every design, so they are
left out.

### Before: shared texture drawn by GPUI (v1)

| Stage | B (MB) | G (ms) | C (ms) | W |
|---|---|---|---|---|
| mpv default shaders: convert, 2-pass lanczos, dither, fp16 FBOs | 97 | 1.6 | 0.4 | 1 |
| Keyed-mutex hand-off between devices (2 flushes, 2 acquires) | 0 | – | 0.1 | 2 |
| `cx.notify()`: GPUI re-lays out the watch page and redraws 2560×1600 | 80 | 1.2 | 4.0 | 1 |
| DWM composes the whole window swap chain | 33 | 0.4 | 0.5 | 1 |
| **Total** | **210** | **3.2** | **5.0** | **5** |

    E = 25.2 + 12.8 + 15.0 + 2.0 = 55 mJ/frame
    30 fps: 1.65 W + P_res (u = 8.2/33.3 = 25%, blocked 75%) 2.25 W = 3.9 W
    60 fps: 3.30 W + P_res (u = 49%, blocked 100%)           3.00 W = 6.3 W

The old software path models at about 3.7 W at 30 fps. It used CPU fast-bilinear
conversion, an atlas upload, and the same UI redraw and DWM work. So v1 saved the
CPU conversion but added mpv's high-quality GPU passes and cross-device sync.
The two biggest costs, the per-frame UI redraw and the residency loss, stayed.
That matches the higher discharge you saw.

### After: Chromium model (v2, this layer)

| Stage | B (MB) | G (ms) | C (ms) | W |
|---|---|---|---|---|
| mpv single bilinear pass, NV12 → swap chain back buffer, 1680×945 | 9.5 | 0.25 | 0.30 | 1 |
| `Present(1, 0)` on the video swap chain (no keyed mutex) | 0 | – | 0.05 | 0 |
| UI redraws only for UI changes (clock ≤ 2 Hz, so 2/30 of v1's redraw) | 5.3 | 0.08 | 0.33 | 0.07 |
| DWM, composed (no MPO): dirty video rectangle only | 19 | 0.25 | 0.20 | 1 |
| **Total, composed** | **33.8** | **0.58** | **0.88** | **2.07** |
| DWM, MPO overlay: no per-frame composition | 0 | 0 | 0.10 | 1 |
| **Total, MPO** | **14.8** | **0.33** | **0.78** | **2.07** |

    Composed: E = 4.06 + 2.32 + 2.64 + 0.83 = 9.9 mJ/frame
      30 fps: 0.30 W + P_res (u = 4.4%, blocked 13%) 0.39 W = 0.69 W
      60 fps: 0.59 W + P_res (u = 8.8%, blocked 26%) 0.79 W = 1.38 W
    MPO:      E = 1.78 + 1.32 + 2.34 + 0.83 = 6.3 mJ/frame
      30 fps: 0.19 W + 0.30 W = 0.49 W

**Predicted saving against v1:** about 3.2 W at 1080p30 and about 4.9 W at
1080p60, plus about 0.2 W more when DWM promotes the video to an overlay.

### Fullscreen (video 2560×1440 on 2560×1600)

The swap chain stays at the 1920×1080 source size and DirectComposition
upscales it, following Chromium's battery rule. mpv writes 11.4 MB per frame
instead of 14.7 MB at the on-screen size. With an overlay plane the scaling is
free; without one, DWM's scaled composition is a single read of the 8.3 MB
frame.

## Measured afterwards

Each build played the same 1080p video (most likely 60 fps) with the laptop on
battery. The author read the battery discharge rate from Windows once per build
(see `docs/z5/measurements.json`).

At 60 fps the model gives these dynamic powers:

- **Software path:** 46 mJ × 60 = 2.76 W, plus 3.0 W residency loss
  (`u` = 52 %, capped), so **5.76 W**
- **v1 (shared texture):** **6.3 W**
- **v2 (video layer):** **1.38 W** composed, **0.98 W** with an overlay plane

| Difference | Model | Measured |
|---|---|---|
| v2 vs v1 | −4.9 W | −7.6 W or more (16 W or more → 8.4 W) |
| v2 vs software path | −4.4 W | −1.5 W (9.9 W → 8.4 W) |
| v1 vs software path | +0.5 W | +6.1 W or more |

The ranking is right, but the sizes are not:

- **The model priced work by bytes and busy time, not by the clock it forces.**
  mpv's default renderer runs at 60 fps with lanczos scaling, fp16 FBOs and
  dithering, and the two devices synchronize every frame. All of that seems to
  keep the 890M at much higher clocks than the byte count suggests.
- **The software path's CPU conversion is cheaper than the assumed 7 ms.** It
  is fast-bilinear swscale/zimg code, vectorized for AVX-512.

The readings also changed a second variable: the v2 build dropped Polly,
`-funroll-loops` and loop vectorization, which the other two still had.

## Checked later: the overlay plane

On 2026-12-28 the app was asked what the display really does
(`IDXGISwapChainMedia::GetFrameStatisticsMedia`, printed with `STREAMTUBE_PERF=1`):
**100 % of the pictures were scanned out of a hardware overlay plane** at 1080p60
in the watch page. So the lower estimate, 0.98 W, is the one that applies.

A probe with the same layer structure got an overlay plane in every case tried:
native size, scaled up 1.33 and 1.5 times, with the controls showing, and with
BGRA8, RGB10A2 and NV12 pictures. Two assumptions were wrong:

- `DXGI_SWAP_CHAIN_FLAG_FULLSCREEN_VIDEO` is not needed. Windows refuses it for
  `CreateSwapChainForComposition`, so the layer never had it.
- `CheckOverlaySupport` reports no overlay support for BGRA8 on this Radeon 890M.
  The desktop compositor puts BGRA8 on an overlay plane all the same.

## Where each rule lives

| Rule | Code |
|---|---|
| Own layer, underlay with a transparent hole | `VideoLayer` (`src/player/mpv/layer.rs`), `Window::paint_video_hole` (gpui-pre), erase blend in `draw_surfaces` (gpui-pre-windows) |
| Root visual with video below UI | `DirectComposition` in gpui-pre-windows |
| Flip-sequential, 2 buffers, `ALPHA_MODE_IGNORE` | `Renderer::render_layer` (`src/player/mpv/d3d11.rs`) |
| `min(on-screen, source)` size, never upscaled by mpv | `render_scale` in `src/player/view.rs` (layer mode) |
| Single cheap pass | `GPU_FAST_OPTIONS` in `src/player/mpv.rs` |
| No UI redraw per frame | `Player::handle_event` (`src/player/controller.rs`) |
| Present only new pictures, hold after seeks | render thread in `src/player/mpv.rs` |

The shared-texture path stays for previews, PiP, the Shorts page and any window
without DirectComposition. The software path stays as the last fallback.
