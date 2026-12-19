# Omawall contributor instructions

Omawall is a native Rust live wallpaper engine for Omarchy Linux and Hyprland,
with cross-platform support across Linux (Wayland + X11 fallback), Windows, and
macOS. Continue the existing implementation. The `v0.3.0` baseline is a tested
pre-release, not a claim that every hardware path is production-ready.

## Start here

1. Run `git status -sb` and `git log -5 --oneline`. Preserve unrelated changes.
   Work from the current integration branch, not an old `feature/*` snapshot.
2. Read [PROGRESS.md](PROGRESS.md) for the last checkpoint and
   [ARCHITECTURE.md](ARCHITECTURE.md) for ownership and platform constraints.
   Check the current code before assuming a documented limitation still applies.
3. Read [README.md](README.md) for user-visible behavior. For performance work,
   start with [BENCHMARKS.md](BENCHMARKS.md) and reproduce the relevant case.
4. Pick one measurable change. Reproduce the problem or add a regression test,
   implement the smallest useful fix, then run the relevant checks below.

## Protect the user's desktop

- Use a private headless compositor for development. Never send test commands
  to the user's running daemon, Hyprland instance, or display power controls.
  Isolate **both** `XDG_RUNTIME_DIR` and `WAYLAND_DISPLAY`, unset inherited
  `HYPRLAND_INSTANCE_SIGNATURE` and `DISPLAY`, and use a private config root.
  Follow [tests/wayland.rs](tests/wayland.rs) rather than guessing socket names.
- Obtain explicit permission before live wallpaper takeover, service activation,
  privileged installation, destructive operations, or edits to user/system
  configuration. Never stop Omarchy Shell, OWE, or another wallpaper service
  to make a test pass. Never replace the current theme or background symlink.
- On Omarchy, `set` can stage media without painting. `blocked_by` is a safety
  check. Do not bypass it or depend on ordering between background layers.
  `handoff` suspends the stock still renderer across all outputs. For an
  authorized test, verify every output has a source, check `status` afterward,
  then use `restore` to resume the stock renderer and exit. See the README for
  crash recovery. A successful `doctor` is **not** a successful handoff test.
- Discover device nodes and capabilities on each host. Prefer the GPU driving
  the display. The original laptop used AMD Renoir for eDP and had a separate
  NVIDIA GTX 1650 Ti. Do not hard-code `renderD129`, probe by waking the
  discrete GPU, or select NVIDIA without explicit authorization.

## Engineering rules

Correctness and stability come first. Reduce CPU, memory, GPU use and power
without lowering source quality. Prefer small Rust changes and native APIs over
new services, frameworks, runtimes or dependencies.

- Keep application logic in Rust. Do not add X11/XWayland, GUI toolkits,
  browser runtimes, external wallpaper engines, or player subprocesses.
  In-process FFmpeg libraries are intentional. The FFmpeg CLI in the benchmark
  script generates synthetic fixtures only; never modify a user's media.
- **Quality is the default.** Preserve source resolution, timestamps, aspect
  ratio, range and supported precision. Do not impose a 30 FPS cap, interpolate,
  re-encode, or skip frames to meet a budget. Refresh rate is not source FPS.
  Expose limitations rather than silently degrading output. Keep explicit
  profile limits separate from Quality. Do not present PQ/HLG as ordinary SDR.
- Preserve background layer-shell semantics: empty input region, no keyboard
  focus, no normal window, configure before attaching a buffer. Keep independent
  output sizing, power state, hotplug and fractional-scale behavior.
- Keep the engine event-driven. A deadline and a Wayland frame callback serve
  different purposes. A still must not redraw continuously. Pause decoding as
  well as drawing when coverage is known. Focus alone is not coverage. Rebase
  the clock on resume instead of racing through missed timestamps.
- Bound queues, caches, file sizes and decoded dimensions. Reuse GPU objects.
  Prefer VA-API → DRM PRIME → EGLImage and native YUV fallback over CPU RGBA
  conversion for video. Retain backing frames while textures reference them.
  Destroy GL resources with the correct context current and release EGL windows
  before destroying Wayland surfaces.
- Document each `unsafe` block's actual invariants. Audit FFI ownership, pointer
  validity, descriptor lifetime and error cleanup. Never edit generated `av.rs`.
  Avoid panics on bad media, IPC, configuration or driver failures.
- Keep IPC user-private, bounded and single-instance. Validate before replacing
  live settings. Never execute shell text from media, config, IPC or shaders.
  `.owshader` is [bounded data](docs/procedural.md), not executable GLSL.

## Code map

