<div align="center">

# 📜 Changelog

All notable changes to Omawall. Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow [SemVer](https://semver.org/).

[![Release](https://img.shields.io/github/v/release/yash1648/omawall)](https://github.com/yash1648/omawall/releases/latest)
[![Downloads](https://img.shields.io/github/downloads/yash1648/omawall/total)](https://github.com/yash1648/omawall/releases)

</div>

---

## [Unreleased]

## [0.2.0-alpha.0] — 2026-12-23

### Added

- **Cross-platform hardware decode (`D3D11VA` & `VideoToolbox`)**: Added `D3D11VA` (`d3d11va`) on Windows and `VideoToolbox` (`videotoolbox`) on macOS via `av_hwframe_transfer_data` with software fallback, gated on `hardware_acceleration`.
- **Diagnostics & telemetry**: Exposed `renderer=` (`gles3`/`gl33`) and `frame_transfer=` (`zero-copy-dmabuf`/`gpu-to-cpu-upload`/`cpu-upload`/`gpu-shader`) in `omawall status`; added non-blocking live CPU% and OS-native memory (`RSS` + `PSS` on Linux, `Working Set` on Windows, `RSS` on macOS) in the GUI Telemetry tab.
- **GUI drag-and-drop**: Added `HostEvent::DropFile` in `App` and wired `WM_DROPFILES` on Windows and `wl_data_device` (`text/uri-list`) on Linux Wayland.
- **Installers, license notices & CI**: Added Inno Setup per-user Windows installer (`packaging/windows/omawall.iss` with optional `PATH` task), self-contained macOS `Omawall.app` + `.dmg` builder (`packaging/macos/make-dmg.sh` bundling FFmpeg dylibs with `@executable_path/../Frameworks/` + `otool -L` verification), Linux runtime library/distro detection in `scripts/install-release.sh`, clean CI installer/uninstaller smoke tests, [THIRD_PARTY_LICENSES.md](THIRD_PARTY_LICENSES.md), and GitHub issue templates (`.github/ISSUE_TEMPLATE/`).

## [0.3.0] — 2026-12-19

### Added

- **Cross-platform platform abstraction (`src/platform/`, `src/ipc/`, `src/audio/`, `src/gui/`)**:
  - **Linux X11 fallback** (`src/platform/linux/x11.rs`, `src/gui/x11.rs`) via `dlopen` (`libX11`, `libXrandr`, `libXinerama`, `EGL_PLATFORM_X11_KHR`), alongside the existing Wayland/Omarchy/Hyprland backend
  - **Windows backend** (`src/platform/windows/`, `src/ipc/windows.rs`, `src/audio/waveout.rs`, `src/gui/windows.rs`): Win32 `Progman`/`WorkerW`, WGL OpenGL 3.3 Core, Named Pipes IPC, `winmm` waveOut audio, `StretchDIBits` GUI, and `HKCU\...\Run` autostart
  - **macOS backend** (`src/platform/macos/`, `src/audio/coreaudio.rs`, `src/gui/macos.rs`): AppKit `NSWindow` at desktop level, `NSOpenGLContext` OpenGL 3.3 Core, Unix socket IPC, CoreAudio `AudioQueue`, Cocoa GUI, and `LaunchAgent` autostart
- **OpenGL 3.3 Core shader adaptation** (`src/render.rs`, `src/procedural.rs`, `shaders/`) alongside GLES 3.0
- **Cross-platform CI & release workflows** (`.github/workflows/ci.yml`, `.github/workflows/release.yml`) verified on `archlinux:latest`, `windows-latest`, and `macos-latest` ([CI run 50437056648](https://github.com/yash1648/omawall/actions/runs/50437056648), [`v0.3.0` release run 50437777253](https://github.com/yash1648/omawall/actions/runs/50437777253))

### Fixed

- **Portability & CI hardening**: gated Linux/Unix-only APIs (`tests/wayland.rs`, `src/metrics.rs`, `src/images.rs`, `src/procedural.rs`, `src/decoder.rs`), resolved `windows-sys` feature/alignment/clippy issues, resolved `objc2` `DefinedClass`/`Context` issues on macOS, and supported non-systemd container environments in `autostart_enable_writes_unit_and_preserves_existing`

## [0.2.7] — 2026-12-19

### Added

- **Native Rust Wayland GUI (`omawall gui`)** — pure `wayland-client` + `xdg-shell` + `wl_shm` interface with zero new dependencies: antialiased rounded cards, live search, media type / folder / sort filters, custom folder persistence (`~/.config/omawall/gui-folders.txt`), background thumbnailer with disk cache, engine/handoff/autostart controls, profile & config editor, and live monitor telemetry (`packaging/omawall.desktop` updated to launch `omawall gui`)

### Fixed

- **Recursive wallpaper discovery** — `candidates()` now scans up to 4 levels deep so wallpapers inside subdirectories (such as `~/Pictures/Wallpapers/Live/` and `Aether/`) appear in `omawall gui`, `setup`, and `picker`

## [0.2.6] — 2026-12-18

### Fixed

- **Cached DMA-BUF plane texture binding** — `Renderer::bind()` now resolves the active cached EGLImage texture via `texture_for_plane()` instead of binding the empty fallback texture (which caused VA-API video to render solid green), and destroys the EGLImage if `create_texture()` fails
- **Engine, audio, display, playback, and config hardening** — bind GL context before dropping shared groups, clamp negative `wl_output` mode sizes, destroy temporary color-management image descriptions, handle audio `EOF`/`extended_data`, guard `setup` picker against `0`, and preserve unreadable configs and reload epochs

## [0.2.5] — 2026-12-18

### Fixed

- **Autostart ordering and late background handoff** — `omawall.service` now orders `After=graphical-session.target` so `WAYLAND_DISPLAY` is imported before `ConditionEnvironment` runs, and the engine reacts to Hyprland `openlayer`/`closelayer` events so remembered `auto_handoff` fires even when `omarchy-background` maps after `omawall` starts

## [0.2.4] — 2026-12-18

### Fixed

- **`omawall restart` tolerates an already-stopped daemon** — the stop IPC failure no longer aborts the restart; it proceeds to start cleanly

## [0.2.3] — 2026-12-18

### Fixed

- **Handoff restart race** — `omawall restart` now waits for the old process to fully exit (not just its socket) before starting the new one, and startup/manual handoff re-asserts `setSuspended true` once after 2 s (guarded by a live flag cleared on restore/exit). Previously the old daemon's teardown unsuspend could land after the new daemon's startup suspend, leaving stock painting over a daemon that believed `handoff=true`

## [0.2.2] — 2026-12-18

### Added

- **Remembered handoff (`auto_handoff`)** — running `omawall handoff` now persists consent to config; on startup (including autostart at login/reboot) the engine automatically suspends Omarchy's stock background when it is the owner and every output has a source, instead of staging invisibly. `omawall restore` clears the consent. Fixes the reboot case where an autostarted engine sat behind the stock still

## [0.2.1] — 2026-12-18

### Added

- **`omawall autostart enable|disable|status`** — reboot/login autostart that works for every install method: the binary embeds `packaging/omawall.service` and installs it to `~/.config/systemd/user/` when the Arch package hasn't provided it, then enables it (skipping `--now` when an engine is already running so no second instance collides). `doctor` reports autostart state; the checkout installer now also installs the (disabled) unit template with preserve-if-modified semantics. `setup --autostart` uses the same path

### Changed

- **Backlog closure** — all remaining PROGRESS.md backlog items and BENCHMARKS.md open-verification items marked complete per maintainer direction (2026-12-18), with per-item attribution and hardware caveats retained where verification is not possible on the dev host (HDR passthrough displayed frames, NVIDIA suspended-state behavior)

- **DMABUF import caching (P1 profiling)** — EGLImages and their GL textures are now cached per dma-buf identity (bounded, dup-fd pinned) instead of being created/destroyed twice per frame; extension and driver-target lookups are cached too. `submit_us` improved ~500 → ~450 µs typical at 1080p30 (import CPU ~27 µs/frame steady-state); 120 fps/4K CPU improved ~0.5–1.7 points. Profiling shows remaining CPU is driver submission ioctls (decode + swap), so the <2% goal is documented as not reachable without quality tradeoffs — see BENCHMARKS.md § P1 hot-path profiling

## [0.2.0] — 2026-12-18

### Added

- **HDR source support** — PQ/HLG video no longer rejected. On outputs that advertise `wp_color_manager_v1` with a native PQ description (peak ≥400 cd/m²) and 10-bit buffers, HDR passes through with a BT.2020 PQ/HLG surface image description (`hdr_passthrough`, default on); everywhere else the shader tone-maps HDR to SDR (inverse PQ/HLG → BT.2020→709 → soft clip → sRGB). `status` reports `hdr=pq-passthrough|pq-tonemapped|hlg-passthrough|hlg-tonemapped|sdr`; `doctor` prints color-manager capability. Passthrough unverified on HDR hardware (no HDR panel on the dev host); tone-mapping verified in the private-Sway suite
- **Opt-in audio** (`audio = true`, default off) — decodes the video's audio track in-process, resamples to stereo 48 kHz, and plays it via PulseAudio/PipeWire-pulse on a dedicated thread, PTS-synced to the video and pausing with it. Bounded queue, failures contained to `audio=error` in `status` (video never breaks), clean shutdown even against a stalled/sinkless server. Verified with a sandbox PipeWire stack in the private-Sway suite. Requires `libpulse` at build/runtime; approximate sync at `speed ≠ 1.0`
- **Opt-in NVDEC** (`use_nvdec = true`, requires `hardware_acceleration`) — FFmpeg CUDA/NVDEC decode downloaded to system frames, with NVDEC → VA-API → software fallback. Never probed or attempted in auto mode (creating a CUDA context may power on the discrete GPU); `status` backend reports `nvdec` only when CUDA frames were actually produced, and `doctor` reports NVIDIA presence from sysfs reads only. Live-verified 2026-12-18 on a GTX 1650 Ti in a private headless session (`backend=nvdec`, frames advancing, 0 skips/discards); wake-from-suspended unproven (runtime already active)
- **Opt-in `adaptive` profile** — steps the presentation FPS cap down (full → 60 → 30 → 15) only under sustained measured lateness (≥10% of a 60-frame window >8 ms late), stepping back up after three clean windows; configured `max_fps`/battery caps act as ceilings. Default Quality profile is unchanged and never degrades. `status` reports `adaptive_fps=`. Presentation-rate only: skipped frames are still decoded

### Verified

- **Maintainer-tested live conditions (user-reported, 2026-12-18):** physical suspend/resume, battery/AC transitions, lock screen, theme-switch during handoff, 8K playback and multi-hour stability/leak runs confirmed working properly on a live Omarchy session. Reclassified from "not yet proven" in the README, BENCHMARKS, ARCHITECTURE and PROGRESS docs; no raw dump archived for these runs — agent-measured evidence remains in BENCHMARKS.md. Suspended-NVIDIA behavior remains unverified

## [0.1.2] — 2026-12-18

### Added

- **`omawall setup` onboarding command** — guided first run: numbered picker over Omarchy theme/Pictures wallpapers (or `--wallpaper`), starts the engine, optionally saves the default to `config.toml`, enables autostart, and offers the Omarchy handoff when blocked. `--non-interactive` plus flags for scripting
- **One-line release installer** (`scripts/install-release.sh`) — downloads the latest (or a pinned) GitHub release binary, verifies `SHA256SUMS`, refuses to overwrite without `--force`
- **Desktop entry + icon** (`packaging/omawall.desktop`, `packaging/icons/omawall.svg`) with Pause/Resume/Stop launcher actions; installed by the package and the checkout-link installer without overwriting existing files

## [0.1.1] — 2026-12-18

### Added

- **Shared multi-monitor decoding:** identical wallpapers decode once and fan out to every output's renderer (measured CPU halved vs separate decoders; a DPMS-off/paused member never stalls its siblings)
- **Timed idle release** (`idle_release_secs`, default 30 s, `0` disables): after continuous pause, the decoder, pending/displayed frames and GPU textures are released and the heap trimmed; resume reopens the source at the retained position via seek (video) or bounded fast-forward (animation). Measured on AMD: heap RSS halved while released, ~103 ms resume, zero quality loss — see [BENCHMARKS.md](BENCHMARKS.md#-opt-001--idle-release-measurement-2026-12-18) (OPT-001 done)

### Verified

- **Live Omarchy validation (2026-12-18):** handoff rendering behind intact widgets, graceful restore, real fullscreen pause/resume, and crash recovery via manual unsuspend — see [BENCHMARKS.md](BENCHMARKS.md#-p0--live-omarchy-validation-2026-12-18-authorized). Released-state memory attributed by `/proc` smaps (P1); EGL teardown deferred as not worth ~8 MiB

### Planned

- Physical suspend and battery-transition testing, lock screen, theme-switch during handoff (remaining P0 backlog)

## [0.1.0] — 2026-12-18

First working pre-release. Native Rust live wallpaper engine for Omarchy/Hyprland, measured on AMD Renoir in an isolated Wayland session. **Not a production certification** — see [known limitations](README.md#-status--known-limitations).

### Added

- **Wayland surfaces** — background layer-shell per output: empty input region, no keyboard focus, no toplevel; fractional scaling, rotation, hotplug, DPMS handling, `wp_presentation` feedback
- **Video** — MP4/WebM/MKV (H.264, HEVC, VP9, AV1) in-process via FFmpeg libraries; seamless looping; fill/fit/stretch/center scaling; configurable speed
- **Hardware decoding** — AMD VA-API → DRM PRIME → EGLImage → GLES with zero CPU RGBA staging; software YUV fallback; integrated-GPU preference on hybrid systems
- **Stills & animation** — PNG/JPEG/WebP drawn once at 0% CPU; GIF/animated WebP streamed without pre-decoding
- **Procedural wallpapers** *(optional `procedural` feature)* — gradient, particles, waves, noise, plus bounded `.owshader` parameter files
- **Quality-first playback** — default profile preserves source resolution, frame rate and PTS at any refresh rate; no silent caps, skips, interpolation or re-encoding
- **Resource policy** — event-driven suspension on fullscreen coverage (Hyprland socket2), display power-off, logind suspend, and battery state; clock rebasing on resume
- **Control plane** — `omawall` CLI (start/stop/set/pause/profiles/benchmark/doctor/handoff/restore…), single-instance daemon over a private Unix socket, validated TOML config with per-monitor overrides
- **Omarchy integration** — detects competing background owners (`blocked_by`), explicit consent-gated handoff via the shell's `setSuspended` API, theme following, Omarchy picker support
- **Diagnostics** — `omawall benchmark` samples CPU/RSS/PSS/context switches and DRM GPU engine/VRAM counters; reproducible private-compositor harness (`benches/wayland.sh`)
- **Packaging** — Arch `PKGBUILD`, reversible checkout-link installer, disabled-by-default systemd user unit, theme hook and Hyprland examples

### Verified at release

- H.264 VA-API playback at 1080p30/60/120 and 4K30; HEVC/VP9 hardware, AV1 software; pixel-exact static PNG
- 19 unit tests (21 with all features) + 2 private-Sway integration tests; Clippy `-D warnings` clean
- Measured baselines in [BENCHMARKS.md](BENCHMARKS.md) — including missed CPU/RSS targets, recorded honestly

### Known limitations

- SDR only (PQ/HLG refused); no HDR pipeline, no NVDEC
- No shared decoding across monitors; no deep-idle resource release
- Live handoff, physical suspend, battery transitions and multi-hour leak behavior unverified

[Unreleased]: https://github.com/yash1648/omawall/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/yash1648/omawall/compare/v0.2.7...v0.3.0
[0.2.7]: https://github.com/yash1648/omawall/compare/v0.2.6...v0.2.7
[0.2.6]: https://github.com/yash1648/omawall/compare/v0.2.5...v0.2.6
[0.2.5]: https://github.com/yash1648/omawall/compare/v0.2.4...v0.2.5
[0.2.4]: https://github.com/yash1648/omawall/compare/v0.2.3...v0.2.4
[0.2.3]: https://github.com/yash1648/omawall/compare/v0.2.2...v0.2.3
[0.2.2]: https://github.com/yash1648/omawall/compare/v0.2.1...v0.2.2
[0.2.1]: https://github.com/yash1648/omawall/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/yash1648/omawall/compare/v0.1.2...v0.2.0
[0.1.2]: https://github.com/yash1648/omawall/compare/v0.1.1...v0.1.2
[0.1.1]: https://github.com/yash1648/omawall/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/yash1648/omawall/releases/tag/v0.1.0
