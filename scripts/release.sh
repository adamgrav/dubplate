#!/usr/bin/env bash
# Produce a release binary without local home-directory paths in Rust diagnostics.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"$'\x1f'"--remap-path-prefix=$PWD=dubplate"
# The test host shares the remapped dependencies but Cargo writes the
# harness to deps/, separate from the executable copied by the bundler.
args=(--locked --profile packaged --target-dir target -p dubplate-desktop)
case "${1:-build}" in
  build) exec cargo build "${args[@]}" ;;
  test-host)
    exec cargo test "${args[@]}" --bin dubplate-desktop --no-run \
      --message-format=json-render-diagnostics
    ;;
  *) echo "Usage: $0 [build|test-host]" >&2; exit 2 ;;
esac
