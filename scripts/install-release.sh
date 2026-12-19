#!/bin/sh
# Install the latest omawall release binary from GitHub (Linux x86_64 & macOS arm64).
# Verifies SHA256SUMS before installing. Refuses to overwrite an existing
# binary unless --force (or FORCE=1) is given.
#
# Usage: install-release.sh [vX.Y.Z] [--force]
# Env:   PREFIX (default ~/.local), OMAWALL_REPO (default yash1648/omawall),
#        OMAWALL_VERSION (default latest), FORCE (0 or 1)
set -eu

repo=${OMAWALL_REPO:-yash1648/omawall}
version=${1:-${OMAWALL_VERSION:-latest}}
force=${FORCE:-0}
if [ "${2:-}" = "--force" ] || [ "$version" = "--force" ]; then
    force=1
    if [ "$version" = "--force" ]; then
        version=${OMAWALL_VERSION:-latest}
    fi
fi
case "$version" in
    latest|v*) ;;
    *) version="v$version" ;;
esac

os=$(uname -s)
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

prefix=${PREFIX:-"$HOME/.local"}
bin_dir="$prefix/bin"
dest="$bin_dir/omawall"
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
