# Keep the media source archive tied to the same inputs as the app.
{ pkgs }:
let
  inherit (pkgs) lib;
  ffmpeg = import ./media-tools.nix { inherit pkgs; };
  packages = with pkgs; [
    ffmpeg
    lame
    mpg123
    libogg
    libvorbis
    libopus
    zlib
  ];
  collect = p: ''
    dest="$root/${p.name}"
    mkdir -p "$dest/source"
    if test -d ${p.src}; then
      cp -R ${p.src}/. "$dest/source/"
    else
      tar -xf ${p.src} --strip-components=1 -C "$dest/source"
    fi
    ${lib.concatMapStringsSep "\n" (file: "cp ${file} \"$dest/${baseNameOf file}\"") (p.patches or [ ])}
    cat > "$dest/postPatch.sh" <<'POSTPATCH'
    ${p.postPatch or ""}
    POSTPATCH
  '';
in
pkgs.runCommand "dubplate-media-sources.tar.gz" { } ''
  root="$PWD/Dubplate-media-sources"
  mkdir -p "$root"
  ${lib.concatMapStringsSep "\n" collect packages}
  cp -R ${pkgs.libopus.models} "$root/opus-models"
  cp ${pkgs.path}/COPYING "$root/Nixpkgs-LICENSE"
  cp ${../LICENSE} "$root/LICENSE"
  ${lib.concatMapStringsSep "\n" (file: "cp ${file} \"$root/${baseNameOf file}\"") [
    ../flake.nix
    ../flake.lock
  ]}
  mkdir -p "$root/nix"
  ${lib.concatMapStringsSep "\n" (file: "cp ${file} \"$root/nix/${baseNameOf file}\"") [
    ./media-flags.nix
    ./media-tools.nix
    ./media-tools-windows.nix
    ./media-notices.nix
    ./media-sources.nix
  ]}
  cat > "$root/BUILD.txt" <<'BUILD'
  On Apple Silicon macOS with Nix flakes enabled, run from this directory
      nix build .#media-tools
  This rebuilds FFmpeg and ffprobe with the locked Nixpkgs inputs. The build
  fetches its own copies of the enclosed sources. See nix/media-tools.nix,
  nix/media-tools-windows.nix and nix/media-flags.nix for
  configure flags and flake.lock for the Nixpkgs revision and codec recipes.
  For the Windows programs, run
      nix build .#media-tools-windows
  This cross-compiles the same FFmpeg and codec sources without mpg123.
  The dubplate-media-tools directory contains upstream FFmpeg without code
  patches. Each source directory is accompanied by its Nix patches and
  postPatch snippet. The snippets run inside Nix builds. The Opus build
  also uses the files in opus-models.
  BUILD
  tar --sort=name --mtime=@1 --owner=0 --group=0 --numeric-owner \
    -czf "$out" Dubplate-media-sources
''
