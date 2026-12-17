#!/bin/bash
# semantic-release prepare: build the Exact macOS production app (with Sparkle 2.x embedded) +
# Rust earshot-mcp helper + signed .mcpb bundle, sign inside-out with Developer ID + hardened
# runtime, and (with notary credentials) notarize & staple, leaving dist/NN-Earshot-<version>.zip.
set -euo pipefail
cd "$(dirname "$0")/.."

version=${1:?usage: release-prepare.sh <version>}
build=${EARSHOT_BUILD_NUMBER:?EARSHOT_BUILD_NUMBER required (CI: the workflow run number)}
[[ $build =~ ^[0-9]+$ ]] || { echo "✗ EARSHOT_BUILD_NUMBER must be a positive integer: $build" >&2; exit 1; }
: "${EARSHOT_SIGN_IDENTITY:?EARSHOT_SIGN_IDENTITY required (e.g. Developer ID Application: Name (TEAMID))}"
: "${MCPB_SIGN_KEY:?MCPB_SIGN_KEY required (Developer ID key, PEM; signs the Claude Desktop extension)}"

rm -rf dist
scripts/build-mac.sh "$version"
app="dist/NN Earshot.app"

# Verify version, Sparkle feed/key, embedded Sparkle.framework, and signed .mcpb extension.
[[ $(/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$app/Contents/Info.plist") == "$version" ]] \
    || { echo "✗ CFBundleShortVersionString is not $version" >&2; exit 1; }
[[ $(/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$app/Contents/Info.plist") == "$build" ]] \
    || { echo "✗ CFBundleVersion is not $build" >&2; exit 1; }
[[ -n $(/usr/libexec/PlistBuddy -c 'Print :SUFeedURL' "$app/Contents/Info.plist") ]] \
    || { echo "✗ SUFeedURL missing from Info.plist" >&2; exit 1; }
[[ -n $(/usr/libexec/PlistBuddy -c 'Print :SUPublicEDKey' "$app/Contents/Info.plist") ]] \
    || { echo "✗ SUPublicEDKey missing from Info.plist" >&2; exit 1; }
[[ -d "$app/Contents/Frameworks/Sparkle.framework" ]] \
    || { echo "✗ Sparkle.framework was not embedded in $app" >&2; exit 1; }
catalog="$app/Contents/Resources/mcpb/agent-plugins"
for file in .claude-plugin/marketplace.json .agents/plugins/marketplace.json plugins/earshot/.mcp.json plugins/earshot/.codex-plugin/plugin.json plugins/earshot/.claude-plugin/plugin.json; do
    [[ -f "$catalog/$file" ]] || { echo "Missing bundled plugin file: $file" >&2; exit 1; }
done
signer=$(scripts/verify-mcpb.sh "$app/Contents/Resources/mcpb/NN Earshot.mcpb")
[[ $signer == "Developer ID Application:"* ]] || { echo "✗ NN Earshot.mcpb signed by $signer, not Developer ID" >&2; exit 1; }

if [[ -n ${NOTARY_KEY:-} ]]; then
    : "${NOTARY_KEY_ID:?NOTARY_KEY_ID required with NOTARY_KEY}" "${NOTARY_KEY_ISSUER:?NOTARY_KEY_ISSUER required with NOTARY_KEY}"
    notary="${RUNNER_TEMP:-$TMPDIR}/notary.p8"
    (umask 077; printf '%s' "$NOTARY_KEY" > "$notary")
    ditto -c -k --sequesterRsrc --keepParent "$app" dist/notarize.zip
    xcrun notarytool submit dist/notarize.zip --key "$notary" --key-id "$NOTARY_KEY_ID" --issuer "$NOTARY_KEY_ISSUER" --wait
    rm -f "$notary" dist/notarize.zip
    xcrun stapler staple "$app"
    xcrun stapler validate "$app"
else
    echo "::warning::NOTARY_KEY is not set; publishing signed but un-notarized (Gatekeeper will block downloads)"
fi

ditto -c -k --sequesterRsrc --keepParent "$app" "dist/NN-Earshot-$version.zip"
# Check the actual distribution archive, including the legacy link after extraction.
check_dir=$(mktemp -d)
trap 'rm -rf "$check_dir"' EXIT
ditto -x -k "dist/NN-Earshot-$version.zip" "$check_dir"
contents="$check_dir/NN Earshot.app/Contents"
[[ "$contents/MacOS/earshot-mcp" -ef "$contents/Helpers/mcp/earshot-mcp" ]]
printf '%s\n' '{"jsonrpc":"2.0","id":1,"method":"tools/list","params":{}}' \
  | "$contents/MacOS/earshot-mcp" --data-dir "$check_dir/empty" \
  | grep -q '"search_notes"'
echo "✓ Prepared $version (build $build)"
