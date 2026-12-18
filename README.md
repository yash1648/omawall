<div align="center">

# 🖼️ Omawall

### A native Rust live wallpaper engine for Omarchy & Hyprland

*Hardware-decoded video, zero-copy GPU rendering, source-true playback — no player subprocesses in sight.*

[![Version](https://img.shields.io/badge/version-0.1.1-blue)](#)
[![License: MIT](https://img.shields.io/badge/license-MIT-green)](LICENSE)
[![Rust edition 2024](https://img.shields.io/badge/rust-2024-orange)](#)
[![Platform: Arch / Omarchy](https://img.shields.io/badge/platform-Arch%20·%20Omarchy-1793d1)](#)
[![Status: pre-release](https://img.shields.io/badge/status-pre--release-yellow)](#-status--known-limitations)

[Quick start](#-quick-start) · [Install](INSTALLATION.md) · [Configuration](#%EF%B8%8F-configuration) · [CLI](#-cli) · [Benchmarks](BENCHMARKS.md) · [Architecture](ARCHITECTURE.md) · [Contributing](CONTRIBUTING.md)

</div>

---

> [!IMPORTANT]
> **Status: tested pre-release, not a production certification.** Video, stills, animations, multi-monitor and DPMS paths are measured and working, and the live Omarchy handoff (including fullscreen suspension and crash recovery) was verified on a real session on 2026-12-18. Physical suspend and battery transitions remain unverified. Read [Omarchy handoff](#-omarchy-handoff-read-this-first) before handing over your desktop.

## ✨ What it does

| | |
|---|---|
| 🎬 **Video** | MP4 · WebM · MKV — H.264, HEVC, VP9, AV1 with seamless looping |
| 🖼️ **Stills** | PNG · JPEG · WebP — drawn once, then **0% CPU forever** |
| 🎞️ **Animation** | GIF · Animated WebP — streamed frame-by-frame, never pre-decoded into RAM |
| 🌈 **Procedural** | Gradient, particles, waves, noise + safe custom parameters *(optional feature)* |
| ⚡ **Hardware path** | AMD VA-API → DRM PRIME → EGLImage → GLES, zero CPU-side RGBA copies |
| 🧠 **Quality-first** | Default profile preserves original resolution, FPS and timestamps. Refresh rate is **not** treated as source FPS |
| 🌙 **Suspension** | Pauses decode + render when the display powers off, the system suspends, or a fullscreen app fully covers an output |
| 🪶 **Lean** | Event-driven single loop (`ppoll`), no polling, no busy-wait, no async runtime, no GUI toolkit |

**Never in the way:** the wallpaper is a native Wayland *background layer* — empty input region, no keyboard focus, no window, no entry in your app switcher.

## 🚀 Quick start

```sh
# 1 — install (pick one; details in INSTALLATION.md)
curl -fsSL https://raw.githubusercontent.com/yash1648/omawall/main/scripts/install-release.sh | bash   # latest release binary, checksum-verified
# …or build from source:
cargo build --release --locked && packaging/install.sh

# 2 — guided first run: pick a wallpaper, optionally save it as default,
#     enable autostart, and hand off from Omarchy's stock background
omawall setup

# 3 — check your session and watch it think
omawall doctor
omawall status
omawall benchmark 10                 # live CPU / memory / GPU sample of the daemon
```

No configuration? The engine starts idle and waits for `set`. Prefer logs? Run `omawall run` in the foreground instead of `omawall start`.

## 🏠 Omarchy handoff — read this first

Omarchy's shell (`omarchy-background`) owns the desktop background by default. Omawall **refuses to paint over another owner** — when `status` shows `blocked_by=omarchy-background`, your media is staged, not rendered.

To temporarily take over the desktop:

```sh
omawall set ~/Pictures/Wallpapers/video.mp4   # stage on every monitor first
omawall handoff                               # suspends the stock still — ALL monitors
omawall status                                # confirm frames are submitting
```

- This calls Omarchy's own `background setSuspended true`. No stock service is stopped, no theme link is rewritten.
- Any other background owner — including an active OWE video layer — **blocks** handoff. Never stack engines, and don't use the stock video picker while handed off.
- Hand back with `omawall restore` (resumes the stock renderer and exits). Normal stop / SIGINT / SIGTERM also attempt restoration.
- After a hard crash, if the stock still is missing: `omarchy-shell background setSuspended false`. (Nothing can guarantee cleanup after `SIGKILL`.)

## 🎛️ CLI

```sh
omawall set /path/to/clip.webm --monitor eDP-1   # per-monitor wallpaper
omawall set ~/Pictures/still.png                 # global wallpaper (all monitors)
omawall pause · resume · toggle                  # transport controls
omawall profile quality|balanced|performance|ultra-saver|custom
omawall set-fps 30                               # implies Custom profile
omawall theme                                    # follow the Omarchy theme background
omawall picker                                   # Omarchy's own background picker menu
omawall reload                                   # re-read config.toml, keep running
omawall benchmark 10                             # 10 s live resource sample
omawall list-monitors · status · doctor · version
omawall restart · stop
```

CLI changes live in memory; `restart` reloads from disk. A `set` reply means *accepted* — check `status` for later decoder errors (`error=…` means that output stopped until the next `set`/`reload`).

<details>
<summary><b>What the <code>status</code> fields mean</b></summary>

| Field | Meaning |
|---|---|
| `backend` | `vaapi-dmabuf`, `software`, `image`, or `gles` |
| `frames` | Buffers submitted for the **current** source |
| `late_8ms` | Renders that started >8 ms after their PTS deadline |
| `skipped` | Presentations omitted by an explicit FPS cap (never in Quality) |
| `submit_us` | Mean CPU time for upload+draw+swap — excludes decode and GPU execution |
| `presented_total` / `discarded_total` / `last_interval_us` | Wayland presentation feedback for the output's lifetime (not reset on source change) |

</details>

## ⚙️ Configuration

Default path: `$XDG_CONFIG_HOME/omawall/config.toml` (usually `~/.config/omawall/config.toml`). Start from [`examples/config.toml`](examples/config.toml). Unknown keys and out-of-range values are rejected, never silently ignored.

```toml
profile = "quality"            # quality | balanced | performance | ultra-saver | custom
scaling = "fill"               # fill (crop) · fit (letterbox) · center · stretch
speed = 1.0                    # 0.1 – 4.0
hardware_acceleration = true
pause_on_fullscreen = true
pause_on_battery = false

[monitors."eDP-1"]             # per-monitor override wins over the global wallpaper
wallpaper = "~/Pictures/Wallpapers/movie.mp4"
```

| Profile | Behavior |
|---|---|
| **Quality** *(default)* | Original resolution & frame rate, source PTS, no caps, no skips |
| **Performance** | Source-true pacing, no caps (identical presentation contract) |
| **Balanced** | Original resolution; optional configured FPS cap |
| **Ultra Saver** | Defaults to a 15 FPS cap; pairs with `pause_on_battery` |
| **Custom** | Full control — `set-fps` switches here automatically |

Scaling, battery, suspend and fullscreen rules are documented in [ARCHITECTURE.md](ARCHITECTURE.md#resource-policy).

## 📊 Performance snapshot

Measured 2026-12-18 on AMD Renoir · isolated Wayland · 1080p source — full methodology in [BENCHMARKS.md](BENCHMARKS.md):

| Workload | CPU¹ | RSS | PSS |
|---|---:|---:|---:|
| Idle / static / paused / display-off | **0.00%** | — | — |
| 1080p30 VA-API | 3.20% | 110.9 MiB | 41.5 MiB |
| 1080p60 VA-API | 6.80% | 110.9 MiB | 44.6 MiB |
| 1080p120 VA-API | 10.60% | 110.3 MiB | 41.3 MiB |
| 4K30 VA-API | 4.40% | 116.2 MiB | 50.0 MiB |
| 1080p30 software | 30.80% | 150.7 MiB | 84.4 MiB |

¹ *% of one logical core.* Hardware-decoded Quality runs: **zero intentional skips, zero compositor discards.** The original <2% CPU / <50 MiB RSS goals were **not** met — quality was never traded for numbers. See [BENCHMARKS.md](BENCHMARKS.md) for the honest accounting.

## ✅ Verify & test

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked                       # 19 unit tests
cargo test --locked --all-features        # 21 unit tests
cargo test --locked --test wayland -- --ignored   # private headless Sway integration
```

> [!TIP]
> Developing? Read [CONTRIBUTING.md](CONTRIBUTING.md) first — especially the desktop-safety rules.

## ⚠️ Status & known limitations

- **SDR only.** PQ/HLG sources are rejected — no HDR output, tone mapping, or color management pipeline yet.
- **No automatic quality reduction.** If hardware can't sustain the source, Omawall reports it via `status` instead of silently degrading.
- **No NVIDIA NVDEC** and no discrete-GPU probing. The integrated GPU driving the display is preferred.
- **Shared decoding:** identical wallpapers on multiple monitors decode **once** and fan out to each output's renderer (measured: same CPU as one output, half the CPU of two separate decoders). Members resync to the live frame after their own pause — no per-output catch-up.
- **Paused state eventually releases resources:** after `idle_release_secs` (default 30 s) of continuous pause the decoder and GPU textures are dropped and reopened on resume (~100 ms). Short pauses still resume instantly.
- **Not yet proven live:** physical suspend/resume, battery transitions, lock screen, theme-switch mid-handoff, 8K throughput, multi-hour leak behavior. (Handoff/restore, real fullscreen pause and SIGKILL recovery *are* live-verified.)
- Decoders run **in-process** (standard native-library risk) — use trusted local media. See [SECURITY.md](SECURITY.md).

## 📚 Documentation map

| Doc | What it covers |
|---|---|
| [INSTALLATION.md](INSTALLATION.md) | Every install method, autostart, update, uninstall, troubleshooting |
| [ARCHITECTURE.md](ARCHITECTURE.md) | Surfaces, event loop, media pipeline, color, trust model, dependencies |
| [BENCHMARKS.md](BENCHMARKS.md) | Measured numbers, methodology, what's *not* proven |
| [PROGRESS.md](PROGRESS.md) | Phase history, validation checkpoint, prioritized backlog, next task |
| [CHANGELOG.md](CHANGELOG.md) | Release history |
| [CONTRIBUTING.md](CONTRIBUTING.md) | Dev setup, safety rules, code map, Git conventions |
| [AGENTS.md](AGENTS.md) | Persistent coding-agent instructions for continuing development |
| [SECURITY.md](SECURITY.md) | Trust model and vulnerability reporting |
| [docs/procedural.md](docs/procedural.md) | Optional GPU effects & the `.owshader` format |
| [packaging/README.md](packaging/README.md) | Reversible installer / PKGBUILD specifics |

## 📄 License

MIT — see [LICENSE](LICENSE).
