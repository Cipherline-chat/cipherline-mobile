#!/usr/bin/env bash
# Build the Rust core for Android, regenerate the Kotlin bindings, then the APK.
#   scripts/build-android.sh            # x86_64 (emulator) + arm64-v8a (phones); dev stack (10.0.2.2)
#   CL_ENV=staging scripts/build-android.sh   # api-staging.cipherline.chat, "Cipherline Staging"
#   CL_ENV=prod    scripts/build-android.sh   # api.cipherline.chat, the build for real users
#   (CL_STAGING_SUFFIX=1 with staging: side-by-side id — only if google-services.json registers it)
# Gradle's verifyEnvIsolation task fails the build if the APK crosses the dev / real-server line.
set -euo pipefail
cd "$(dirname "$0")/.."
case "${CL_ENV:-dev}" in dev|staging|prod) ;; *) echo "CL_ENV must be dev, staging or prod (got '$CL_ENV')" >&2; exit 2;; esac
[ -f "$HOME/.cargo/env" ] && source "$HOME/.cargo/env"
[ -f /etc/profile.d/android-sdk.sh ] && source /etc/profile.d/android-sdk.sh
: "${ANDROID_HOME:?set ANDROID_HOME to your Android SDK}"
export ANDROID_NDK_HOME="${ANDROID_NDK_HOME:-$ANDROID_HOME/ndk/27.1.12297006}"
# KLIPY (GIF search): the build-time key, when this machine has one (never printed).
# Set CL_KLIPY_API_KEY yourself (from your own KLIPY account); without it GIF search is simply off.
# CL_CARGO_FEATURES: test builds only (e.g. short-mute adds a 20-second mute duration); unset in every shipped build.
cargo ndk -t x86_64 -t arm64-v8a -o android/app/src/main/jniLibs build --release --locked -p cl-ffi ${CL_CARGO_FEATURES:+--features "$CL_CARGO_FEATURES"}
# The Android copies carry ~8 MB each of symbol tables nothing reads at run time (speed-pass). Strip ONLY these copies: the host
# target/release/libcl_ffi.so must keep its symbols, uniffi-bindgen reads its metadata from them.
for so in android/app/src/main/jniLibs/*/libcl_ffi.so; do "$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-strip" --strip-unneeded "$so"; done
# The call-audio JNI entry points (core/cl-audio-ffi, linked into libcl_ffi.so) must be exported from every ABI: Kotlin's
# AudioEngineJni resolves them by name at runtime, and a linker that drops them only shows up as an UnsatisfiedLinkError in a call.
NM="$ANDROID_NDK_HOME/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-nm"
for abi in x86_64 arm64-v8a; do
  # (no `grep -q`: under pipefail its early exit SIGPIPEs llvm-nm and the check would fail on a hit)
  "$NM" -D --defined-only "android/app/src/main/jniLibs/$abi/libcl_ffi.so" | grep 'Java_chat_cipherline_nativeapp_calls_AudioEngineJni_nProcess' >/dev/null \
    || { echo "libcl_ffi.so ($abi) does not export the audio engine JNI symbols" >&2; exit 1; }
done
cargo build --release --locked -p cl-ffi ${CL_CARGO_FEATURES:+--features "$CL_CARGO_FEATURES"}
cargo run --release --locked -q -p cl-ffi --bin uniffi-bindgen -- generate \
  --library target/release/libcl_ffi.so --language kotlin --no-format \
  --out-dir android/app/src/main/java
# Firebase (push wake-ups only; the server never sends content). The Gradle build applies the google-services plugin, which needs
# android/app/google-services.json from YOUR Firebase project (gitignored, never committed). The application id is chat.cipherline.app;
# change it (and register that id in your Firebase project) if you are building your own fork.
[ -f android/app/google-services.json ] || { echo "android/app/google-services.json is missing: download it from your Firebase project (see README)." >&2; exit 3; }
# Release signing: supply your own upload key through the environment (CL_UPLOAD_STORE_FILE, CL_UPLOAD_STORE_PASSWORD, CL_UPLOAD_KEY_ALIAS).
# Without it the release build is signed with the debug key and is not installable over an official build.
(cd android && ./gradlew assembleRelease --no-daemon -q)
ls -la android/app/build/outputs/apk/release/app-release.apk
# A stable, self-describing copy: cipherline-native-<sha>-<env>.apk (dev|staging|prod) next to the Gradle output.
SHA="$(git rev-parse --short=8 HEAD 2>/dev/null || echo unknown)"
NAMED="android/app/build/outputs/named/cipherline-native-$SHA-${CL_ENV:-dev}.apk"
mkdir -p "$(dirname "$NAMED")" && cp android/app/build/outputs/apk/release/app-release.apk "$NAMED" && echo "$NAMED"
