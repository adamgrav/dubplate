# Dubplate

An offline audio workbench for inspecting recordings, editing album metadata
and converting tracks on Apple Silicon Macs. Built with Rust and
[Rune](https://github.com/anomalyco/rune).

See the [roadmap](ROADMAP.md) for planned workflows and acceptance criteria.

## Local development

On an Apple Silicon Mac with macOS 14 or newer and Nix flakes enabled, run
`nix develop -c just run`. The first run fetches build dependencies and
generates the original *Tidal Studies* demo recordings. The initial comparison
renders two versions of Breakwater, one with a 12 kHz low-pass filter.

Use `nix develop` or allow the included `.envrc` in direnv. In that shell,
`just check` checks formatting, runs Clippy and tests, and builds the app.
`just snapshot` renders the demo to `target/dubplate.png`. The development
shell supplies FFmpeg and ffprobe. Regenerate the icon with
`node scripts/icon.cjs` and the test media with `just fixtures`.
