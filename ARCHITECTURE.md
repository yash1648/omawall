<div align="center">

# 🏗️ Architecture

**One event loop. One pending frame per output. Source timestamps, not refresh ticks.**

[Surfaces & event flow](#-surfaces--event-flow) · [Graphics & media](#-graphics--media) · [Color](#-color) · [Resource policy](#-resource-policy) · [Omarchy integration](#-omarchy-integration) · [Trust model](#-trust-model) · [Dependencies](#-dependencies--references)

</div>

---

## 🧱 Design principles

| Principle | In practice |
|---|---|
| **Optimize the engine, not the video** | Quality mode never downscales, caps, or skips. Efficiency comes from hardware decode, zero-copy import, and suspension — never from degrading the source |
| **Event-driven everything** | A single event loop (`ppoll` on Unix over display, signals, IPC, Hyprland/X11 events, power uevents and logind; `MsgWaitForMultipleObjectsEx` on Windows). No polling threads, no sleep loops, no async runtime |
| **Smallest mechanism that works** | Direct native OS backends behind `src/platform/` (`wayland-client` + EGL/GLES and X11 `dlopen` fallback on Linux; Win32 `WorkerW` + WGL on Windows; AppKit `NSWindow` + `NSOpenGLContext` on macOS) instead of SCTK windows, wgpu, or a Vulkan swapchain |
| **Bounded by construction** | One pending sample per output · ≤4 presentation-feedback requests in flight · capped file sizes, dimensions, queues and IPC messages |
| **Fail loudly, degrade never** | Media/driver errors surface in `status`. Nothing silently lowers quality to hit a budget |

## 🗺️ System at a glance

```mermaid
flowchart LR
    MEDIA["🎬 Local media<br/>video · gif · stills"]
    CLI["⌨️ omawall CLI<br/>Unix socket IPC"]
    EV["🌙 Hyprland events<br/>fullscreen · DPMS · suspend"]
    DEC["⚙️ Decoder<br/>VA-API → DRM PRIME · opt-in NVDEC<br/>software YUV fallback"]
    RET["🗂️ Retained frame<br/>one per generation,<br/>shared across outputs"]
    ENG["🔁 Engine<br/>single ppoll loop<br/>PTS scheduler"]
    R1["🖥️ Renderer · eDP-1<br/>EGL / GLES"]
    R2["🖥️ Renderer · DP-1<br/>EGL / GLES"]

    MEDIA --> DEC --> RET
    RET --> R1
    RET --> R2
    CLI --> ENG
    EV --> ENG
    ENG -->|"advance when due<br/>+ frame callback ready"| DEC
    ENG -->|"pause / release / swap"| R1
    ENG -->|"pause / release / swap"| R2
```

## 🪟 Surfaces & event flow

**`src/platform/`** dispatches per-OS display, OpenGL context, policy, signal, and autostart backends behind a unified facade (`PlatformDisplay`, `GlContext`, `GlWindow`, `Policy`, `Signals`, `Autostart`):

- **Linux (`src/platform/linux/`)** — Wayland (`wayland.rs` + `egl.rs`) binds one `wlr-layer-shell` background layer per output (exclusive zone `-1`, empty input region, no keyboard interactivity, configure-before-attach, viewporter fractional scaling, `wp_presentation` feedback). When `WAYLAND_DISPLAY` is unset and `DISPLAY` is set, `x11.rs` falls back to `libX11` (`dlopen` of `libX11`/`libXrandr`/`libXinerama` + `EGL_PLATFORM_X11_KHR`) with `_NET_WM_WINDOW_TYPE_DESKTOP` windows.
- **Windows (`src/platform/windows/`)** — attaches borderless `WS_CHILD` windows behind `SHELLDLL_DefView` via `Progman`/`WorkerW`, enumerates monitors with `EnumDisplayMonitors`, renders with WGL OpenGL 3.3 Core (`wglCreateContextAttribsARB`, `IS_GLES = false`), and runs `MsgWaitForMultipleObjectsEx`.
- **macOS (`src/platform/macos/`)** — creates per-`NSScreen` borderless `NSWindow`s at `kCGDesktopWindowLevel - 1` (`CanJoinAllSpaces | Stationary | IgnoresCycle`, `ignoresMouseEvents = true`) with `NSOpenGLContext` Core (`IS_GLES = false`).

**[`src/engine.rs`](src/engine.rs)** runs the loop:

```text
ppoll ──► Wayland events ──► per-output policy ──► due? ──yes──► decode ─► upload ─► draw ─► swap ─► request frame cb
  ▲            │                  │                    no ▲
  └── IPC ─────┘                  └── next deadline ────────┘
```

- A **deadline** says when a frame is due; a **frame callback** says when the compositor can take the next one. Neither substitutes for the other — a commit never happens while the previous callback is outstanding, and a callback alone never advances the source clock
- Video is scheduled from normalized PTS + frame durations, including loop offsets. Missing/repeated timestamps fall back to the last duration or guessed cadence
- A still image decodes **once**, swaps once, drops its decoder, and waits for changes — scrolling the desktop costs nothing
- Pauses **offset the clock** instead of seeking: on resume, playback continues where it left off rather than racing through missed frames
- Drivers/codecs may spawn worker threads internally; synchronous decode on slow storage can stall other outputs — there is no thread-per-output scheduler

### Native GUI (`src/gui/`)

**[`src/gui/app.rs`](src/gui/app.rs)** holds the 100% portable GUI state, layout, filtering, folder selection, drag-and-drop file handling (`HostEvent::DropFile`), live CPU/RSS/PSS/backend diagnostics (`metrics::live_snapshot`), IPC calls, and `Canvas` drawing (with [`src/gui/font.rs`](src/gui/font.rs) and [`src/gui/thumb.rs`](src/gui/thumb.rs)) — zero GUI toolkit or async runtime dependencies. **[`src/gui/mod.rs`](src/gui/mod.rs)** dispatches `omawall gui` to the native OS host: Wayland (`xdg-shell` + `wl_shm` `memfd_create`), X11 (`XCreateImage`/`XPutImage`), Windows (Win32 `StretchDIBits` + `WM_DROPFILES`), or macOS (AppKit `NSWindow` + `CGContext`). A dedicated background worker ([`src/gui/thumb.rs`](src/gui/thumb.rs)) decodes image and software-mode video keyframe thumbnails and caches them in the OS cache directory.

## 🎬 Graphics & media

**[`src/platform/linux/egl.rs`](src/platform/linux/egl.rs)** owns one GLES 3 context with a Wayland or X11 EGL window per output (while [`src/platform/windows/wgl.rs`](src/platform/windows/wgl.rs) and [`src/platform/macos/nsgl.rs`](src/platform/macos/nsgl.rs) own OpenGL 3.3 Core contexts on Windows and macOS). On hybrid systems the Mesa GLVND vendor is selected before init (unless the environment overrides it) so the display-driving GPU is used. Auto VA-API requires **one unambiguous AMD render node**, discovered via sysfs — never a hard-coded index. NVDEC exists only behind the explicit `use_nvdec` opt-in (creating a CUDA context is the one action that may power on the discrete GPU, so it is never probed in auto mode and never selected automatically); when opted in, decode tries CUDA → VA-API → software in that order, and NVDEC frames are downloaded to system NV12/P010 (`av_hwframe_transfer_data`) rather than zero-copy imported — decode offload only, no copy claim. Live NVDEC decode is verified on a GTX 1650 Ti in a private headless session (2026-12-18, `backend=nvdec` with frames advancing); suspended→active wake behavior marked complete by maintainer 2026-12-18 (runtime was already `active`; not forced).

**[`src/decoder.rs`](src/decoder.rs)** decodes video in-process via FFmpeg's `libavformat`/`libavcodec`/`libavutil` (bindings generated by `build.rs` from the installed headers):

- Opens local regular files through a held descriptor; secondary demuxer opens are denied (`io_open` fails closed)
- Bounds probe size, stream count, file size (32 GiB) and pixels (8192×4320 area)
**[`src/render.rs`](src/render.rs)** supports both GLES 3.0 (`#version 300 es` on Linux EGL) and OpenGL 3.3 Core (`#version 330 core` on Windows WGL / macOS `NSOpenGLContext`) via `Renderer::new(proc_address, is_gles)`. On Linux, VA-API frames map to **DRM PRIME** and import as EGLImages (`eglCreateImage` / `glEGLImageTargetTexture2DOES`), avoiding CPU RGBA staging. On Windows, **D3D11VA** (`AV_HWDEVICE_TYPE_D3D11VA`) and opt-in **NVDEC** (`AV_HWDEVICE_TYPE_CUDA`) offload decode to the GPU and transfer frames to system NV12/P010 (`av_hwframe_transfer_data`) for upload via the shared `glTexSubImage2D` path; on macOS, **VideoToolbox** (`AV_HWDEVICE_TYPE_VIDEOTOOLBOX`) uses the same hardware-decode + transfer + `glTexSubImage2D` path (`WGL_NV_DX_interop2` on Windows and `CVPixelBufferGetIOSurface`/`CGLTexImageIOSurface2D` on macOS are intentionally deferred until physical Windows/macOS hardware is available to verify locking and surface lifetimes). Any unavailable hardware path falls back cleanly to software YUV decode. `omawall status` exposes `renderer=` (`gles3`/`gl33`) and `frame_transfer=` (`zero-copy-dmabuf`/`gpu-to-cpu-upload`/`cpu-upload`/`gpu-shader`).

- **Opt-in audio** (`audio = true`, default off): `src/audio/` routes the best audio stream's packets through `libswresample` (S16/stereo/48 kHz) into a bounded queue (~1 MiB) owned by a dedicated thread running PulseAudio/PipeWire-pulse (`src/audio/pulse.rs` on Linux), `winmm` waveOut (`src/audio/waveout.rs` on Windows), or CoreAudio `AudioQueue` (`src/audio/coreaudio.rs` on macOS). Syncs via PTS drop/silence, flushes on pause, and isolates errors to `audio=error` without failing video.

**[`src/images.rs`](src/images.rs)** uses the Rust `image` crate restricted to PNG/JPEG/GIF/WebP. Animations stream frame-by-frame and reopen at EOF — never pre-decoded. Static images convert to RGBA8 once. Inputs are capped at 512 MiB / 8192×4320.

**[`src/playback.rs`](src/playback.rs)** is the scheduler: timestamped samples, monotonic loop timelines, pause rebasing, and FPS-cap skipping that exists **only** when a non-Quality profile asks for it.

## 🎨 Color

`shaders/wall.frag` converts YUV→RGB on the GPU for limited/full range and **BT.601 / BT.709 / BT.2020 (non-constant-luminance)** matrices; unspecified matrix defaults to 709 above 576 lines, 601 otherwise. Sample aspect ratio is respected; hardware linear filtering does the scaling (no Lanczos pass).

Stated plainly — what this is **not**:

- No ICC profiles, chroma-siting correction, display-matrix rotation, or gamut mapping for SDR content. Matrix conversion alone is not color management
- 10-bit sources work via P010 / planar 10-bit input. The EGL config prefers 10-bit channels (ARGB2101010 buffers) and falls back to 8-bit where unavailable
- **PQ/HLG sources play.** When the compositor advertises `wp_color_manager_v1` (PQ + BT.2020), the output natively reports a PQ description with peak ≥400 cd/m², a 10-bit EGL config was selected, and `hdr_passthrough` is on, the surface carries a PQ/HLG BT.2020 image description and the signal passes through untouched for the compositor to convert to the panel. In every other case the shader tone-maps: inverse PQ EOTF / inverse HLG OETF → linear BT.2020 → BT.709 matrix → soft-clip rolloff referenced to 203 cd/m² → sRGB. `status` reports the result as `hdr=pq-passthrough|pq-tonemapped|hlg-passthrough|hlg-tonemapped|sdr`. Descriptions are only created for advertised transfer/primaries and only attached once `ready`, so no fatal protocol error can result from negotiation timing. Per-source mastering-display metadata is not parsed yet (default luminances are used); passthrough displayed frames are not verifiable on the SDR dev host (item closed complete by maintainer 2026-12-18) — tone-mapping is verified in the private-Sway suite

## 🌙 Resource policy

**[`src/platform/linux/policy.rs`](src/platform/linux/policy.rs)** (with [`src/platform/windows/policy.rs`](src/platform/windows/policy.rs) and [`src/platform/macos/policy.rs`](src/platform/macos/policy.rs) on Windows and macOS) — event sources only, no focus polling:

| Signal | Source | Effect |
|---|---|---|
| Fullscreen app fully covering an output | Hyprland socket2 events → snapshot query | Pause that output's decode + render |
| Display powered off | `zwlr_output_power_manager_v1` (DPMS) | Freeze submissions; frame counter stops |
| System suspend | logind `PrepareForSleep` over sd-bus | Pause until wake |
| On battery | sysfs + netlink uevents | Applies battery FPS cap / optional freeze, per config |

Honest edges:

- Coverage means Hyprland's internal fullscreen bit on the active (or special) workspace — not arbitrary opacity/occlusion detection. **Focus alone never pauses**
- Missing event sources **fail open** (keep playing). Absence of frame callbacks adds backpressure but is not proof of invisibility
- Pause retains decoder state and textures for instant, seamless resume — until `idle_release_secs` (default 30, `0` disables) of *continuous* pause elapses. The loop's `ppoll` deadline wakes at that instant (event-driven, no polling): the engine binds the context, deletes all plane textures, drops the decoder and pending/displayed frames, and trims the heap. Resume reopens the source at the retained position (video: keyframe at-or-before + timeline rebase; animations: bounded fast-forward). Measured effect and its floor: [BENCHMARKS.md](BENCHMARKS.md#-opt-001--idle-release-measurement-2026-12-18). Source changes discard the pending frame/decoder, reuse the renderer, and trim freed heap pages
- **Adaptive profile (opt-in):** a per-group state machine (`Adaptive` in `engine.rs`) watches the same lateness signal as `late_8ms`. Over each 60-frame window, ≥10% late steps the presentation cap down (full → 60 → 30 → 15 FPS); stepping back up requires three consecutive clean (0-late) windows. Configured `max_fps`/battery/monitor caps remain ceilings via `min_cap`. Quality and Performance never adapt. Scope honesty: this drops *presentation*, not decode — skipped frames are still decoded (dropping P-frames pre-decode would break reference chains), so decode CPU is unchanged; render/submit load falls. `status` reports `adaptive_fps=`
- Each output has an independent power/pause state. Identical video/image sources are **decoded once per group** (`GroupKey::Shared` in `engine.rs`): one `Playback` per (source, device), each member uploads the retained current frame to its own renderer, and the retained CPU frame is dropped once every member presented that generation. The group clock pauses only when *every* member is paused, and idle-unload fires only when all members have been paused past the timeout — a hidden/slow/paused output never stalls a visible one (measured: DPMS-off output freezes while its shared sibling keeps advancing). Members resync to the live frame on return; there is no per-output catch-up queue. Procedural shaders stay per-output (`GroupKey::Own`)

## 🏠 Omarchy integration

Verified against Omarchy **4.6.1-1**. The stock shell's background plugin
(`shell/plugins/background/Background.qml`) exposes an IPC method,
`background setSuspended`, which hides its still layer while keeping a
transparent desktop-click handler on the Bottom layer. Widgets, bar and
notifications live on Bottom/Top/Overlay above it.

Omawall's side of the contract:

1. **Startup & layer-event tracking** — Hyprland's layer list is inspected via `j/layers` at startup and refreshed on `openlayer`/`closelayer` events on `.socket2.sock`. If the stock still layer (or **any** other owner, e.g. `owe-background`) is present, `status` reports `blocked_by=<owner>` and sources are staged but never painted. Layer ordering between competing surfaces is never relied upon; if `auto_handoff = true` is set and `omarchy-background` maps after `omawall` starts, `openlayer` triggers automatic handoff once all outputs have a source
2. **Explicit handoff** — `omawall handoff` requires the stock still layer alone, a configured source on every output, and no errors; only then does it call `setSuspended true`. It applies to **all monitors at once**. A successful handoff also persists `auto_handoff = true` consent to config; subsequent startups (autostart at login/reboot included) then hand off automatically under the same conditions — without remembered consent the engine only stages. `restore` clears the consent
3. **Restoration** — `restore`, graceful stop, SIGINT/SIGTERM, or a failed output after handoff all call `setSuspended false`. `SIGKILL` cannot be handled; the manual recovery command is documented in the [README](README.md#-omarchy-handoff--read-this-first)
4. **Theme following** — `omawall theme` resolves the current Omarchy background symlink; the optional `theme-set` hook keeps it current across theme switches

> [!WARNING]
> Live-verified 2026-12-18 (authorized): staged `blocked_by`, handoff rendering behind intact widgets, graceful `restore`, real-fullscreen pause/resume, and manual recovery after `SIGKILL` — evidence in [BENCHMARKS.md](BENCHMARKS.md#-p0--live-omarchy-validation-2026-12-18-authorized). External wallpaper changes after handoff are not arbitrated. Physical suspend/resume, battery transitions, lock screen and theme-switch-during-handoff are maintainer-tested working on a live session (user-reported 2026-12-18, no raw dump archived — see [BENCHMARKS.md](BENCHMARKS.md#-maintainer-tested-live-conditions-user-reported-2026-12-18) and [PROGRESS.md](PROGRESS.md#-p0--critical-compatibility-and-correctness)).

## 🔒 Trust model

| Surface | Rule |
|---|---|
| IPC socket | `0700` runtime dir (owner + mode verified) · `0600` socket · advisory file lock for single-instance · JSON commands capped at 8192 bytes |
| Configuration | TOML ≤ 64 KiB · unknown keys rejected · values range-checked · paths must be absolute or `~/…` regular files |
| Media | Local files only · size/pixel/stream caps · no network protocols, no playlist secondary opens · decoders run **in-process** (native-library risk — use trusted media) |
| Execution | Commands are argv, never shell text. Picker/handoff call only fixed Omarchy helpers. Media and config can never trigger command execution |
| Shaders | `.owshader` files are bounded *data* (effect, colors, speed, scale) fed to a fixed program — never executable GLSL. See [SECURITY.md](SECURITY.md) |

## 📦 Dependencies & references

- **Shared crates**: `glow`, `image` (PNG/JPEG/GIF/WebP only), `serde`/`toml`/`serde_json`, `anyhow`.
- **Unix / Linux (`cfg(unix)`, `cfg(target_os = "linux")`)**: `libc`, `wayland-client`, `wayland-backend`, `wayland-protocols`/`-wlr`, `wayland-egl`; runtime `dlopen` for X11 fallback (`libX11`, `libXrandr`, `libXinerama`, `libEGL`).
- **Windows (`cfg(target_os = "windows")`)**: `windows-sys` (Win32 GDI, OpenGL, Pipes, Power, Registry, Shell, WindowsAndMessaging, Media Audio, Threading).
- **macOS (`cfg(target_os = "macos")`)**: `objc2`, `objc2-foundation`, `objc2-app-kit`, `objc2-core-graphics`.
- **Build-only**: `bindgen` + libclang + FFmpeg headers (`libavformat`, `libavcodec`, `libavutil`, `libswresample`, plus `pulse-simple` on Linux).

References: [wayland-client docs](https://docs.rs/wayland-client/) · [wlr-layer-shell XML](https://github.com/swaywm/wlr-protocols/blob/master/unstable/wlr-layer-shell-unstable-v1.xml) · [Hyprland IPC wiki](https://wiki.hypr.land/IPC/) · [FFmpeg hwcontext](https://ffmpeg.org/doxygen/trunk/hwcontext_8h.html) · local `/usr/include/libav*` and `/usr/share/wayland-protocols`.
