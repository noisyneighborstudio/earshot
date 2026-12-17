#!/bin/bash
# Build with Exact 3, then add Earshot's native resources before final signing.
set -euo pipefail
cd "$(dirname "$0")/.."
version=${1:-0.0.0}
build=${EARSHOT_BUILD_NUMBER:-1}
name="NN Earshot Dev"
id=studio.noisyneighbor.earshot.dev
profile=debug
flags=""
sign=(-)
if [[ $# -gt 0 ]]; then
  name="NN Earshot"
  id=studio.noisyneighbor.earshot
  profile=release
  flags=--release
  sign=("${EARSHOT_SIGN_IDENTITY:?}" --options runtime --timestamp)
fi
out=.exact/build/macos
mkdir -p dist "$out"
scripts/exact3.sh cargo build --locked --bin earshot-mcp $flags
scripts/exact3.sh build macos --out "$out" --bundle-id "$id" --version "$version" --build-number "$build" $flags
stage=$(mktemp -d "$out/stage.XXXXXX")
trap 'rm -rf "$stage"' EXIT
app="$stage/$name.app"
ditto "$out/NNEarshot.app" "$app"
contents="$app/Contents"
info="$contents/Info.plist"
plutil -replace CFBundleDisplayName -string "$name" "$info"
plutil -replace CFBundleName -string "$name" "$info"
for pair in NSMicrophoneUsageDescription:microphone NSSpeechRecognitionUsageDescription:speechRecognition NSAudioCaptureUsageDescription:systemAudio; do
  purpose=$(plutil -extract "purpose\.${pair#*:}" raw strings/en.json)
  plutil -replace "${pair%:*}" -string "$purpose" "$info"
done
# The shared PNG has a transparent inset. Let macOS mask the full-bleed
# artwork once, and have actool generate the matching legacy ICNS fallback.
icon="$stage/Earshot.icon"
mkdir -p "$icon/Assets"
cp assets/macos-icon.json "$icon/icon.json"
cp assets/icon-1024.png "$icon/Assets/"
xcrun actool "$PWD/$icon" --compile "$PWD/$contents/Resources" --platform macosx \
  --minimum-deployment-target "$(plutil -extract LSMinimumSystemVersion raw "$info")" \
  --app-icon Earshot --output-partial-info-plist "$PWD/$stage/icon.plist"
/usr/libexec/PlistBuddy -c "Merge $stage/icon.plist" "$info"
mkdir -p "$contents/Helpers/mcp"
install -m 755 "target/$profile/earshot-mcp" "$contents/Helpers/mcp/earshot-mcp"
ln -s ../Helpers/mcp/earshot-mcp "$contents/MacOS/earshot-mcp"
scripts/build-mcpb.sh "bundle-resources/NN Earshot.mcpb" "$version"
ditto bundle-resources "$contents/Resources/mcpb"

sign_code() { codesign --force --sign "${sign[@]}" "$1"; }
sign_code "$contents/Helpers/mcp/earshot-mcp"
if [[ $profile == release ]]; then
  # Pin the same Sparkle binary SwiftPM resolved for the previous host.
  sparkle=$(plutil -extract pins.0.state.version raw Package.resolved)
  zip=".exact/Sparkle-$sparkle.zip"
  if [[ ! -f $zip ]]; then
    curl -fsSL --retry 3 "https://github.com/sparkle-project/Sparkle/releases/download/$sparkle/Sparkle-for-Swift-Package-Manager.zip" -o "$stage/sparkle.zip"
    mv "$stage/sparkle.zip" "$zip"
  fi
  echo "4c2e48a3e50ebcc2c88a58a4c7264a1a99c3c31857ce754357afb9cdb323022a  $zip" | shasum -a 256 -c -
  ditto -x -k "$zip" "$stage/sparkle"
  framework="$contents/Frameworks/Sparkle.framework"
  ditto "$stage/sparkle/Sparkle.xcframework/macos-arm64_x86_64/Sparkle.framework" "$framework"
  install -m 755 "$stage/sparkle/bin/sign_update" .exact/sign_update
  for item in "$framework"/Versions/B/XPCServices/*.xpc "$framework"/Versions/B/{Autoupdate,Updater.app} "$framework"; do
    sign_code "$item"
  done
  for key in SUFeedURL SUPublicEDKey; do
    plutil -replace "$key" -string "$(plutil -extract "$key" raw scripts/sparkle.json)" "$info"
  done
  plutil -replace SUEnableAutomaticChecks -bool "$(plutil -extract SUEnableAutomaticChecks raw scripts/sparkle.json)" "$info"
fi
if [[ $profile == release ]]; then
  plutil -create xml1 "$stage/entitlements.plist"
  plutil -insert 'com\.apple\.security\.device\.audio-input' -bool YES "$stage/entitlements.plist"
  codesign --force --sign "${sign[@]}" --entitlements "$stage/entitlements.plist" "$app"
else
  sign_code "$app"
fi
codesign --verify --deep --strict "$app"
rm -rf "dist/$name.app"
mv "$app" dist/
