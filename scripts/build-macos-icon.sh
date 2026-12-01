#!/bin/sh
# Rebuilds src-tauri/icons/Assets.car, the macOS 26 app icon, from
# src-tauri/icons/Gitlane.icon. Needs Xcode 26 (actool). Run it after changing
# the artwork and commit the result; CI uses the committed Assets.car.
# The artwork is full-bleed (square, no rounded corners): macOS applies its own shape.
# Older macOS ignores Assets.car and uses icon.icns.
set -eu
cd "$(dirname "$0")/../src-tauri/icons"
out=$(mktemp -d)
xcrun actool Gitlane.icon --compile "$out" --platform macosx --target-device mac \
  --minimum-deployment-target 11.0 --app-icon Gitlane --include-all-app-icons \
  --output-partial-info-plist "$out/partial.plist" --errors --warnings >/dev/null
cp "$out/Assets.car" Assets.car
rm -rf "$out"
echo "Wrote src-tauri/icons/Assets.car"
