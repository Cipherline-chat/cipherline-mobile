#!/usr/bin/env bash
# Build the Rust core for iOS (device + Apple-silicon simulator), generate the Swift bindings and
# package them as ios/Generated/ClCore.xcframework + ios/Generated/cl_ffi.swift. Run on the Mac.
set -euo pipefail
cd "$(dirname "$0")/.."
[ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"
export IPHONEOS_DEPLOYMENT_TARGET=16.0
OUT=ios/Generated

# --- Stale-artifact guard (2026-11-26) -----------------------------------------------------------
# Cargo decides "fresh" from source mtimes vs. dep-info files, and the unit hashes of workspace
# crates do NOT include the checkout path. Two checkouts sharing one target dir (a target dir that was a
# symlink into another checkout) therefore reuse each other's artifacts whenever the other
# tree built later than this tree's files were written: a release shipped a host dylib without the new
# exports (bindgen then emitted a Swift file lacking types). Every checkout owns its own target dir.
ROOT=$(pwd -P)
TD_RAW="${CARGO_TARGET_DIR:-$ROOT/target}"
if [ -e "$TD_RAW" ]; then TD=$(cd -P "$TD_RAW" && pwd -P)
else TD="$(cd -P "$(dirname "$TD_RAW")" && pwd -P)/$(basename "$TD_RAW")"; fi
case "$TD" in
  "$ROOT"/*) ;;
  *) echo "build-ios: REFUSING to build: cargo target dir resolves to $TD, outside this checkout ($ROOT)." >&2
     echo "  A shared target dir lets cargo reuse another checkout's stale artifacts. Fix: rm -f target" >&2
     echo "  (if it is a symlink) / unset CARGO_TARGET_DIR, or point CARGO_TARGET_DIR inside $ROOT." >&2
     echo "  To keep third-party deps warm, seed a per-checkout dir: CL_SEED_TARGET_FROM=<old target> $0" >&2
     exit 78 ;;
esac
if [ -L "$ROOT/target" ]; then
  echo "build-ios: REFUSING to build: $ROOT/target is a symlink (-> $(readlink "$ROOT/target")); remove it." >&2; exit 78
fi
# Optional one-time seed: APFS-clone another target dir (instant, no extra disk) so third-party deps stay
# warm, then make every workspace source newer than every cloned artifact so cargo recompiles all of them.
if [ -n "${CL_SEED_TARGET_FROM:-}" ] && [ ! -e "$TD" ] && [ -d "$CL_SEED_TARGET_FROM" ]; then
  echo "build-ios: seeding $TD from $CL_SEED_TARGET_FROM"
  cp -cR "$CL_SEED_TARGET_FROM" "$TD" 2>/dev/null || cp -R "$CL_SEED_TARGET_FROM" "$TD"
  find "$ROOT/core" "$ROOT/Cargo.toml" "$ROOT/Cargo.lock" \( -name '*.rs' -o -name 'Cargo.toml' -o -name build.rs -o -name Cargo.lock \) -exec touch {} +
fi
export CARGO_TARGET_DIR="$TD"
echo "build-ios: target dir $TD (checkout-local)"
rm -rf "$OUT" && mkdir -p "$OUT/headers"

# KLIPY (GIF search): export CL_KLIPY_API_KEY (your own KLIPY key) before running this script.
# Without it the app still builds, but GIF search says "not available".
[ -n "${CL_KLIPY_API_KEY:-}" ] || echo "WARNING: no KLIPY key on this machine - GIF search will be OFF in this build" >&2
cargo build --release --locked -p cl-ffi --target aarch64-apple-ios ${CL_CARGO_FEATURES:+--features "$CL_CARGO_FEATURES"}
cargo build --release --locked -p cl-ffi --target aarch64-apple-ios-sim ${CL_CARGO_FEATURES:+--features "$CL_CARGO_FEATURES"}
cargo build --release --locked -p cl-ffi ${CL_CARGO_FEATURES:+--features "$CL_CARGO_FEATURES"}   # host build: the bindgen reads its metadata

cargo run --release --locked -q -p cl-ffi --bin uniffi-bindgen -- generate \
  --library "$TD/release/libcl_ffi.dylib" --language swift --no-format --out-dir "$OUT/gen"
mv "$OUT/gen/cl_ffi.swift" "$OUT/cl_ffi.swift"
cp "$OUT/gen/cl_ffiFFI.h" "$OUT/headers/"
# The XCFramework's module map must be named module.modulemap.
cp "$OUT/gen/cl_ffiFFI.modulemap" "$OUT/headers/module.modulemap"
rm -rf "$OUT/gen"
# The real-time call-audio C ABI (core/cl-audio-ffi) is linked into libcl_ffi.a. Swift calls it directly (never through UniFFI), so its
# header joins the same clang module as the UniFFI header: `import cl_ffiFFI` then also gives cla_new / cla_process_48k_s16 / ...
cp core/cl-audio-ffi/include/cl_audio.h "$OUT/headers/"
grep -q 'header "cl_ffiFFI.h"' "$OUT/headers/module.modulemap" || { echo "module.modulemap has no cl_ffiFFI.h line: cannot add cl_audio.h" >&2; exit 1; }
perl -pi -e 's|header "cl_ffiFFI.h"|header "cl_ffiFFI.h"\n    header "cl_audio.h"|' "$OUT/headers/module.modulemap"
grep -q 'header "cl_audio.h"' "$OUT/headers/module.modulemap" || { echo "failed to add cl_audio.h to the module map" >&2; exit 1; }

# Fail fast, with a clear message, if the generated Swift does not match the Rust source / the libs.
bash scripts/verify-ios-bindings.sh "$OUT/cl_ffi.swift" \
  "$TD/release/libcl_ffi.dylib" "$TD/aarch64-apple-ios/release/libcl_ffi.a" "$TD/aarch64-apple-ios-sim/release/libcl_ffi.a"

xcodebuild -create-xcframework \
  -library "$TD/aarch64-apple-ios/release/libcl_ffi.a" -headers "$OUT/headers" \
  -library "$TD/aarch64-apple-ios-sim/release/libcl_ffi.a" -headers "$OUT/headers" \
  -output "$OUT/ClCore.xcframework" >/dev/null
rm -rf "$OUT/headers"
ls -la "$OUT"
