<div align="center">

# 📦 Installing Omawall

**Five ways in — pick one. None of them enable services, start the engine, or touch your desktop configuration.**

[Overview](#-overview) · [Requirements](#-requirements) · [Install](#-install) · [Verify](#-verify-the-install) · [Autostart](#-autostart-optional) · [Update](#-update) · [Uninstall](#-uninstall) · [Troubleshooting](#-troubleshooting)

</div>

---

## 🧭 Overview

| Method | Best for | Leaves behind |
|---|---|---|
| **A. Checkout link** | Development, fast rebuilds | Symlink `~/.local/bin/omawall` → your checkout |
| **B. Cargo install** | Clean per-user binary | `~/.cargo/bin/omawall` |
| **C. Arch package** | System-wide, package-manager managed | `/usr/bin/omawall`, disabled user unit, examples |
| **D. Build only** | Trying it without installing anything | `target/release/omawall` in the checkout |
| **E. One-liner script** | Fastest path to a released binary | `~/.local/bin/omawall` (checksum-verified download) |

> [!IMPORTANT]
> Use **one** method at a time. Mixing them leaves multiple `omawall` binaries on `PATH` and makes `which omawall` a coin flip.

---

## ✅ Requirements

| Kind | Requirement |
|---|---|
| Linux OS & DE | Arch Linux x86-64 · tested on Omarchy 4.6.1-1 (Hyprland `wlr-layer-shell`, generic Wayland, or X11 fallback via `libX11`/`libEGL`) |
| Windows OS | Windows 10/11 (Win32 `WorkerW` + WGL OpenGL 3.3 Core; pending `windows-latest` CI verification) |
| macOS | macOS (AppKit `NSWindow` + `NSOpenGLContext`; pending `macos-latest` CI verification) |
| Rust | Current stable ≥ 1.85 (edition 2024); 1.100.1 used for `v0.2.7` |
| Build tools | Linux: `base-devel`, `clang` **with libclang resource headers**, `pkgconf`, `cargo` · Windows: MSVC or GNU Rust + LLVM (`LIBCLANG_PATH`) · macOS: Xcode Command Line Tools + `pkgconf` |
| Libraries | Linux: FFmpeg (`ffmpeg`), `wayland`, `libglvnd`, `systemd-libs`, `gcc-libs`, `libpulse` (opt-in audio) · Windows/macOS: FFmpeg dev headers & libraries |
| GPU | Linux: GLES 3 capable Wayland/X11 EGL driver (AMD VA-API / Mesa recommended) · Windows/macOS: OpenGL 3.3 Core |
| Optional | `libva-utils` (decode diagnostics), `grim` (screenshot checks in tests) |

```sh
# Arch / Omarchy — build dependencies
sudo pacman -S --needed base-devel clang pkgconf rust ffmpeg wayland libglvnd systemd-libs mesa libpulse libva-utils
```

```powershell
# Windows (PowerShell) — LLVM + FFmpeg dev libs (include/, lib/, bin/ on PATH)
$env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
$env:BINDGEN_EXTRA_CLANG_ARGS = "-IC:\ffmpeg\include"
$env:RUSTFLAGS = "-L native=C:\ffmpeg\lib"
cargo build --release --locked
```

```sh
# macOS — Homebrew FFmpeg + pkgconf
brew install ffmpeg pkgconf
FFMPEG_PREFIX="$(brew --prefix ffmpeg)"
BINDGEN_EXTRA_CLANG_ARGS="-I${FFMPEG_PREFIX}/include" \
  RUSTFLAGS="-L native=${FFMPEG_PREFIX}/lib" \
  cargo build --release --locked
```

> [!NOTE]
> `bindgen` runs at build time and must find Clang's `stddef.h`. If the build dies with
> `fatal error: 'stddef.h' file not found`, your `clang` install is incomplete — reinstall `clang`, don't hand-edit the generated FFmpeg bindings.

Hardware decode is **detected, not assumed**. On hybrid-GPU laptops Omawall prefers the GPU driving the display and never probes the discrete GPU.

---

## 🚀 Install

### A — Checkout link *(development)*

```sh
git clone https://github.com/yash1648/omawall.git
cd omawall
cargo build --release --locked            # add --features procedural for GPU effects
packaging/install.sh                        # links ~/.local/bin/omawall → target/release/omawall
```

Keep the checkout in place — rebuilding replaces the binary the symlink points to. Custom prefix: `PREFIX=/opt/omawall packaging/install.sh` (removal needs the same values).

### B — Cargo install *(per-user)*

```sh
cargo install --path . --locked            # --features procedural optional
# remove later with: cargo uninstall omawall
```

### C — Arch package *(system-wide)*

```sh
cd packaging
makepkg -si                                 # builds, checks, installs via pacman
```

Installs `/usr/bin/omawall`, a **disabled** systemd user unit (`/usr/lib/systemd/user/omawall.service`), and examples under `/usr/share/omawall/examples/`. Remove with `sudo pacman -Rns omawall`.

### D — Build only *(no install)*

```sh
cargo build --release --locked
./target/release/omawall doctor
```

### E — One-liner release installer

```sh
curl -fsSL https://raw.githubusercontent.com/yash1648/omawall/main/scripts/install-release.sh | bash
# specific version: … | bash -s -- v0.2.7     · replace existing binary: … | bash -s -- latest --force
```

Downloads the `omawall` binary and its `SHA256SUMS` from GitHub Releases, verifies the checksum, and installs to `~/.local/bin/omawall` (`PREFIX` overrides the prefix). Refuses to overwrite an existing binary unless `--force`/`FORCE=1` is given. Then run **`omawall gui`** or **`omawall setup`** for first-run configuration.

---

## 🔎 Verify the install

> [!TIP]
> Easiest path from here: run **`omawall setup`** — it checks your session, lets you pick a wallpaper, and walks you through defaults, autostart and the Omarchy handoff. The manual steps below show exactly what it automates.

Run these **inside your graphical session** — `doctor` must connect to your Wayland compositor:

```sh
which omawall                               # confirm you got the binary you expect
omawall version                             # omawall 0.2.7
omawall doctor                              # config path, AMD node, outputs, background owner
```

Expected `doctor` output ends with something like:

```text
config=…/omawall/config.toml profile=Quality AMD=Some("…") WAYLAND_DISPLAY=Some("…") procedural=false
layer-shell: available, outputs=1
active background: Some("omarchy-background")
```

<details>
<summary><b>Staged vs. live on Omarchy</b> — why <code>blocked_by=omarchy-background</code> is normal</summary>

Omawall never paints over a competing background. On a stock Omarchy desktop the shell owns the background layer, so `status` reports `blocked_by=omarchy-background` and your selections are **staged, not rendered**. Rendering over it requires the explicit handoff:

```sh
omawall set ~/Pictures/Wallpapers/video.mp4  # stage first
omawall handoff                              # suspends the stock still (all monitors)
omawall status                               # confirm frames are being submitted
omawall restore                              # hand the desktop back to the stock renderer (and exit)
```

`restore`, normal stop, SIGINT and SIGTERM all attempt restoration. After a hard crash (`SIGKILL`), recover the stock still with:

```sh
omarchy-shell background setSuspended false
```

And **never stack engines**: an active OWE video layer (`owe-background`) also blocks handoff — pick one owner at a time. Full details: [README → Omarchy handoff](README.md#-omarchy-handoff--read-this-first).

</details>

---

## ⚙️ Autostart *(optional)*

Choose **exactly one** method. On **Windows**, `omawall autostart enable|disable|status` manages `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`. On **macOS**, it manages `~/Library/LaunchAgents/com.omawall.daemon.plist` via `launchctl`. On **Linux**, it manages the systemd user service below:

### systemd user service *(recommended)*

```sh
omawall autostart enable    # installs ~/.config/systemd/user/omawall.service if needed, then enables it
omawall autostart status    # installed / enabled / active
omawall autostart disable   # stops and disables (unit file kept)
```

The binary embeds the same unit that `packaging/omawall.service` ships, so this works for **every** install method (release binary, checkout link, cargo, package — the package pre-installs the unit to `/usr/lib/systemd/user/`, in which case only the enable step runs). The unit orders `After=graphical-session.target` and gates on `ConditionEnvironment=WAYLAND_DISPLAY` so `uwsm`/compositor environment export completes before launch. One nuance: the engine starts *staged* behind Omarchy's stock background — run `omawall handoff` once (or toggle Handoff in `omawall gui`) and that consent is remembered (`auto_handoff = true` in config), so from then on autostart/reboots hand the desktop over automatically (including when `omarchy-background` maps after `omawall` starts). `omawall restore` forgets it again. If an engine is already running, enable skips `--now` so no second instance collides with the single-instance lock; the service takes over at next login. `omawall doctor` prints the autostart state too. The unit runs `omawall run` in the foreground with restart-on-failure, gated on `WAYLAND_DISPLAY`; `omawall` must be on the user manager's `PATH` (true for `~/.local/bin` in normal sessions).

Manual equivalent:

```sh
systemctl --user daemon-reload
systemctl --user enable --now omawall.service
```

### Hyprland — `exec-once` (`.conf`)

```ini
exec-once = omawall run
```

### Hyprland — Lua

```lua
hl.on("hyprland.start", function()
    hl.exec_cmd("omawall run")
end)
```

Snippets live in [`packaging/hyprland.conf`](packaging/hyprland.conf) / [`packaging/hyprland.lua`](packaging/hyprland.lua). Copy them; never edit the stock Omarchy files in place.

### Follow theme switches *(optional)*

```sh
mkdir -p ~/.config/omarchy/hooks/theme-set.d
cp packaging/theme-set ~/.config/omarchy/hooks/theme-set.d/omawall   # only if that name is free
```

The hook sends `omawall theme` to an already-running engine whenever Omarchy switches themes.

---

## 🔄 Update

| Method | Update steps |
|---|---|
| A. Checkout link | `git pull && cargo build --release --locked` — the symlink picks it up instantly |
| B. Cargo | `cargo install --path . --locked --force` |
| C. Package | `git pull`, then `cd packaging && makepkg -si` |
| D. Build only | `git pull && cargo build --release --locked` |

Rebuild after **any system FFmpeg ABI upgrade** — the bindings are generated against the installed FFmpeg 9 headers.

---

## 🗑️ Uninstall

First undo whatever autostart you added (remove the Hyprland snippet / hook, or `systemctl --user disable omawall.service`), then:

| Method | Removal |
|---|---|
| A. Checkout link | `packaging/uninstall.sh` — removes **only** the symlink if it still points at this checkout; refuses otherwise |
| B. Cargo | `cargo uninstall omawall` |
| C. Package | `sudo pacman -Rns omawall` |
| D. Build only | `rm -rf target/` in the checkout |

Then stop the engine (`omawall stop`, or `omawall restore` if you handed off). If the stock wallpaper is missing after an unclean stop, run `omarchy-shell background setSuspended false`.

> [!WARNING]
> No uninstaller deletes your config (`~/.config/omawall/`), your wallpapers, or the `omawall` runtime socket directory contents beyond what the daemon cleans up itself. Remove `~/.config/omawall` manually if you want a fully clean slate.

---

## 🛠️ Troubleshooting

| Symptom | Likely cause & fix |
|---|---|
| `doctor` can't connect to Wayland | Run it in the graphical session; check `WAYLAND_DISPLAY`, private (0700) `XDG_RUNTIME_DIR`, and the Hyprland instance signature |
| `blocked_by=omarchy-background` | Stock shell owns the background — stage media, then `omawall handoff` (see above) |
| Video plays but `status` says `software` unexpectedly | Check `vainfo --display drm --device /dev/dri/renderD…`, EGL import errors in `omawall run` stderr, and the source pixel format — VA-API may be unavailable for that codec/profile |
| Build fails: `stddef.h not found` | Incomplete Clang install — see the note under [Requirements](#-requirements) |
| `omawall` runs but nothing renders | Usage errors are reported in `status` (`error=…`), not the `set` reply. A failed output stays stopped until the next `set`/`reload` |
| Wallpaper vanished after a crash | `omarchy-shell background setSuspended false` restores the stock still |
| Compositor restarted on a new socket | Restart Omawall from the new session environment — the old socket/instance signature is gone |
| Unsure which binary is running | `which omawall` — you probably mixed install methods (see the warning at the top) |

Still stuck? `omawall run` in the foreground prints decoder/EGL errors to stderr, and `omawall benchmark 10` samples the live daemon's CPU, memory and GPU counters.
