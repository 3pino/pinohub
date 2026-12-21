#!/usr/bin/env bash
# Build the pinohub core: sing-box-lx with our patches applied.
# The patches come from neptuel (3pino/neptuel); their identifiers keep the `neptuel` name
# (for example the endpoint option `neptuel_power_mode`).
#
#   core/build.sh            -> core/out/libbox.aar (Android, arm64 only)
#   core/build.sh android    -> the same
#   core/build.sh desktop    -> core/out/pinohub-core-x86_64-unknown-linux-gnu
#                               core/out/pinohub-core-x86_64-pc-windows-msvc.exe
#                               (a PC: sing-box itself, run by the app as a child process; development/tunnel.md, "PC")
#
# Needs: git, go (version from sing-box-lx/go.version). Android also needs JDK 17, Android SDK+NDK
# (ANDROID_HOME / ANDROID_NDK_HOME) and make. The desktop binaries are plain Go (no cgo): both are built on Linux.
# CI (.github/workflows/core.yml) does both; there is no need to build them by hand.
set -euo pipefail

target="${1:-android}"
case "$target" in
  android | desktop) ;;
  *) echo "usage: core/build.sh [android|desktop]" >&2; exit 2 ;;
esac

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

if [ "$target" = android ]; then
  # build_libbox stamps Libbox.version() from `git describe`; keep the upstream tag
  # and mark the build as ours.
  git -C "$sb" -c user.name=pinohub -c user.email=pinohub@localhost \
    commit --allow-empty --quiet -am "pinohub: patched core" || true
  git -C "$sb" tag -f "$SING_BOX_LX_TAG-pinohub" >/dev/null

  # --- build libbox.aar (arm64 only) -----------------------------------------
  (
    cd "$sb"
    make lib_install
    export PATH="$PATH:$(go env GOPATH)/bin"
    go run ./cmd/internal/build_libbox -target android -platform android/arm64
  )

  cp "$sb/libbox.aar" "$out/libbox.aar"
  echo "built $out/libbox.aar"
  exit 0
fi

# --- build the desktop binaries ----------------------------------------------
# The tags are the ones the app needs: the tailscale endpoint (gvisor for its userspace network stack), the mixed
# inbound's proxy, QUIC and uTLS for the connections the endpoint makes, and `with_lx_command`, which the `api`
# service and `sing-box api tailscale status` (how the app reads the tailnet's state) need. What a PC does not
# use (clash api, wireguard, naive, openvpn, ...) is left out: the binary is smaller.
# `badlinkname`, `tfogo_checklinkname0` and `-checklinkname=0` (release/LDFLAGS) are what sing-box needs to link.
tags="with_gvisor,with_quic,with_utls,with_tailscale,with_lx_command,badlinkname,tfogo_checklinkname0"
version="${SING_BOX_LX_TAG#v}"
ldflags="-X 'github.com/sagernet/sing-box/constant.Version=$version-pinohub' $(cat "$sb/release/LDFLAGS") -s -w -buildid="
export GOTOOLCHAIN=local CGO_ENABLED=0

build() { # <goos> <goarch> <output name>
  echo "building $3"
  (cd "$sb" && GOOS="$1" GOARCH="$2" go build -trimpath -tags "$tags" -ldflags "$ldflags" -o "$out/$3" ./cmd/sing-box)
}
build linux amd64 pinohub-core-x86_64-unknown-linux-gnu
build windows amd64 pinohub-core-x86_64-pc-windows-msvc.exe
ls -l "$out"
