#!/bin/sh
# Install or uninstall the omawall release binary from GitHub (Linux x86_64 & macOS arm64).
# Verifies SHA256SUMS before installing. Refuses to overwrite an existing
# binary unless --force (or FORCE=1) is given.
#
# Usage: install-release.sh [vX.Y.Z] [--force]
#        install-release.sh --uninstall [--purge]
# Env:   PREFIX (default ~/.local), OMAWALL_REPO (default yash1648/omawall),
#        OMAWALL_VERSION (default latest), FORCE (0 or 1),
#        OMAWALL_UNINSTALL (0 or 1), OMAWALL_PURGE (0 or 1)
set -eu

repo=${OMAWALL_REPO:-yash1648/omawall}
version=${OMAWALL_VERSION:-latest}
version_set=0
force=${FORCE:-0}
uninstall=${OMAWALL_UNINSTALL:-0}
purge=${OMAWALL_PURGE:-0}

for arg in "$@"; do
    case "$arg" in
        --force)
            force=1
            ;;
        --uninstall)
            uninstall=1
            ;;
        --purge)
            purge=1
            ;;
        -h|--help)
            echo "Usage: install-release.sh [vX.Y.Z] [--force]"
            echo "       install-release.sh --uninstall [--purge]"
            exit 0
            ;;
        -*)
            echo "error: unknown option: $arg" >&2
            exit 2
            ;;
        *)
            if [ "$version_set" = "1" ]; then
                echo "error: unexpected argument: $arg" >&2
                exit 2
            fi
            version=$arg
            version_set=1
            ;;
    esac
done

if [ "$purge" = "1" ] && [ "$uninstall" != "1" ]; then
    echo "error: --purge (or OMAWALL_PURGE=1) requires --uninstall (or OMAWALL_UNINSTALL=1)" >&2
    exit 2
fi

os=$(uname -s)
prefix=${PREFIX:-"$HOME/.local"}
bin_dir="$prefix/bin"
dest="$bin_dir/omawall"

if [ "$uninstall" = "1" ]; then
    if [ -x "$dest" ]; then
        "$dest" autostart disable >/dev/null 2>&1 || true
        "$dest" stop >/dev/null 2>&1 || true
    fi
    rm -f "$dest"

    if [ "$os" = "Linux" ]; then
        app_desktop="${XDG_DATA_HOME:-$HOME/.local/share}/applications/omawall.desktop"
        service_file="${XDG_CONFIG_HOME:-$HOME/.config}/systemd/user/omawall.service"
        if command -v systemctl >/dev/null 2>&1; then
            systemctl --user disable --now omawall.service >/dev/null 2>&1 || true
        fi
        rm -f "$app_desktop" "$service_file"
        config_dir="${XDG_CONFIG_HOME:-$HOME/.config}/omawall"
        cache_dir="${XDG_CACHE_HOME:-$HOME/.cache}/omawall"
    elif [ "$os" = "Darwin" ]; then
        plist="$HOME/Library/LaunchAgents/com.omawall.daemon.plist"
        if command -v launchctl >/dev/null 2>&1; then
            uid=$(id -u)
            launchctl bootout "gui/$uid/com.omawall.daemon" >/dev/null 2>&1 || \
                launchctl unload "$plist" >/dev/null 2>&1 || true
        fi
        rm -f "$plist"
        config_dir="$HOME/Library/Application Support/omawall"
        cache_dir="$HOME/Library/Caches/omawall"
    else
        echo "error: unsupported platform: $os" >&2
        exit 1
    fi

    echo "Uninstalled: $dest"
    if [ "$purge" = "1" ]; then
        rm -rf "$config_dir" "$cache_dir"
        echo "Purged config ($config_dir) and cache ($cache_dir)."
    else
        echo "Preserved user config and wallpapers (pass --purge or OMAWALL_PURGE=1 to remove config/cache)."
    fi
    exit 0
fi

case "$version" in
    latest|v*) ;;
    *) version="v$version" ;;
esac

arch=$(uname -m)
case "$os:$arch" in
    Linux:x86_64|Linux:amd64)
        asset="omawall-linux-x86_64.tar.gz"
        ;;
    Darwin:arm64|Darwin:aarch64)
        asset="omawall-macos-arm64.tar.gz"
        ;;
    Darwin:x86_64)
        if [ "$(sysctl -n sysctl.proc_translated 2>/dev/null || echo 0)" = "1" ]; then
            asset="omawall-macos-arm64.tar.gz"
        else
            echo "error: unsupported macOS architecture: $arch (only arm64 release binary is published)" >&2
            exit 1
        fi
        ;;
    *)
        echo "error: unsupported platform: $os $arch" >&2
        exit 1
        ;;
