# Testing Dubplate

Run the following commands inside `nix develop` on an Apple Silicon Mac. Tests use
the generated [Tidal Studies album](../fixtures/README.md) and disposable files.
Use a writable local APFS volume for the recovery tests, or NTFS on Windows. Keep `target/samples/` reserved
for the generator. The automated tests do not send sound to an output device.

## Linux engine checks

On x86_64 Linux follow the [engine guide](linux-engine.md). Use a checkout
on writable ext4 or Btrfs. The engine recipes put test files under `target/`
even when the system temporary directory is on tmpfs.

With KVM available to the Nix builder, `just test-engine-vm` compiles the
locked engine tests and runs the binaries with the restricted media tools as
an unprivileged user on fresh ext4 and Btrfs disks. It runs the otherwise
ignored checks for mount boundaries, read-only storage, full disks, ownership,
groups, ACLs and file flags. Recovery tests stop child processes during save
and restore, then reopen the journal and compare the recovered bytes. These
tests simulate process death while the OS keeps running. The VM receives
only the test programs and synthetic
fixtures as project inputs. It does not mount a host media directory.

## Pick a check

| Command | What it exercises |
| --- | --- |
| `just check` | Formatting, Clippy, unit and integration tests, engine properties, Rune interactions and the debug build |
| `just test-ui` | Desktop interactions, including actual background jobs and filesystem operations |
| `just simulate-regressions` | Two identical replays of each saved failure sequence |
| `just simulate` | Ten trials per model using seed 41, with 24 actions per trial |
| `just simulate-deep` | One hundred trials per seed and model, seeds 41 through 45 |
| `just ui-gallery` | Rune renders and element trees in compact light and wide dark windows |
| `just check-kid3` | An independent reader for the mixed-artist, two-disc export. Set `KID3_CLI` if `kid3-cli` is outside PATH. |
| `just bundle` | Relocation, ad hoc signing, dependency and protocol checks, then an isolated smoke test using only bundled helpers |
| `just package` | Bundle, extract and test the local ad hoc build, then write the DMG, ZIP, media sources and SHA256SUMS to `target/dist/<version>/` |
| `just check-bundle` | Bundle verification and a second run of the Rust tests using the packaged codecs |
| `just publish` | Push and publish the notarized release, then compare the public downloads. `--dry-run` only checks it. |
| `just windows-remote <test, build or check>` | Test, build or check the Windows app on a PC over SSH |
| `just windows <folder>` | Package programs built on Windows as an update ZIP and installer in `target/windows/<version>/` |

Open `target/ui-gallery/index.html` to inspect the captures. Split, inline,
spectrum, table and A/B views cover both themes at both sizes. The overlay marks
the reserved macOS window controls. The script checks clearance, dimensions,
control bounds and accessible names. Pixel samples check that sidebar grain
stays out of the search box, tags, inline editor, batch inputs and presets.
The script also checks rendered frames during sidebar changes for artwork
leaking into the batch editor. The desktop tests
run Rune’s audit for contrast, target sizes, names and roles across the same
scenes. Accessibility actions select and sort tracks, seek and adjust volume.
Expand **Compare with previous** on changed views to see the last capture and
the difference image. Black pixels are unchanged.
A failed render leaves the previous gallery in place. Check clipping and keyboard
focus manually. A tree with labels cannot establish VoiceOver usability.

## Reproduce an interaction

