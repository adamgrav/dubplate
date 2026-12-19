# Dubplate · offline first release

The daily test is one album from Finder to a finished folder. Open it without importing a library, check a questionable track, correct the album artist without destroying individual credits, embed the cover, renumber two discs, preview filenames and save. Reopen the result in another player. Track every reason to reach for Kid3 or Spek.

## Architecture and boundaries

- Build the entire desktop UI in Rust with [Rune](https://github.com/anomalyco/rune).
- Keep audio and metadata code independent of Rune. Send typed results and shared pixel buffers to the UI. Give each selection a generation number, cancel obsolete work, and discard stale results. Use one bounded queue for interactive work and a lower priority for folder scans.
- No network services, accounts, telemetry, MusicBrainz, remote artwork or automatic updates. Build dependencies may need fetching. At runtime, accept local files only. A user-mounted network volume needs separate write testing.
- Start on Apple Silicon. Keep the Nix dev shell and the workspace lockfile. Pin Rune to an exact upstream revision. Update separately, rerun interaction and render tests, and measure startup, memory and scrolling before accepting a bump.

## 1 · Replace Spek first

**First increment.** Drop a folder or select files in Rune. Show names immediately, fill in tags and technical metadata asynchronously, and inspect the selected track. Support arrow keys, Open With, cancellation, per-file failures and reopening the last folder. Keep the audio output closed.

**Full inspection.** Replace the 45-second preview with streaming analysis. Generate an overview from overlapping windows covering the entire track, then render detail tiles on demand. Support time and frequency readouts, pan, zoom, channel selection, adjustable FFT size and dB range, linked comparison, and PNG export. Align comparison axes in seconds and Hz even at different sample rates. Show unmeasured regions explicitly. Keep spectral observations separate from provenance claims.

**Acceptance.** A sweep and a short high-frequency burst in the last minute of a long fixture appear in the right place. Verify silence, inverted stereo, clipped audio, 44.1/48/96/192 kHz sources, truncation and cancellation. Compare known files against Spek with matched settings. No audio device opens while browsing or analyzing.

## 2 · Prepare an album without touching originals

- Build a keyboard-driven table with range selection, editable columns, inline validation and track-to-track navigation. Add a resizable inspector with artwork, raw tags and a before/after view.
- Model bulk changes as leave alone, replace or explicitly clear. Preserve mixed values by default. Support album artist, multiple artists, composer, compilation, dates, disc and track totals, sort fields, comments, genres and local front/back artwork. Include paste from a tabular selection, disc-aware numbering, undo/redo and recoverable drafts.
- Evaluate Lofty against a fixture matrix before choosing the writer. Prioritize FLAC/Vorbis comments and MP3 ID3v2.3/2.4, then M4A/AAC/ALAC, Opus and Ogg. Allow inspection when a format cannot yet be rewritten safely. Preserve repeated fields, unknown frames, artwork, ReplayGain, embedded cue sheets and gapless metadata.
- Export new tagged copies first. Avoid lossy metadata conversions when saving tags.

**Acceptance.** Edit album artist on a mixed-artist double album, undo, redo, restart and export. Verify untouched metadata with an independent reader and compare encoded audio payloads before and after. Track format-specific exceptions explicitly.

## 3 · Earn the Save command

- Show a single review of field changes, artwork and file operations. Recheck source identity, free space and permissions before writing. Stage a sibling temporary file, verify audio and metadata, preserve file attributes, flush and replace atomically where supported. Retain recoverable originals with an explicit cleanup action.
- Journal each file in an album operation. Distinguish pending, completed and failed items after a crash. Never imply that a folder of individual replacements is atomic. Stop on changed files. Treat links, read-only media and untested network shares conservatively.
- Add tag-to-filename and filename-to-tag templates, leading zeros, multi-disc directories and preview. Detect collisions, cycles, Unicode normalization and case-only changes before touching files.

**Acceptance.** Inject disk-full, interrupted save, external edit, duplicate name, unsupported field and denied permission failures on disposable copies. Demonstrate recovery after restart. Enable direct saves only for proven format and filesystem combinations.

## 4 · Listening and conversion

Keep silence the default. Open shared output only on Play, follow the system default, and release it on pause, end, failure or quit. Never request microphone access or change system routing. Test Bluetooth disconnect/reconnect, output switching, sleep/wake and simultaneous playback by another app. After interruption, require an explicit resume if output changes unexpectedly.

Add position-linked A/B, optional gain matching and looped selection. Keep the original file and converted output clearly distinct. Add a cancellable FFmpeg copy/convert queue with per-format metadata policy, file collision checks and independent output verification. Never imply lossless encoding restores lost bandwidth.

## 5 · Daily trial and public release

Use disposable copies for user trials. Record which actions still require another app and prioritize those over feature counts. Proposed performance budgets on the development Mac in release mode are a usable window within one second, first visible local folder rows within 250 ms, smooth 60 Hz scrolling through 10,000 rows, and cancellation feedback within 100 ms. Measure cold and warm runs, idle CPU, peak memory for a two-hour track and repeated track changes. Bound cache bytes and worker count. These are targets, not measurements.

Before publishing, choose a license, review dependency and font notices and the exact FFmpeg build and distribution terms, audit history for private paths and media, and include only redistributable fixtures. Add CI, contributor instructions, a supported-format matrix, accessibility checks, offline launch tests and a signed, notarized Mac build that works without Nix. Publish only after an explicit release decision.