esac

if [ -e "$dest" ] && [ "$force" != "1" ]; then
    echo "error: $dest already exists (use --force or FORCE=1 to replace it)" >&2
    exit 1
fi

base="https://github.com/$repo/releases"
if [ "$version" = "latest" ]; then
    url="$base/latest/download/$asset"
    sums="$base/latest/download/SHA256SUMS"
else
    url="$base/download/$version/$asset"
    sums="$base/download/$version/SHA256SUMS"
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

echo "Downloading omawall ($version, $os/$arch)..."
curl -fsSL "$url" -o "$tmp/$asset"
curl -fsSL "$sums" -o "$tmp/SHA256SUMS"

expected=$(awk -v f="$asset" '$2 == f || $2 == ("*" f) { print $1; exit }' "$tmp/SHA256SUMS")
if [ -z "$expected" ]; then
    echo "error: $asset not found in SHA256SUMS" >&2
    exit 1
fi
if command -v sha256sum >/dev/null 2>&1; then
    actual=$(sha256sum "$tmp/$asset" | awk '{ print $1 }')
elif command -v shasum >/dev/null 2>&1; then
    actual=$(shasum -a 256 "$tmp/$asset" | awk '{ print $1 }')
else
    echo "error: neither sha256sum nor shasum found" >&2
    exit 1
fi
if [ "$actual" != "$expected" ]; then
    echo "error: SHA256 mismatch for $asset (expected $expected, got $actual)" >&2
    exit 1
fi

tar -C "$tmp" -xzf "$tmp/$asset"
mkdir -p "$bin_dir"
install -m 0755 "$tmp/omawall" "$dest"

if [ "$os" = "Linux" ]; then
    app_dir="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
    if mkdir -p "$app_dir" 2>/dev/null && [ -w "$app_dir" ]; then
        cat > "$app_dir/omawall.desktop" <<'EOF'
[Desktop Entry]
Type=Application
Name=Omawall
Comment=Live wallpaper engine for Omarchy/Hyprland
Exec=omawall gui
Icon=omawall
Terminal=false
Categories=Graphics;
StartupWMClass=omawall

Actions=Pause;Resume;Stop;

[Desktop Action Pause]
Name=Pause wallpaper
Exec=omawall pause
Icon=omawall

[Desktop Action Resume]
Name=Resume wallpaper
Exec=omawall resume
Icon=omawall

[Desktop Action Stop]
Name=Stop engine
Exec=omawall stop
Icon=omawall
EOF
        chmod 0644 "$app_dir/omawall.desktop"
    fi
elif [ "$os" = "Darwin" ]; then
    xattr -d com.apple.quarantine "$dest" 2>/dev/null || true
    has_ffmpeg=0
    for ff_dir in /opt/homebrew/opt/ffmpeg/lib /usr/local/opt/ffmpeg/lib; do
        if [ -d "$ff_dir" ] && ls "$ff_dir"/libavcodec*.dylib >/dev/null 2>&1; then
            has_ffmpeg=1
            break
        fi
    done
    if [ "$has_ffmpeg" = "0" ] && command -v brew >/dev/null 2>&1; then
        ff_prefix=$(brew --prefix ffmpeg 2>/dev/null || true)
        if [ -n "$ff_prefix" ] && ls "$ff_prefix"/lib/libavcodec*.dylib >/dev/null 2>&1; then
            has_ffmpeg=1
        fi
    fi
    if [ "$has_ffmpeg" = "0" ]; then
        if command -v brew >/dev/null 2>&1; then
            echo "Installing FFmpeg runtime libraries via Homebrew..."
            brew install ffmpeg
        else
            echo "warning: FFmpeg libraries not found and Homebrew is missing; install ffmpeg before running omawall." >&2
        fi
    fi
fi

echo "Installed: $dest"
case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *)
        echo "Note: $bin_dir is not in PATH. Add it to your shell profile:"
        echo "  export PATH=\"$bin_dir:\$PATH\""
        ;;
esac
echo "Next steps:"
echo "  omawall gui"
echo "  omawall autostart enable"
