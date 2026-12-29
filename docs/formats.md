# Formats and verification

## Opening and tagging

Dubplate uses the first audio stream for inspection, listening and conversion.
Files that can be decoded may still be read-only for tags. The Info panel and
save review report format restrictions.

| Container and codec | Tag editing | Limits |
| --- | --- | --- |
| FLAC | Vorbis comments and native picture blocks | A single comment block. Untouched comments retain their order, spelling and repeated values. |
| Ogg Vorbis and Ogg Opus | Vorbis comments and embedded pictures | Single logical stream with supported header pages. Invalid checksums, chains and multiplexed streams stop a write. |
| MP3 | ID3v2.3 and ID3v2.4 | Keeps the version. ID3v2.3 replacements take one value and a four-digit year. Older or flagged layouts and files with only secondary tags are protected. Totals require the corresponding track or disc number. Tempo is a whole number. |
| MPEG-4 AAC and ALAC | iTunes-style metadata | One track, unfragmented container. Track and disc values are numeric, so padding may disappear. One untyped cover role and whole-number tempo. |
| WAV, AIFF, AIFC, ADTS AAC, WavPack, Monkey’s Audio | Read-only | Inspection depends on decoder support. A pure rename or plain copy can retain the complete original byte stream. |

Use the **Fields** tab to see the text fields exposed by the reader. Untouched
metadata such as ReplayGain, embedded cue sheets and private frames stays in the
source format when tagging. Unsupported structures can cause review or verification
to refuse a write. Do not expect every binary frame to appear as editable text.

JPEG and PNG imports are limited to 32 MiB each, with separate decoded-image
limits. Replacing a role replaces every picture of that role on the selection.
Extract any pictures you want to keep first. M4A only accepts a front-cover edit.
See [artwork conversion](artwork.md) for sizing, transparency, quality and
the smaller limit on individual FLAC metadata blocks.

## Choosing an output

For phones and computers, start with **Everyday** (AAC in M4A). If your
player supports Opus, **Efficient** uses a lower target bitrate and can
preserve more custom FLAC fields. To use 96 kbps Opus, select Efficient
then change Quality. **Legacy** uses MP3 V0 for older players. **Lossless**
uses FLAC and **Editing** uses WAV. Check the sample rate and depth when
working with high-resolution originals.

| Format | Output | Settings | Source metadata |
| --- | --- | --- | --- |
| Opus | `.opus` | 96–320 kbps VBR, 48 kHz | Tags and pictures |
| MP3 | `.mp3` | V0, V2 or 128–320 kbps | Tags and pictures |
| AAC | `.m4a` | 96–320 kbps | Tags and one cover |
| Vorbis | `.ogg` | Quality 3–10 | Tags and pictures |
| FLAC | `.flac` | 16 or 24 bit | Tags and pictures |
| ALAC | `.m4a` | 16 or 24 bit | Tags and one cover |
| WAV and AIFF | `.wav`, `.aiff` | Integer PCM, 16, 24 or 32 bit | Audio only |
| AAC in ADTS | `.aac` | 96–320 kbps | Audio only |

Settings are discrete presets. Lossy output accepts mono or stereo. For surround
recordings, the inspector shows the speaker layout when known. A surround
conversion requires a known layout and must preserve speaker assignments. If a preset
cannot represent the layout, try WAV or export a copy.

The estimated audio size excludes covers, tags and container overhead.
Dubplate uses duration and target bitrate for bitrate presets. VBR can
finish larger or smaller. MP3 V0/V2 and Vorbis quality modes have no fixed
target. FLAC and ALAC show the PCM size before compression. The disk space
check uses a separate allowance. Completed rows show actual file sizes.

Automatic rate keeps the input rate when the encoder accepts it. Otherwise
MP3 and AAC use a supported lower rate. Vorbis above 200 kHz uses 176.4
or 192 kHz. Opus always uses 48 kHz. Check the rate and bit depth in the
preview, especially when converting floating-point sources to integer PCM.
Mono Opus accepts up to 256 kbps. When MP3 or AAC cannot carry the
requested bitrate at the source rate, the preview identifies the file.
Select a lower bitrate or choose a supported rate in the queue.

Lossless output cannot recover information discarded by a lossy encoder.
When any selected stream is lossy or unclassified, the entire lossless queue
waits for **Allow for this queue**. Use it when you specifically need a
lossless working file, then click **Convert**. Editing the settings or starting
another queue requires a new review. Presets never retain this permission.

Engine consumers can also call `Plan::wrap_adts` to place raw AAC in a
taggable M4A. The engine verifies both the encoded AAC packets and the
decoded samples after tagging. The desktop encoder presets still request
an encode.

Conversion starts from the edited view of each track. **Tags + artwork** carries
portable descriptive fields and supported pictures. M4A takes the front image
or the first available picture. Other tagged presets accept one picture per role,
and review names a file that has more.
**Tags only** omits pictures. **Audio only** omits all source metadata. An encoder
may add its own identification.

The queue lists skipped fields. FLAC, Opus and Vorbis share a comment format,
so converting between them also carries compatible custom text and repeated
values. Other combinations use a set of portable descriptive fields.
A number stored as `3/12` becomes a separate number and total. MP3 and M4A hold one
text for lyrics, so `UNSYNCEDLYRICS` goes before `LYRICS` when both exist.
Dubplate omits known technical fields such as ReplayGain, R128, channel masks
and cue sheets. Use **Audio only** to keep private tags out of listening copies.
Use **Export copies** to retain the encoded audio and its native metadata.

