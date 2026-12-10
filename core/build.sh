#!/usr/bin/env bash
# Build the pinohub core: sing-box-lx's libbox.aar with our patches applied.
# The patches come from neptuel (3pino/neptuel); their identifiers keep the `neptuel` name
# (for example the endpoint option `neptuel_power_mode`).
#
#   core/build.sh            -> core/out/libbox.aar (arm64 only)
#
# Needs: git, go (version from sing-box-lx/go.version), JDK 17, Android SDK+NDK
# (ANDROID_HOME / ANDROID_NDK_HOME), make.
set -euo pipefail

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=core.pin
source "$here/core.pin"

work="$here/work"
out="$here/out"
mkdir -p "$work" "$out"

# --- sagernet/tailscale at the pinned commit + our patches -------------------
ts="$work/tailscale"
if [ ! -d "$ts/.git" ]; then
  git clone --quiet "$SAGERNET_TS_REPO" "$ts"
fi
git -C "$ts" reset --hard --quiet
git -C "$ts" checkout --quiet "$SAGERNET_TS_COMMIT"
git -C "$ts" reset --hard --quiet
for p in "$here"/patches/tailscale/*.patch; do
  [ -e "$p" ] || continue
  echo "tailscale: applying $(basename "$p")"
  git -C "$ts" apply --index "$p"
done

# --- sing-box-lx at the pinned tag + our patches -----------------------------
sb="$work/sing-box-lx"
if [ ! -d "$sb/.git" ]; then
  git clone --quiet "$SING_BOX_LX_REPO" "$sb"
fi
git -C "$sb" reset --hard --quiet
git -C "$sb" fetch --quiet --tags
git -C "$sb" checkout --quiet "$SING_BOX_LX_TAG"
git -C "$sb" reset --hard --quiet
# Only the forked Go modules; clients/* (Apple, Android, desktop) are not needed.
git -C "$sb" submodule update --init --recursive --quiet -- submodules
for p in "$here"/patches/sing-box-lx/*.patch; do
  [ -e "$p" ] || continue
  echo "sing-box-lx: applying $(basename "$p")"
  git -C "$sb" apply --index "$p"
done

# Point the sagernet/tailscale module at our patched checkout.
(cd "$sb" && go mod edit -replace "github.com/sagernet/tailscale=$ts")

# --- sagernet/sing (the version sing-box-lx requires) + our patches ----------
# Taken from the module cache, so the version always follows sing-box-lx's go.mod.
sing="$work/sing"
sing_dir="$(cd "$sb" && go mod download -json github.com/sagernet/sing | sed -n 's/^\s*"Dir": "\(.*\)",$/\1/p')"
[ -n "$sing_dir" ] || { echo "sing: module not found" >&2; exit 1; }
chmod -R u+w "$sing" 2>/dev/null || true
rm -rf "$sing"
cp -r "$sing_dir" "$sing"
chmod -R u+w "$sing"
for p in "$here"/patches/sing/*.patch; do
  [ -e "$p" ] || continue
  echo "sing: applying $(basename "$p")"
  (cd "$sing" && git apply "$p")
done
(cd "$sb" && go mod edit -replace "github.com/sagernet/sing=$sing")

# build_libbox stamps Libbox.version() from `git describe`; keep the upstream tag
# and mark the build as ours.
git -C "$sb" -c user.name=pinohub -c user.email=pinohub@localhost \
  commit --allow-empty --quiet -am "pinohub: patched core" || true
git -C "$sb" tag -f "$SING_BOX_LX_TAG-pinohub" >/dev/null

# --- build libbox.aar (arm64 only) -------------------------------------------
(
  cd "$sb"
  make lib_install
  export PATH="$PATH:$(go env GOPATH)/bin"
  go run ./cmd/internal/build_libbox -target android -platform android/arm64
)

cp "$sb/libbox.aar" "$out/libbox.aar"
echo "built $out/libbox.aar"