[Tear](https://github.com/anomalyco/tear) drives the same Rune controls as the
desktop tests. Its host and property library are development dependencies. The
runner builds the CLI from the locked checkout into `target/tear-cli/`.
No global installation is needed.

| Model | Checks |
| --- | --- |
| `selection` | Filtering, sort order, range anchors and active rows |
| `edits` | Mixed album credits, clearing, repeated values and undo |
| `drafts` | Delayed autosaves, lock conflicts, rapid Quit, retry and restart |
| `inline` | Consecutive title edits, switching views and a damaged next track |
| `batch` | Delayed previews, two-disc numbering and filename changes |
| `timeline` | Unequal A/B durations, zoom, seeking, loops and silent transport |
| `covers` | Image jobs completing after selection and page changes |
| `browser` | Expanding, collapsing and hiding files during pending listings and edits |
| `scan` | Partial reads, reloads, cancellation and stale replies |
| `conversion` | Preset changes, destination checks and stopping queued work |
| `recovery` | Real temporary saves, renames, restore conflicts and cleanup |

The host uses a private home and temporary directory. Controlled worker delivery
makes ordering reproducible. The regular tests cover the concurrent workers,
real codec processes and silent output callback separately.

```sh
just simulate batch --seeds 7..9 --runs 20 --max-steps 50
just simulate timeline --runs 2 --record
```

On failure, run the printed `just simulate-replay` command with its model and
`tpbt1_` token. To record a replay, run
`just simulate MODEL --replay TOKEN --record` with the same values. Open the
printed recording directory’s `index.html`. The most recent JSON result for
each model is under `target/simulate-MODEL.json` and is replaced on the next run.

For a new regression, save the minimized token and expected ordered actions in
[regressions.json](../desktop/src/simulate/regressions.json). Fix the invariant,
then run both replay and fresh trials. The runner rejects stale tokens, masked
failures, different action sequences and incomplete runs.

Engine properties use a separate replay format. To extend the normal run, use

```sh
PBT_SEED=125902 PBT_MAX_RUNS=2000 cargo test --locked -p dubplate-engine --test properties
```

For a single property, pass its printed `tpbt2_` token as `PBT_REPLAY` and
select the test by name with `-- --exact`. Keep generated failure caches and
recordings out of Git.

## Profile a release build

- `just bench` measures first rows and full discovery for 10,000 tiny mono WAVs,
  480 headless scroll steps, selection and cancellation latency, and sampled
  process memory during repeated A/B zooms. It also measures select-all, title
  sorting, filtering and scrolling on 10,000 tagged rows in memory, typing and
  undo on 1,000 selected tracks without disk persistence, then converts two
  synthetic FLACs to AAC and Opus with the usual output verification. Headless
  frame timings exclude GPU presentation.
- `just bench-window` opens a temporary window, reports first presentation,
  idle process CPU time and resident memory, scrolls 10,000 synthetic rows and
  closes itself. Compare externally timed 60 Hz updates with continuous scrolling
  on Rune’s frame clock. Keep the window visible and use the same display.
  A locked display can skip drawing entirely. Discard runs with no presentations.
- `just bench-long` generates a two-hour FLAC under `target/bench/` and measures
  the analyzer and rasterizer with `/usr/bin/time -l`. Its peak resident size
  excludes the rest of the desktop and the decoder process.

For an independent spectrum check, compare `01.flac` and `02.flac` with Spek
using the left channel, a 2048-point Hann window and linear frequency.
Look above 12 kHz in both tracks. For a numerical comparison the
[profile example](../engine/examples/profile.rs) accepts an optional second
argument containing 1600 time columns of 1024 little-endian float32 dB levels.
It reports relative band maxima and dominant-bin offsets because the window
normalization and time aggregation can differ.

## Manual release checks

1. Launch the bundle from outside the checkout on a Mac without Nix. Try Finder
   **Open With**, file and folder drops, a narrow window, full screen, both
   appearances and VoiceOver. Confirm the three window controls remain clear.
2. On disposable album copies, mix credits across two discs, change a cover,
   restart, rename, export and reopen in a second reader. Interrupt a save.
   Check that no hidden `.dubplate-*` file remains, then undo the saves in History.
3. At a comfortable volume, play a quiet fixture alongside another app. Switch
   outputs, disconnect and reconnect Bluetooth, then try sleep and wake.
   Check for a clear stop and an explicit resume after an interruption. Verify
   the app releases output on pause and quit, and leaves system settings alone.

## macOS direct saves with Finder metadata

Use a disposable copy of a generated FLAC in a new local Music subfolder.
Add a Finder tag and open the copy from Finder with the test bundle. Check
`ls -l@` for `com.apple.macl` and `com.apple.lastuseddate#PS` before editing.
The system can assign the staged file a separate access entry in this context.
A command-line test in a temporary directory may copy the attribute unchanged.

Change Album, choose **Save → Update originals**, then quit and reopen the
folder. Verify the new Album, unchanged audio, Finder tag, permissions and
dates, and that no hidden file remains. In **History & recovery**, restore the
original. Compare it with the pre-save bytes and check the restored attributes.
Keep access records out of fixtures.

[Back to Dubplate](../README.md)

## Windows packages

The media tools and packages are built on the Mac. The programs are built on a
64-bit Windows PC with Rust, the Visual Studio C++ tools and OpenSSH. Set
`DUBPLATE_WINDOWS_HOST` to its SSH host. The default is `windows-pc`.

```sh
nix develop -c just windows-remote test
nix develop -c just windows-remote build
nix develop -c just windows-remote check
```

- **test** copies the working tree, then runs Clippy and all tests on the PC. Run it after
  changing saving, updates, file handling or the interface, not only before a release.
- **build** needs a clean checkout. It builds the committed source on the PC and packages it
  in `target/windows/<version>/`.
- **check** runs the packaged app’s self-check and updates a disposable copy, including a
  broken update that has to roll back. Sign in to the PC with the SSH account first,
  because the updated app has to open a window.

The scripts work in `dubplate-dev` in that account’s folder, at low priority with eight
build jobs. They leave an installed Dubplate alone.

Without SSH, run `scripts\windows\build.ps1` on the PC and copy `dubplate-desktop.exe` and
`dubplate-setup.exe` from `target\packaged` to a folder on the Mac. Then run
`nix develop -c just windows <folder>`. Packaging rejects programs that need a separate
C++ runtime or contain local folder names. For tests, set `DUBPLATE_FFMPEG` to the
`Helpers` folder of the package and keep the generated demo album in `target\samples`.

To test an update by hand, sign in to the desktop, build the tests with
`cargo test -p dubplate-desktop --no-run` and pass the reported program.

```powershell
scripts\windows\check-update.ps1 -Tests <test program> -Archive <Windows ZIP>
scripts\windows\check-update.ps1 -Tests <test program> -Archive <Windows ZIP> -Fails
```

The second command stops the new app from starting and checks that the previous copy
returns. Before a release, also run the installer, open the app from the Start menu
and remove it in Windows Settings.

## Notarized releases

Use a Mac with full Xcode selected, a valid Developer ID Application identity
in the login keychain and a [notarytool Keychain profile](https://developer.apple.com/documentation/technotes/tn3147-migrating-to-the-latest-notarization-tool).
The default profile is `apple-notary`. Set `DUBPLATE_NOTARY_PROFILE` to use
another. With multiple identities, set `DUBPLATE_SIGNING_IDENTITY` to the
40-character fingerprint from `security find-identity -v -p codesigning`.
Keep the private key and password in Keychain.

For each stable release, bump the desktop, engine, setup and update signer versions
together, refresh Cargo.lock and increment `CFBundleVersion` in
`scripts/Info.plist`. The build number is the update sequence. Never reuse
a published sequence for different bytes.

The update signer uses the **Dubplate Update Signing** generic password in
Keychain. Its account matches the public key in `desktop/update.pub`.
Keep an encrypted backup of this item separate from the Developer ID identity.
Restore the same item on a new release machine. Changing the public key
requires a migration for existing installations. Local builds and tests
need no release credentials.

Release both platforms together. Run `just windows-remote test`, `build` and `check` on
the release commit first. The release includes the Windows packages, and one signed manifest
lists both platforms. Packaging stops if the Windows programs are missing or come from
different source. `DUBPLATE_MACOS_ONLY=1` skips Windows for an urgent Mac fix. Windows
copies then report an error when they check for updates, so follow with a full release.

Run `nix develop -c just notarize` from the intended release checkout.
This signs a separate copy with hardened runtime and secure timestamps,
notarizes and staples the app, then builds, signs and notarizes the disk
image. Allow up to 30 minutes per submission. It never publishes
to GitHub. If waiting times out, run the printed `just notarize-resume`
command inside the development shell. Keep the corresponding
`target/notary.*` directory intact until verification finishes.

Use only the DMG, ZIP, Windows ZIP and installer, media sources, `latest.json` and `SHA256SUMS` from
`target/notarized/<version>/` after the command succeeds. The ZIP is rebuilt
after stapling. The extracted app must pass signature, ticket, Gatekeeper,
distribution and isolated media checks. The ZIP in the submission directory
predates stapling. The files in `target/dist/` are for local testing.

The packaging check mounts the DMG read-only and compares its app with
the extracted ZIP. It also checks the Applications link, background and
Finder layout. Open the final DMG in Finder to inspect the text, icon
positions and footer with the path and status bars visible. Eject it
before testing the upgrade.

With the previous release ZIP in its own version directory, exercise the
signed manifest, staging, swap, rollback and relaunch on temporary
copies. The test briefly opens and closes an isolated app on the desktop.
Set the previous version to match the package being tested.

```sh
nix develop -c just check-update 0.1.2
```

Write the release notes in `target/release-<version>.md`, then publish from `main`
with the GitHub CLI signed in.

```sh
nix develop -c just publish --dry-run
nix develop -c just publish
```

The first command only checks that the files, notes, versions and commits belong together.
The second pushes `main`, attaches all files to a draft tagged `v<version>`, makes it
public and compares the public downloads. If it stops halfway, run it again.

Keep the ZIP filenames unchanged. The app reads
`releases/latest/download/latest.json` and checks the Ed25519 signature
and ZIP digest before trusting a replacement. A separate opt-in check,
`cargo test --locked -p dubplate-desktop public_download_redirects -- --ignored`,
fetches only the current public release checksums through Rune.
