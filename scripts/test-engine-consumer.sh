#!/usr/bin/env bash
# Build the public example in its own workspace using only normal dependencies.
# Run after the locked engine checks have populated the offline Cargo cache.
set -euo pipefail
cd "$(dirname "$0")/.."
project=$(mktemp -d)
work=$(mktemp -d "$PWD/target/edition.XXXXXXXX")
trap 'rm -rf -- "$project" "$work"' EXIT
mkdir -p "$project/consumer/src" "$work/out"
cp engine/examples/edition.rs "$project/consumer/src/main.rs"
cp target/samples/01.flac "$work/input.flac"
ln -s "$PWD" "$project/dubplate"
cp Cargo.lock "$project/consumer/Cargo.lock"
manifest="$project/consumer/Cargo.toml"
cat > "$manifest" <<'TOML'
[workspace]

[package]
name = "edition-consumer"
version = "0.0.0"
edition = "2024"

[dependencies]
anyhow = "1"
dubplate-engine = { path = "../dubplate/engine" }
TOML

export CARGO_TARGET_DIR="$PWD/target/consumer"
export DUBPLATE_FFMPEG="$PWD/target/media-tools/bin"
export CARGO_PROFILE_DEV_DEBUG=0
# Cargo prunes the workspace-only entries in the private copy of the lock.
cargo tree --offline --manifest-path "$manifest" -e normal --prefix none > "$work/tree"
if grep -E '^(dubplate-desktop|rune|tear|cpal|alsa|rodio|coreaudio)( |-)' "$work/tree"; then
    echo "Unexpected desktop or audio-device dependency" >&2
    exit 1
fi
cargo build --offline --locked --manifest-path "$manifest"
consumer="$CARGO_TARGET_DIR/debug/edition-consumer"
"$consumer" "$work/input.flac" "$work/out"
test -s "$work/out/input.m4a"
cmp "$work/input.flac" target/samples/01.flac
"$DUBPLATE_FFMPEG/ffprobe" -v error -select_streams a:0 \
    -show_entries stream=codec_name,channels,sample_rate,bit_rate:format_tags=title \
    "$work/out/input.m4a" | tee "$work/probe"
for field in codec_name=aac channels=2 sample_rate=48000 "TAG:title=Breakwater (Everyday)"; do
    grep -Fxq "$field" "$work/probe"
done
