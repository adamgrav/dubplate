#!/bin/bash
set -euo pipefail
mkdir -p target samples
rustc -O fixtures/synth.rs -o target/synth
make_track(){
 target/synth "$1" | ffmpeg -y -v error -f s16le -ar 48000 -ac 2 -i - -metadata artist="North Pier" -metadata album="Tidal Studies" -metadata date=2026 -metadata genre=Electronic -metadata track="$2" -metadata title="$3" "${@:5}" "samples/$2.$4"
}
make_track 0 01 "Breakwater" flac
make_track 0 02 "Breakwater (12 kHz)" flac -af "aresample=24000,aresample=48000"
make_track 1 03 "Low Water" m4a -b:a 160k
make_track 2 04 "Buoy Lines" mp3 -b:a 128k
make_track 3 05 "Overfall" flac -af "volume=10dB"
