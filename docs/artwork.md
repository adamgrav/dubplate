# Resize and convert artwork

Open **Art**, choose a picture role, then **Resize & convert…**. **Original**
shows the active track's unmodified picture. Switch back to **Convert** to
resume your settings. Every preview starts from that same source, so moving a
slider repeatedly won't accumulate JPEG loss.

- **Longest edge** starts at 1200 px and never exceeds the source. A 1600 × 1000
  cover becomes 1200 × 750. A 640 × 640 cover stays 640 × 640. Drag near a mark
  to snap to it, click the size, or type an exact value and press Return. With
  a slider focused, use the arrow keys for single steps and Home or End to
  reach its limits.
- To change format alone, move the slider to the original size. For artwork
  larger than the slider's 4096 px limit, choose **Full**.
- **Format** starts at JPEG. New JPEGs start at quality 84. If the original
  JPEG already fits, Dubplate keeps its bytes until you adjust quality or
  reduce its size. PNG hides the quality slider and keeps transparency.
  JPEG uses white behind transparent pixels. A new encode bakes orientation
  into the pixels and can discard metadata such as EXIF and color profiles.

Click the **magnifier** to compare in the center of the window. Drag the divider
between the original on the left and the preview on the right. **2×** enlarges
the center and **Fit** restores the whole image. Display previews are limited
to 1600 px for responsiveness. The dimensions and file size describe the actual
encoded result. Hover over the size for exact bytes per track. Press Escape
to close the split view and keep your settings.

**Apply** stages the exact preview for the selection as one undoable edit.
It replaces **all** pictures of that role with this picture. Other roles stay
intact. Cancel or Escape in the inspector discards the preview. Save edits
explicitly or convert from the draft to make a new audio file. M4A has a
single untyped cover role.
During audio conversion to M4A, Dubplate selects the front or the first
available picture. Check the [format rules](formats.md) before saving.

## Using the engine

Call the synchronous transform on a worker thread. Keep the result with
the reviewed source version until the user applies it. A caller can use
`Picture::thumbnail` to display the result. Clone the picture into each
selected patch to share its encoded bytes.

```rust
use dubplate_engine::art::{Format, Picture, Transform};
use dubplate_engine::edit::Patch;

fn preview(front: &Picture) -> anyhow::Result<Picture> {
    let picture = front.transform(Transform {
        format: Format::Jpeg,
        longest_edge: Some(1200),
        jpeg_quality: Some(84),
    })?;
    let (w, h) = picture.dimensions()?;
    println!("{w} × {h} px · {} bytes", picture.data.len());
    Ok(picture)
}

fn apply(patch: &mut Patch, reviewed: &Picture) {
    patch.art.insert(reviewed.kind, Some(reviewed.clone()));
}
```

`Transform::default()` preserves format, dimensions and bytes. Use `None`
for original size or automatic quality. Automatic quality preserves a fitting
JPEG and uses 92 when encoding is necessary. A numeric quality requests a
fresh JPEG even at original size. The API accepts 32–4096 px and
quality 1–100. The picture keeps its kind and description. The encoded
bytes determine the MIME type. `Picture::resized` remains a shortcut for
an original-format fit. JPEG and PNG inputs and outputs are limited to
32 MiB each. Normal decode limits and container checks still apply. In
particular, a FLAC picture block including its headers must be under 16 MiB.
The [edition example](../engine/examples/edition.rs) stages the edit without
writing the source FLAC and checks the resulting AAC/M4A cover.

## Comparing 600 and 1200 px

Run `cargo run --release --locked -p dubplate-engine --example cover_sizes`
in the development shell. The [comparison](../engine/examples/cover_sizes.rs)
generates three 1800 px square PNGs and tests JPEG qualities 76, 84 and 92.
The table shows the quality 84 trial. Album sizes include 12 copies of the
picture bytes, excluding audio and container overhead.

| Synthetic cover | Edge | Bytes per track | Bytes for 12 tracks | PSNR at 600 px | PSNR at 1200 px |
|---|---:|---:|---:|---:|---:|
| Gradient | 600 | 22,336 | 268,032 | 44.67 dB | 41.17 dB |
| Gradient | 1200 | 65,571 | 786,852 | 51.32 dB | 46.63 dB |
| Linework | 600 | 111,053 | 1,332,636 | 34.10 dB | 26.46 dB |
| Linework | 1200 | 440,002 | 5,280,024 | 41.38 dB | 34.72 dB |
| Grain | 600 | 87,484 | 1,049,808 | 34.09 dB | 25.50 dB |
| Grain | 1200 | 533,818 | 6,405,816 | 44.31 dB | 32.03 dB |

Each PSNR column compares decoded RGB against the master at one display
size, using Lanczos3 for scaling. Higher values mean lower pixel error.
This measures fidelity to these images, including the grain. It cannot
predict personal preference or the size of another cover.

At 1200 px the linework kept more detail, at a cost of about 3.95 MB
extra per 12 tracks. The gradient cost about 0.52 MB extra. Choose 600
for compact files, and check the preview before choosing 1200 for detail.
The [round-trip tests](../engine/tests/artwork.rs) check both JPEG sizes
and PNG in FLAC and AAC/M4A using Dubplate and FFmpeg. In a separate check
on macOS 27.3.1, AVFoundation exposed both JPEG sizes and a 640 px PNG as
M4A artwork. ImageIO decoded all three. AVFoundation reported the FLACs as
playable but returned no artwork through its common metadata API, including
for the unchanged FLAC fixture. Try a sample on the intended player.
