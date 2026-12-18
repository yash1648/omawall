#!/usr/bin/env bash
set -euo pipefail

root=$(cd -- "$(dirname -- "$0")/.." && pwd -P)
link=${DESTDIR-}${PREFIX:-"$HOME/.local"}/bin/omawall
[[ $# == 0 && $link == /* ]] || { echo 'Usage: PREFIX=/absolute/path uninstall.sh' >&2; exit 2; }
if [[ ! -L $link ]] || ! cmp -s <(readlink -n -- "$link") <(printf %s "$root/target/release/omawall"); then
    echo "Not a link to this checkout; leaving $link alone." >&2
    exit 1
fi
unlink -- "$link"

# Remove desktop entry + icon only if they still match this checkout's copies.
share=${link%/bin/omawall}/share
for pair in \
    "$root/packaging/omawall.desktop:$share/applications/omawall.desktop" \
    "$root/packaging/icons/omawall.svg:$share/icons/hicolor/scalable/apps/omawall.svg"; do
    src=${pair%%:*}
    dst=${pair##*:}
    if [[ -f $dst ]] && cmp -s -- "$src" "$dst"; then
        unlink -- "$dst"
    elif [[ -e $dst ]]; then
        echo "Leaving $dst (modified or not ours)"
    fi
done
