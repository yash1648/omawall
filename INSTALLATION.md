<div align="center">

# 📦 Installing Omawall (`v0.3.0`)

**One-command installers, manual binaries, or source builds for Linux, Windows, and macOS. None of the installers enable services, start the engine, or touch your desktop configuration.**

[Quick Install](#-quick-install-recommended) · [Other Install Methods](#-other-install-methods) · [Post-Install & First Run](#-post-install--first-run) · [Autostart](#-autostart-optional) · [Update](#-update) · [Uninstall](#-uninstall) · [Troubleshooting](#-troubleshooting)

</div>

---

> [!IMPORTANT]
> Use **one** install method at a time. Mixing methods leaves multiple `omawall` binaries on `PATH` and makes `which omawall` / `where.exe omawall` unpredictable.

---

## ⚡ Quick Install (Recommended)

### Linux & macOS

```sh
curl -fsSL https://raw.githubusercontent.com/yash1648/omawall/main/scripts/install-release.sh | sh
```

Automatically downloads the latest release, verifies `SHA256SUMS`, and installs to `~/.local/bin/omawall`. On **Linux** (`x86_64`), it also writes a `.desktop` launcher (`~/.local/share/applications/omawall.desktop`) and checks required runtime libraries. On **macOS**, for a self-contained app bundle without Homebrew, use the `.dmg` (`Omawall.app`) from Releases.

### Windows (PowerShell)

```powershell
irm https://raw.githubusercontent.com/yash1648/omawall/main/scripts/install.ps1 | iex
```

Automatically downloads the latest release, verifies `SHA256SUMS`, extracts `omawall.exe` with bundled FFmpeg DLLs to `%LOCALAPPDATA%\Omawall\bin`, adds it to your User `PATH`, and creates a Start Menu shortcut.

### First run

```sh
omawall gui
omawall autostart enable
```

---

## 📦 Other Install Methods

<details>
<summary><b>Manual Binary Download</b> (<code>v0.3.0</code> tarballs/zip + <code>SHA256SUMS</code>)</summary>

Release artifacts are published on [GitHub Releases (`v0.3.0`)](https://github.com/yash1648/omawall/releases/tag/v0.3.0):

| Asset | Target | Contents |
|---|---|---|
| `omawall` | Linux (`x86_64`) | Standalone binary |
| `omawall-linux-x86_64.tar.gz` | Linux (`x86_64`) | Tarball containing `omawall` |
| `omawall-windows-x86_64-setup.exe` | Windows (`x86_64`) | Per-user Inno Setup installer (`omawall.exe` + FFmpeg DLLs, no admin required) |
| `omawall-windows-x86_64.zip` | Windows (`x86_64`) | Portable zip (`omawall.exe` + bundled FFmpeg DLLs) |
| `omawall-macos-arm64.dmg` / `omawall-macos-x86_64.dmg` | macOS (`arm64` / `x86_64`) | Disk image with `Omawall.app` |
| `omawall-macos-arm64.tar.gz` / `omawall-macos-x86_64.tar.gz` | macOS (`arm64` / `x86_64`) | Tarball containing `omawall` |
| `SHA256SUMS` | All | SHA-256 checksums for all release assets |

#### Linux (`x86_64`)

```sh
curl -fLO https://github.com/yash1648/omawall/releases/download/v0.3.0/omawall-linux-x86_64.tar.gz
curl -fLO https://github.com/yash1648/omawall/releases/download/v0.3.0/SHA256SUMS
sha256sum -c --ignore-missing SHA256SUMS
tar -xzf omawall-linux-x86_64.tar.gz
install -Dm755 omawall ~/.local/bin/omawall
```

Ensure `~/.local/bin` is on your `PATH`, and make sure runtime libraries (`ffmpeg`, `wayland`, `libglvnd`, `mesa`, `systemd-libs`, and optionally `libpulse` for audio) are installed.

#### Windows (`x86_64`)

Keep `omawall.exe` and the bundled `.dll` files in the same directory:

```powershell
# 1. Download archive and checksums
$ver = "v0.3.0"
$base = "https://github.com/yash1648/omawall/releases/download/$ver"
Invoke-WebRequest "$base/omawall-windows-x86_64.zip" -OutFile omawall-windows-x86_64.zip
Invoke-WebRequest "$base/SHA256SUMS" -OutFile SHA256SUMS

# 2. Verify SHA256
$expected = (Select-String -Path SHA256SUMS -Pattern "omawall-windows-x86_64\.zip$").Line.Split()[0]
$actual = (Get-FileHash .\omawall-windows-x86_64.zip -Algorithm SHA256).Hash.ToLower()
if ($actual -ne $expected) { throw "SHA256 mismatch: expected $expected, got $actual" }
"SHA256 OK: $actual"

# 3. Extract omawall.exe + bundled FFmpeg DLLs
$dest = "$env:LOCALAPPDATA\Omawall\bin"
Expand-Archive -Path .\omawall-windows-x86_64.zip -DestinationPath $dest -Force

# 4. Add to user PATH (open a new terminal afterward)
$userPath = [Environment]::GetEnvironmentVariable("Path", "User")
if ($userPath -notlike "*$dest*") {
    [Environment]::SetEnvironmentVariable("Path", "$userPath;$dest", "User")
}
```

#### macOS (`arm64` & `x86_64`)

Use the self-contained `Omawall.app` inside `omawall-macos-<arch>.dmg` (bundles FFmpeg runtime libraries inside `Contents/Frameworks/`), or the standalone tarball (`brew install ffmpeg` required for the standalone CLI binary):

```sh
# Standalone tarball (requires Homebrew FFmpeg)
brew install ffmpeg
curl -fLO https://github.com/yash1648/omawall/releases/download/v0.3.0/omawall-macos-arm64.tar.gz
curl -fLO https://github.com/yash1648/omawall/releases/download/v0.3.0/SHA256SUMS
grep 'omawall-macos-arm64.tar.gz' SHA256SUMS | shasum -a 256 -c -
tar -xzf omawall-macos-arm64.tar.gz
mkdir -p ~/.local/bin
install -m 755 ./omawall ~/.local/bin/omawall
```

Ensure `~/.local/bin` is on your `PATH` (for example in `~/.zshrc`: `export PATH="$HOME/.local/bin:$PATH"`).

</details>

<details>
<summary><b>Arch Linux / Omarchy (<code>packaging/</code>)</b></summary>

For system-wide `pacman`-managed installation (`/usr/bin/omawall`) or reversible symlinked checkout installs, see [packaging/README.md](packaging/README.md):

```sh
# System-wide Arch package
cd packaging && makepkg -si

# Reversible per-user symlink to a local release build (~/.local/bin/omawall)
cargo build --release --locked && packaging/install.sh
```

</details>

<details>
<summary><b>Building from Source</b> (Linux, Windows, macOS)</summary>

Requires current stable Rust (edition 2024, ≥ 1.85; `v0.3.0` built with 1.100.1).

> [!NOTE]
> `bindgen` runs at build time and must find Clang's `stddef.h`. If the build fails with `fatal error: 'stddef.h' file not found`, your `clang` / LLVM installation is incomplete — fix `clang` or `LIBCLANG_PATH`, never hand-edit generated FFmpeg bindings.

#### Linux

**1. Install build & runtime dependencies:**

```sh
# Arch / Omarchy (verified)
sudo pacman -S --needed base-devel clang pkgconf rust ffmpeg wayland libglvnd systemd-libs mesa libdrm libpulse libva-utils
```

Other distributions (equivalent package hints):

```sh
# Ubuntu / Debian
sudo apt update && sudo apt install -y \
  build-essential clang libclang-dev pkg-config \
  libavcodec-dev libavformat-dev libavutil-dev libswscale-dev libswresample-dev \
  libwayland-dev libegl-dev libglvnd-dev libpulse-dev libsystemd-dev libdrm-dev

# Fedora
sudo dnf install -y \
  gcc clang clang-devel pkgconf-pkg-config \
  ffmpeg-free-devel wayland-devel mesa-libEGL-devel libglvnd-devel \
  pulseaudio-libs-devel systemd-devel libdrm-devel
```

**2. Pick one source install method:**

| Method | Best for | Command |
|---|---|---|
| **Checkout link** | Development, fast rebuilds | `cargo build --release --locked && packaging/install.sh` |
| **Cargo install** | Clean per-user binary (`~/.cargo/bin/omawall`) | `cargo install --path . --locked` |
| **Arch package** | System-wide (`pacman`-managed `/usr/bin/omawall`) | `cd packaging && makepkg -si` |
| **Build only** | Trying without installing | `cargo build --release --locked` (`./target/release/omawall`) |

Add `--features procedural` (or `--all-features`) to enable optional GPU shader effects. With `packaging/install.sh`, rebuilding updates the target of the `~/.local/bin/omawall` symlink automatically (`PREFIX=/opt/omawall packaging/install.sh` for a custom prefix).

#### Windows

Install Rust (`rustup`), LLVM (`libclang`), and BtbN shared FFmpeg dev libraries, then build:

```powershell
# 1. Install LLVM (either winget or choco)
winget install LLVM.LLVM
# or: choco install llvm -y

# 2. Download BtbN FFmpeg shared dev build to C:\ffmpeg
$url = "https://github.com/BtbN/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl-shared.zip"
Invoke-WebRequest -Uri $url -OutFile "$env:TEMP\ffmpeg.zip"
Expand-Archive -Path "$env:TEMP\ffmpeg.zip" -DestinationPath "$env:TEMP\ffmpeg-extract" -Force
$root = Get-ChildItem -Path "$env:TEMP\ffmpeg-extract" -Directory | Select-Object -First 1
if (Test-Path "C:\ffmpeg") { Remove-Item "C:\ffmpeg" -Recurse -Force }
Move-Item -Path $root.FullName -Destination "C:\ffmpeg" -Force

# 3. Configure bindgen/linker env vars and build
$env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
$env:FFMPEG_DIR = "C:\ffmpeg"
$env:BINDGEN_EXTRA_CLANG_ARGS = "-IC:/ffmpeg/include"
$env:RUSTFLAGS = "-L native=C:\ffmpeg\lib"
$env:PATH = "C:\ffmpeg\bin;$env:PATH"

git clone https://github.com/yash1648/omawall.git
cd omawall
cargo build --release --locked
```

When copying `target\release\omawall.exe` elsewhere, also copy `C:\ffmpeg\bin\*.dll` alongside it or keep `C:\ffmpeg\bin` on `PATH`.

#### macOS

Install Xcode Command Line Tools, Homebrew FFmpeg, and `pkgconf`, then build:

```sh
xcode-select --install   # if not already installed
brew install ffmpeg pkgconf

git clone https://github.com/yash1648/omawall.git
cd omawall

FFMPEG_PREFIX="$(brew --prefix ffmpeg)"
export BINDGEN_EXTRA_CLANG_ARGS="-I${FFMPEG_PREFIX}/include"
export RUSTFLAGS="-L native=${FFMPEG_PREFIX}/lib"
export PKG_CONFIG_PATH="${FFMPEG_PREFIX}/lib/pkgconfig"

cargo build --release --locked
install -m 755 target/release/omawall ~/.local/bin/omawall
```

</details>

---

## 🚀 Post-Install & First Run

> [!TIP]
> Easiest path on all platforms: run **`omawall gui`** to browse wallpapers and configure settings visually, or **`omawall setup`** for a guided CLI first run.

### Config & runtime paths by OS

| OS | Config file | Autostart target |
|---|---|---|
| **Linux** | `$XDG_CONFIG_HOME/omawall/config.toml` (`~/.config/omawall/config.toml`) | `~/.config/systemd/user/omawall.service` |
| **Windows** | `%APPDATA%\omawall\config.toml` | `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` (`Omawall`) |
| **macOS** | `~/Library/Application Support/omawall/config.toml` | `~/Library/LaunchAgents/com.omawall.daemon.plist` |

### Verify the install

Run these inside your graphical session:

```sh
omawall version                             # omawall 0.3.0
omawall doctor                              # config path, GPU/display backend, outputs, owner
```

On Linux/Omarchy, expected `doctor` output ends with something like:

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

`omawall autostart` uses each OS's native mechanism:

```sh
omawall autostart enable    # install/register autostart for the current binary
omawall autostart status    # check installed / enabled / active state
omawall autostart disable   # disable autostart
```

- **Linux (`systemd --user`)**: installs `~/.config/systemd/user/omawall.service` (if not already present via `/usr/lib/systemd/user/omawall.service`) and enables it (`After=graphical-session.target`, `ConditionEnvironment=WAYLAND_DISPLAY`). Ensure `omawall` is on the user manager's `PATH`. On Omarchy, run `omawall handoff` once (or toggle Handoff in `omawall gui`) to persist `auto_handoff = true` so reboots hand over automatically; `omawall restore` clears it.
- **Windows (`Registry Run`)**: writes `"<path-to-omawall.exe>" run` to `HKCU\Software\Microsoft\Windows\CurrentVersion\Run` under value `Omawall`.
- **macOS (`LaunchAgent`)**: writes `~/Library/LaunchAgents/com.omawall.daemon.plist` (`com.omawall.daemon`) and loads it with `launchctl`.

### Hyprland manual snippets *(Linux alternative)*

If you prefer Hyprland startup over `systemd --user` (use one or the other, not both):

```ini
# ~/.config/hypr/hyprland.conf
exec-once = omawall run
```

```lua
-- Lua config
hl.on("hyprland.start", function()
    hl.exec_cmd("omawall run")
end)
```

Snippets live in [`packaging/hyprland.conf`](packaging/hyprland.conf) and [`packaging/hyprland.lua`](packaging/hyprland.lua). Copy them; never edit stock Omarchy files in place.

### Follow Omarchy theme switches *(Linux optional)*

```sh
mkdir -p ~/.config/omarchy/hooks/theme-set.d
cp packaging/theme-set ~/.config/omarchy/hooks/theme-set.d/omawall   # only if that name is free
```

The hook sends `omawall theme` to a running engine whenever Omarchy switches themes.

---

## 🔄 Update

| Method | Update steps |
|---|---|
| Prebuilt Linux / macOS (`install-release.sh`) | `curl -fsSL https://raw.githubusercontent.com/yash1648/omawall/main/scripts/install-release.sh \| sh -s -- latest --force` |
| Prebuilt Windows (`install.ps1`) | `irm https://raw.githubusercontent.com/yash1648/omawall/main/scripts/install.ps1 \| iex` (re-run to overwrite with latest) |
| Checkout link | `git pull && cargo build --release --locked` — the symlink picks it up instantly |
| Cargo install | `cargo install --path . --locked --force` |
| Arch package | `git pull && cd packaging && makepkg -si` |

Rebuild from source after **any system FFmpeg ABI upgrade** — bindings are generated against the installed FFmpeg headers.

---

## 🗑️ Uninstall

### Prebuilt releases

**Linux & macOS** (stops the engine, disables autostart, removes the binary, `.desktop` entry / `LaunchAgent` / `systemd --user` unit):

```sh
curl -fsSL https://raw.githubusercontent.com/yash1648/omawall/main/scripts/install-release.sh | sh -s -- --uninstall
```

Also supports `OMAWALL_UNINSTALL=1`. Pass `--purge` (or `OMAWALL_PURGE=1`) to also remove your config (`~/.config/omawall` or `~/Library/Application Support/omawall`) and cache (`~/.cache/omawall` or `~/Library/Caches/omawall`).

**Windows (PowerShell)** (stops the engine, removes `Registry Run`, user `PATH` entry, `%LOCALAPPDATA%\Omawall\bin`, and Start Menu shortcut):

```powershell
$env:OMAWALL_UNINSTALL = "1"; irm https://raw.githubusercontent.com/yash1648/omawall/main/scripts/install.ps1 | iex
```

Or with a local copy: `.\scripts\install.ps1 -Uninstall` (add `-Purge` or `$env:OMAWALL_PURGE = "1"` to also remove `%APPDATA%\omawall` and `%LOCALAPPDATA%\omawall`).

### Other install methods

First disable autostart (`omawall autostart disable`, plus any Hyprland snippet or theme hook you added) and stop the engine (`omawall stop`, or `omawall restore` if handed off on Omarchy):

| Method | Removal |
|---|---|
| Checkout link | `packaging/uninstall.sh` (removes only the symlink if it still points at this checkout) |
| Cargo install | `cargo uninstall omawall` |
| Arch package | `sudo pacman -R omawall` (or `sudo pacman -Rns omawall`) |
| Build only | `rm -rf target/` in the checkout |

> [!WARNING]
> User config and wallpapers are preserved by default. Only `--purge` / `-Purge` deletes the config and cache directories (your wallpaper media files are never touched).

---

## 🛠️ Troubleshooting

| Symptom | Likely cause & fix |
|---|---|
| `doctor` can't connect to Wayland | Run inside the graphical session; check `WAYLAND_DISPLAY`, private (`0700`) `XDG_RUNTIME_DIR`, and `HYPRLAND_INSTANCE_SIGNATURE` |
| `blocked_by=omarchy-background` | Stock shell owns the background — stage media with `omawall set`, then run `omawall handoff` |
| Video plays but `status` says `software` unexpectedly | Check `vainfo --display drm --device /dev/dri/renderD…`, EGL import errors in `omawall run` stderr, and source pixel format |
| Build fails: `stddef.h not found` | Incomplete `clang` / LLVM install — see the note under **Building from Source** in [Other Install Methods](#-other-install-methods) |
| Windows: `omawall.exe` fails to start (missing DLL) | Keep `omawall.exe` in the same folder as the bundled FFmpeg `.dll` files from `omawall-windows-x86_64.zip` |
| macOS: Gatekeeper blocks `omawall` | Run `xattr -d com.apple.quarantine /path/to/omawall` and ensure `brew install ffmpeg` is installed |
| `omawall` runs but nothing renders | Check `omawall status` for `error=…`; a failed output stays stopped until the next `set`/`reload` |
| Wallpaper vanished after a crash (Omarchy) | `omarchy-shell background setSuspended false` restores the stock still |
| Unsure which binary is running | `which omawall` (Unix) / `where.exe omawall` (Windows) — you likely mixed install methods |

Still stuck? `omawall run` in the foreground prints decoder/render errors to stderr, and `omawall benchmark 10` samples the live daemon's CPU, memory, and GPU counters.

---

## 🔐 Code Signing, Notarization & Distribution

- **Release status**: GitHub Releases are published as **pre-releases** (`--prerelease`) until Windows and macOS desktop integration are runtime-verified on physical hardware. All artifacts are accompanied by `SHA256SUMS`.
- **Linux**: Distributed as prebuilt binaries (`install-release.sh`) and Arch `PKGBUILD` (`packaging/PKGBUILD`). Generic `.deb`/`.rpm` packages are currently deferred because FFmpeg/Wayland SONAMEs vary across Ubuntu/Debian/Fedora releases; source builds (`cargo build --release --locked`) or `install-release.sh` are recommended outside Arch.
- **Windows**: `omawall-windows-x86_64-setup.exe` (Inno Setup, `PrivilegesRequired=lowest`, optional User `PATH` task) and `omawall-windows-x86_64.zip` bundle BtbN FFmpeg GPL shared DLLs (note: GPLv3 redistribution terms apply to the bundled FFmpeg DLLs). Both are currently **unsigned** (no Authenticode certificate), so Windows SmartScreen may display an unrecognized-publisher prompt. Production distribution requires signing with an Authenticode certificate (`signtool.exe`).
- **macOS**: `Omawall.app` inside `.dmg` is self-contained (FFmpeg dylibs are bundled inside `Contents/Frameworks/` with `@executable_path/../Frameworks/` install names, ad-hoc signed), while standalone `.tar.gz` binaries require Homebrew `ffmpeg`. Because releases are currently **not** signed with an Apple Developer ID or notarized, macOS Gatekeeper may block downloaded binaries until an Apple Developer ID Application certificate (`codesign --options runtime`), `xcrun notarytool submit`, and `xcrun stapler staple` are provisioned.
