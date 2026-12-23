# Extract the upstream notices from the same Nixpkgs revision as the bundled
# dynamic libraries. A renamed or removed file should fail the package build.
{
  pkgs,
  windows ? false,
}:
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
  mingw = pkgs.pkgsCross.mingw-ucrt-x86_64.windows.mingw_w64;
  extract =
    package: files:
    lib.concatMapStringsSep "\n" (file: ''
      tar -xOf ${package.src} ${package.name}/${file} > "$out/${package.name}-${baseNameOf file}.txt"
    '') files;
in
pkgs.runCommand "dubplate-media-notices${lib.optionalString windows "-windows"}" { } ''
  mkdir -p "$out"
  cp ${libopus.src}/COPYING "$out/${libopus.name}-COPYING.txt"
  cp ${libopus.src}/LICENSE_PLEASE_READ.txt "$out/${libopus.name}-LICENSE.txt"
  ${extract libogg [ "COPYING" ]}
  ${extract libvorbis [ "COPYING" ]}
  ${extract lame [
    "COPYING"
    "LICENSE"
  ]}
  ${lib.optionalString (!windows) (
    extract mpg123 [
      "COPYING"
      "doc/LICENSE"
      "doc/PATENTS"
    ]
  )}
  ${lib.optionalString windows ''
    tar -xOf ${mingw.src} mingw-w64-v${mingw.version}/COPYING.MinGW-w64-runtime/COPYING.MinGW-w64-runtime.txt \
      > "$out/mingw-w64-runtime-COPYING.txt"
  ''}
  ${extract zlib [ "LICENSE" ]}
  for notice in "$out"/*; do test -s "$notice"; done
''
