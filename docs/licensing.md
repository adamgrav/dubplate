# Licenses and bundled components

The [MIT license](../LICENSE) covers Dubplate, including its original demo
generators and artwork. Third-party components retain their own licenses.

Run `nix develop -c just bundle` and choose **Help → Licenses & Acknowledgements**
in the app. Finder opens the notices for that build in
`target/Dubplate.app/Contents/Resources/Notices/`.

- `Rust.txt` lists the desktop's runtime dependencies for Apple Silicon, their
  declared licenses and the matching texts. [The collector](../scripts/notices.cjs)
  uses the locked Cargo graph. Where a published crate omits its notice, the
  [upstream copy](../scripts/notices) is keyed by its source revision.
- Rune supplies Inter and IBM Plex Mono. Both font licenses are included
  separately from Rune's MIT license.
- Dubplate invokes FFmpeg and ffprobe as separate programs. The
  [media build](../media-tools.nix) selects local protocols and a limited codec
  set. `FFmpeg-build.txt` records the version and configuration. The bundle
  includes FFmpeg's license files and [upstream notices](../media-notices.nix)
  for Opus, Ogg, Vorbis, LAME, mpg123 and zlib.

## Before distributing a binary

Review the exact build, bundled libraries and notices on every dependency
update. Prepare the corresponding third-party sources, patches and build
instructions for the artifacts being offered. Check the
[FFmpeg distribution checklist](https://ffmpeg.org/legal.html) and the terms
of each linked library. A successful local bundle check verifies the inventory
and executable behavior. It does not complete this distribution review.
