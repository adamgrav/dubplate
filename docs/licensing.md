# Licenses and bundled components

The [MIT license](../LICENSE) covers Dubplate, including its original demo
generators and artwork. Third-party components retain their own licenses.

Run `nix develop -c just bundle` and choose **Help → Licenses & Acknowledgements**
in the app. Finder opens the notices for that build in
`target/Dubplate.app/Contents/Resources/Notices/`.

- `Rust.txt` lists the runtime dependencies of the desktop on each platform, their
  declared licenses and the matching texts. [The collector](../scripts/notices.cjs)
  uses the locked Cargo graph. Where a published crate omits its notice, the
  [upstream copy](../scripts/notices) is keyed by its source revision.
- The engine's loudness meter is adapted from ebur128. Its MIT notice is included.
- Rune supplies Inter and IBM Plex Mono. Both font licenses are included
  separately from Rune's MIT license.
- Dubplate invokes FFmpeg and ffprobe as separate programs. The
  [media build](../nix/media-tools.nix) selects local protocols and a limited codec
  set. `FFmpeg-build.txt` records the version and configuration. The bundle
  includes FFmpeg's license files and [upstream notices](../nix/media-notices.nix)
  for Opus, Ogg, Vorbis, LAME, mpg123 and zlib.
- The Windows app keeps the same notices in its `Notices` folder. Choose **Licenses &
  Acknowledgements** in the toolbar settings menu. Its [media build](../nix/media-tools-windows.nix)
  shares the codec list, links the libraries into each program and leaves out mpg123.

## Before distributing a binary

Run [the notarized build](testing.md#notarized-releases) to generate the DMG, app ZIP, Windows downloads, the matching
[media source archive](../nix/media-sources.nix), signed update manifest
and SHA256SUMS together. The
archive includes the upstream sources, patches, build instructions and the
locked Nix configuration for the media tools. Keep these downloads together
on the same release.

Review the linked libraries and notices on each dependency update. Check
the [FFmpeg distribution checklist](https://ffmpeg.org/legal.html) and the
terms of each linked library. The bundle checks verify the inventory and
executable behavior. They do not complete this distribution review.
