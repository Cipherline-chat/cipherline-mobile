#!/usr/bin/env bash
# Regenerate patches/livekit-<ver>-cipherline.patch: the full diff between pristine upstream client-sdk-swift <ver> and ios/Vendor/LiveKit/Sources.
# Usage: ios/Vendor/regen-livekit-patch.sh <upstream-version>   (needs network for the clone)
set -euo pipefail
VER="${1:-2.18.0}"
HERE="$(cd "$(dirname "$0")" && pwd)"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
git clone -q --depth 1 --branch "$VER" https://github.com/livekit/client-sdk-swift "$T/up"
mkdir "$T/a" "$T/b"; cp -r "$T/up/Sources" "$T/a/Sources"; cp -r "$HERE/LiveKit/Sources" "$T/b/Sources"
(cd "$T" && diff -ruN a b) > "$HERE/patches/livekit-$VER-cipherline.patch" || true
echo "upstream $VER = $(git -C "$T/up" rev-parse HEAD)"; grep -c '^diff' "$HERE/patches/livekit-$VER-cipherline.patch" | sed 's/$/ files differ/'
