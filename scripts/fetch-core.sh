#!/usr/bin/env bash
# Download the core named in core/core.release. It is not in git. Needs `gh` (GH_TOKEN in CI).
#
#   scripts/fetch-core.sh                    # Android: libbox.aar -> app/src-tauri/libs/ (skip if it is there)
#   scripts/fetch-core.sh --desktop          # a PC: pinohub-core-<this machine's target> -> app/src-tauri/binaries/
#   scripts/fetch-core.sh [--desktop] --force  # download again
#
# The desktop build needs the binary even to compile (Tauri's `externalBin` in tauri.linux.conf.json and
# tauri.windows.conf.json), `cargo test` and `tauri dev` included.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=../core/core.release
source "$root/core/core.release"

desktop=0
force=0
for arg in "$@"; do
  case "$arg" in
    --desktop) desktop=1 ;;
    --force) force=1 ;;
    *) echo "usage: scripts/fetch-core.sh [--desktop] [--force]" >&2; exit 2 ;;
  esac
done

if [ "$desktop" = 1 ]; then
  triple="$(rustc -vV | sed -n 's/^host: //p')"
  case "$triple" in
    x86_64-unknown-linux-gnu) name="pinohub-core-$triple" ;;
    x86_64-pc-windows-msvc) name="pinohub-core-$triple.exe" ;;
    *) echo "core: no desktop core for $triple" >&2; exit 1 ;;
  esac
  dest="$root/app/src-tauri/binaries"
  asset="$name"
else
  name=libbox.aar
  dest="$root/app/src-tauri/libs"
  asset=libbox.aar
fi

if [ -f "$dest/$name" ] && [ "$force" = 0 ]; then
  echo "core: $dest/$name exists (use --force to download again)"
  exit 0
fi
mkdir -p "$dest"
gh release download "$TAG" --repo "$REPO" --pattern "$asset" --dir "$dest" --clobber
[ "$desktop" = 1 ] && chmod +x "$dest/$name"
echo "core: $REPO $TAG -> $dest/$name"