| Change | Start with |
| --- | --- |
| CLI, `setup`, `autostart`, picker, process startup, GPU environment | `src/main.rs`, `src/platform/{linux,windows,macos}/autostart.rs` |
| Native GUI (`omawall gui`): portable state/canvas/thumbnailer + OS hosts | `src/gui/{mod.rs,app.rs,canvas.rs,font.rs,keys.rs,thumb.rs,wayland.rs,x11.rs,windows.rs,macos.rs}` |
| TOML defaults, profiles, paths and monitor overrides | `src/config.rs`, `examples/config.toml` |
| IPC transport (Unix socket / Windows Named Pipe), permissions and instance lock | `src/ipc/{mod.rs,unix.rs,windows.rs}` |
| Event loop, per-output state, shell handoff and recovery | `src/engine.rs` |
| Platform facade & display/surface backends (Wayland layer-shell, X11 `dlopen`, Win32 `WorkerW`, macOS `NSWindow`) | `src/platform/mod.rs`, `src/platform/linux/{mod.rs,wayland.rs,x11.rs}`, `src/platform/windows/{mod.rs,display.rs}`, `src/platform/macos/{mod.rs,display.rs}` |
| Fullscreen/layer IPC, battery events and logind / OS power policy | `src/platform/linux/policy.rs`, `src/platform/windows/policy.rs`, `src/platform/macos/policy.rs` |
| FFmpeg bindings, codec selection, mapping and loop timestamps | `build.rs`, `src/decoder.rs` |
| Opt-in audio playback (PulseAudio/PipeWire, `winmm`, CoreAudio) | `src/audio/{mod.rs,pulse.rs,waveout.rs,coreaudio.rs}` |
| Stills, animation streaming, scheduling and pause/resume | `src/images.rs`, `src/playback.rs` |
| GL/EGL/WGL/NSGL lifetime, plane import, color conversion and scaling | `src/platform/linux/egl.rs`, `src/platform/windows/wgl.rs`, `src/platform/macos/nsgl.rs`, `src/render.rs`, `shaders/` |
| Optional GPU effects | `src/procedural.rs`, Cargo feature `procedural` |
| Resource sampling and reproducible scenarios | `src/metrics.rs`, `benches/wayland.sh` |
| Arch package, reversible installation, hooks and service | [packaging/README.md](packaging/README.md), `packaging/` |

## Build and verify

Use current stable Rust, edition 2024. A fresh Arch checkout needs the native
build dependencies listed in the README, especially FFmpeg development headers,
Clang/libclang **and its resource headers**, Wayland, EGL and systemd libraries.
Local `.tmp/` tools and `.cargo/config.toml` are ignored and not portable.
Do not depend on them in CI. For a missing `stddef.h`, check the Clang resource
include path before changing FFmpeg bindings.

Run from the repository root. For code changes, check both feature sets:

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked
cargo test --locked --all-features
cargo build --locked --release
cargo build --locked --release --all-features
```

The two builds write the same binary path. Record which one you measured.
For Wayland, rendering, IPC or lifecycle changes, explicitly run the ignored
suite with Sway, swaymsg and Mesa installed. Install `grim` only with permission;
without it the suite skips pixel assertions.

```sh
cargo test --locked --all-features --test wayland -- --ignored
```

The suite uses private Sway and **simulated Hyprland IPC**. It does not prove
physical suspend, real fullscreen coverage, HDR, battery transitions or Omarchy
handoff. (That automated-suite limit stands; maintainer live-testing of
suspend/battery/lock screen/theme-switch/8K/multi-hour runs is recorded in
BENCHMARKS.md as user-reported — do not revert those entries to "unverified".)
Cross-platform builds and unit tests are also verified in CI (`.github/workflows/ci.yml`)
across `archlinux:latest` (including `tests/wayland.rs`), `windows-latest`, and
`macos-latest` (run `50437056648`; `v0.3.0` release run `50437777253`).
Report untested paths explicitly. For docs-only changes, verify paths,
commands and claims against the checkout; don't activate a desktop session.

## Performance and next work

For an AMD benchmark, set `AMD_NODE` to the verified integrated render node.
Build release first. The script creates a private compositor and stores generated
fixtures and results under `target/`.

```sh
AMD_NODE="${AMD_NODE:?Set the verified AMD render node first}" \
  SECONDS_PER_CASE=10 SOAK_SECONDS=180 bash benches/wayland.sh
```

Compare identical media, GPU, output mode, profile, duration and build flags.
Report CPU as a percentage of one logical core, RSS and PSS separately, GPU
engine counters, frame submissions, presentation discards and late starts.
Device watts are not application watts; heap RSS is not a leak detector.
Preserve raw evidence and never substitute targets for measurements.

If no narrower task is assigned, prioritize these gaps:

1. Profile 1080p30 VA-API CPU and memory against `<2%` CPU and `<50 MiB` RSS
   targets. Check allocations and driver mappings before changing the pipeline.
2. Validate longer playback, repeated source switches, and disconnect/reconnect
   soaks: track FDs, memory trends, pacing, and `idle_release_secs` resume.
3. With permission, validate live shell handoff/restoration, autostart on
   reboot, suspend, battery, and discrete-GPU sleep, as well as HDR passthrough
   and opt-in NVDEC on suitable hardware.

## Handoff and Git

- Keep `Cargo.lock` tracked. Keep local toolchains, test media, package archives,
  build output, credentials and personal paths out of commits.
- When asked to commit, use focused branches from `main` and sequential
  Conventional Commits following `.gitmessage`. No co-author trailers.
  Preserve existing history and tags. Do not publish, merge, tag, force-push or
  change Git identity unless requested.
- Update `PROGRESS.md` for milestones, `ARCHITECTURE.md` for design changes,
  `BENCHMARKS.md` for measured results, and the README/examples for user-facing
  changes. Finish with the changed behavior, checks actually run, remaining
  limits and the next concrete step.