## Comparing audio

**A/B** keeps both native rates on a shared axis. A 44.1 kHz recording
can represent frequencies up to 22.05 kHz. When paired with a 48 kHz file,
the area above 22.05 kHz is hatched on the first plot. A dark area within
the measured range means little energy at the chosen scale. For example,
[fullband Opus](https://www.rfc-editor.org/rfc/rfc6716#section-2) encodes up
to 20 kHz even at a high bitrate. This bandwidth limit is distinct from
waveform peaks reaching full scale.

For two versions of the same recording, choose **Difference**. Dubplate
decodes both to 32-bit floating point at the higher rate and estimates a
whole-sample offset within 250 ms. A positive delay means B starts later.
If the estimate is uncertain, the files retain their original timestamps.
The plot shows B minus A along A’s timeline. Only overlapping samples in the
visible range count. The files need matching channel counts up to eight, a
known matching layout for surround, and a sample rate up to 192 kHz.

![Difference between the demo track and its 12 kHz low-pass version](screenshots/difference.png)

- **Difference vs A** compares the RMS level of the difference with A.
  More negative values mean a smaller difference. **Level change** compares
  the RMS levels of B and A. Both are undefined when A is silent.
- **Correlation** near +1 can include a gain change. **Residual** is the
  absolute RMS level of the difference. An exact match applies only to
  the compared samples, channels and precision.
- Resampling, level changes and small timing errors can produce strong
  differences. These numbers cannot predict what you can hear. **Match
  loudness** only changes playback volume.

## What happens on disk

1. Review checks source identity, format limits, destination paths, permissions
   and available space. Collisions include duplicate names, case-only changes,
   normalization aliases and rename cycles. New files require unused names.
2. Dubplate stages each result beside its destination. For a tag edit it reopens
   the file, checks tags, pictures and stream properties, and compares a digest of
   the encoded audio packets with the source. A plain copy or rename compares all
   bytes. It rechecks source identity before publication.
3. For conversion, Dubplate checks the output codec, rate, channel count, requested
   depth and decoded duration. For recognized lossless sources with a known depth
   and lossless outputs at the same rate and at least that depth, it also compares
   the decoded 32-bit integer PCM streams. Resampling and bit-depth reduction can
   change samples. A floating-point source that exceeds full scale is refused for
   lossless output, because whole-number samples would clip it.
4. On macOS, direct updates require a writable local APFS volume and an owned, writable,
   single-link file with ordinary permissions. The macOS document tracking flag
   is allowed on its own. Other flags block replacement. Dubplate copies filesystem
   metadata and checks permissions, ownership, creation and modification times,
   and extended attributes. Before the swap it records the bytes that differ from
   the original and checks that they reproduce the original exactly. It swaps in the
   staged version atomically, verifies it and then removes the original. A rename
   needs a second filesystem operation. The journal tracks
   each step.

The [Linux engine](linux-engine.md#updating-originals) supports direct updates
only for eligible FLACs in controlled local ext4 and Btrfs directories.

On macOS, a new staging file can already have its own access entry in
`com.apple.macl`. The system metadata copy can combine that entry with the
original's. In tests on macOS 27.3.1, the APFS exchange kept each access
record with its filename through both save and restore. Dubplate requires
the attribute to remain readable when present on the original and leaves its
contents to macOS. Every other source attribute, including Finder tags and
`com.apple.lastuseddate#PS`, must match byte for byte.

On Windows, Dubplate writes only to local NTFS drives.
Windows cannot exchange two files atomically, so a direct update takes three
renames that never overwrite a file. After a crash between them, Dubplate
finishes or reverses the update at the next launch. The file can be missing from
its folder until then. Other programs cannot write to the original during a save,
and one that keeps the file open stops the save. Hidden, read-only, compressed,
encrypted and cloud files can only be exported. Dubplate keeps dates, ordinary
attributes, access permissions and attached data streams, but a saved file
belongs to the account that saved it. The original is a hidden file beside the
album while a save runs.

Folder scans skip symbolic links and hidden children. Writes to network volumes
are disabled. A mounted share can still involve network access by the OS when read.

## Recovery

- **Unsaved drafts** (⇧⌘S) lists staged changes. A draft stays usable after its drive
  is reconnected or only file attributes change. If a source changes, review the
  draft separately before discarding it. A failed draft write keeps the window
  open so you can retry or export your edits.
- **History & recovery** (⇧⌘H) lists saves and copies, including incomplete
  operations. After cancellation or a crash, check each file before trying again.
  Restore the newest version first when several saves affect the same path.
- **Restore** rebuilds the original from the saved file and the recorded difference,
  compares a digest of every byte and swaps it in. The edits from that save are
  removed. Restoring is unavailable while the file differs from the saved version,
  for example after another program changed its tags.
- The recorded difference is stored with the journals in Dubplate’s application data.
  It contains previous tags and any replaced artwork, but no second copy of the audio.
  **Clean up** removes it and leaves the saved file alone.
- Versions up to 0.2.1 retained the whole original as a hidden file beside the album.
  History can still restore, export or clean up those files.

[Back to Dubplate](../README.md)
