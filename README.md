# Dubplate

Inspect a recording, edit an album and make listening copies in one offline app
for Mac and Windows. Dubplate opens files directly from their folders. Browsing and
analysis are silent. Your music stays on your computer. No account, library import or telemetry is involved.
Update checks are optional and off by default.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/screenshots/album-dark.png">
  <img alt="Tidal Studies with the file tree, tag editor, waveform and spectrogram" src="docs/screenshots/album.png">
</picture>

**Apple Silicon · macOS 14+ · Windows 11 on x64 · [Install](#install)**

[Edit tags](#prepare-an-album) · [Compare recordings](#try-a-track) · [Convert audio](#convert-audio) · [Supported formats](docs/formats.md)

## Install

On an Apple Silicon Mac running macOS 14 or later, download the **macOS-arm64.dmg**
from the [latest release](https://github.com/adamgrav/dubplate/releases/latest).
Open the disk image, drag **Dubplate** to Applications and eject the disk image.
The ZIP contains the same app and is also used for in-app updates.

To verify a download, compare its checksum with the matching entry in
`SHA256SUMS` from the same release. For example, run this in the download folder.

```sh
shasum -a 256 Dubplate-*-macOS-arm64.dmg
```

The app includes [FFmpeg](https://ffmpeg.org/)
and ffprobe under LGPL 2.1 or later, plus **Tidal Studies**, an original synthetic demo album.
The matching media sources are attached to the same release.

For a Developer ID signed and notarized build, choose version 0.1.1 or later.
The original 0.1.0 release and local development builds use ad hoc signatures.
If macOS reports a problem, check the version and checksum before opening the app.

### Windows

On a 64-bit Intel or AMD PC, download **Windows-x64-Setup.exe** from the
[latest release](https://github.com/adamgrav/dubplate/releases/latest) and open it. It installs
Dubplate for your account, adds it to the Start menu and opens it. You don’t need
to be an administrator.

The Windows programs carry no publisher signature, so Windows may say that it
protected your PC. Compare the checksum with `SHA256SUMS`, then choose
**More info → Run anyway**. Smart App Control can block unsigned apps completely.

```powershell
Get-FileHash Dubplate-*-Windows-x64-Setup.exe
```

Remove Dubplate in **Settings → Apps → Installed apps**. Drafts and saving history stay
in `%LOCALAPPDATA%\Dubplate`. The Windows ZIP is for in-app updates. A copy that you unpack
from it yourself can check for updates but can’t install them.

This guide shows Mac shortcuts. On Windows, press **Ctrl** for **⌘**, **Shift** for **⇧**
and **Enter** for **Return**.

### Software updates

Install the latest version manually if you’re upgrading from 0.1.0 or 0.1.1. From 0.1.2,
choose **Dubplate → Check for Updates…** to check GitHub for a stable release.
On Windows, choose **Check for Updates…** in the toolbar settings menu.
A message at the bottom right shows the result. Choose **Download** to prepare a
verified copy, then **Restart** when you’re ready. Restarting stops playback and
waits for file jobs. If you close the message, the status bar still shows the update.
If the app can’t replace itself, use the manual installation steps above.

The toolbar settings menu also has **Check for updates daily** and **Download
updates automatically**. An update found this way only shows in the status bar.
Dubplate only restarts when you ask. You can keep both options off and use the
app entirely offline.

### Build from source

Install the Apple command line tools and Nix with flakes enabled. From the
repository root, run

```sh
nix develop -c just bundle
open target/Dubplate.app
```

The first build fetches dependencies. The finished app runs without Nix.

Dubplate follows the system appearance. In **View options** at the top right,
choose [Light](docs/screenshots/album.png) or [Dark](docs/screenshots/album-dark.png) to override it.

## Open your music

Drop audio files or a folder onto the start screen, press **⌘O**, or pick a
favorite or recent folder. To resume where you left off, enable **Reopen last
folder at launch** in **View options**. The demo only opens when you choose it.

## Try a track

1. Choose **Try demo album** or press **⇧⌘D**, select **Breakwater**, then press **⌘B** and **⌘2**.
   A stays pinned while the selection drives B. Compare the energy above 12 kHz.
   Paired readings run from A to B. Gray hatching marks time or frequencies
   outside a track’s measured range. Choose **Difference** to see where the
   decoded signals differ, then **Show A/B** to go back. A cutoff alone cannot
   establish a recording’s source or encoding history.
2. Drag on either plot to zoom both. Use **⇧←** and **⇧→** to pan, **⌘0** to fit
   and **⇧⌘E** to export a labeled PNG. Use **FFT** for detail and channel.
   The menu beside it sets the frequency range, dB scale and palette. It shows
   the palette name or **Scale** when space is tight. The default **Breakwater**
   and purple **Classic** palettes use the same calibration in both themes and
   in exported PNGs.
3. Press **Space** to listen. Click the waveform to seek, drag to loop and press
   **⌘\\** to switch sources. **Match loudness**
   lowers the louder side for playback only. Orange waveform bars mark full-scale
   peaks. These can occur without audible distortion.
   **←** and **→** seek five seconds. **⌘←** restarts or, within the first
   three seconds, goes back one track. **⌘→** advances in visible table order.
4. Press **⌘1** to return to the split view. **⌘/** opens the offline shortcut guide.

![Breakwater and its 12 kHz low-pass version in a linked comparison](docs/screenshots/compare.png)

## Prepare an album

![The file tree, spectrogram and tag inspector with date field suggestions](docs/screenshots/fields.png)

Start with a disposable copy. Drop a folder or press **⌘O**. Enable subfolders in
Settings if needed. **⌘F** filters the table, **⌘A** selects the visible rows
and **⌘R** rereads the files. **⇧⌘O** reopens the most recent folder.

In **Files**, a disclosure arrow lists the contents without opening tracks.
Click a folder name to load it or an audio filename to select that track.
Within the open album, **⌘-click** toggles a track. **Shift-click** selects
a range in the order shown in the tree or table where you clicked. Tracks
hidden by the table filter stay out of the range. Choosing a hidden track
in the tree clears the filter.
**⌘↑** shows neighboring folders while keeping the table intact. Use the
star to save a favorite. The folder stack toggles **Show folders only**.
Click the album title for a larger cover or the artwork to edit it.

- Set **Album artist** on the selection. Untouched mixed values retain individual
  credits. Use the × beside a field to clear it across the selection. Separate
  multiple artists, composers or genres with a semicolon and a space.
- **Fields** suggests common names as you type. Use ↓ and Return to choose
  one, or type a custom name and press Return. **Replace** changes an
  existing value across the selection. Dates and numbers use the rules of
  the selected tag formats.
- Double-click a cell or press **F2** to edit. Return advances to the next row.
  **⌘C** and **⌘V** use visible editable columns in table order. In tabular
  paste, an empty cell keeps its value and a single dash clears it.
- Drop one JPEG or PNG to stage a front cover. In **Art**, choose the cover role
  first to replace a back cover or booklet. Review the selection before applying.
- Choose **Resize & convert…** to preview a JPEG or PNG. The longest edge starts
  at 1200 px or the original size, whichever is smaller. Click the magnifier
  to compare the original and preview with a draggable divider. **Apply** stages
  the reviewed picture for the selected tracks as one undoable edit.
  [Artwork controls and cover sizes](docs/artwork.md).
- Use **⌘J** to number each disc in table order. Enable **Set total** to write
  the final number per disc or specify a count. Preview a rename such as
  `Disc {disc:01}/{track:02} - {title}`. The extension is automatic. **From name**
  reads the same pattern from existing paths. Apply stages one undoable change.
- **⌘Z** and **⇧⌘Z** undo and redo edits. **⇧⌘S** shows drafts across folders.

## Save and recover

**⌘S** opens review. Identical changes are grouped. Use **Show individual files**
to check each track. Verify the files, fields, artwork and names before confirming.
**Export copies** leaves originals and drafts in place. The demo only allows copies.
On eligible files on local APFS or NTFS drives, **Update originals** replaces one verified file at
a time and leaves no copy beside it. An album can finish partially.

Open **History & recovery** with **⇧⌘H** to inspect each result or undo a save.
Dubplate stores only what each save changed, such as the previous tags and artwork,
with its own data. Undo needs the saved file unchanged, so undo later saves first.
Versions up to 0.2.1 kept each original as a hidden `.dubplate-*` file. Use
**Clean up** in History to remove those. Keep a separate backup.

## Convert audio

![Five conversion presets with estimated audio sizes for the demo album](docs/screenshots/convert.png)

**⌘E** opens conversion. Choose a starting point or adjust the individual
controls. **Everyday** starts with 256 kbps AAC in M4A. **Efficient** uses
160 kbps VBR Opus for smaller listening copies. Compare estimated audio
sizes on the cards. **Legacy** and **Lossless** show *Varies* because the
compressed size depends on the music. Opus runs at 48 kHz and encodes up
to 20 kHz. Keep FLAC at the original rate and depth for a lossless collection.
Check the estimated audio size, omitted fields and destination before starting.

**My presets** saves the format, quality, sample rate, metadata policy and
filename pattern together. Choose **Use current settings as default** to
start new conversions with that combination, or **Remember last settings**
to follow your latest choices. A preset never picks a destination or starts
a conversion. To remove one, load it and reopen **My presets**.

Browse while the queue runs. **Convert** starts a fresh setup when idle.
**Last results** rechecks the previous batch in this session. Choose **Reconvert**
to use its original source and reviewed edits. Existing names stay protected.
**A/B** opens a temporary comparison. Press **Esc** to return to the same album,
selection and scroll position.

See [formats and verification](docs/formats.md) for supported tags, output
presets and [how to read Difference](docs/formats.md#comparing-audio).
Preferences, recent paths, draft metadata, staged artwork and operation
history live in `~/Library/Application Support/Dubplate/`.

## Develop and contribute

Enter `nix develop` or use the included `.envrc` with direnv. Run `just run`
for a development window, `just check` for the workspace and `just simulate`
for randomized interaction tests. The [testing guide](docs/testing.md) covers
replay, visual checks, independent verification and profiling.

The [Rust engine](engine/src) owns media, edits and file operations. It can
also run [headlessly on x86_64 Linux](docs/linux-engine.md). The
[desktop](desktop/src) uses [Rune](https://github.com/anomalyco/rune) throughout.
Keep slow work off the UI thread, test changes with generated material, and
include a focused regression test with a fix. Use Conventional Commits. Reproduce
reports with synthetic files before sharing traces or screenshots.

## License

Dubplate is available under the [MIT license](LICENSE). See
[licenses and bundled components](docs/licensing.md) for third-party notices.
