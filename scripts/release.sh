#!/usr/bin/env bash
# Produce a release binary without local home-directory paths in Rust diagnostics.
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=$HOME=~"$'\x1f'"--remap-path-prefix=$PWD=dubplate"
cargo build --locked --profile packaged --target-dir target -p dubplate-desktop
