#!/usr/bin/env bash
# Produce a release binary without local home-directory paths in Rust diagnostics.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"$'\x1f'"--remap-path-prefix=$PWD=dubplate"
args=(--locked --target-dir target -p dubplate-desktop)
case "${1:-build}" in
  build) exec cargo build --profile packaged "${args[@]}" ;;
  # Cargo writes this harness to deps/ under its own profile.
  test-host)
    exec cargo test --profile test-host "${args[@]}" --bin dubplate-desktop --no-run \
      --message-format=json-render-diagnostics
    ;;
  *) echo "Usage: $0 [build|test-host]" >&2; exit 2 ;;
esac
