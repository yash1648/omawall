#!/usr/bin/env bash
set -euo pipefail

root=$(cd -- "$(dirname -- "$0")/.." && pwd -P)
binary=$root/target/release/omawall
bin=${DESTDIR-}${PREFIX:-"$HOME/.local"}/bin
[[ $# == 0 && $bin == /* ]] || { echo 'Usage: PREFIX=/absolute/path install.sh' >&2; exit 2; }
[[ -f $binary && -x $binary ]] || { echo 'Run cargo build --release --locked first.' >&2; exit 1; }
mkdir -p -- "$bin"
ln -sT -- "$binary" "$bin/omawall"

# Desktop entry + icon (only if absent — never overwrite existing files).
share=${bin%/bin}/share
mkdir -p -- "$share/applications" "$share/icons/hicolor/scalable/apps"
for pair in \
    "$root/packaging/omawall.desktop:$share/applications/omawall.desktop" \
    "$root/packaging/icons/omawall.svg:$share/icons/hicolor/scalable/apps/omawall.svg"; do
    src=${pair%%:*}
    dst=${pair##*:}
    if [[ -e $dst || -L $dst ]]; then
        echo "Keeping existing $dst"
    else
        cp -- "$src" "$dst"
    fi
done
