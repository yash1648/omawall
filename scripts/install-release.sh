#!/usr/bin/env bash
# Install the latest omawall release binary from GitHub.
# Verifies SHA256SUMS before installing. Refuses to overwrite an existing
# binary unless --force (or FORCE=1) is given.
#
# Usage: install-release.sh [vX.Y.Z] [--force]
# Env:   PREFIX (default ~/.local), OMAWALL_REPO (default yash1648/omawall)
set -euo pipefail

repo=${OMAWALL_REPO:-yash1648/omawall}
version=${1:-latest}
force=${FORCE:-0}
if [[ ${2:-} == --force || $version == --force ]]; then
    force=1
    [[ $version == --force ]] && version=latest
fi
[[ $version == latest || $version == v* ]] || version=v$version

dest=${PREFIX:-"$HOME/.local"}/bin/omawall
if [[ -e $dest && $force != 1 ]]; then
    echo "error: $dest already exists (use --force to replace it)" >&2
    exit 1
fi

base="https://github.com/$repo/releases"
if [[ $version == latest ]]; then
    url="$base/latest/download/omawall"
    sums="$base/latest/download/SHA256SUMS"
else
    url="$base/download/$version/omawall"
    sums="$base/download/$version/SHA256SUMS"
fi

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
echo "Downloading omawall ($version)..."
curl -fsSL "$url" -o "$tmp/omawall"
curl -fsSL "$sums" -o "$tmp/SHA256SUMS"
(cd "$tmp" && sha256sum -c SHA256SUMS)
install -Dm755 "$tmp/omawall" "$dest"
echo "Installed: $dest"
echo "Next: omawall doctor && omawall setup"
