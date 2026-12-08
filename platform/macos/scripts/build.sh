#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
#
# Unsigned Release build of Garim.app with the camera extension embedded,
# warnings as errors. Output: platform/macos/build/Release/Garim.app.
# Signing is a separate step (scripts/sign.sh).
# CFBundleVersion is the build number; CFBundleShortVersionString is the
# workspace version (Config/Version.cmake).
#
# usage: scripts/build.sh [build number]   (default: seconds since the epoch)

set -euo pipefail

root=$(cd "$(dirname "$0")/.." && pwd)
build_number=${1:-$(date +%s)}
if [[ $# -gt 1 || ! $build_number =~ ^[0-9]+$ ]]; then
    echo "usage: $0 [build number (digits)]" >&2
    exit 64
fi

cmake -G Xcode -S "$root" -B "$root/build" \
    -DCMAKE_OSX_ARCHITECTURES=arm64 \
    -DCMAKE_OSX_DEPLOYMENT_TARGET=12.3 \
    -DCMAKE_OSX_SYSROOT=macosx \
    -DGARIM_RELEASE=OFF \
    -DGARIM_BUILD_NUMBER="$build_number"

xcodebuild -project "$root/build/GarimCamera.xcodeproj" -scheme Garim -configuration Release \
    CODE_SIGNING_ALLOWED=NO \
    SWIFT_TREAT_WARNINGS_AS_ERRORS=YES \
    GCC_TREAT_WARNINGS_AS_ERRORS=YES \
    build
