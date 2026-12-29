# Using the Rust engine on Linux

The `dubplate-engine` crate runs headlessly on x86_64 Linux. An application can
read tracks and artwork, analyze audio, preview edits, export edited copies and
convert to new files. It can also update eligible local FLACs and restore
earlier versions. It needs no display, sound device, account or running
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
   and `analysis::analyze` for measurements. Use [`Picture::transform`](artwork.md)
   to prepare a cover once and share its exact encoded bytes across a selection.
2. Stage fields, pictures and filenames with `edit::Patch`. Inspect
   `Patch::preview` and `convert::preview`, including skipped fields. A preview
   authorizes no writes. Rebuild the plan after any change. The edition example
   tries a 600 px JPEG at quality 84 when a front cover exists and verifies
   the embedded bytes after conversion.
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

## Updating originals

Use `save::Mode::Update` only after the user approves replacement. Build a
fresh plan and call `save::run` with a private, persistent journal directory.
Keep the journal and its undo files together. Never open journals from an
untrusted source. Serialize saves, recovery and all other writers to the tree.
File locks are advisory. A program with an open descriptor can ignore them.
In particular, keep the tree out of reach of concurrent network clients.

Direct updates support single-link regular FLAC files on writable local ext4
and Btrfs. The caller must own the file and its source and destination folders.
Use ordinary owner-readable and owner-writable files without execute or special
bits. Group and public write access, directory ACLs and file flags other than
the ordinary ext4 extent flag block updates. Only visible `user.*` file
attributes are supported. A visible file ACL or security label blocks the
operation. Unprivileged processes cannot see every privileged attribute.
Avoid managed trees that rely on hidden metadata.

Dubplate checks owner, group, permissions, modification time and supported
attributes on the replacement. The inode, creation time and change time can
change. Reading can update access time. A save verifies the encoded audio
and reconstructs the original byte for byte from the edited file and its undo
data before discarding the displaced original. The exchange is atomic per file.
A requested rename is a separate no-replace operation on the same filesystem.

After an interruption, enumerate `save::journals` and call `save::Journal::open`
on the relevant journal. Opening can read entire files, finish cleanup and
record the outcome. Run it off the UI thread. Check each record before acting.
Use `restore(index)` when `can_restore()` is true. An occupied old name blocks
restore. On a conflict, keep both versions and the journal. If
`can_extract()` is true, use `extract` with a fresh name to copy the retained
version. Reserve `cleanup` for explicitly discarding an unfinished stage or
giving up recovery data. Compact undo depends on the saved version and cannot
replace a separate backup.
