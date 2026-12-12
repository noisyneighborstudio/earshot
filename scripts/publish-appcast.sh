#!/bin/bash
# semantic-release publish: sign the zip with Sparkle's EdDSA key, upload it and then
# appcast.xml to the R2 bucket behind SUFeedURL, and link the download from the
# GitHub release. Zip first, so the enclosure URL resolves before any client can read the appcast.
set -euo pipefail
cd "$(dirname "$0")/.."

version=${1:?usage: publish-appcast.sh <version> <git-tag>}
tag=${2:?git tag required}
build=${EARSHOT_BUILD_NUMBER:?EARSHOT_BUILD_NUMBER required}
repo=${GITHUB_REPOSITORY:?GITHUB_REPOSITORY required}
: "${SPARKLE_PRIVATE_KEY:?SPARKLE_PRIVATE_KEY required}"
: "${CLOUDFLARE_API_TOKEN:?CLOUDFLARE_API_TOKEN required (R2 edit on the earshot-releases bucket)}"
: "${CLOUDFLARE_ACCOUNT_ID:?CLOUDFLARE_ACCOUNT_ID required}"
export GH_TOKEN=${GITHUB_TOKEN:?GITHUB_TOKEN required}
bucket=earshot-releases

app="dist/NN Earshot.app"
artifact="dist/NN-Earshot-$version.zip"
[[ -f $artifact ]] || { echo "✗ missing $artifact; prepare did not run" >&2; exit 1; }
info="$app/Contents/Info.plist"
feed=$(/usr/libexec/PlistBuddy -c 'Print :SUFeedURL' "$info")
minimum=$(/usr/libexec/PlistBuddy -c 'Print :LSMinimumSystemVersion' "$info")
public_key=$(/usr/libexec/PlistBuddy -c 'Print :SUPublicEDKey' "$info")

# Sign Ed25519 archive digest with Sparkle's EdDSA key.
# Prefer Sparkle's bundled sign_update tool (handles both 32-byte seeds and legacy 64-byte keys);
# fall back to Bun's node:crypto Ed25519 when sign_update is not present.
sign_update=""
if [[ -n ${SPARKLE_SIGN_UPDATE:-} && -x ${SPARKLE_SIGN_UPDATE} ]]; then
    sign_update="$SPARKLE_SIGN_UPDATE"
elif command -v sign_update >/dev/null 2>&1; then
    sign_update=$(command -v sign_update)
else
    sign_update=$(find target .exact build -type f -name sign_update -perm -u+x 2>/dev/null | head -n 1 || true)
fi

if [[ -n $sign_update ]]; then
    # Key via stdin: never on disk, never in argv.
    signature=$(printf '%s' "$SPARKLE_PRIVATE_KEY" | "$sign_update" -f - -p "$artifact")
else
    signature=$(printf '%s' "$SPARKLE_PRIVATE_KEY" | bun -e '
import crypto from "node:crypto";
import { readFileSync } from "node:fs";

const rawKey = Buffer.from(readFileSync(0, "utf8").trim(), "base64");
const pubRaw = Buffer.from(process.argv[2].trim(), "base64");
let seed;
if (rawKey.length === 32) {
  seed = rawKey;
} else if (rawKey.length === 64 && rawKey.subarray(32).equals(pubRaw)) {
  seed = rawKey.subarray(0, 32);
} else {
  console.error(`Unsupported SPARKLE_PRIVATE_KEY length (${rawKey.length} bytes) without sign_update`);
  process.exit(1);
}
const pkcs8 = Buffer.concat([Buffer.from("302e020100300506032b657004220420", "hex"), seed]);
const priv = crypto.createPrivateKey({ key: pkcs8, format: "der", type: "pkcs8" });
const sig = crypto.sign(null, readFileSync(process.argv[1]), priv);
process.stdout.write(sig.toString("base64"));
' "$artifact" "$public_key")
fi
[[ ${#signature} -eq 88 ]] || { echo "✗ unexpected signature length (${#signature})" >&2; exit 1; }

# Verify Ed25519 signature against SUPublicEDKey using Bun's node:crypto (macOS /usr/bin/openssl
# is LibreSSL and does not support Ed25519 pkeyutl -rawin).
bun -e '
import crypto from "node:crypto";
import { readFileSync } from "node:fs";

const pubRaw = Buffer.from(process.argv[1].trim(), "base64");
const sigRaw = Buffer.from(process.argv[2].trim(), "base64");
if (pubRaw.length !== 32 || sigRaw.length !== 64) {
  console.error("Invalid Ed25519 public key or signature length");
  process.exit(1);
}
const spki = Buffer.concat([Buffer.from("302a300506032b6570032100", "hex"), pubRaw]);
const pub = crypto.createPublicKey({ key: spki, format: "der", type: "spki" });
if (!crypto.verify(null, readFileSync(process.argv[3]), pub, sigRaw)) {
  console.error("Signature verification failed");
  process.exit(1);
}
' "$public_key" "$signature" "$artifact" \
    || { echo "✗ SPARKLE_PRIVATE_KEY does not match SUPublicEDKey" >&2; exit 1; }

put() { # <object> <file> <content-type> <cache-control>
    npx --no-install wrangler r2 object put "$bucket/$1" --remote --file "$2" --content-type "$3" --cache-control "$4"
}

name=$(basename "$artifact")
url="${feed%/*}/$name"
size=$(stat -f %z "$artifact")
# Versioned name, never overwritten: cache it forever.
put "$name" "$artifact" application/zip "public, max-age=31536000, immutable"
got=$(curl -sL --retry 5 --retry-all-errors -o /dev/null -w '%{http_code} %{size_download}' "$url")
[[ $got == "200 $size" ]] || { echo "✗ $url not served whole (got: $got, want: 200 $size)" >&2; exit 1; }

published=$(LC_ALL=C date -u '+%a, %d %b %Y %H:%M:%S +0000')
appcast=$(mktemp)
cat > "$appcast" <<XML
<?xml version="1.0" encoding="utf-8"?>
<rss version="2.0" xmlns:sparkle="http://www.andymatuschak.org/xml-namespaces/sparkle">
<channel><title>NN Earshot Updates</title><item>
<title>NN Earshot $version</title><pubDate>$published</pubDate>
<link>https://github.com/$repo/releases/tag/$tag</link>
<sparkle:minimumSystemVersion>$minimum</sparkle:minimumSystemVersion>
<enclosure url="$url" sparkle:version="$build" sparkle:shortVersionString="$version" length="$size" type="application/octet-stream" sparkle:edSignature="$signature"/>
</item></channel></rss>
XML
# Short cache: clients see a new release within minutes.
put appcast.xml "$appcast" application/xml "public, max-age=300"
rm -f "$appcast"

notes=$(gh release view "$tag" -R "$repo" --json body --jq .body)
gh release edit "$tag" -R "$repo" --notes "$notes

**Download:** [$name]($url)"
echo "✓ Published $version → $feed"
