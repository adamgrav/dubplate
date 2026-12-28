# Using the Rust engine on Linux

The `dubplate-engine` crate runs headlessly on x86_64 Linux. An application can
read tracks and artwork, analyze audio, preview edits, export edited copies and
convert to new files. It needs no display, sound device, account or running
service. The Rune desktop app remains a Mac and Windows application.

## Try it

Use a checkout on writable ext4 or Btrfs. From its root, run

```sh
nix develop
just check-engine
just check-engine-tools
just check-engine-consumer
```

The first command inside the shell builds and tests the engine with the locked
workspace and generates the synthetic album using full FFmpeg. The second runs
the tests with the restricted runtime tools. The third builds the
[edition example](../engine/examples/edition.rs) offline in a separate Cargo
workspace, checks its normal dependency tree, runs it and compares the original
with the fixture. The workspace lockfile also covers desktop and development
dependencies, which Cargo may fetch on first use.

To try the same example by hand with a fresh private output directory, run

```sh
out=$(mktemp -d "$PWD/target/edition.XXXXXXXX")
DUBPLATE_FFMPEG="$PWD/target/media-tools/bin" \
  cargo run --locked -p dubplate-engine --example edition -- \
  "$PWD/target/samples/01.flac" "$out"
```

## Embedding

Add `dubplate-engine = { path = "../dubplate/engine" }` under the caller’s
`[dependencies]`, adjusting the path to the checkout. The example uses
`anyhow = "1"` for its own errors. Keep the two workspaces separate.

Build `nix build .#media-tools` and set `DUBPLATE_FFMPEG` to the absolute path
of `result/bin` before starting the process. This variable names the directory
containing both `ffmpeg` and `ffprobe`. Keep the Nix closure available. The
tools use the pinned FFmpeg source and the shared [codec list](../nix/media-flags.nix).
Only file and pipe protocols are enabled. PNG plot export also uses a font.
The Linux shell sets `DUBPLATE_PLOT_FONT` to DejaVu Sans. Set it to a readable
TrueType font in a minimal runtime.

1. Give `media::read` an absolute path to a stable, regular input. Keep the
   returned track and its file stamp together. Use `art::embedded` for artwork
   and `analysis::analyze` for measurements.
2. Stage fields, pictures and filenames with `edit::Patch`. Inspect
   `Patch::preview` and `convert::preview`, including skipped fields. A preview
   authorizes no writes. Rebuild the plan after any change.
3. For an edited copy, build a `save::Plan` with `Mode::Copies` and pass a
   private, persistent journal directory to `save::run`. Check the returned
   report for an error and the list of completed tracks. Reopen the journal
   to inspect interrupted stages before requesting cleanup.
4. For conversion, build a `convert::Plan` and pass each of its tasks unchanged
   to `convert::convert_verified` with a progress callback and a `tools::Cancel`
   token. Keep the returned stamp with the output path. The default is AAC in
   M4A at a target of 256 kbps with tags and artwork. Set `quality` to `192`
   for the smaller preset. Actual bitrate varies with content. Each output is
   decoded in full before publication. Lossless conversions also compare
   decoded samples when rate and precision permit.

## Storage contract

Use dedicated, caller-controlled local directories for output, staging and
journals. Linux checks the active mount using `statx` mount IDs, procfs and
mount flags. The supported writable filesystems are ext4 and Btrfs. A network
share, overlay, tmpfs, read-only mount or unidentified filesystem is refused.
Use the local filesystem directly. A file read successfully from another
volume does not establish that it is safe to write there.

The chosen root is resolved at review. Derived paths cannot cross into a
different mount or subvolume or traverse a symlink. The engine rechecks
directory and file identities, checks for equivalent case and Unicode names,
and publishes each new audio file with a no-replace rename. Only the exact
destination name has an atomic exclusion guarantee. Serialize other writers
in these directories, including changes to their parents and mounts.

A batch can finish some tracks before cancellation or failure. For all-or-none
visibility, give each batch a fresh private directory and expose it only
after checking every result. The caller owns job persistence, source selection,
quotas and the lifetime of those directories. A killed conversion can leave
a hidden temporary file there. Retire a private batch only once its workers
have stopped. Never remove hidden files by name from an unrelated directory.
