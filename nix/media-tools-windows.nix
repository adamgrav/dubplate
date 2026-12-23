# FFmpeg and ffprobe for 64-bit Windows, cross-compiled as standalone programs.
{ pkgs }:
let
  inherit (pkgs) lib;
  cross = pkgs.pkgsCross.mingw-ucrt-x86_64;
  flags = import ./media-flags.nix;
  autotools =
    package:
    package.overrideAttrs (old: {
      configureFlags = (old.configureFlags or [ ]) ++ [
        "--disable-shared"
        "--enable-static"
      ];
      dontDisableStatic = true;
      doCheck = false;
    });
  libogg = cross.libogg.overrideAttrs { cmakeFlags = [ "-DBUILD_SHARED_LIBS=OFF" ]; };
in
rec {
  codecs = {
    inherit libogg;
    libopus = cross.libopus.overrideAttrs (old: {
      mesonFlags = old.mesonFlags ++ [ "-Ddefault_library=static" ];
      doCheck = false;
    });
    # FFmpeg decodes MP3 itself, so leave out the mpg123 decoder.
    lame = autotools (
      cross.lame.override {
        decoderSupport = false;
        frontendSupport = false;
      }
    );
    libvorbis = autotools (cross.libvorbis.override { inherit libogg; });
    zlib = cross.zlib.override { shared = false; };
  };
  tools = cross.stdenv.mkDerivation {
    pname = "dubplate-media-tools";
    inherit (pkgs.ffmpeg-headless) version src;
    nativeBuildInputs = [
      cross.buildPackages.pkg-config
      pkgs.nasm
      pkgs.perl
    ];
    depsBuildBuild = [ pkgs.stdenv.cc ];
    buildInputs = lib.attrValues codecs;
    postPatch = "patchShebangs .";
    configurePlatforms = [ ];
    setOutputFlags = false;
    dontDisableStatic = true;
    configureFlags = [
      "--enable-cross-compile"
      "--cross-prefix=${cross.stdenv.cc.targetPrefix}"
      "--pkg-config=${cross.stdenv.cc.targetPrefix}pkg-config"
      "--pkg-config-flags=--static"
      "--host-cc=clang"
      "--arch=x86_64"
      "--target-os=mingw64"
      "--extra-ldflags=-static"
    ]
    ++ flags.base
    ++ [ "--enable-w32threads" ]
    ++ flags.codecs;
    enableParallelBuilding = true;
    installTargets = [ "install-progs" ];
    postInstall = ''
      mkdir -p "$out/share/dubplate"
      cp COPYING.LGPLv2.1 LICENSE.md "$out/share/dubplate/"
      cp ffbuild/config.mak "$out/share/dubplate/"
    '';
  };
}
