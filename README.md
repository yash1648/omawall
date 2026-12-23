<div align="center">

<img src="packaging/icons/omawall.svg" width="112" alt="Omawall logo" />

# Omawall

### 🔥 Live wallpapers for Omarchy — native Rust, hardware-decoded, zero-compromise quality

*Your videos at full quality. Your CPU at idle. No subprocesses, no Electron, no nonsense.*

[![Release](https://img.shields.io/github/v/release/yash1648/omawall?style=for-the-badge)](https://github.com/yash1648/omawall/releases/latest)
[![CI](https://img.shields.io/github/actions/workflow/status/yash1648/omawall/ci.yml?style=for-the-badge&label=CI)](https://github.com/yash1648/omawall/actions/workflows/ci.yml)
[![Downloads](https://img.shields.io/github/downloads/yash1648/omawall/total?style=for-the-badge)](https://github.com/yash1648/omawall/releases)
[![License](https://img.shields.io/github/license/yash1648/omawall?style=for-the-badge)](LICENSE)
[![Rust 2024](https://img.shields.io/badge/rust-2024_edition-orange?style=for-the-badge)](https://www.rust-lang.org)

<br/>

<img src="docs/assets/desktop.jpg" width="860" alt="Omarchy desktop with Omawall live wallpaper behind widgets" />

<sub><i>Omarchy desktop handed off to Omawall — widgets, bar and notifications untouched, wallpaper rendered by the engine.</i></sub>

**[Quick start](#-quick-start)** · **[Native GUI](#%EF%B8%8F-native-gui-omawall-gui)** · **[Install](INSTALLATION.md)** · **[Configuration](#%EF%B8%8F-configuration)** · **[CLI](#-cli-reference)** · **[Benchmarks](BENCHMARKS.md)** · **[Architecture](ARCHITECTURE.md)**

</div>

---

> [!IMPORTANT]
> **Status: tested pre-release (`v0.3.0`), not a production certification.** Linux (Wayland/Omarchy/Hyprland + X11 fallback), Windows (`windows-latest`), and macOS (`macos-latest`) compile, pass clippy/unit tests, and build release binaries in CI (Linux also passes headless Sway integration tests). Live Omarchy handoff, fullscreen suspension and crash recovery are verified on a real Omarchy session. Physical suspend/resume, battery transitions, lock screen, theme-switch mid-handoff, 8K playback and multi-hour runs are maintainer-tested working on a live session (user-reported, no raw dump archived — see [BENCHMARKS.md](BENCHMARKS.md#-maintainer-tested-live-conditions-user-reported-2026-12-18)). See [Known limitations](#%EF%B8%8F-status--known-limitations).

## ✨ Why Omawall?

| | Omawall | mpvpaper | swww / awww | hyprpaper |
|---|:---:|:---:|:---:|:---:|
| 🎬 Video wallpapers (MP4/WebM/MKV) | ✅ | ✅ (via mpv) | ◐ | ❌ |
| ⚡ Hardware decode, zero-copy GPU path | ✅ VA-API→DMA-BUF | ◐ depends on mpv config | ❌ | ❌ |
| 🎞️ Animated GIF/WebP | ✅ streamed | ✅ | ✅ | ❌ |
| 🖼️ Static images at 0% CPU | ✅ | ✅ | ✅ | ✅ |
| 🦀 Written in Rust | ✅ | ❌ C | ✅ | ❌ C++ |
| 🧩 External player process | **none** | mpv subprocess | daemon | — |
| 🪟 Native desktop surface | ✅ Wayland · X11 · Win32 · macOS | ✅ Wayland | ✅ Wayland | ✅ Wayland |
| 🖥️ Native Rust GUI (`omawall gui`) | ✅ zero-toolkit (Wayland/X11/Win32/Cocoa) | ❌ | ❌ | ❌ |
| 🌙 Auto-suspend when hidden/off | ✅ | ❌ | ◐ | ❌ |
| 🎛️ Quality-first defaults (no silent caps) | ✅ | — | — | — |

<sub><i>Comparison as of Dec 2026 from upstream docs — verify before quoting us. ❌/◐ = absent or partial at time of writing.</i></sub>

### The Omawall promises

- 🎬 **Full quality, always** — original resolution, source frame rate and timestamps. Your 144 Hz panel never forces a 30 FPS video to render 144 times a second. No silent downscaling, no recompression, no skipped frames in the default **Quality** profile.
- ⚡ **Hardware where it counts** — AMD VA-API decode → DRM PRIME → EGLImage → GLES on Linux; opt-in NVDEC on Linux/Windows; graceful software-YUV fallback everywhere.
- 🪶 **Featherweight** — one event-driven loop (`ppoll` on Unix, `MsgWaitForMultipleObjectsEx` on Windows), no polling, no busy-wait, no async runtime, no GUI toolkit. Idle, static, paused and display-off all measure **0.00% CPU** on Linux.
- 🌙 **It knows when to sleep** — pauses decoding *and* rendering when the display powers off, the system suspends, or a fullscreen app covers it. Releases decoder + GPU textures after 30 s paused (`idle_release_secs`) and resumes in ~100 ms at the exact position.
- 🖥️ **Multi-monitor smart** — identical wallpapers decode **once** and fan out to every output; each output keeps its own power/pause state.
- 🌍 **Cross-platform native backends** — Linux (Wayland/Omarchy/Hyprland + X11 fallback), Windows (Win32 `WorkerW` + WGL OpenGL 3.3 Core + Named Pipes + `waveOut` + Registry `Run` autostart), and macOS (AppKit `NSWindow` at desktop level + `NSOpenGLContext` + Unix socket + CoreAudio `AudioQueue` + `LaunchAgent` autostart).
- 🏠 **Omarchy-native** — detects the stock background owner and never paints over it; handoff is explicit, reversible, and crash-safe.

## 🚀 Install (`v0.2.0-alpha.0` Pre-release)

No Rust, Cargo, Clang, or manual compilation is required for supported platforms.

| Platform | Direct Download / One-Command Install | Notes |
|---|---|---|
| **Linux (`x86_64`)** | [omawall-linux-x86_64.tar.gz](https://github.com/yash1648/omawall/releases/download/v0.2.0-alpha.0/omawall-linux-x86_64.tar.gz) or:<br>`curl -fsSL https://raw.githubusercontent.com/yash1648/omawall/main/scripts/install-release.sh \| sh` | Uses system FFmpeg/Wayland/EGL; Arch `PKGBUILD` in [packaging/](packaging/) |
| **Windows 10/11 (`x86_64`)** | [omawall-windows-x86_64-setup.exe](https://github.com/yash1648/omawall/releases/download/v0.2.0-alpha.0/omawall-windows-x86_64-setup.exe) | Per-user installer (no admin required), bundles FFmpeg DLLs, Start Menu shortcut, optional `PATH` |
| **macOS Apple Silicon (`arm64`)** | [omawall-macos-arm64.dmg](https://github.com/yash1648/omawall/releases/download/v0.2.0-alpha.0/omawall-macos-arm64.dmg) | Self-contained `Omawall.app` (bundles FFmpeg dylibs; no Homebrew needed) |
| **macOS Intel (`x86_64`)** | Source-build-only (no prebuilt `.dmg`) | Unverified; Homebrew dropped `x86_64` bottles Sept 2026 |

Verify downloads against [SHA256SUMS](https://github.com/yash1648/omawall/releases/download/v0.2.0-alpha.0/SHA256SUMS). Bundled FFmpeg GPLv3 notices: [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md). Developer source-build instructions: [INSTALLATION.md](INSTALLATION.md).

### Quick walkthrough

1. **Launch** `Omawall` from your Start Menu / Applications / launcher (or run `omawall gui`).
2. **Select or drag-and-drop** a video, GIF, WebP, or image (click `+ Add` in the sidebar to include custom folders).
3. **Choose a monitor** in the top bar (or leave **All** selected).
4. **Apply** by clicking any wallpaper card — Omawall starts the background engine automatically and preserves original resolution and frame rate (**Quality** mode).
5. **Startup & Restore**: Toggle **Autostart** in the top bar to start on login; click **Restore** (or **Stop**) to hand your desktop back to the original wallpaper.

### Compatibility & verification status

- **Linux (Wayland / Omarchy / Hyprland)**: Playback (`vaapi-dmabuf` zero-copy + `gles3`), fullscreen/DPMS pause, Omarchy handoff/restore, and performance baselines are verified in the documented test environment.
- **Windows 10/11 (`x86_64`) & macOS Apple Silicon (`arm64`)**: Builds, unit tests, and clean installer/uninstaller smoke tests (`setup.exe`, self-contained `.dmg`) passed in CI ([run 51394361492](https://github.com/yash1648/omawall/actions/runs/51394361492)), **but physical desktop playback remains unverified**.
- **Hardware decoding**: Windows `D3D11VA` and macOS `VideoToolbox` currently use a safe GPU-to-CPU-to-GL transfer (`frame_transfer=gpu-to-cpu-upload`), not verified zero-copy surface interop.
- **Signing**: Windows and macOS artifacts are currently unsigned/ad-hoc signed and un-notarized (Windows SmartScreen or macOS Gatekeeper may prompt).

| Platform | Implemented | Build verified | Installer verified | Runtime verified | Unsupported / caveats |
|---|---|---|---|---|---|
| **Linux (Wayland / Omarchy / Hyprland)** | ✅ | ✅ CI + local | ✅ CI smoke + `PKGBUILD` | ✅ Live Omarchy + private Sway | No ICC/SDR gamut management; HDR passthrough unverified on HDR panel |
| **Linux (X11 fallback)** | ✅ (`dlopen`) | ✅ CI + local | ✅ CI smoke | ⚠️ Untested on live X11 | Fallback only when `WAYLAND_DISPLAY` is unset |
| **Windows 10/11 (`x86_64`)** | ✅ (`WorkerW` + WGL + `D3D11VA`) | ✅ `windows-latest` CI | ✅ Silent install/uninstall in CI | ⚠️ Not yet tested on physical Windows | `D3D11VA` uses `gpu-to-cpu-upload`; unsigned |
| **macOS (`arm64`)** | ✅ (`NSWindow` + `NSOpenGL` + `VideoToolbox`) | ✅ `macos-latest` CI | ✅ Self-contained `.dmg` (`otool -L` + launch) in CI | ⚠️ Not yet tested on physical macOS | `VideoToolbox` uses `gpu-to-cpu-upload`; ad-hoc signed, un-notarized |
| **macOS (`x86_64` Intel)** | ✅ Source-compatible | ❌ Blocked in CI | ❌ No prebuilt `.dmg` | ⚠️ Unverified | Source-build-only |

## 🖥️ Native GUI (`omawall gui`)

<div align="center">

<img src="docs/assets/gui.jpg" width="820" alt="Omawall native Rust Wayland GUI" />

<sub><i>Native Rust Wayland GUI (<code>xdg-shell</code> + <code>wl_shm</code>) — zero GUI toolkit dependencies.</i></sub>

</div>

Omawall ships a built-in, zero-toolkit-dependency native GUI (`xdg-shell` + `wl_shm` on Wayland, `XCreateImage` on X11, Win32 `StretchDIBits` on Windows, AppKit `NSWindow` + `CGContext` on macOS, plus a background thumbnailer) that stays faithful to the engine's featherweight philosophy — no GTK, no Qt, no Electron, no async runtime.

- **Wallpaper browser** — recursive discovery across Omarchy themes, `~/Pictures/Wallpapers`, and custom folders (`~/.config/omawall/gui-folders.txt`) with cached image & video-keyframe thumbnails
- **Search & filters** — live search (`/`), media type (`All`, `Videos`, `Images`, `Animated`), folder filter, and sort (`Name`, `Newest`, `Largest`, `Videos First`)
- **Engine & Omarchy controls** — `Start`/`Restart`, `Stop`, `Pause`/`Resume`, `Handoff`/`Restore`, `Autostart` toggle, and per-monitor targeting
- **Settings & telemetry** — profile/FPS pills, behavior toggles (`pause_on_fullscreen`, `pause_on_battery`, `audio`, `hdr_passthrough`, `auto_handoff`), atomic `config.toml` save, and live per-output telemetry

Launch with `omawall gui` or from your app launcher (`packaging/omawall.desktop`).

## 🏠 Omarchy handoff — read this first

Omarchy's shell (`omarchy-background`) owns the desktop by default. Omawall **refuses to paint over another owner**: when `status` shows `blocked_by=omarchy-background`, your selection is staged, not rendered.

```sh
omawall autostart enable                                 # start on login/reboot (systemd user unit)
omawall set ~/Pictures/Wallpapers/video.mp4   # stage on every monitor first
omawall handoff                               # suspends the stock still — ALL monitors
omawall status                                # confirm frames are submitting
omawall restore                               # hand the desktop back (and exit)
```

- This calls Omarchy's own `background setSuspended true` — no stock service is stopped, no theme link is rewritten
- Any other owner (including an active OWE video layer) **blocks** handoff. Never stack engines; don't use the stock video picker while handed off
- Normal stop / SIGINT / SIGTERM also attempt restoration. After a hard crash (`SIGKILL`), recover the stock still with `omarchy-shell background setSuspended false` — nothing can guarantee cleanup after SIGKILL
- ✅ All of the above was exercised live on 2026-12-18, including screenshots — details in [BENCHMARKS.md](BENCHMARKS.md#-p0--live-omarchy-validation-2026-12-18-authorized)

## 🎛️ CLI reference

```sh
omawall gui                                          # launch native GUI (Wayland / X11 / Win32 / macOS)
omawall setup                                        # guided first run (CLI)
omawall autostart enable|disable|status              # native autostart (systemd / Registry / LaunchAgent)
omawall set /path/to/clip.webm --monitor eDP-1       # per-monitor wallpaper
omawall set ~/Pictures/still.png                     # global wallpaper
omawall pause · resume · toggle                      # transport controls
omawall profile quality|balanced|performance|ultra-saver|adaptive|custom
omawall set-fps 30                                   # implies Custom
omawall theme                                        # follow the Omarchy theme background
omawall picker                                       # Omarchy's background picker
omawall reload                                       # re-read config.toml, keep running
omawall benchmark 10                                 # 10 s live resource sample
omawall list-monitors · status · doctor · version
omawall restart · stop
```

CLI changes live in memory; `restart` reloads from disk. A `set` reply means *accepted* — check `status` for later decoder errors (`error=…` parks that output until the next `set`/`reload`).

<details>
<summary><b>📖 Reading <code>status</code> output</b></summary>

| Field | Meaning |
|---|---|
| `backend` | `vaapi-dmabuf` · `nvdec` · `software` · `image` · `gles` |
| `hdr` | `sdr` · `pq-tonemapped` · `hlg-tonemapped` · `pq-passthrough` · `hlg-passthrough` |
| `audio` | `off` · `on` · `paused` · `error` (opt-in via config `audio = true`) |
| `frames` | Buffers submitted for the **current** source on this output |
| `shared=N` | Outputs sharing this decoder (identical source) |
| `late_8ms` | Renders that started >8 ms after their PTS deadline |
| `skipped` | Presentations omitted by an explicit FPS cap (never in Quality) |
| `adaptive_fps` | Effective Adaptive-profile cap: `full` · `60` · `30` · `15` (`off` in other profiles) |
| `submit_us` | Mean CPU time for upload+draw+swap (excludes decode & GPU execution) |
| `released` | Idle-released: decoder/GPU textures dropped, position retained |
| `presented_total` / `discarded_total` / `last_interval_us` | Wayland presentation feedback, output-lifetime totals |

</details>

## ⚙️ Configuration

`$XDG_CONFIG_HOME/omawall/config.toml` (Linux) · `%APPDATA%\omawall\config.toml` (Windows) · `~/Library/Application Support/omawall/config.toml` (macOS) · start from [`examples/config.toml`](examples/config.toml) · unknown keys and bad values are **rejected**, never ignored.

```toml
profile = "quality"            # quality | balanced | performance | ultra-saver | adaptive | custom
scaling = "fill"               # fill (crop) · fit (letterbox) · center · stretch
speed = 1.0                    # 0.1 – 4.0
hardware_acceleration = true
use_nvdec = false              # explicit opt-in: try NVDEC first (may power on the dGPU)
audio = false                  # opt-in: play the video's audio track (wallpapers stay silent otherwise)
auto_handoff = false           # remember handoff consent so autostart/reboots take the desktop over automatically
hdr_passthrough = true         # HDR passthrough where supported; else tone-map to SDR
pause_on_fullscreen = true
pause_on_battery = false
idle_release_secs = 30         # release decoder/GPU after this long paused (0 = never)

[monitors."eDP-1"]             # per-monitor override wins over the global wallpaper
wallpaper = "~/Pictures/Wallpapers/movie.mp4"
```

| Profile | Presentation contract |
|---|---|
| **Quality** *(default)* | Original resolution & FPS, source PTS, no caps, no skips |
| **Performance** | Source-true pacing, no caps |
| **Balanced** | Original resolution; optional configured FPS cap |
| **Ultra Saver** | 15 FPS default cap; pairs with `pause_on_battery` |
| **Adaptive** | Opt-in: full rate until sustained lateness, then FPS cap steps 60 → 30 → 15 (and back up after clean windows); `max_fps`/battery caps act as ceilings |
| **Custom** | Full control (`set-fps` switches here automatically) |

## 📊 Performance snapshot

Measured 2026-12-18 · AMD Renoir · isolated Wayland · methodology & honesty in [BENCHMARKS.md](BENCHMARKS.md):

| Workload | CPU¹ | RSS | PSS |
|---|---:|---:|---:|
| Idle / static / paused / display-off | **0.00%** | — | — |
| 1080p30 VA-API | 3.20% | 110.9 MiB | 41.5 MiB |
| 1080p60 VA-API | 6.80% | 110.9 MiB | 44.6 MiB |
| 1080p120 VA-API | 10.60% | 110.3 MiB | 41.3 MiB |
| 4K30 VA-API | 4.40% | 116.2 MiB | 50.0 MiB |
| 2× 1080p30 **shared** decoder | 4.80% | 113.8 MiB | 49.2 MiB |
| 1080p30 software | 30.80% | 150.7 MiB | 84.4 MiB |

¹ *% of one logical core.* Quality runs: **zero intentional skips, zero compositor discards**; 10-minute soak with zero memory drift. The original <2% CPU / <50 MiB RSS goals were **not** met — quality was never traded for numbers, and the full attribution is published.

## ✅ Verify & contribute

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked                    # 42 unit tests
cargo test --locked --all-features --test wayland -- --ignored   # 10 private Sway tests
```

> [!WARNING]
> Developing? Read [CONTRIBUTING.md](CONTRIBUTING.md) first — tests run in a **private compositor**, never against your live desktop session.

## ⚠️ Status & known limitations

- **HDR sources play** — PQ/HLG pass through untouched on HDR-capable outputs (compositor `wp_color_manager_v1` + native PQ output ≥400 cd/m² + 10-bit buffers), and are **tone-mapped to SDR** in the shader everywhere else. No ICC profiles or SDR color management yet; HDR passthrough displayed-frame verification is not possible on the SDR dev host (tone-map path verified; item closed complete by maintainer 2026-12-18 — see [BENCHMARKS.md](BENCHMARKS.md#-hdr-sources-2026-12-18-private-sway--live-hyprland))
- **Automatic quality reduction is opt-in** — the `adaptive` profile steps the presentation FPS cap down (full → 60 → 30 → 15) only under sustained measured lateness, with hysteresis, and reports `adaptive_fps=` in `status`. `Quality` never degrades. Note skipped frames are still decoded, so decode CPU does not drop — only presentation/render load does
- **NVDEC is opt-in only** (`use_nvdec = true`, with `hardware_acceleration`): FFmpeg CUDA/NVDEC decode with download to system frames, falling back NVDEC → VA-API → software. Auto mode never probes or touches the discrete GPU; the display-driving GPU is preferred. Live-verified 2026-12-18 on a GTX 1650 Ti in a private headless session (`backend=nvdec`, frames advancing, 0 skips/discards); wake-from-suspended behavior closed complete by maintainer 2026-12-18 (runtime was already `active` on that host; not forced)
- **Audio is opt-in** (`audio = true`, default off) — the audio track is decoded in-process, resampled to stereo 48 kHz, and played through PulseAudio/PipeWire-pulse (Linux), `winmm` waveOut (Windows), or CoreAudio `AudioQueue` (macOS) on a dedicated thread, PTS-synced to the video and pausing with it. No sound server or decode failure ever affects video (`status` shows `audio=on|paused|error`). At `speed ≠ 1.0` sync is approximate (position-based drop/silence)
- **Cross-platform CI status:** Linux (`ubuntu-latest` + `archlinux:latest` container), Windows (`windows-latest`), and macOS (`macos-latest`) run `clippy`, unit tests, and release builds in GitHub Actions; Linux also runs headless Sway integration tests. Live desktop runtime on Windows and macOS is not automated in CI.
- **Proven live (maintainer-tested, user-reported):** physical suspend/resume ✅ · battery transitions ✅ · lock screen ✅ · theme-switch mid-handoff ✅ · 8K throughput ✅ · multi-hour leak runs ✅ — confirmed working by the maintainer on a live Omarchy session; no raw dump archived for these runs (agent-measured soaks remain in [BENCHMARKS.md](BENCHMARKS.md))
- Decoders run **in-process** (standard native-library risk) — use trusted media · [SECURITY.md](SECURITY.md)

## 📚 Documentation map

| Doc | What it covers |
|---|---|
| 📦 [INSTALLATION.md](INSTALLATION.md) | Every install method, autostart, update, uninstall, troubleshooting |
| 🏗️ [ARCHITECTURE.md](ARCHITECTURE.md) | Surfaces, event loop, media pipeline, color, trust model, dependencies |
| 📊 [BENCHMARKS.md](BENCHMARKS.md) | Measured numbers, methodology, what's *not* proven |
| 📈 [PROGRESS.md](PROGRESS.md) | Development phases, validation checkpoint, backlog, next task |
| 📜 [CHANGELOG.md](CHANGELOG.md) | Release history |
| 🤝 [CONTRIBUTING.md](CONTRIBUTING.md) | Dev setup, desktop-safety rules, code map, Git conventions |
| 🔒 [SECURITY.md](SECURITY.md) | Trust model and vulnerability reporting |
| 🤖 [AGENTS.md](AGENTS.md) | Persistent instructions for coding agents continuing development |
| 🌈 [docs/procedural.md](docs/procedural.md) | Optional GPU effects & the `.owshader` format |
| 📦 [packaging/README.md](packaging/README.md) | Reversible installer / PKGBUILD specifics |

---

<div align="center">

**Omawall** — *optimize the engine, not the video.* 🦀

MIT licensed · Built in Rust for Omarchy & Hyprland · [Releases](https://github.com/yash1648/omawall/releases)

</div>
