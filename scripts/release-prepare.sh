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
mkdir -p dist bundle-macos bundle-resources

# 1. Build bundled Rust MCP helper and Claude Desktop .mcpb extension before packaging the Exact macOS app.
bun exact.mjs --help >/dev/null
rust_pin=${EXACT_RUST_TOOLCHAIN:-$(bun -e 'console.log(Bun.TOML.parse(await Bun.file(".exact/checkout/rust-toolchain.toml").text()).toolchain.channel)')}
cargo +"$rust_pin" build --manifest-path .exact/shells/Cargo.toml -p earshot-data --bin earshot-mcp --release
install -m 755 target/release/earshot-mcp bundle-macos/earshot-mcp
scripts/build-mcpb.sh "bundle-resources/NN Earshot.mcpb" "$version"

# 2. Build Exact macOS production bundle with version, build number, and embedded Sparkle.framework.
# Resolve EARSHOT_SIGN_IDENTITY to its 40-hex SHA-1 fingerprint (Exact's EXACT_DEVELOPER_ID and
# signRelease verify baked code with `certificate leaf = H"<sha1>"`).
if [[ $EARSHOT_SIGN_IDENTITY =~ ^[0-9A-Fa-f]{40}$ ]]; then
    sign_sha1=$(printf '%s' "$EARSHOT_SIGN_IDENTITY" | tr '[:lower:]' '[:upper:]')
else
    sign_sha1=$(security find-identity -v -p codesigning | awk -v id="$EARSHOT_SIGN_IDENTITY" 'index($0, "\"" id "\"") { print $2; exit }')
    [[ -n $sign_sha1 ]] || { echo "✗ Could not resolve SHA-1 for signing identity: $EARSHOT_SIGN_IDENTITY" >&2; exit 1; }
fi

EXACT_VERSION="$version" \
EXACT_BUILD_NUMBER="$build" \
EXACT_UPDATE_TRUST=production \
EXACT_DEVELOPER_ID="$sign_sha1" \
  bun exact.mjs mac --distribution --json > dist/exact-mac.json

built_app=$(python3 -c 'import json; print(json.load(open("dist/exact-mac.json"))["path"])')
[[ -n $built_app && -d $built_app ]] || { echo "✗ Exact macOS app bundle not found" >&2; exit 1; }
rm -f dist/exact-mac.json
ditto "$built_app" "dist/NN Earshot.app"

app="dist/NN Earshot.app"

# Swift releases registered this absolute path in Codex, Claude and editors.
# Preserve it inside the signed bundle without duplicating the executable.
ln -s ../Helpers/mcp/earshot-mcp "$app/Contents/MacOS/earshot-mcp"

# 3. Sign inside-out (Sparkle XPC helpers, Updater.app, Autoupdate, Sparkle.framework, dylibs,
# earshot-mcp, and main bundle with grants-derived entitlements + hardened runtime + timestamp).
SIGN_APP="$app" SIGN_IDENTITY="$sign_sha1" bun -e '
import { readFileSync } from "node:fs";
import { resolve } from "node:path";
import { signRelease } from "./.exact/checkout/host/apple/assets.mjs";

const bundle = resolve(process.env.SIGN_APP);
const manifest = JSON.parse(readFileSync("app.json", "utf8"));
const receipt = JSON.parse(readFileSync(resolve(bundle, "Contents/Resources/receipt.json"), "utf8"));
signRelease(bundle, {
  compat: receipt.build?.compat,
  manifest,
  identity: process.env.SIGN_IDENTITY,
  id: manifest.app.id,
  scratch: resolve("dist"),
  sandbox: false,
});
'
rm -f dist/entitlements-*.plist
codesign --verify --deep --strict --verbose=2 "$app"

# 4. Verify version, Sparkle feed/key, embedded Sparkle.framework, and signed .mcpb extension.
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
