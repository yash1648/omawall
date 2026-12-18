# Omawall

Rust background-layer renderer for Hyprland on Omarchy. No X display, media-player process or GUI toolkit is required. This is a tested pre-release, **not a production certification**. The desktop handoff has not been exercised on the user's live session.

## Build

Arch x86-64, stable Rust with Cargo, `base-devel`, `clang` (including libclang and resource headers), `pkgconf`, `wayland`, `libglvnd`, `systemd-libs`, FFmpeg 9 headers/libraries, Mesa and a working GLES 3 Wayland driver. AMD acceleration needs a usable VA-API driver and permission to open its DRM render node. `libva-utils` is optional for diagnosis.

```sh
cargo build --release --locked
target/release/omawall doctor
# Optional fixed-program shaders, including validated custom parameters:
cargo build --release --locked --features procedural
```

See [packaging](packaging/README.md) for the optional link installer, PKGBUILD, systemd unit, theme hook and removal. `cargo install --path . --locked` and `cargo uninstall omawall` are alternatives. Don't mix methods. No command in the build steps enables services or writes your desktop configuration.

## First use

Run in the foreground with `omawall run` for logs or use `omawall start` for a background instance. Without configuration the engine starts idle. In another terminal:

```sh
omawall list-monitors
omawall set "$HOME/Pictures/Wallpapers/video.mp4"
omawall status
```

**On Omarchy:** select a still in the stock shell first. When `status` reports `blocked_by=omarchy-background`, sources are staged, not rendered. Only if you want to temporarily replace the desktop background, run `omawall handoff`. Then check `omawall status` again. This explicitly calls `omarchy-shell background setSuspended true` and applies to **all monitors**. Set a default wallpaper before handing off. Other background owners, including an active OWE video layer, block handoff; do not stack engines. No stock service is stopped and no theme link is rewritten. Do not use the stock video picker during handoff.

`omawall restore` resumes the stock renderer and exits. Normal stop, SIGINT and SIGTERM also attempt restoration. After a crash or force-kill, if the stock still is missing, run `omarchy-shell background setSuspended false`. No program can guarantee cleanup after SIGKILL. Recheck after a shell restart. On Wayland sessions without Hyprland IPC, arrange for no competing wallpaper first.

## Control

```sh
omawall set /absolute/path/clip.webm --monitor eDP-1
omawall pause
omawall resume
omawall toggle
omawall profile balanced
omawall set-fps 30            # explicitly changes to Custom
omawall profile quality       # removes presentation cap
omawall profile ultra-saver
omawall theme                 # resolve the current Omarchy background link
omawall picker                # use the installed Omarchy theme background menu
omawall reload                # replace runtime settings from TOML
omawall benchmark 10          # observe current daemon for ten seconds
omawall stop
```

`restart` stops and starts from disk, not from transient commands. `version` and `doctor` work independently. Replies to set/reload indicate acceptance; check `status` for subsequent decoder or rendering errors. A failed output stays stopped until a new set/reload. `frames` counts submitted buffers for the current source, `late_8ms` counts late starts of rendering, `skipped` counts profile-limited presentations, `submit_us` averages CPU wall time for upload/draw/swap, not GPU execution. Where available, `presented_total`, `discarded_total` and `last_interval_us` are Wayland feedback for the output lifetime, not reset on source changes.

See [example config](examples/config.toml). Default location: `$XDG_CONFIG_HOME/omawall/config.toml` or `~/.config/omawall/config.toml`. Unknown keys and invalid values fail validation. CLI changes are in memory. Monitor overrides take precedence; global `set` replaces all wallpaper assignments. Scaling: `fill` preserves aspect and crops, `fit` letterboxes, `center` uses native size and crops if needed, `stretch` changes aspect. Speed range 0.1–4.0. Quality and Performance both follow source PTS, ignoring FPS caps. Balanced and Custom honor optional caps; Ultra Saver defaults to 15 FPS. `pause_on_battery` explicitly freezes all media. No preset reduces decode resolution. No audio stream is played.

## Verification and limits

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
cargo test --all-features
cargo clippy --all-targets --all-features -- -D warnings
cargo test --test wayland -- --ignored  # private Sway, swaymsg, Mesa, optional grim
```

Read [measurements](BENCHMARKS.md), [architecture and constraints](ARCHITECTURE.md), [procedural effects](docs/procedural.md) and [progress](PROGRESS.md). SDR only; PQ/HLG sources are rejected. Do not assume 8K throughput, HDR, lossless color, perfect pacing, NVIDIA decoding or transparent resume across a new Hyprland session. No automatic quality reduction occurs when throughput is insufficient.

**Troubleshooting:** Run `doctor` in the target user's graphical session, then `run` for stderr. Check `WAYLAND_DISPLAY`, a private 0700 `XDG_RUNTIME_DIR`, the Hyprland instance signature and read/write access to the integrated render node. If `software` is unexpected, inspect `vainfo --display drm --device /dev/dri/renderD…`, EGL import errors and the source pixel format. `blocked_by` means another background is present. After a compositor restart with a different socket or instance signature, restart from the new graphical environment. Rebuild after a system FFmpeg ABI upgrade.
