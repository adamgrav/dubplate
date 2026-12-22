#!/usr/bin/env bash
# Regenerate only the project-owned demo recordings.
set -euo pipefail
cd "$(dirname "$0")/.."
album=${1:-target/samples}
mkdir -p target "$album"
work=$(mktemp -d target/album.XXXXXX)
trap 'rm -rf -- "$work"' EXIT
rustc -O fixtures/synth.rs -o "$work/synth"
rustc -O fixtures/cover.rs -o "$work/cover"
bars=()
quality=2
if [[ ${2:-} == --demo ]]; then
  bars=(4)
  quality=12
fi
"$work/cover" | ffmpeg -v error -nostdin -f rawvideo -pix_fmt rgb24 -s 640x640 -i - \
  -frames:v 1 -q:v "$quality" "$work/cover.jpg"
make_track() {
  "$work/synth" "$1" "${bars[@]}" | ffmpeg -v error -nostdin -f s16le -ar 48000 -ac 2 -i - -i "$work/cover.jpg" \
    -map 0:a -map 1:v -c:v copy -disposition:v attached_pic -metadata:s:v comment="Cover (front)" \
    -metadata artist="North Pier" -metadata album_artist="North Pier" -metadata album="Tidal Studies" \
    -metadata date=2026 -metadata genre=Electronic -metadata track="$2" -metadata disc=1 \
    -metadata title="$3" "${@:5}" "$work/$2.$4"
}
make_track 0 01 "Breakwater" flac
make_track 0 02 "Breakwater (12 kHz)" flac -af "aresample=24000,aresample=48000"
make_track 1 03 "Low Water" m4a -b:a 160k
if [[ ${2:-} == --demo ]]; then
  mv "$work/01.flac" "$work/02.flac" "$work/03.m4a" "$album/"
  exit 0
fi
make_track 2 04 "Buoy Lines" mp3 -b:a 128k
make_track 3 05 "Overfall" flac -af "volume=10dB"
for file in 01.flac 02.flac 03.m4a 04.mp3 05.flac cover.jpg; do
  mv "$work/$file" "$album/$file"
done
