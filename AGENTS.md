# Dubplate

Dubplate is a lightweight, offline desktop application for inspecting,
tagging, organizing and converting audio collections. Prioritize a fast,
responsive interface and efficient workflows for music collectors.

## Project decisions

- Write application code in Rust and build the entire desktop UI with Rune.
- Pin Rune to an explicit upstream revision.
- Keep audio processing and metadata independent of the desktop interface.
- Maintain the Nix development environment and justfile.
- Keep the application usable entirely offline, without accounts, telemetry
  or mandatory library imports.

## Audio and file integrity

- Preserve original media until the user explicitly saves changes.
- Metadata edits must preserve audio content and unrelated metadata.
- Make file operations recoverable and conversions non-destructive.
- Present spectral observations without claiming recording provenance.
- Use original synthetic audio and redistributable fixtures for development
  and testing. Never commit personal media or private metadata.

## Working in this repository

Work autonomously within the requested scope. Local builds, application
launches, fixture generation, testing and debugging are expected. Resolve
issues you encounter and continue without requesting approval at routine
checkpoints.

Choose verification appropriate to the change. Preserve unrelated work.

Keep Mac and Windows in step. Test changes on both and release both together,
as described in the testing guide.

Commit coherent increments using Conventional Commits without seeking
approval for each commit. Treat the entire Git history as public.
Do not push or publish without explicit authorization.

See the [README](README.md) for usage and the [testing guide](docs/testing.md)
for local checks.
