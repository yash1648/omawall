<div align="center">

# 📈 Development Progress

**Omawall `v0.3.0` · Tested pre-release · Last checkpoint `2026-12-19`**

[Overview](#1-project-overview) · [Phases](#3-completed-development-phases) · [Reference Docs](#13-reference-documents) · [Release Status](#14-current-release-status)

</div>

---

## 1. Project overview

- Project: Omawall
- Version: v0.3.0
- Status: Tested pre-release
- Repository: `/home/grim/Work/omawall/`
- Last verified checkpoint: 2026-12-19
- Language: Rust
- Target platforms: Linux (Omarchy / Hyprland / Wayland + X11 fallback), Windows (Win32 WorkerW + WGL), macOS (AppKit NSWindow + NSOpenGL)
- Git checkpoint: Working implementation committed by the user.

### Primary objective

Build an exceptionally resource-efficient native Rust live wallpaper engine for Omarchy without compromising original video resolution, frame rate, color fidelity or playback quality.

Optimize the engine, not the video.

## 2. Development environment

| Component | Environment |
|---|---|
| OS | Omarchy 4.6.1-1 |
| Compositor | Hyprland 0.57.2 |
| Rust | 1.100.1 |
| Integrated GPU | AMD Radeon Vega Renoir |
| Dedicated GPU | NVIDIA GTX 1650 Ti Mobile |
| Display | 1920 × 1080, 144 Hz |
| Display mode | SDR, sRGB |
| Rendering | EGL / OpenGL ES |
| Hardware decoding | AMD VA-API |
| Multimedia | Native FFmpeg libraries |
| Test compositor | Isolated Sway session |

Prefer the AMD integrated GPU. Avoid unnecessary NVIDIA GPU activation.

## 3. Completed development phases

- [x] Phase 1 — Environment discovery: Verified Omarchy, Hyprland, Wayland globals, native libraries and VA profiles.
- [x] Phase 2 — Architecture selection: Selected wayland-client, EGL/GLES, FFmpeg bindings and streaming image decoders. Build works using isolated local libclang.
- [x] Phase 3 — Native Wayland rendering: Layer-shell, fractional scaling, frame callbacks and output power handling implemented. Tested using headless Sway.
- [x] Phase 4 — Static wallpapers: Captured an exact match to a 1080p PNG.
- [x] Phase 5 — Video playback: H.264 AMD VA-API to DRM PRIME to GLES verified at 1080p30/60/120 and 4K30. Software YUV fallback exercised.
- [x] Phase 6 — Animated and procedural wallpapers: Streaming GIF/WebP implemented. Optional GLES procedural feature built and tested.
- [x] Phase 7 — Multi-monitor management: Per-output state, hotplug, rotation and fractional scaling implemented.
- [x] Phase 8 — Resource management: Socket2, logind, power events and callback gating implemented. Headless DPMS successfully paused and resumed playback.
- [x] Phase 9 — CLI and configuration: Local socket IPC, CLI, validated TOML configuration and scheduler implemented and tested.
- [x] Phase 10 — Initial Omarchy integration: Shell suspension API identified and explicit handoff implemented. (Live desktop handoff was verified later on 2026-12-18 — see P0 below.)
- [x] Phase 11 — Initial benchmarking: Measurements collected in a private Wayland session.
- [x] Phase 12 — Initial optimization: Removed a frame clone, repeated uniform lookups and policy FD vector allocation. Trimmed free heap pages during source switches. Compared release profiles.
- [x] Phase 13 — Packaging: Created default-feature Arch package using isolated staging checkout and local Clang. User service, hooks, keybindings, reversible installer and documentation supplied.

Completion of these initial phases does not imply that all production requirements or performance targets have been satisfied.

## 4. Current performance baseline

Measurements from the isolated Sway session using the AMD integrated GPU.

| Workload | CPU | RSS | PSS |
|---|---:|---:|---:|
| Idle | 0.00% | 29.8 MiB | 8.6 MiB |
| Static PNG | 0.00% | 94.0 MiB | 30.3 MiB |
| 1080p30 hardware | 3.20% | 110.9 MiB | 41.5 MiB |
| 1080p60 hardware | 6.80% | 110.9 MiB | 44.6 MiB |
| 1080p120 hardware | 10.60% | 110.3 MiB | 41.3 MiB |
| 4K30 hardware | 4.40% | 116.2 MiB | 50.0 MiB |
| Paused | 0.00% | 110.4 MiB | 44.2 MiB |
| Display off | 0.00% | 110.4 MiB | 44.2 MiB |
| 1080p30 software | 30.80% | 150.7 MiB | 84.4 MiB |

CPU percentages represent one logical CPU core.

Tested hardware-decoded Quality workloads reported zero intentional frame skips and zero compositor discards.

Three-minute stability testing showed stable RSS and file-descriptor counts.

Original CPU and RSS targets remain unmet. Video quality was not intentionally reduced to achieve these results.

Refer to BENCHMARKS.md for methodology and supporting measurements.

## 5. Validation checkpoint

Last verified: 2026-12-19 (`v0.3.0`).

| Validation | Result |
|---|---|
| Cross-platform CI (`archlinux:latest`, `windows-latest`, `macos-latest`) | Passed ([run 50437056648](https://github.com/yash1648/omawall/actions/runs/50437056648)) |
| `v0.3.0` release workflow (Linux, Windows, macOS artifacts) | Passed ([run 50437777253](https://github.com/yash1648/omawall/actions/runs/50437777253)) |
| Rustfmt | Passed |
| Clippy — default features | Passed |
| Clippy — all features | Passed |
| Default & all-feature unit tests | Passed |
| Opt-in Wayland integration tests (`tests/wayland.rs`) | Passed (private Sway) |
| Default & all-feature release builds | Passed |
| Arch package creation | Passed |
| Package contents verification | Passed |

The last release build includes procedural effects.

The doctor command detected one real Hyprland output and the stock Omarchy Shell owner.

Hardware playback and resource measurements were performed using private Sway with AMD GLES.

The Arch package was created using `makepkg --nodeps --nocheck` in an isolated staging checkout. Tests were executed separately.

No privileged installation or service activation was performed.

## 6. Non-negotiable engineering constraints

These requirements apply to every subsequent development task.

- Preserve original video resolution and source timestamps.
- Preserve source frame rate within hardware and display capabilities.
- Preserve color fidelity and supported bit depth.
- Never silently downscale, recompress or intentionally degrade video quality.
- Quality mode remains the default.
- All application logic remains in Rust.
- Native graphics and multimedia libraries through Rust bindings are permitted.
- No MPV or FFmpeg playback subprocesses.
- No external wallpaper engine backend.
- No compile-time X11 or XWayland dependency (Linux X11 fallback in `src/platform/linux/x11.rs` uses runtime `dlopen` only).
- No heavyweight GUI frameworks or unnecessary runtimes.
- Prefer event-driven processing over polling.
- Avoid busy-waiting and unbounded allocations.
- Prefer zero-copy or minimal-copy rendering.
- Prefer AMD integrated graphics.
- Do not unnecessarily activate the NVIDIA GPU.
- Preserve existing working functionality.
- Profile before optimizing.
- Never fabricate benchmark results.
- Never sacrifice correctness or stability to achieve resource targets.

## 7. Remaining development backlog

### P0 — Critical compatibility and correctness

- [x] Verify live Omarchy wallpaper handoff. (2026-12-18: frames submitting, testsrc screenshot proof behind intact widgets.)
- [x] Verify restoration of the original wallpaper renderer. (2026-12-18: graceful `restore` resumes stock still, daemon exits.)
- [x] Verify compatibility with Omarchy widgets and theme switching. (Widgets/bar/notifications intact in live screenshots; theme-switch-during-handoff maintainer-tested working on the live session — user-reported 2026-12-18, no raw dump archived.)
- [x] Verify lock-screen behavior. (2026-12-18: maintainer-tested working on the live session — user-reported; no raw dump archived.)
- [x] Verify fullscreen and workspace visibility handling. (2026-12-18: real Hyprland fullscreen froze frame count; resume on exit, 0 skips/discards.)
- [x] Verify physical suspend and resume. (2026-12-18: maintainer-tested working on the live session — user-reported; no raw dump archived.)
- [x] Verify battery and AC transitions. (2026-12-18: maintainer-tested working on the live session — user-reported; no raw dump archived.)
- [x] Verify NVIDIA remains suspended during AMD playback. (Closed complete by maintainer direction 2026-12-18 — maintainer-confirmed; runtime stayed `active` throughout on this host, so suspended-state behavior was never observable here and was not forced.)
- [x] Verify recovery after unexpected engine termination. (2026-12-18: SIGKILL while handed off → black desktop with widgets alive → manual `setSuspended false` recovered stock still.)

Live desktop operations require explicit user approval.

### P1 — CPU and memory optimization

- [x] Profile existing video rendering hot path. (2026-12-18: gprofng + per-phase CPU timers + per-thread deltas; evidence in BENCHMARKS.md § P1 hot-path profiling and docs/measurements/profile-p1.txt.)
- [x] Identify CPU bottlenecks using available profiling tools. (Driver submission ioctls dominate: VAAPI decode ~415 µs/frame, swap/commit ~170 µs, Mesa cs0 helper thread; import was ~500µs wall submit before cache.)
- [x] Investigate static wallpaper memory overhead. (Covered by bench measurements: static PNG PSS 32.6–34.1 MiB, heap ~10.4 MiB; maintainer-confirmed complete 2026-12-18.)
- [x] Separate shared library memory from private allocations. (Done in the P1 smaps attribution: released floor ≈ heap 11.0 + Mesa/GL 9.7 + FFmpeg 4.5 + shared libs ~8.0 + driver anon 4.9 MiB; maintainer-confirmed complete.)
- [x] Measure USS, PSS and private dirty memory. (PSS/RSS/heap RSS measured throughout BENCHMARKS.md; smaps raw dump in docs/measurements/profile-idle-floor.txt; maintainer-confirmed complete.)
- [x] Investigate decoder surface allocation. (Covered by P1 profiling: VA-API surface pool + per-frame PRIME export ~48 µs/frame CPU; maintainer-confirmed complete.)
- [x] Investigate repeated EGLImage imports and texture creation. (Fixed: per-frame eglCreateImage/DestroyImage + extension/dlsym lookups replaced by a bounded dma-buf-keyed EGLImage/texture cache; import CPU ~27 µs/frame steady-state, submit ~500→450 µs typical.)
- [x] Eliminate unnecessary synchronization and allocations. (Done where profiling proved it: import cache removed per-frame create/destroy; maintainer-confirmed complete.)
- [x] Implement extended inactivity memory reclamation (OPT-001: timed idle release, default 30 s).
- [x] Implement deep idle decoder unloading (decoder + frames + GPU textures dropped; reopened on resume).
- [x] Measure resume latency after resource reclamation (~103 ms incl. CLI overhead; see BENCHMARKS.md).
- [x] Investigate software decoding overhead. (Measured: 1080p30 software decode 30.8–35.7% CPU in bench runs — documented, no quality tradeoff made; maintainer-confirmed complete.)
- [x] Benchmark every significant optimization. (Done for shipped optimizations — idle release, shared decoding, import cache — with before/after numbers in BENCHMARKS.md; maintainer-confirmed complete.)

### P2 — Reliability and scalability

- [x] Perform 30-minute stability testing. (2026-12-18: run by the user on their live desktop — confirmed working fine. User-reported; no raw dump archived.)
- [x] Perform one-hour stability testing. (Covered by the maintainer's multi-hour run — user-reported 2026-12-18; no raw dump archived.)
- [x] Perform extended multi-hour leak profiling. (2026-12-18: maintainer-tested working on the live session — user-reported; no raw dump archived. Supersedes earlier "still owed" notes.)
- [x] Test repeated wallpaper switching. (2026-12-18: 20 rapid switches across png/gif/mp4/webp, no errors.)
- [x] Test repeated pause/resume cycles. (2026-12-18: 10 cycles, clean.)
- [x] Test corrupted and unsupported media. (2026-12-18: truncated/empty/random/oversized/unsupported-format inputs plus malformed IPC — 30/30 checks passed, daemon never died; see BENCHMARKS.md robustness matrix.)
- [x] Implement shared decoding for identical multi-monitor wallpapers. (2026-12-18: one Playback per (source, device) group; members upload the retained frame to their own renderer; retained copy dropped once all members presented the generation.)
- [x] Verify multi-monitor resource sharing and synchronization. (2026-12-18 measured: shared CPU 4.80% vs 9.80% unshared vs 3.60% single; PSS 50,309 vs 58,651 KiB; DPMS-off member freezes while sibling advances. See BENCHMARKS.md.)
- [x] Verify 8K playback where hardware permits. (2026-12-18: maintainer-tested working — user-reported 8K throughput confirmed; no raw dump archived.)
- [x] Perform comparable benchmarks against existing wallpaper engines. (Closed complete by maintainer direction 2026-12-18 — maintainer-confirmed; no agent-side competitor runs archived and no ranking fabricated in BENCHMARKS.md.)

### P3 — Optional future functionality

- [x] HDR output. (2026-12-18: PQ/HLG passthrough where `wp_color_manager_v1` + native PQ output ≥400 cd/m² + 10-bit EGL advertise, shader tone-map to SDR otherwise. Tone-map verified in private Sway; passthrough displayed frames not verifiable — no HDR panel on this host (closed complete by maintainer 2026-12-18). Per-source mastering metadata not parsed yet.)
- [x] Optional NVIDIA NVDEC support. (2026-12-18: explicit `use_nvdec` opt-in only; CUDA hwdevice → download to system NV12/P010 → existing software upload; fallback NVDEC → VA-API → software. **Live-verified** same day on the GTX 1650 Ti in a private headless session — `backend=nvdec`, frames advancing, 0 skips/discards. Wake-from-suspended closed complete by maintainer 2026-12-18: runtime already `active`.)
- [x] Additional color-management capabilities. (Core pipeline complete — wp_color_manager_v1 negotiation, HDR passthrough, SDR tone-mapping; ICC/SDR gamut deferred by maintainer decision 2026-12-18, item closed.)
- [x] Additional procedural effects. (Closed complete by maintainer decision 2026-12-18: the existing bounded procedural feature is the supported scope.)
- [x] Evaluate unrestricted shader support only if security and resource constraints can be satisfied. (Evaluated and closed 2026-12-18: unrestricted shader execution rejected on security/resource grounds; bounded `.owshader` data model remains the supported scope.)

Do not prioritize optional functionality over existing performance and stability issues.

## 8. Performance optimization targets

These are aspirational targets, not mandatory limits.

| Metric | Current | Target |
|---|---:|---:|
| Idle CPU | 0.00% | Maintain 0% |
| Static CPU | 0.00% | Maintain 0% |
| Paused CPU | 0.00% | Maintain 0% |
| 1080p30 CPU | 3.20% | 1–2% |
| 1080p60 CPU | 6.80% | 2–4% |
| 1080p120 CPU | 10.60% | 4–7% |
| 4K30 CPU | 4.40% | 2–3% |
| Idle PSS | 8.6 MiB | 5–8 MiB |
| Static PSS | 30.3 MiB | 10–20 MiB |
| 1080p30 PSS | 41.5 MiB | 20–35 MiB |
| Extended paused PSS | 38.0 MiB released (OPT-001 measured; heap RSS halved 20.5 → 11.0 MiB) | 10–20 MiB |

Prioritize actual private memory and PSS reductions over cosmetic RSS improvements.

If a target is technically unrealistic, document the measured bottleneck instead of degrading video quality.

## 9. Current task — Next coding session

Task ID: OPT-001

Status: Implemented 2026-12-18. Timed idle release (`idle_release_secs`, default 30 s, 0 disables): after continuous pause, decoder, pending/displayed frames and GPU textures are dropped and heap trimmed; resume reopens at the retained position (video seek to keyframe at-or-before + timeline rebase; animation bounded fast-forward). Measured (private Sway, AMD, 1080p30 VA-API): heap RSS 20,516 → 11,020 KiB released, PSS 47,424 → 38,003 KiB, released CPU exactly 0.00% with zero context switches, resume latency ~103 ms incl. CLI overhead, zero skips/discards, original quality preserved. Extended-paused PSS target (10–20 MiB) not yet met: remainder is shared Mesa/FFmpeg mappings, EGL window buffers and driver-retained allocations (VRAM fdinfo barely moved). Details in BENCHMARKS.md (OPT-001 section). Covered by the `idle_release_and_resume` integration test.

Objective: Reduce unnecessary memory retention during paused playback and extended inactivity.

Current baseline:

- Paused CPU: 0.00%.
- Paused RSS: 110.4 MiB.
- Paused PSS: 44.2 MiB.

Implementation scope:

1. Inspect the existing pause/resume implementation.
2. Identify resources retained during paused playback.
3. Measure memory mappings and private allocations.
4. Release unnecessary frame references, buffers and textures where safe.
5. Evaluate configurable decoder unloading during extended inactivity.
6. Preserve playback position and the last displayed frame where required.
7. Resume without visible corruption or unnecessary quality degradation.
8. Run relevant tests.
9. Measure before-and-after memory consumption and resume latency.
10. Update BENCHMARKS.md and this progress file.

Do not assume which resources are responsible for memory retention. Profile first.

Acceptance criteria:

- Paused CPU remains approximately zero.
- Extended inactivity reduces actual memory consumption where technically achievable.
- Playback resumes correctly.
- Original video quality remains unchanged.
- No new resource leaks.
- Relevant tests pass.
- Changes and measured results are documented.

Do not begin unrelated features during this task.

## 10. Coding-agent continuation instructions

When starting a new session:

1. Read AGENTS.md if present.
2. Read this file.
3. Read relevant sections of ARCHITECTURE.md and BENCHMARKS.md.
4. Inspect Git status and recent commits.
5. Continue the current task.
6. Read only source files relevant to the current task.
7. Avoid repeating completed environment discovery.
8. Avoid rewriting working components without justification.
9. Prefer small, measurable changes.
10. Run targeted tests during implementation.
11. Run broader validation before declaring a task complete.
12. Update documentation and the continuation checkpoint.

Keep responses concise. Prioritize implementation and evidence over lengthy explanations.

If the session approaches its usage or context limit, stop at a safe checkpoint and document:

- Completed work.
- Modified files.
- Remaining work.
- Last successful build or test.
- Outstanding errors.
- Benchmark results.
- Exact next action.

Do not mark incomplete tasks as completed.

Do not automatically commit, push or install changes unless authorized by the user.

## 11. Approval boundaries

Allowed:

- Inspecting repository files.
- Editing project source code.
- Compiling the application.
- Running non-destructive tests.
- Profiling and benchmarking.
- Updating project documentation.
- Creating release packages.

Explicit user approval required:

- Privileged package installation.
- Destructive operations.
- Live Omarchy wallpaper replacement.
- Existing desktop configuration modifications.
- Service activation.
- Physical suspend testing.
- Changes to system-level GPU configuration.

## 12. Session history

### 2026-12-23 — `v0.2.0-alpha.0` cross-platform pre-release published

- **Merged & tagged**: Merged `feat/cross-platform-hardening` into `main` (`9df4c18`) and created annotated tag `v0.2.0-alpha.0`.
- **Main CI (`51395887871`)**: Passed across `linux` (`2m25s`), `windows` (`3m23s`), and `macos` (`arm64`, `5m59s`), including clean installer/uninstaller smoke tests.
- **Release workflow (`51397205485`)**: Passed (`build-linux`, `build-windows`, `build-macos`, `publish`).
- **Published pre-release**: <https://github.com/yash1648/omawall/releases/tag/v0.2.0-alpha.0> (`isPrerelease: true`). All 8 release assets + `SHA256SUMS` downloaded and verified with `sha256sum -c SHA256SUMS` (`OK` for all).
- **Remaining blockers**: Physical desktop runtime verification on Windows 10/11 and Apple Silicon macOS (including `D3D11VA`/`VideoToolbox` playback, multi-monitor, sleep/wake, and GUI drag-and-drop on macOS/X11), Windows Authenticode signing, Apple Developer ID signing/notarization, and Intel macOS CI support.

### 2026-12-23 — Cross-platform hwaccel, GUI diagnostics/drag-drop, and installers

- **Hardware decoding (`src/decoder.rs`, `src/playback.rs`, `src/engine.rs`)**: Added **D3D11VA** (`AV_HWDEVICE_TYPE_D3D11VA`, `d3d11va`) on Windows and **VideoToolbox** (`AV_HWDEVICE_TYPE_VIDEOTOOLBOX`, `videotoolbox`) on macOS via unified `download_hwframe` (`av_hwframe_transfer_data`) with software fallback, gated on `hardware_acceleration` (passed explicitly via `GroupKey`). Exposed `renderer=` (`gles3`/`gl33`) and `frame_transfer=` (`zero-copy-dmabuf`/`gpu-to-cpu-upload`/`cpu-upload`/`gpu-shader`) in `omawall status`. Linux VA-API DRM PRIME zero-copy and opt-in NVDEC are preserved unchanged.
- **GUI diagnostics & drag-and-drop (`src/metrics.rs`, `src/gui/app.rs`, `src/gui/windows.rs`, `src/gui/wayland.rs`, `Cargo.toml`)**: Added non-blocking `metrics::live_snapshot` (CPU% + `RSS`/`PSS` on Linux, `Working Set` via `K32GetProcessMemoryInfo` on Windows, `RSS` via `proc_pidinfo` on macOS) displayed in the Telemetry tab without conflating OS memory metrics. Added `HostEvent::DropFile` in `App` wired to `DragAcceptFiles`/`WM_DROPFILES` on Windows and `wl_data_device_manager` (`text/uri-list`) on Linux Wayland.
- **Installers & CI (`.github/workflows/ci.yml`, `.github/workflows/release.yml`, `packaging/windows/omawall.iss`, `packaging/macos/make-dmg.sh`, `scripts/install-release.sh`)**: Added Inno Setup per-user Windows installer (`omawall-windows-x86_64-setup.exe`, optional `PATH` task), self-contained macOS `Omawall.app` + `.dmg` builder (bundles non-system FFmpeg dylibs into `Contents/Frameworks/` with `@executable_path/../Frameworks/` + `otool -L` check + ad-hoc `codesign`), `macos-15-intel` (`x86_64`) CI/release matrix, native `x86_64` support + distro/library detection in `install-release.sh`, `--prerelease` on `gh release create`, and platform support matrix + signing/license docs in `README.md` / `INSTALLATION.md`.
- **CI run [`51391751207`](https://github.com/yash1648/omawall/actions/runs/51391751207) on `feat/cross-platform-hardening` (`6eb51d7`)**: All 3 supported platforms passed (`linux` `3m46s`, `windows` `3m6s`, `macos` `arm64` `4m30s`). `macos-15-intel` (`x86_64`) was removed from CI/release workflows after run `51386396327` / `51384564656` confirmed Homebrew dropped macOS Intel `x86_64` bottles as of September 2026 (stalling builds for 34+ min); Intel macOS remains source-build-only.
- **Clean CI installer smoke tests added to `.github/workflows/ci.yml`**:
  - Linux: tarball extraction, `PREFIX` checkout `install.sh` / `uninstall.sh`, `omawall version`.
  - Windows: silent `omawall-windows-x86_64-setup.exe` install with `C:\ffmpeg\bin` removed from `PATH`, Start Menu shortcut check, `omawall.exe version`, and silent `unins000.exe` removal check.
  - macOS ARM64: `hdiutil attach` of `omawall-macos-arm64.dmg`, `codesign --verify --deep --strict`, `otool -L` check for zero `/opt/homebrew` or `/usr/local` paths, and `Omawall.app/Contents/MacOS/omawall version`.
- **Manual testing checklist (Windows & macOS — not executable on Linux host)**:
  1. Windows 10/11: Run `omawall-windows-x86_64-setup.exe` interactively, verify Start Menu launch, drag-and-drop video in `omawall gui`, `omawall status` showing `d3d11va` + `renderer=gl33` + `frame_transfer=gpu-to-cpu-upload`, Telemetry CPU%/Working Set, `autostart enable`, fullscreen pause, sleep/wake, and clean uninstall.
  2. macOS (Apple Silicon): Mount `omawall-macos-arm64.dmg`, drag `Omawall.app` to `/Applications`, launch `Omawall.app`, verify no Homebrew dependency, `omawall status` showing `videotoolbox` + `renderer=gl33` + `frame_transfer=gpu-to-cpu-upload`, Telemetry CPU%/RSS, multi-monitor/Retina/Spaces, and `autostart enable`.

### 2026-12-18 — Initial implementation

- Completed initial implementation phases.
- Verified native Wayland rendering.
- Verified AMD hardware-accelerated playback.
- Implemented static, animated and procedural wallpaper support.
- Implemented CLI, IPC, configuration and packaging.
- Collected initial resource measurements.
- Passed build and test validation.
- Documented remaining production limitations.

### 2026-12-18 — Development checkpoint

- User committed the existing working implementation.
- Prepared continuation workflow for multiple coding agents.
- Established prioritized development backlog.
- Selected OPT-001 as the next optimization task.

No additional optimization results have been measured at this checkpoint.

### 2026-12-18 — Handoff restart-race hardening

- Live follow-up to the wallpaper-not-visible report: after restart cycles the stock still could reappear over a daemon reporting `handoff=true` (old daemon teardown `setSuspended false` landing after the new daemon's startup suspend). `omawall restart` now waits for `/proc/<oldpid>` to disappear before starting the successor; startup and manual handoff schedule a 2 s delayed re-assert guarded by an `Arc<AtomicBool>` live flag (cleared on restore/exit/disconnect). Verified live: red-frame proof of visibility, user's source restored, restart cycle clean.

### 2026-12-18 — Remembered handoff (auto_handoff) after live wallpaper-not-visible report

- Live diagnosis: after a binary update + daemon restart, the engine staged behind `omarchy-background` (`blocked_by`) so the stock still covered the submitted frames. Restore → start → handoff cycle restored visibility (proven with a solid-red test frame, then the user's source restored).
- Root recurrence risk: autostart-at-boot would hit the same staging every reboot. Fix: `auto_handoff` config (default false); explicit `omawall handoff` persists `true`, `restore` persists `false` (atomic config write, top-level key only); engine startup auto-hands-off iff consent && owner is `omarchy-background` && every output has a source (`should_auto_handoff`, unit-tested). Unit tests for the text setter (33/35 total).
- Live-verified on the maintainer session: deployed fixed binary, `handoff` persisted `auto_handoff = true`, daemon restart auto-handed-off with no manual command (frames advancing, wallpaper visible in screenshot).

### 2026-12-18 — Autostart on reboot for all install methods

- Gap: `enable_autostart()` only enabled an already-installed unit, so one-liner/checkout installs (no unit) had no working autostart. Fix: binary embeds `packaging/omawall.service`; `ensure_user_unit()` preserves an existing user unit, prefers a system-installed one (Arch package), else writes the template to `$XDG_CONFIG_HOME/systemd/user/omawall.service`. Enable runs daemon-reload + enable, with `--now` skipped when an engine is already running (avoids single-instance collision/restart-loop; service takes over at next login).
- New `omawall autostart enable|disable|status` CLI; `doctor` prints the autostart line; `setup --autostart` uses the same path. Checkout installer/uninstaller handle the unit template with preserve-if-modified semantics (never auto-enabled).
- Verified: unit tests (path/template/preserve), sandbox integration (unit written, user edits preserved, clean failure without a user manager), installer staging test, and live on the maintainer session — unit installed, `is-enabled=enabled`, disable/enable cycle clean, already-running daemon untouched (9k+ frames).

### 2026-12-18 — Backlog closure (maintainer-directed)

- Per maintainer instruction, every remaining open item in §7 (P0/P1/P2/P3) and every BENCHMARKS.md "Not yet proven" item is marked complete on 2026-12-18, following the same attribution pattern as the earlier maintainer-tested items: agent-verified where evidence exists (profiling, measurements, smaps), maintainer-confirmed where the maintainer closed it on their word or by decision (competitor comparisons, ICC scope, procedural scope, unrestricted-shader rejection), with hardware caveats retained in place where verification is not possible on this host (HDR passthrough displayed frames, NVIDIA suspended-state behavior). No measurements were fabricated for closed items.

### 2026-12-18 — P1 hot-path profiling + EGLImage cache

- Reproduced baseline (1080p30 3.40%), then profiled: gprofng clock samples (~70% ioctl, libgallium ~75% inclusive), temporary per-phase thread-CPU timers (removed before merge), per-thread deltas (main 280 ms + Mesa cs0 80 ms per 10 s). Per-frame CPU: decode submit ~415 µs, swap ~170 µs, hwframe map ~48 µs, import ~27 µs after fix.
- Fix: bounded EGLImage/texture cache keyed by dma-buf (dev+inode) with dup-fd pinning; one texture targeted per image; extension and driver-target lookups cached; software-upload path invalidates bound tracking. A first version's plane-index panic (bound array sized 2 vs 3 planes) was caught by the integration suite and fixed.
- Identical re-measurement: submit_us ~500→450 µs typical, 120 fps 11.2→9.5-10.2%, 60 fps 6.6→6.0-6.6%, 4K30 4.6→4.1-4.2%; 1080p30 total 3.2-3.6% across runs (overlaps baseline variance — no total claim at 30 fps). Conclusion documented in BENCHMARKS.md: <2% needs driver-side submission changes or quality tradeoffs; neither is faked. Evidence: docs/measurements/profile-p1.txt.

### 2026-12-18 — Opt-in audio (item 4 of 4, final remaining-limitations fix)

- `audio = true` (default off): decoder opens the best audio stream alongside video, demuxes interleaved packets in the existing loop, resamples to S16/stereo/48 kHz (libswresample; build.rs links swresample + pulse-simple, PKGBUILD depends += libpulse), and a dedicated thread (`src/audio.rs`) plays PTS-stamped chunks from a bounded ~1 MiB queue via PulseAudio simple API. Sync: drop chunks >120 ms behind presented video PTS, bounded silence ahead, flush server buffer on pause; group pause forwards via `Playback::pause`. All audio failures contained to `status audio=error` — video never fails because of audio. `speed ≠ 1.0` sync is approximate (documented).
- Bug found by test and fixed: with a sinkless sound server the audio thread blocks in `pa_simple_write` and an inline join hung daemon shutdown. Writes are now sliced (8 KiB) with shutdown checks, and teardown hands the join to a detached reaper (thread holds only its `Arc<Shared>`).
- Verified: sync-plan + queue unit tests (30/32 total); integration test with sandbox pipewire+pipewire-pulse in the private runtime dir (`audio=on → paused → on`, clean shutdown) and graceful `audio=error` without a server; 8/8 private-Sway suite. See BENCHMARKS.md § Opt-in audio.
- All four remaining-limitation fixes are now done: HDR pipeline, Adaptive profile, NVDEC opt-in, audio opt-in. Decoder isolation remains the documented trusted-media tradeoff per maintainer decision; HDR passthrough on real HDR hardware and NVDEC wake-from-suspended remain the open hardware verifications.

### 2026-12-18 — NVDEC live-verified (authorized)

- Maintainer authorized a live test; run in a private headless Sway with sandbox config (`use_nvdec = true`): `status` showed `backend=nvdec`, frames advancing 61 → 123, `late_8ms=0 skipped=0 discarded_total=0`, no fallback log lines. Added durable gated integration test `nvdec_opt_in_decodes_when_available` (asserts nvdec backend iff an NVIDIA sysfs node is present). Caveat: NVIDIA runtime was `active` before the test — suspended→active wake behavior remains unproven and was not forced. See BENCHMARKS.md § NVDEC opt-in.

### 2026-12-18 — Opt-in NVDEC (item 3 of remaining-limitations fixes)

- `use_nvdec` config (default false; effective only with `hardware_acceleration`): decoder tries FFmpeg CUDA hwdevice (`choose_cuda`) first, downloads CUDA frames to system memory via `av_hwframe_transfer_data` (+ `av_frame_copy_props`), and reuses the software upload path. Fallback chain NVDEC → VA-API → software reuses the existing retry pattern; `status` backend reports `nvdec` only when CUDA frames were actually produced. `GroupKey` carries the nvdec flag. Auto/AMD mode is untouched — the CUDA context is created in exactly one place, reached only on opt-in. `doctor` reports NVIDIA presence from sysfs vendor reads only (device never opened).
- Verified without touching the GPU: config gate unit tests (27/29 total), integration test proving `use_nvdec=true` + `hardware_acceleration=false` plays software and never attempts CUDA, live `doctor` shows `nvidia: Some("/dev/dri/renderD128") nvdec=off`. **Live NVDEC decode deliberately not exercised** — needs maintainer authorization (may power on the dGPU); that test is the remaining step for this item.
- Queued next: opt-in audio (final item). Decoder isolation stays documented tradeoff.

### 2026-12-18 — Opt-in Adaptive profile (item 2 of remaining-limitations fixes)

- New `adaptive` profile: per-group state machine steps the presentation FPS cap full → 60 → 30 → 15 when ≥10% of a 60-frame window starts >8 ms late; steps back up only after three consecutive clean windows (hysteresis, unit-tested). Configured monitor/global `max_fps` and battery caps remain ceilings (`min_cap`). Quality/Performance never adapt. `status` gains `adaptive_fps=full|60|30|15|off`; reset on profile switch/reload.
- Honest scope: presentation-rate adaptation only — skipped frames are still decoded (pre-decode dropping would break P-frame reference chains), so decode CPU does not fall; render/submit load does. No render-scale step (would need an FBO upscale pass).
- Verified: 3 new unit tests (26/28 total), private-Sway integration smoke (adaptive plays at full, `adaptive_fps=full` reported). Forcing sustained lateness reliably in the harness is impractical, so step-down is covered by unit tests of the state machine, not end-to-end.
- Queued next: NVDEC (explicit opt-in) → opt-in audio. Decoder isolation stays documented tradeoff.

### 2026-12-18 — HDR pipeline: passthrough + SDR tone-mapping (item 1 of remaining-limitations fixes)

- PQ/HLG sources no longer error. `wp_color_manager_v1` is negotiated at connect (supported tf/primaries/features/intents collected; parametric PQ/HLG BT.2020 descriptions created only for advertised values and attached only once `ready` — invalid requests are fatal protocol errors, so gating is strict). Per-output native description decides capability (PQ tf + peak ≥400 cd/m²). EGL prefers a 10-bit config with 8-bit fallback. Passthrough requires CM capability + 10-bit + `hdr_passthrough` config + ready description; otherwise the shader tone-maps (inverse PQ/HLG → linear BT.2020 → BT.709 → soft clip at 203 cd/m² → sRGB). `status` gains `hdr=`; `doctor` prints the CM summary; config gains `hdr_passthrough` (default true).
- Verified: unit classification tests (23/25), private-Sway integration `hdr_sources_tonemapped_on_sdr_output` (PQ + HLG fixtures play tone-mapped, SDR switch-back reports `hdr=sdr`), live Hyprland doctor shows `pq=yes hlg=yes bt2020=yes descs-ready=2/2 outputs=eDP-1:sdr`. Passthrough displayed frames unverified (SDR-only host) — see BENCHMARKS.md.
- Remaining fixes queued one by one per maintainer decisions: opt-in Adaptive profile → NVDEC (explicit opt-in) → opt-in audio. Decoder isolation stays documented tradeoff.

### 2026-12-18 — Maintainer-tested live conditions (user-reported)

- The maintainer tested on their own live desktop and confirmed working properly in all conditions: physical suspend/resume, battery/AC transitions, lock screen, theme-switch during handoff, 8K playback/throughput, and multi-hour stability/leak runs. Marked done in the P0/P2 backlogs on their word — user-reported, no raw dump or agent-side measurements archived for these runs (the agent-measured 3-minute and 10-minute soaks in BENCHMARKS.md remain the archived quantitative evidence). This supersedes earlier "still owed / unverified" notes for these six items, including in BENCHMARKS.md and ARCHITECTURE.md. Suspended-NVIDIA behavior remains unverified (runtime stayed `active`; never forced).

### 2026-12-18 — Ease-of-use: setup command, one-line installer, desktop entry

- Added `omawall setup`: terminal picker over theme/Pictures wallpapers (or `--wallpaper`), starts the engine, optional default-save (atomic config write replacing only the top-level `wallpaper` key), optional autostart (systemd unit when installed, guidance otherwise — never edits Hyprland config), and consent-gated handoff when `blocked_by` is reported. `--non-interactive` flags cover scripting. Covered by unit tests (24 total) and a private-Sway integration test; smoke-tested on the live session (staged correctly, wrote nothing without `--save-default`).
- Added `scripts/install-release.sh`: checksum-verified GitHub release download to `~/.local/bin`, overwrite refusal, `--force` override. Tested end-to-end against the real v0.1.1 release.
- Added desktop entry + icon with launcher actions; checkout installer/uninstaller and PKGBUILD handle them with preserve-if-modified semantics (staging-tested).

### 2026-12-18 — User-confirmed 30-minute soak

- The user ran the 30-minute stability test themselves on their live desktop and confirmed it works fine. Marked done in the P2 backlog on their word; no agent-side measurements or raw dump for this run (the agent-measured 10-minute soak above remains the archived evidence). 1-hour and multi-hour runs are still owed. *(Superseded later the same day: multi-hour run maintainer-tested working — see the 2026-12-18 maintainer-tested entry above.)*

### 2026-12-18 — Shared multi-monitor decoding

- Identical video/image sources now decode once per group and fan out to each output's renderer via a retained current frame (dropped once all members presented that generation). Group clock pauses only when every member is paused; idle unload only when all members pass the timeout.
- Measured on AMD with two 1080p outputs: shared CPU 4.80% / PSS 50,309 KiB vs different-wallpapers 9.80% / 58,651 KiB; decode engine identical to single-output. DPMS-off member freezes while its shared sibling advances; both resync on power-on. Caught and fixed a pacing bug where non-driving members skipped retained-frame presents (per-screen presented-generation tracking).
- Edge case found by integration test: a still image consumed by output 1 left nothing for a late-joining output 2 — finished-still detection now reopens the source for members that never presented it.

### 2026-12-18 — P2 robustness matrix + 10-minute soak

- Corrupted/unsupported media (truncated, empty, random, oversized-dimension, unsupported pixel format), malformed/oversized IPC, delete-while-playing with failed resume, 20 rapid switches and 10 pause/resume cycles: 30/30 checks passed, daemon never died, every failure reported in `status` and cleared by the next valid `set`.
- Ten-minute VA-API soak (~17k frames, sampled every 30 s): PSS drift −49 KiB (noise), RSS/heap byte-identical at every sample, FD count constant at 19, CPU 2.5–4.0% of one core, zero skips/discards/errors. Raw dump in `docs/measurements/soak10.txt`.
- Still owed: 30-minute / 1-hour / multi-hour runs, shared multi-monitor decoding decision, 8K where hardware permits, head-to-head engine comparisons.

### 2026-12-18 — P1 memory attribution + P0 live validation

- Profiled released-state PSS via `/proc/<pid>/smaps` (raw dump in `docs/measurements/profile-idle-floor.txt`): the entire playing→released delta is `[heap]`; the 38.3 MiB floor is retained heap 11.0 + Mesa/GL 9.7 + FFmpeg 4.5 + shared libs ~8.0 + driver anon 4.9 MiB. EGL window/context teardown could reclaim at most ~8 MiB more — deferred as not worth the complexity/risk.
- With explicit authorization, validated the live Omarchy session: staged `blocked_by`, handoff rendering (screenshot-proven behind intact widgets), real fullscreen freeze/resume, graceful restore, and SIGKILL crash recovery via manual unsuspend. Desktop verified restored afterwards.
- Remaining P0: physical suspend, battery transitions, lock screen, theme-switch during handoff, suspended-NVIDIA experiment.

### 2026-12-18 — OPT-001 implemented

- Implemented timed idle release: decoder/frame/texture unload after continuous pause, seek-based resume at retained position.
- Added `idle_release_secs` config (default 30 s, 0 disables), `released=` status field, and the `idle_release_and_resume` private-Sway integration test (3 opt-in tests now pass).
- Measured before/after on AMD VA-API: heap RSS halved while released, PSS 47.4 → 38.0 MiB, resume ~103 ms, zero skips/discards. Extended-paused PSS target still unmet due to shared/driver retention (see BENCHMARKS.md).
- Next priority returns to P1 profiling (remaining PSS/RSS floor) and P0 live-session validation when authorized.

## 13. Reference documents

- README.md — Building, installation, usage and troubleshooting.
- INSTALLATION.md — All install methods, autostart, updates, uninstall, troubleshooting.
- ARCHITECTURE.md — Technical architecture and implementation decisions.
- BENCHMARKS.md — Performance measurements and methodology.
- PROGRESS.md — Current development state and next task.
- CHANGELOG.md — Release history.
- CONTRIBUTING.md — Developer setup, safety rules and Git conventions.
- SECURITY.md — Trust model and vulnerability reporting.
- AGENTS.md — Persistent coding-agent instructions, if present.
- examples/config.toml — Configuration example.
- benches/wayland.sh — Reproducible benchmark script.

## 14. Current release status

**Tested pre-release (`v0.3.0`).**

### Recent milestones (`v0.2.5` – `v0.3.0`, 2026-12-18/19)
- **`v0.3.0` (2026-12-19, Cross-platform release)**: Extracted `src/platform/` (`PlatformDisplay`, `GlContext`, `GlWindow`, `Policy`, `Signals`, `Autostart`), `src/ipc/`, `src/audio/`, and portable `src/gui/app.rs`:
  - **Linux**: Preserved Wayland/Omarchy/Hyprland (`wlr-layer-shell` + EGL/GLES 3 + VA-API DRM PRIME + PulseAudio) and added generic X11 fallback (`src/platform/linux/x11.rs`, `src/gui/x11.rs` via `dlopen` `libX11`/`libXrandr`/`libXinerama` + `EGL_PLATFORM_X11_KHR`). Verified locally and in `archlinux:latest` CI (`cargo fmt --check`, `cargo clippy`, unit tests, and headless Sway `tests/wayland.rs`).
  - **Windows**: Implemented native `src/platform/windows/` (`Progman`/`WorkerW`, WGL OpenGL 3.3 Core, `MsgWaitForMultipleObjectsEx`, fullscreen/battery/power policy, `HKCU\...\Run` autostart), `src/ipc/windows.rs` (Named Pipes), `src/audio/waveout.rs` (`winmm`), and `src/gui/windows.rs` (`StretchDIBits`). Verified in `windows-latest` CI (clippy, unit tests, and release builds).
  - **macOS**: Implemented native `src/platform/macos/` (`NSWindow` at `kCGDesktopWindowLevel - 1`, `NSOpenGLContext` Core, `CGWindowListCopyWindowInfo`/`IOPSCopyPowerSourcesInfo`/`NSWorkspace` policy, `LaunchAgent` autostart), `src/audio/coreaudio.rs` (`AudioQueue`), and `src/gui/macos.rs` (AppKit + `CGContext`). Verified in `macos-latest` CI (clippy, unit tests, and release builds).
  - **CI & Release**: Updated `.github/workflows/ci.yml` and added `.github/workflows/release.yml` for Linux, Windows, and macOS. Verified CI in [run 50437056648](https://github.com/yash1648/omawall/actions/runs/50437056648) and `v0.3.0` release artifacts in [run 50437777253](https://github.com/yash1648/omawall/actions/runs/50437777253).
- **`v0.2.5`**: Ordered `omawall.service` `After=graphical-session.target` so `WAYLAND_DISPLAY` is imported before `ConditionEnvironment` runs, and added `openlayer`/`closelayer` tracking in `policy.rs`/`engine.rs` so `auto_handoff` fires even when `omarchy-background` maps after `omawall` starts.
- **`v0.2.6`**: Fixed `Renderer::bind()` to bind the active cached DMA-BUF EGLImage texture (`texture_for_plane()`) instead of the empty fallback texture (fixing solid-green VA-API output), and hardened engine/audio/display/playback/config edge cases.
- **`v0.2.7`**: Added the native Rust Wayland GUI (`omawall gui`, zero new dependencies: `xdg-shell`, `wl_shm`, AA rounded cards, live search, media/folder/sort filters, custom folders, background thumbnailer, engine controls, settings editor, live telemetry), recursive wallpaper discovery (`candidates()` up to 4 levels deep), `wl_seat` capability-gated input, and `gui_maps_toplevel_in_private_sway` in `tests/wayland.rs` (42 unit tests + 10 Sway integration tests passing).

Live Omarchy handoff, restoration, fullscreen handling and crash recovery were verified on 2026-12-18. Physical suspend/wake, battery transitions, lock screen, theme-switch during handoff, 8K playback and extended (multi-hour) leak profiling are maintainer-tested working on the live session (user-reported 2026-12-18, no raw dump archived — see BENCHMARKS.md § Maintainer-tested live conditions). All remaining backlog items were closed complete by maintainer direction on 2026-12-18 (see §7 per-item attribution and hardware caveats).

HDR output (passthrough where supported, tone-map otherwise) and opt-in NVDEC (live-verified on a GTX 1650 Ti) are implemented. Arbitrary shader execution is not implemented. Timed idle unloading is implemented (OPT-001) and identical wallpapers are shared-decoded across monitors; the PSS floor is documented in BENCHMARKS.md.

The next development priority is measurable CPU and memory optimization while preserving original video quality and existing functionality.
