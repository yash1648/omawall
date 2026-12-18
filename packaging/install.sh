#!/usr/bin/env bash
set -euo pipefail

root=$(cd -- "$(dirname -- "$0")/.." && pwd -P)
binary=$root/target/release/omawall
bin=${DESTDIR-}${PREFIX:-"$HOME/.local"}/bin
[[ $# == 0 && $bin == /* ]] || { echo 'Usage: PREFIX=/absolute/path install.sh' >&2; exit 2; }
[[ -f $binary && -x $binary ]] || { echo 'Run cargo build --release --locked first.' >&2; exit 1; }
mkdir -p -- "$bin"
ln -sT -- "$binary" "$bin/omawall"
