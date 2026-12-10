#!/usr/bin/env bash
# Download the core (libbox.aar) named in core/core.release to app/src-tauri/libs/libbox.aar.
# The Android build needs it; it is not in git. Needs `gh` (GH_TOKEN in CI).
#
#   scripts/fetch-core.sh          # skip if the file is already there
#   scripts/fetch-core.sh --force  # download again
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
# shellcheck source=../core/core.release
source "$root/core/core.release"

dest="$root/app/src-tauri/libs"
if [ -f "$dest/libbox.aar" ] && [ "${1:-}" != "--force" ]; then
  echo "core: $dest/libbox.aar exists (use --force to download again)"
  exit 0
fi
mkdir -p "$dest"
gh release download "$TAG" --repo "$REPO" --pattern libbox.aar --dir "$dest" --clobber
echo "core: $REPO $TAG -> $dest/libbox.aar"
