#!/bin/bash
# Repeat the opt-in synthetic checks with existing models. No downloads.
set -euo pipefail
cd "$(dirname "$0")/.."
fixture=$(mktemp -d /private/tmp/earshot-model-check.XXXXXX)
trap 'rm -rf "$fixture"' EXIT
mkdir -p "$fixture/Library/Application Support/Earshot"
ln -s "${EARSHOT_TEST_HOME:-$HOME}/Library/Application Support/Earshot/CommandModels" "$fixture/Library/Application Support/Earshot/CommandModels"
for project in whisper.cpp llama.cpp; do
    mkdir "$fixture/$project.build"
    ln -s "${EARSHOT_TEST_HELPERS:-/opt/homebrew/bin}" "$fixture/$project.build/bin"
done
/usr/bin/say -o "$fixture/sample.aiff" "Find on page."
/usr/bin/afconvert "$fixture/sample.aiff" "$fixture/sample.wav" -f WAVE -d LEI16@16000 -c 1
python3 - "$fixture/blue.png" <<'PY'
import struct
import sys
import zlib

def chunk(tag, body):
    return struct.pack(">I", len(body)) + tag + body + struct.pack(">I", zlib.crc32(tag + body))

with open(sys.argv[1], "wb") as file:
    file.write(b"\x89PNG\r\n\x1a\n")
    file.write(chunk(b"IHDR", struct.pack(">IIBBBBB", 384, 384, 8, 2, 0, 0, 0)))
    file.write(chunk(b"IDAT", zlib.compress((b"\0" + b"\0\0\xff" * 384) * 384)))
    file.write(chunk(b"IEND", b""))
PY
EARSHOT_MODEL_FIXTURE="$fixture" scripts/exact3.sh cargo test --locked --offline offline_models_with_egress_blocked -- --ignored --nocapture
