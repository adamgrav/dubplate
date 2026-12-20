# Roadmap

The daily test is one album from Finder to a finished folder. Inspect a track,
correct the album artist without losing individual credits, replace a cover,
renumber two discs, preview filenames and save. Reopen the result in another
player. Prioritize reasons to reach for another app over additional features.

## Offline preview

| Workflow | Available now | Next check |
| --- | --- | --- |
| Browsing | Lazy file tree, folder-only view, favorites, recents and table filtering | Check large removable drives and paths with limited access. |
| Inspection | Whole-track analysis, linked A/B, aligned difference, zoom, channel selection and PNG export | Check unusual sample rates and longer recordings against independent readers. |
| Editing | Table and inspector edits, multiple values, artwork, batch tools, undo and local drafts | Exercise different tagging conventions on disposable album copies. Extend the [format matrix](docs/formats.md) only after preservation tests. |
| Saving | Verified copies, guarded APFS updates and journaled recovery | Trial interrupted multi-disc operations and external edits on additional volumes. Keep network writes disabled. |
| Conversion | Nine output formats, guided and saved presets, size estimates and temporary A/B with the original | Compare encoder delay, channel layouts and metadata in other players. |
| Listening | Explicit Play, seeking, loops, level matching and position-linked A/B | Verify device changes, simultaneous playback, Bluetooth disconnect and sleep on hardware. |
| Accessibility | Keyboard shortcuts, labeled controls, theme support and window clearance tests | Walk through a full album with VoiceOver and keyboard alone. |

## Development targets

Keep the desktop entirely in Rune and the Rust engine independent of the UI.
Use bounded workers and caches. Keep browsing and analysis silent. No accounts,
telemetry, online metadata lookup or automatic updates.

On Apple Silicon, target a usable window within one second, first local folder
rows within 250 ms, 60 Hz scrolling through 10,000 rows and cancellation feedback
within 100 ms. Use the [testing guide](docs/testing.md) to compare launch, idle
CPU, memory during repeated selections and a two-hour analysis. When advancing
a pinned Rune revision, replay saved interactions and inspect the gallery.

## Before public distribution

- Complete the manual checks on a Mac without Nix. Verify a fresh install and
  an upgrade with existing preferences, drafts and retained originals.
- Review the [binary distribution requirements](docs/licensing.md#before-distributing-a-binary)
  and prepare the matching third-party sources for each build.
- Review Git history and generated artifacts for private data. Ship only
  synthetic demo material and verify CI on the intended runner.
- Set a release bundle identifier, sign with Developer ID, notarize and test
  the downloaded artifact. Publication requires an explicit release decision.
