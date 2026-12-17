#!/bin/bash
# Run Earshot against a private snapshot of upstream Exact. The carrier and
# data crate must agree on canonical paths, so don't symlink the SDK.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
sdk="$PWD/.exact/upstream"
ref=$(cat exact.rev)
[[ $ref =~ ^[0-9a-f]{40}$ ]]
if [[ ${1:-} == setup && ! -e $sdk ]]; then
  mkdir -p .exact
  tmp=$(mktemp -d "$PWD/.exact/sdk.XXXXXX")
  trap 'rm -rf "$tmp"' EXIT
  if [[ -n ${EXACT:-} ]]; then
    git -C "$EXACT" archive "$ref" | tar -xf - -C "$tmp"
  else
    curl -fsSL --retry 3 "https://codeload.github.com/expo/exact/tar.gz/$ref" | tar -xz --strip-components=1 -C "$tmp"
  fi
  cp exact.rev "$tmp/.earshot-revision"
  mv "$tmp" "$sdk"
fi
if [[ -L $sdk ]] || ! cmp -s exact.rev "$sdk/.earshot-revision"; then
  echo "Run bun run setup. Move aside any stale .exact/upstream first." >&2
  exit 1
fi
# The pinned host otherwise anchors the popover to the hidden main window.
# Apply only to our private SDK snapshot, including existing development builds.
if [[ ${1:-} == setup || ${1:-} == build || ${1:-} == dev ]]; then
  patch_file=scripts/exact-status-popover.patch
  if ! git apply --directory=.exact/upstream --reverse --check "$patch_file" 2>/dev/null; then
    git apply --directory=.exact/upstream "$patch_file"
  fi
fi
export RUSTUP_TOOLCHAIN=$(bun -e 'console.log(Bun.TOML.parse(await Bun.file(".exact/upstream/rust-toolchain.toml").text()).toolchain.channel)')
export CARGO_PROFILE_DEV_DEBUG=0
unset CARGO_TARGET_DIR
exact="$sdk/target/debug/exact"
case ${1:-} in
  setup)
    rustup toolchain install "$RUSTUP_TOOLCHAIN" --profile minimal --target wasm32-unknown-unknown
    # Upstream starts Cargo with RUSTUP_TOOLCHAIN cleared for the test carrier.
    cp "$sdk/rust-toolchain.toml" rust-toolchain.toml
    bun install --frozen-lockfile --cwd "$sdk"
    (cd "$sdk" && cargo build --locked -p exact-cli --bin exact -p contract --bin contract)
    # The native linker and test carrier invoke Cargo offline.
    (cd "$sdk" && cargo fetch --locked)
    cargo fetch --locked
    ;;
  verify)
    "$exact" check macos
    cargo build --locked --bin earshot-mcp
    cargo test --locked
    EXACT_AGENT=1 "$exact" test
    ;;
  contract) shift; exec "$sdk/target/debug/contract" "$@" ;;
  cargo) shift; exec cargo "$@" ;;
  test) export EXACT_AGENT=1; exec "$exact" "$@" ;;
  *) exec "$exact" "$@" ;;
esac
