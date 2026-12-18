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
