# Tidal Studies

The fictional artist North Pier and this mini-album are part of Dubplate.
The demo recordings come from the deterministic synthesizer in [synth.rs](synth.rs).
[The generator](generate.sh) writes the generated files under `target/samples/`.
Reserve that directory for fixtures, as regeneration replaces those files.

- Breakwater and its filtered counterpart have the same source and nominal 48 kHz sample rate.
- Low Water and Buoy Lines exercise AAC and MP3 playback and tags.
- Overfall is deliberately clipped. Use a low listening volume.

The app bundle uses `generate.sh <output-directory> --demo` to make four-bar
(9.6 second) versions of the first three tracks with more compressed cover art.
The two Breakwater tracks retain the same source for A/B comparison. The bundle
build checks that the album fits within 2 MiB. Development builds use the full
five-track set for tests and benchmarks.

No external recordings, samples, or online lookups are needed.

[The cover generator](cover.rs) draws the album's coastal landscape with seeded
noise, layered silhouettes and a sunset. Each track carries the same embedded
JPEG. Use the original generators for redistribution instead of checking large
derived media into the repository.
