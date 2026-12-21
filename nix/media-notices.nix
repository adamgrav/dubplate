# Extract the upstream notices from the same Nixpkgs revision as the bundled
# dynamic libraries. A renamed or removed file should fail the package build.
{ pkgs }:
let
  inherit (pkgs)
    lib
    libopus
    lame
    mpg123
    libogg
    libvorbis
    zlib
    ;
  extract =
    package: files:
    lib.concatMapStringsSep "\n" (file: ''
      tar -xOf ${package.src} ${package.name}/${file} > "$out/${package.name}-${baseNameOf file}.txt"
    '') files;
in
pkgs.runCommand "dubplate-media-notices" { } ''
  mkdir -p "$out"
  cp ${libopus.src}/COPYING "$out/${libopus.name}-COPYING.txt"
  cp ${libopus.src}/LICENSE_PLEASE_READ.txt "$out/${libopus.name}-LICENSE.txt"
  ${extract libogg [ "COPYING" ]}
  ${extract libvorbis [ "COPYING" ]}
  ${extract lame [
    "COPYING"
    "LICENSE"
  ]}
  ${extract mpg123 [
    "COPYING"
    "doc/LICENSE"
    "doc/PATENTS"
  ]}
  ${extract zlib [ "LICENSE" ]}
  for notice in "$out"/*; do test -s "$notice"; done
''
