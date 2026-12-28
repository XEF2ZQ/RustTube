<div align="center">

<img src="docs/z5/charts/0-hero.svg" alt="RustTube Z5: Chromium's DirectComposition video layer in Rust, built for AMD Zen 5" width="100%">

<br>

![Rust](https://img.shields.io/badge/Rust-1.100.0%20·%20gnullvm-B7410E?logo=rust&logoColor=white)
![Target](https://img.shields.io/badge/target--cpu-znver5-ED1C24?logo=amd&logoColor=white)
![LTO](https://img.shields.io/badge/ThinLTO-opt--level%203%20·%20CGU%208-6E40C9)
![LLVM](https://img.shields.io/badge/clang%20%2B%20lld-23.0-262D3A?logo=llvm)
![Video](https://img.shields.io/badge/video-DirectComposition%20layer%20·%20d3d11va-1E7B34)
![libmpv](https://img.shields.io/badge/libmpv-0.42.0-690F7A)
![Platform](https://img.shields.io/badge/Windows%2011-x64-0078D4?logo=windows)
[![License](https://img.shields.io/badge/license-MIT-555555)](LICENSE)

**A fork of [RustTube](https://github.com/amitskr/RustTube) that shows YouTube video the way Chromium does on Windows,<br>built for one CPU, and measured on its battery.**

</div>

---

## ⚡ In 30 seconds

| Question | Answer |
|---|---|
| **What** | [RustTube 1.4.0](https://github.com/amitskr/RustTube), a native YouTube client in Rust, with **Chromium's video presentation model** rebuilt in Rust: the video gets **its own DirectComposition layer** and swap chain, and the app's UI is **no longer redrawn for every video frame** |
| **How much power?** | **8.4 W** while playing a 1080p60 video, against **9.9 W** for the original RustTube built with the same toolchain (**−15 %**) and **16 W or more** for my first GPU version (**−48 %**) |
| **Battery life** | **≈ 8.9 h** of 1080p60 playback on a full 74.7 Wh charge, up from **≈ 7.5 h** (an estimate: capacity ÷ discharge) |
| **Doing nothing** | **Costs nothing**: an idle or minimized window went from **about 1,800 processor wake-ups a second to 0–1**; music in the background needs **79 % less** processor time ([details](#-frames-on-demand-no-work-when-nothing-changes)) |
| **Built for** | **AMD Ryzen AI 9 HX 370** (Zen 5 + Zen 5c) with **Radeon 890M**: `-C target-cpu=znver5`, ThinLTO, clang and lld 23, **without** Polly, `-funroll-loops` or loop vectorization |
| **The readings** | **True battery discharge rates**: the laptop ran **on battery**, one reading per build, same video. A logged 5-minute battery run of this fork averaged **8.74 W** at 60 Hz ([details](#-battery-run-with-logging)). The power model was written **before** the readings and was **right about direction but wrong about size** ([details](#-the-power-model-against-reality)) |

---

## 🥊 The three builds

| Colour in charts | Build | Video path | Discharge at 1080p60 |
|:---:|---|---|---|
| 🟥 | **RustTube Z5** *(this fork, [`f1cb2d7`](https://github.com/XEF2ZQ/RustTube/commit/f1cb2d7))* | decoder → **own DirectComposition layer** → screen | **8.4 W** |
| 🟦 | **RustTube 1.4.0, original** *(upstream [`e8d2003`](https://github.com/XEF2ZQ/RustTube/commit/e8d2003), same toolchain)* | decoder → copy to RAM → **CPU converts** → upload → GPUI redraws the window | **9.9 W** |
| ⬛ | **First GPU fork** *([`da6e785`](https://github.com/XEF2ZQ/RustTube/commit/da6e785), [PR #8](https://github.com/amitskr/RustTube/pull/8))* | decoder → GPU texture → **GPUI redraws the whole window every frame** | **16 W or more** |

> 🟥 and 🟦 run the same app with the same compiler setup; only the video path and the loop-optimisation flags differ ([see below](#-exact-compiler-flags)). ⬛ is the lesson: **keeping frames on the GPU is not enough** if every frame still redraws the whole window.

---

## 🏁 Results

<p align="center"><img src="docs/z5/charts/1-runtime.svg" width="100%" alt="Estimated playback time on a full battery for the three builds"></p>
<p align="center"><img src="docs/z5/charts/2-discharge.svg" width="100%" alt="Battery discharge while playing 1080p60 for the three builds"></p>

<details>
<summary><b>More charts:</b> modelled memory traffic and CPU / GPU time per video frame</summary>
<br>
<p align="center"><img src="docs/z5/charts/4-memory-per-frame.svg" width="100%" alt="Modelled DRAM traffic per video frame"></p>
<p align="center"><img src="docs/z5/charts/5-busy-per-frame.svg" width="100%" alt="Modelled CPU and GPU busy time per video frame"></p>
</details>

**How to read the charts:**
- The **dashed line** is the original RustTube.
- The **red bar** is this fork. Its marker compares it with the original.
- Charts 1 and 2 are **readings**: battery discharge rates with the laptop **on battery**. Charts 4 and 5 are **estimates** from the power model, not hardware counters.
- The display, power mode and GPU state of a battery run were logged by script: see [Battery run with logging](#-battery-run-with-logging).
- The video was **"The F-35 Is absolutely Ridiculous"** (War Thunder gameplay, 1080p, most likely 60 fps), played full width in the watch page on battery. Raw numbers: [`docs/z5/measurements.json`](docs/z5/measurements.json).

### What changed, and what didn't

| 🟢 **Less work per video frame** | 🔴 **Costs that stay** | ⚪ **Unchanged** |
|---|---|---|
| The UI is **not redrawn** for video frames (before: whole watch page laid out and drawn, 60 times a second) | The **video decoder** (AMD VCN) still decodes every frame | Every feature: captions, ambient glow, aspect crop, seek, fullscreen, mini player |
| **One** bilinear GPU pass per frame instead of mpv's multi-pass high-quality scaling | The **display panel** and its backlight (the biggest single consumer) | **PiP, the Shorts page and hover previews** keep the previous image path |
| **No hand-off between two GPU devices** (no keyed mutex, no forced flushes) | Network, audio, Wi-Fi | **macOS and Linux**: no change at all |
| The video picture is never larger than its size on screen | | **Software fallback** if the GPU path fails |

---

## 🎬 How the video layer works

Think of the window as **two transparent sheets stacked on top of each other**, which Windows' compositor (DWM) lays over the desktop:

```
 BEFORE (both earlier builds)                  AFTER (this fork, Chromium's model)
 ─────────────────────────────                 ───────────────────────────────────
 new video frame                                new video frame
   └─► GPUI rebuilds the whole watch page         └─► mpv draws it straight into the
       (layout, text, thumbnails, controls)           VIDEO LAYER's swap chain, once
   └─► GPUI redraws the 2560×1600 window           └─► Present()  ── done
   └─► DWM composites the whole window
                                                ┌──────────────── window ─────────────────┐
 60 times a second, even when nothing           │  UI layer (GPUI)   ┌── hole ──┐          │
 but the video moved.                           │  redrawn only when │ (transp.)│          │
                                                │  the UI changes    └──────────┘          │
                                                │  video layer  ─────► shows through hole  │
                                                └──────────────────────────────────────────┘
```

**Step by step, in the order the code runs:**

1. **The player view asks for a layer.** `src/player/view.rs` gets the window's DirectComposition tree from GPUI and passes the player's on-screen rectangle to `Mpv::set_layer`.
2. **The layer is a visual below the UI.** [`src/player/mpv/layer.rs`](src/player/mpv/layer.rs) puts a **container visual** under GPUI's UI visual. The container clips to the player, an offset visual positions the picture, and a scale transform stretches the swap chain to its size on screen.
3. **The swap chain uses Chromium's settings.** [`src/player/mpv/d3d11.rs`](src/player/mpv/d3d11.rs) (`render_layer`) creates a BGRA swap chain with `FLIP_SEQUENTIAL`, **2 buffers** and `ALPHA_MODE_IGNORE`. Windows moves it to a **hardware overlay plane**: the display reads the picture straight from memory, and the desktop compositor doesn't have to draw it (**100 % of the pictures**, [checked in the app](docs/windows-video-layer-power-model.md#checked-later-the-overlay-plane)).
4. **mpv draws straight into the swap chain.** The hardware decoder (`d3d11va`) feeds mpv's renderer, which writes the frame into the swap chain's back buffer in **one bilinear pass** (`GPU_FAST_OPTIONS` in [`src/player/mpv.rs`](src/player/mpv.rs)). Then `Present(1, 0)`. The UI thread is **not woken** unless the picture first appears, changes size, or an analysis sample is due.
5. **The UI cuts a hole.** GPUI's window swap chain uses premultiplied alpha. `Window::paint_video_hole` (patched GPUI) draws the player rectangle with an **erase blend**, `destination × (1 − coverage)`, so those pixels become transparent and the video layer shows through. Controls, captions and menus painted later cover it as usual.
6. **Seeks don't flash.** After a seek, mpv may re-render the old picture. `set_hold_picture` keeps that re-render off the screen until the new picture arrives.

**Why this saves power:**
- The expensive part was never moving pixels. It was **redrawing the whole application 60 times a second**.
- Each redraw is CPU work (layout, text, building the scene) plus a full-window GPU pass.
- Together they kept the processor from reaching its **deep sleep states** between frames.
- Now a frame costs one small GPU pass and one present, and the chip sleeps for most of each 16.7 ms frame.

Full design notes: [`docs/windows-video-layer-power-model.md`](docs/windows-video-layer-power-model.md) (the model) and [`docs/windows-gpu-playback.md`](docs/windows-gpu-playback.md) (the GPU path and its fallbacks).

---

## 🧮 The power model against reality

Before anyone measured, I wrote a power model of each video path ([`docs/windows-video-layer-power-model.md`](docs/windows-video-layer-power-model.md)). For every stage it adds up four costs per frame: **memory traffic, GPU busy time, CPU busy time and wake-ups**. It also adds a penalty for the time those bursts keep the chip out of deep sleep.

<p align="center"><img src="docs/z5/charts/3-model-vs-measured.svg" width="100%" alt="Power model prediction against the measured readings"></p>

| | 🔮 **Model** (60 fps) | 📏 **Measured** |
|---|---|---|
| **Layer vs first GPU fork** | −4.9 W | **−7.6 W** or more |
| **Layer vs original** | −4.4 W | **−1.5 W** |
| **First GPU fork vs original** | +0.5 W | **+6.1 W** or more |

**What the model got right:** the ranking. The layer is cheapest and the first GPU fork the most expensive. The reason is right too: per-frame UI redraws dominate.

**What it got wrong (hypotheses, not measured):**
- **It underrated mpv's default GPU renderer.** The first GPU fork ran mpv's high-quality settings: lanczos scaling, 16-bit intermediate buffers, dithering. At 60 fps that keeps the Radeon 890M's 3D engine at high clocks, and on top of that the two GPU devices waited on each other every frame. The model priced this work by bytes moved, not by the clock and voltage it forces.
- **It overrated the original software path.** The original converts frames on the CPU with fast bilinear code that the compiler vectorizes for AVX-512. That is cheaper than the 7 ms per frame I assumed, so the original had less to lose.

---

## 🔋 Battery run with logging

To record the conditions, the same video was played again on the installed RustTube Z5 build **with the laptop on battery**. A script logged the battery and system state every 5 s for about 5 minutes, starting 30 s after unplugging. Raw samples: [`docs/z5/battery-run.json`](docs/z5/battery-run.json).

| Measured on battery | Value |
|---|---|
| **Average discharge** (55,516 → 54,799 mWh in 295 s) | **8.74 W** |
| **Windows discharge rate** (57 readings, all on battery) | median **8.6 W**, range 8.4 – 9.9 W |
| **Display** | **60 Hz**, brightness **30 %** |
| **Power settings** | Balanced plan, power mode **Best power efficiency** |
| **RustTube CPU time** | **0.26 cores** (25.6 % of one of 24 threads) |
| **Radeon 890M engines used by RustTube** | video decoder **≈ 18 %** · 3D **≈ 3.7 %** |
| **Playback on a full charge** | **≈ 8.5 h** (74.68 Wh ÷ 8.74 W) |

**Reading the result:**
- It **agrees with the 8.4 W reading** above.
- RustTube's own 3D work, mostly mpv's single bilinear pass per frame, keeps the GPU's 3D engine busy **under 4 % of the time** at 60 fps.
- The hardware video decoder does most of the GPU work.

---

## 😴 Frames on demand: no work when nothing changes

**How it was found:** the desktop compositor (`dwm.exe`, the part of Windows that puts all windows together) was busy for about **50 ms of every second**, because of a RustTube window that was **minimized**.

**The cause** is in GPUI's Windows code, so the original RustTube has it too. A thread asked every window to redraw on **every screen refresh**, for as long as the app was open:

```
 BEFORE                                          NOW
 ──────                                          ───
 repeat forever:                                 repeat forever:
   wait for the next screen refresh                sleep until a window asks for a frame
   ask EVERY window to redraw                      wait for the next screen refresh
                                                   ask THAT window to redraw
 240 Hz screen = 240 rounds a second,
 with nothing to draw, even while minimized      nothing to draw = no rounds at all
```

<p align="center"><img src="docs/z5/charts/6-wakeups.svg" width="100%" alt="Processor wake-ups per second before and after frames on demand"></p>
<p align="center"><img src="docs/z5/charts/7-cpu-time.svg" width="100%" alt="Processor time per second before and after frames on demand"></p>

| | Wake-ups per second | Processor time per second |
|---|---|---|
| **Idle, window open** | 1,712 → **1** | 37.1 → **0.1 ms** |
| **Idle, minimized** | 1,873 → **0** | 34.6 → **0.0 ms** |
| **Audio only, window open** | 1,938 → **311** | 64.0 → **16.8 ms** |
| **Audio only, minimized** | 2,031 → **268** | 53.0 → **11.3 ms** |
| **1080p60 video** | 3,282 → **1,634** | 116.2 → **87.8 ms** |

**Reading the result:**
- **Wake-ups matter because of sleep.** A processor saves the most power in its deepest sleep states, and every wake-up pulls it out of them, even if there is hardly anything to do.
- **What is left is real work.** Windows asks for new sound 100 times a second; the rest is mpv decoding sound and video.
- **A faster screen wasted more.** The old loop ran once per refresh. These numbers are from 240 Hz; at 60 Hz the loop ran a quarter as often, so the saving is smaller there.
- **Nothing got slower.** An animation still gets every refresh: 482 frames in 2 seconds on the 240 Hz screen, before and after.

**Also fixed on the way:**
- **Audio only** redrew the whole window about 20 times a second to move the progress bar by a pixel or two. Now it is 4 times.
- **The account's watch history** was fetched every minute, even while minimized. Now only while the window is visible; activating the window fetches it as before.

**What made it tricky:** a thread that asks forever repairs every lost request by itself. One that asks once must not lose any, or an animation freezes. So a request counts as served only when the window has **really drawn**, a minimized window's request waits until it is shown, and touchpad scrolling asks for frames until its momentum ends. [`src/ui/frames_test.rs`](src/ui/frames_test.rs) and the tests in [`vsync.rs`](vendor/gpui-pre-windows/src/vsync.rs) check this. Details: [`PATCHES.md`](vendor/gpui-pre-windows/PATCHES.md).

---

## 💻 Exact hardware

| Part | Exactly |
|---|---|
| **Laptop** | ASUS ROG Zephyrus G16 **GA605WI**, BIOS **GA605WI.316** (2025-07-24) |
| **CPU** | AMD **Ryzen AI 9 HX 370**: 12 cores (4 Zen 5 + 8 Zen 5c), 24 threads, AVX-512 on a 256-bit datapath |
| **GPU used** | AMD **Radeon 890M** (RDNA 3.5, integrated), driver **32.0.13022.1001**. It decodes video (VCN) and draws everything |
| **Second GPU** | NVIDIA GeForce RTX 4070 Laptop: switched off (device not started); RustTube runs on the Radeon |
| **Memory** | **32 GB LPDDR5X-7500** (Micron MT62F2G32D4DS-026 WT) |
| **Display** | 2560×1600 internal panel, 240 Hz maximum; **60 Hz at 30 % brightness on battery** (logged during the battery run) |
| **Power settings on battery** | Balanced plan, power mode **Best power efficiency** |
| **Battery** | **74.68 Wh** full-charge capacity |
| **OS** | Windows 11 Home, build **26300** |
| **Video stack** | libmpv **v0.42.0-38-gbcde6b93c** (Direct3D 11 render API), hardware decoding `d3d11va` |

---

## 🔧 Exact compiler flags

| Layer | Setting |
|---|---|
| **Rust** | **1.100.0** (`0ef1bc386`, LLVM 23.1.5), target **`x86_64-pc-windows-gnullvm`** (LLVM/MinGW ABI, not MSVC) |
| **CPU target** | `-C target-cpu=znver5` for all Rust code. LLVM's own `znver5` vector width is kept |
| **Optimisation** | Cargo release profile: `opt-level = 3`, `lto = "thin"`, `codegen-units = 8` |
| **Turned off** | `-C no-vectorize-loops` for Rust and `-fno-vectorize` for C. **No Polly** (`-mllvm -polly`) and **no `-funroll-loops`**: the original 9.9 W and first-fork 16 W builds still had all three. The SLP vectorizer (straight-line code) stays on |
| **Linker** | rustc → **MSYS2 CLANG64 clang 22.1.2** as the driver → **LLVM lld 23.0.0** (`--ld-path`) |
| **C / C++ deps** | **clang 23.0.0** (`acf9eede`) with `--target=x86_64-w64-windows-gnu --sysroot=<msys64>/clang64 -march=znver5 -O3 -flto=thin -fno-vectorize` (QuickJS, through `rquickjs-sys`) |
| **Shaders** | GPUI's HLSL compiled with the Windows SDK **fxc 10.0.28000.0** |
| **Patched dependency** | `rquickjs-sys 0.14.0` has no `gnullvm` bindings and passes MSVC-only `CFLAGS`. The build script uses its GNU bindings (same ABI) and gives clang its own flags |
| **Result** | `rusttube.exe` **52,328,960 bytes**, imports **only Windows system DLLs**, **118,742** AVX-512 (`zmm`) instructions (148,332 with loop vectorization on). SHA-256 of the measured build (with `-Local`): `B8E0BB5F…E51324D8` |
| **With frames on demand** | the build of 2026-12-28, same flags: **51,413,504 bytes**, **116,289** `zmm` instructions, SHA-256 `8ED67C44…375A4BF2` |

<details>
<summary><b>The exact environment</b> (what <code>tools/windows/build-z5.ps1</code> sets)</summary>

```powershell
$env:RUSTUP_TOOLCHAIN = '1.100.0-x86_64-pc-windows-gnullvm'
$env:CARGO_PROFILE_RELEASE_OPT_LEVEL     = '3'
$env:CARGO_PROFILE_RELEASE_LTO           = 'thin'
$env:CARGO_PROFILE_RELEASE_CODEGEN_UNITS = '8'
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_LINKER   = 'C:\msys64\clang64\bin\clang.exe'
$env:CARGO_TARGET_X86_64_PC_WINDOWS_GNULLVM_RUSTFLAGS =
    '-Ctarget-cpu=znver5 -Cno-vectorize-loops -Clink-arg=--ld-path=C:/llvm-install/bin/ld.lld.exe'
$env:CC  = 'C:\llvm-install\bin\clang.exe'    # clang 23.0.0
$env:CXX = 'C:\llvm-install\bin\clang++.exe'
$env:AR  = 'C:\llvm-install\bin\llvm-ar.exe'
$env:CFLAGS = '--target=x86_64-w64-windows-gnu --sysroot=C:/msys64/clang64 ' +
              '-resource-dir=C:/msys64/clang64/lib/clang/22 -march=znver5 -O3 -flto=thin -fno-vectorize'
$env:CXXFLAGS = $env:CFLAGS
$env:GPUI_FXC_PATH = 'C:\Program Files (x86)\Windows Kits\10\bin\10.0.28000.0\x64\fxc.exe'
cargo build --release --target x86_64-pc-windows-gnullvm --bin rusttube -j 12 `
    --config "patch.crates-io.rquickjs-sys.path='target/z5/rquickjs-sys'"
```
</details>

### 🧩 The machine-specific patch

[`tools/windows/z5-local.patch`](tools/windows/z5-local.patch) holds three changes that only make sense on this laptop. The measured build includes them (`build-z5.ps1 -Local`):

| Change | Why |
|---|---|
| mpv `d3d11-adapter = "AMD Radeon(TM) 890M Graphics"` | Keeps the RTX 4070 asleep if the software fallback ever runs |
| mpv `config = no`, `load-scripts = no` | Ignores any `mpv.conf` or scripts on the machine, so nothing else changes the measured path |
| `libmpv-2.dll` only from the app folder | Never picks up another libmpv from `PATH` |

---

## 🔁 Reproduce

**You need:**
- Windows 11 x64
- the Rust toolchain: `rustup toolchain install 1.100.0-x86_64-pc-windows-gnullvm --profile minimal`
- MSYS2 with the **CLANG64** environment
- an LLVM 23 build with clang and lld
- the Windows SDK (for `fxc.exe`)
- `libmpv-2.dll` 0.42 or newer in `third_party/mpv/`

```powershell
.\tools\windows\build-z5.ps1 -Local             # the measured build; drop -Local for portable code
copy third_party\mpv\libmpv-2.dll target\x86_64-pc-windows-gnullvm\release\
python tools\make_z5_charts.py                   # charts from docs/z5/measurements.json
cargo test --release                             # unit tests (any toolchain)
```

The GPU tests are ignored by default. They need red test clips and real hardware; [`docs/windows-gpu-playback.md`](docs/windows-gpu-playback.md) explains how to make the clips.

```powershell
$env:RUSTTUBE_D3D11_TEST_CLIPS = "C:\clips\h264.mp4;C:\clips\vp9.webm;C:\clips\av1.mp4"
cargo test --release native_decode_video_layer -- --ignored --nocapture
cargo test --release native_decode_shared_texture -- --ignored --nocapture
```

`native_decode_video_layer` creates a real window with a DirectComposition tree and checks five things:
- each codec decodes natively (`d3d11va`)
- the frame lands in the layer's swap chain, with the right colour
- the swap chain resizes
- a held picture is not presented
- turning the layer off falls back to GPUI images

Frames on demand, with a real window, and the wake-up numbers above (each run uses its own empty profile and plays silently):

```powershell
cargo test --release windows_draw_on_demand -- --ignored --nocapture
cargo test --release -p gpui-pre-windows --lib vsync     # the scheduler's own tests
.\tools\windows\measure-wakeups.ps1 -Mode idle -Old old\rusttube.exe -New new\rusttube.exe   # or audio, video
```

---

## ⚠️ Limitations

- **One laptop, one video, one reading per build.** Each reading is a battery discharge rate with the laptop on battery. It is not a pre-registered multi-round benchmark like [Thorium Z5](https://github.com/XEF2ZQ/thorium-z5)'s.
- **The first GPU fork drew 16 W or more**, so the −48 % is the smallest saving against it.
- **The logged battery run includes its logger**: one battery query every 5 s, display and GPU counters every 30 s.
- **Two variables changed at once against the original:** the video path **and** the loop flags (Polly, `-funroll-loops` and loop vectorization were removed). Their separate effects were not measured.
- **Runtime hours are estimates** (capacity ÷ discharge), not a measured rundown.
- **The battery readings are older than frames on demand.** They come from the build of 2026-12-20. The newer build has no battery reading yet; its numbers are wake-ups and processor time, measured plugged in at 240 Hz.
- **The desktop compositor's own saving is not measured yet.** The 50 ms per second above are from before the fix.
- **Windows only.** PiP, the Shorts page and hover previews still use the image path. macOS and Linux are untouched.
- **No binaries are distributed.** The flags target one CPU (`znver5`); the build crashes on CPUs without AVX-512.

---

## 📁 Repository map

This fork adds or changes only these files. Everything else is [upstream RustTube](https://github.com/amitskr/RustTube).

```
src/player/mpv/layer.rs           the DirectComposition video layer (new)
src/player/mpv/d3d11.rs           D3D11 renderer: shared textures, layer swap chain, GPU tests
src/player/mpv.rs                 render thread: layer vs image path, held pictures, fast GPU options
src/player/controller.rs          no UI redraw for layer frames
src/player/view.rs                layer placement and the hole in the UI
vendor/gpui-pre/                  DirectCompositionHost, Window::paint_video_hole, GPU-backed images
vendor/gpui-pre-windows/          root visual under the UI, erase blend, shared-texture drawing,
                                  frames on demand (src/vsync.rs)
src/ui/frames_test.rs             test: windows draw on demand and never lose a frame
docs/windows-video-layer-power-model.md   the power model (written before the readings)
docs/windows-gpu-playback.md      GPU playback design, fallbacks and the hardware test
docs/z5/                          measurements.json, battery-run.json (logged battery run) and the charts
docs/RUSTTUBE.md                  the original RustTube README: features, install, settings
tools/windows/build-z5.ps1        the exact build
tools/windows/z5-local.patch      the three machine-specific changes
tools/windows/measure-wakeups.ps1 wake-ups and processor time of two builds
tools/make_z5_charts.py           charts in the Thorium Z5 house style
```

**What RustTube itself does** (SponsorBlock, DeArrow, Return YouTube Dislike, downloads, live streams and more) is described in [`docs/RUSTTUBE.md`](docs/RUSTTUBE.md).

---

<div align="center">

**Built on [RustTube](https://github.com/amitskr/RustTube) by Amit Sarkar, itself a fork of [Stream Tube](https://github.com/Avaneesh-Inamdar/Stream-Tube-Desktop) by Avaneesh Inamdar.**<br>
Video presentation follows Chromium's <code>SwapChainPresenter</code> / <code>DCLayerTree</code>, as used by [Thorium](https://github.com/Alex313031/thorium). Not affiliated with YouTube, Google, AMD or ASUS.<br>
<sub>MIT licence, like upstream (<a href="LICENSE">LICENSE</a>). Chart style from <a href="https://github.com/XEF2ZQ/thorium-z5">Thorium Z5</a>.</sub>

</div>
