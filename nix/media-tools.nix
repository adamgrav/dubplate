{ pkgs }:
let
  inherit (pkgs) lib;
  host = pkgs.stdenv.hostPlatform;
  inherit (pkgs)
    ffmpeg-headless
    libopus
    lame
    libvorbis
    libogg
    ;
  flags = import ./media-flags.nix;
  platformFlags =
    if host.isDarwin then
      [
        "--cc=clang"
        "--cxx=clang++"
        "--host-cc=clang"
        "--arch=aarch64"
        "--target_os=darwin"
      ]
    else
      [
        "--arch=${host.parsed.cpu.name}"
        "--target_os=linux"
      ];
in
pkgs.stdenv.mkDerivation {
  pname = "dubplate-media-tools";
  inherit (ffmpeg-headless) version src;
  nativeBuildInputs = [
    pkgs.pkg-config
    pkgs.perl
  ]
  ++ lib.optional host.isx86 pkgs.nasm;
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
  configureFlags = platformFlags ++ flags.base ++ [ "--enable-pthreads" ] ++ flags.codecs;
  enableParallelBuilding = true;
  installTargets = [ "install-progs" ];
  postInstall = ''
    mkdir -p "$out/share/dubplate"
    cp COPYING.LGPLv2.1 LICENSE.md "$out/share/dubplate/"
    cp ffbuild/config.mak "$out/share/dubplate/"
  '';
}
