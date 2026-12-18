#!/usr/bin/env bash
set -euo pipefail

root=$(cd -- "$(dirname -- "$0")/.." && pwd -P)
binary=$root/target/release/omawall
bin=${DESTDIR-}${PREFIX:-"$HOME/.local"}/bin
[[ $# == 0 && $bin == /* ]] || { echo 'Usage: PREFIX=/absolute/path install.sh' >&2; exit 2; }
[[ -f $binary && -x $binary ]] || { echo 'Run cargo build --release --locked first.' >&2; exit 1; }
mkdir -p -- "$bin"
ln -sT -- "$binary" "$bin/omawall"

# Desktop entry + icon + systemd unit template (only if absent — never
# overwrite existing files, and never enable the unit from the installer;
# `omawall autostart enable` does that on request).
share=${bin%/bin}/share
unitdir=${DESTDIR-}${XDG_CONFIG_HOME:-"$HOME/.config"}/systemd/user
mkdir -p -- "$share/applications" "$share/icons/hicolor/scalable/apps" "$unitdir"
for pair in \
    "$root/packaging/omawall.desktop:$share/applications/omawall.desktop" \
    "$root/packaging/icons/omawall.svg:$share/icons/hicolor/scalable/apps/omawall.svg" \
    "$root/packaging/omawall.service:$unitdir/omawall.service"; do
    src=${pair%%:*}
    dst=${pair##*:}
    if [[ -e $dst || -L $dst ]]; then
        echo "Keeping existing $dst"
    else
        cp -- "$src" "$dst"
    fi
done
