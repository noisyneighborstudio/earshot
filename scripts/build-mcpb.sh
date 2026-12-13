#!/bin/bash
# Builds NN Earshot.mcpb, the Claude Desktop extension (github.com/modelcontextprotocol/mcpb), from
# extension/. Install in Settings opens the bundled copy.
# With MCPB_SIGN_CERT + MCPB_SIGN_KEY (PEM, Developer ID; CI) it's signed, so Claude Desktop names the publisher.
set -euo pipefail
out=${1:?usage: build-mcpb.sh <out.mcpb> <version>}
version=${2:?version required}
root="$(cd "$(dirname "$0")/.." && pwd)"
ext="$root/extension"
bun "$root/scripts/package-plugins.mjs"

stage=$(mktemp -d)
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/server"
cp "$ext/manifest.json" "$stage/manifest.json"
plutil -replace version -string "$version" "$stage/manifest.json"
install -m 755 "$ext/earshot" "$stage/server/earshot"
if [[ -f "$root/assets/app-icon.png" ]]; then
    cp "$root/assets/app-icon.png" "$stage/icon.png"
else
    cp "$root/assets/icon-1024.png" "$stage/icon.png"
fi

mkdir -p "$(dirname "$out")"
rm -f "$out"
ditto -c -k --norsrc "$stage" "$out"
if [[ -n ${MCPB_SIGN_KEY:-} ]]; then
    : "${MCPB_SIGN_CERT:?MCPB_SIGN_CERT required with MCPB_SIGN_KEY}"
    # MCPB appends a detached signature. Claude Desktop's ZIP reader rejects
    # trailing bytes unless they are included in the EOCD comment length.
    # Measure the trailer, update the unsigned header, then sign those exact
    # bytes. Patching the header after signing would break verification.
    sign_bundle() {
        "$root/node_modules/.bin/mcpb" sign "$1" --cert "$MCPB_SIGN_CERT" --key "$MCPB_SIGN_KEY" \
            --intermediate "$ext/DeveloperIDCA.pem"
    }
    cp "$out" "$stage/measure.mcpb"
    sign_bundle "$stage/measure.mcpb"
    /usr/bin/python3 -I - "$out" "$stage/measure.mcpb" <<'PYTHON'
from pathlib import Path
import struct, sys
archive, probe = map(Path, sys.argv[1:])
data = archive.read_bytes()
signed = probe.read_bytes()
if data[-22:-18] != b"PK\x05\x06" or data[-2:] != b"\0\0" or not signed.startswith(data + b"MCPB_SIG_V1"):
    sys.exit("Expected a comment-free ZIP and an appended MCPB signature")
archive.write_bytes(data[:-2] + struct.pack("<H", len(signed) - len(data)))
PYTHON
    sign_bundle "$out"
    [[ $(stat -f %z "$out") == $(stat -f %z "$stage/measure.mcpb") ]] || {
        echo "MCPB signature length changed between signing passes" >&2
        exit 1
    }
fi
