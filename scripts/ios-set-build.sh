#!/usr/bin/env bash
# Stamp the TestFlight build number (YYMMDDHHMM, local time) for ALL three targets (app + share + broadcast read the same
# xcconfig, so they always match). Run on the Mac right before Product > Archive. Optional: ios-set-build.sh 0.2.1  (marketing version).
set -euo pipefail
cd "$(dirname "$0")/../ios/Config"
BUILD="$(date +%y%m%d%H%M)"
VER="${1:-$(sed -n 's/^MARKETING_VERSION = //p' Version.xcconfig)}"
SHA="$(git rev-parse --short=8 HEAD 2>/dev/null || echo dev)"
printf '// Written by scripts/ios-set-build.sh — git-ignored.\nMARKETING_VERSION = %s\nCURRENT_PROJECT_VERSION = %s\nCL_GIT_SHA = %s\n' "$VER" "$BUILD" "$SHA" > Version.local.xcconfig
echo "iOS version $VER build $BUILD commit $SHA -> ios/Config/Version.local.xcconfig"
