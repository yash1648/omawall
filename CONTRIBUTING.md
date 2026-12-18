<div align="center">

# 🤝 Contributing to Omawall

**One measurable change at a time. Quality of the image first, quality of the code always.**

[![CI](https://img.shields.io/github/actions/workflow/status/yash1648/omawall/ci.yml)](https://github.com/yash1648/omawall/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/yash1648/omawall)](https://github.com/yash1648/omawall/releases/latest)

[Setup](#-development-setup) · [Desktop safety](#-protect-the-users-desktop) · [Engineering rules](#-engineering-rules) · [Code map](#-code-map) · [Verify](#-build--verify) · [Performance](#-performance-work) · [Git conventions](#-git-conventions)

</div>

---

## 🛠️ Development setup

```sh
git clone https://github.com/yash1648/omawall.git && cd omawall
sudo pacman -S --needed base-devel clang pkgconf rust ffmpeg wayland libglvnd systemd-libs mesa libpulse
cargo build --release --locked
cargo build --release --locked --features procedural   # optional GPU effects
```

Full requirements (including the Clang resource-header gotcha): [INSTALLATION.md](INSTALLATION.md#-requirements).

Before touching code, read — in this order — [PROGRESS.md](PROGRESS.md) (state + next task), [ARCHITECTURE.md](ARCHITECTURE.md) (constraints), and the [BENCHMARKS.md](BENCHMARKS.md) methodology if your change can move numbers. Then check the current code; documented limitations may already be fixed.

## 🛡️ Protect the user's desktop

This is the rule that outranks convenience — Omawall tests run next to a real, valued desktop session:

- **Always test in a private headless compositor.** Isolate *both* `XDG_RUNTIME_DIR` and `WAYLAND_DISPLAY`, unset inherited `HYPRLAND_INSTANCE_SIGNATURE` and `DISPLAY`, use a private config root. Copy the pattern from [`tests/wayland.rs`](tests/wayland.rs) — never guess socket names, never reuse a live runtime dir
- **Never** send test commands to a running daemon/session: no live `set`, DPMS toggles, handoffs, or service control without explicit user approval
- **Never** stop Omarchy Shell, OWE, or another wallpaper engine to make a test pass; never rewrite the theme/background symlinks; never install packages or enable services mid-task
- Discover GPU nodes per host. Prefer the display-driving GPU. Never hard-code `renderD129`, and never probe a discrete GPU in a way that wakes it

## 📐 Engineering rules

Correctness and stability first. Then minimize CPU, RAM, GPU and power — **by optimizing the engine, never by degrading the video.**

- **Rust only.** No X11/XWayland, GUI toolkits, browser runtimes, external wallpaper engines, or player subprocesses. In-process FFmpeg libraries are intentional; the benchmark script's FFmpeg *CLI* is fixture generation only and must never touch user media
- **Quality is the default.** Preserve resolution, timestamps, aspect, range and precision. No 30 FPS caps, interpolation, re-encoding or intentional skips in Quality mode — refresh rate ≠ source FPS. Surface limitations; don't hide them in degradation. PQ/HLG are refused, never passed off as SDR
- **Event-driven.** Deadlines schedule; frame callbacks authorize. Stills don't redraw. Known coverage pauses *decoding*, not just drawing, and focus alone is not coverage. Resume rebases the clock — never race through missed frames
- **Bounded everything:** queues, caches, file sizes, dimensions, IPC messages. Reuse GL textures; prefer VA-API → DRM PRIME → EGLImage → native YUV over CPU RGBA. Keep backing frames alive while textures reference them; destroy GL with the right context current, EGL windows before Wayland surfaces
- **`unsafe` needs its invariants written down** — ownership, pointer validity, descriptor lifetime, cleanup on error. Never edit generated `av.rs`. Bad media/IPC/config must produce errors, not panics
- **Trust boundaries stay shut:** private IPC socket with single-instance lock, validated config before it replaces live settings, argv never shell text, `.owshader` is data — not GLSL. See [SECURITY.md](SECURITY.md)

## 🗺️ Code map

| Change | Start with |
|---|---|
| CLI, `setup`, `autostart`, picker, startup, GPU env | `src/main.rs` |
| Native Wayland `xdg-shell` + `wl_shm` GUI (`omawall gui`) | `src/gui/` |
| Profiles, TOML, paths, monitor overrides | `src/config.rs` · `examples/config.toml` |
| Socket permissions & instance lock | `src/ipc.rs` |
| Event loop, per-output state, handoff | `src/engine.rs` |
| Layer-shell, scaling, DPMS, color, presentation | `src/display.rs` |
| Fullscreen, layer IPC, battery, logind | `src/policy.rs` |
| FFmpeg init, codec pick, PRIME mapping, loop PTS | `build.rs` · `src/decoder.rs` |
| Opt-in PulseAudio/PipeWire audio playback | `src/audio.rs` |
| Stills, streaming, scheduling | `src/images.rs` · `src/playback.rs` |
| EGL lifetime, plane import, color, scaling | `src/egl.rs` · `src/render.rs` · `shaders/` |
| Procedural effects | `src/procedural.rs` · [docs/procedural.md](docs/procedural.md) |
| Sampling & benchmark scenarios | `src/metrics.rs` · `benches/wayland.sh` |
| Packaging & service | [packaging/README.md](packaging/README.md) |

## 🔍 Build & verify

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo clippy --locked --all-targets --all-features -- -D warnings
cargo test --locked                            # 42 tests
cargo test --locked --all-features             # 42 tests
cargo build --locked --release
cargo build --locked --release --all-features  # ⚠️ same output path — note which you measured
cargo test --locked --all-features --test wayland -- --ignored   # private Sway suite
```

The integration suite needs Sway/swaymsg/Mesa (`grim` optional — pixel checks skip without it). It uses **simulated** Hyprland IPC: it does not prove physical suspend, real fullscreen, HDR, battery transitions, or live handoff (that automated-suite limit stands; maintainer live-testing of suspend/battery/lock screen/theme-switch is recorded separately in [BENCHMARKS.md](BENCHMARKS.md#-maintainer-tested-live-conditions-user-reported-2026-12-18) as user-reported). Say so in your report when relevant. Docs-only changes: verify every link, path and command against the checkout instead.

## 📊 Performance work

```sh
cargo build --release --locked --all-features
AMD_NODE="${AMD_NODE:?Set the verified AMD render node first}" \
  SECONDS_PER_CASE=10 SOAK_SECONDS=180 bash benches/wayland.sh
```

- Compare like with like: same media, GPU, mode, profile, duration, build flags
- Report CPU as % of **one logical core**; RSS and PSS separately; GPU engine deltas; submissions/discards/late-starts. Device watts ≠ app watts; heap RSS ≠ leak evidence
- Keep raw outputs with your results and update [BENCHMARKS.md](BENCHMARKS.md) — **never fabricate or round a target into a result**
- Current gaps are tracked in [PROGRESS.md](PROGRESS.md#-p1--cpu--memory-optimization); the next task is OPT-001 (paused-state memory)

## 🌿 Git conventions

- Branch from `main`: `feature/<scope>-<slug>` (scopes: `wayland`, `media`, `render`, `engine`, `ipc`, `config`, `policy`, `packaging`, `docs`)
- Sequential [Conventional Commits](https://www.conventionalcommits.org/) per [`.gitmessage`](.gitmessage): imperative subject ≤50 chars, body explains *why*, wrap at 72
- **No co-author trailers.** One author, clean blame
- Merge feature branches back with `--no-ff`; tag releases `vX.Y.Z` (annotated) and update [CHANGELOG.md](CHANGELOG.md) in the same series
- Keep `Cargo.lock` tracked; keep `target/`, `.tmp/`, package archives, media fixtures and credentials out of commits
- Don't publish, force-push, retag, or change git identity unless asked

## ✅ Before you call it done

Report: what changed · checks actually run (with feature set) · benchmark deltas or path to raw data · what remains unverified · exact next step. Update [PROGRESS.md](PROGRESS.md) at checkpoints, [ARCHITECTURE.md](ARCHITECTURE.md) for design changes, and the README/examples for anything users can see.
