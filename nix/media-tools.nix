{ pkgs }:
let
  inherit (pkgs)
    ffmpeg-headless
    libopus
    lame
    libvorbis
    libogg
    ;
  flags = import ./media-flags.nix;
in
pkgs.stdenv.mkDerivation {
  pname = "dubplate-media-tools";
  inherit (ffmpeg-headless) version src;
  nativeBuildInputs = [
    pkgs.pkg-config
    pkgs.perl
  ];
  buildInputs = [
    libopus
    lame
    libvorbis
    libogg
    pkgs.zlib
  ];
  postPatch = "patchShebangs .";
  configurePlatforms = [ ];
  setOutputFlags = false;
  configureFlags = [
    "--cc=clang"
    "--cxx=clang++"
    "--host-cc=clang"
    "--arch=aarch64"
    "--target_os=darwin"
  ]
  ++ flags.base
  ++ [ "--enable-pthreads" ]
  ++ flags.codecs;
  enableParallelBuilding = true;
  installTargets = [ "install-progs" ];
  postInstall = ''
    mkdir -p "$out/share/dubplate"
    cp COPYING.LGPLv2.1 LICENSE.md "$out/share/dubplate/"
    cp ffbuild/config.mak "$out/share/dubplate/"
  '';
}
