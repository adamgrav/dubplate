{
  description = "Dubplate desktop and headless audio engine";
  inputs.nixpkgs.url = "https://channels.nixos.org/nixpkgs-unstable/nixexprs.tar.zst";

  outputs =
    { nixpkgs, ... }:
    let
      darwinSystem = "aarch64-darwin";
      linuxSystem = "x86_64-linux";
      darwin = import nixpkgs { system = darwinSystem; };
      linux = import nixpkgs { system = linuxSystem; };
      mediaPackages = pkgs: {
        media-tools = import ./nix/media-tools.nix { inherit pkgs; };
        media-notices = import ./nix/media-notices.nix { inherit pkgs; };
        media-sources = import ./nix/media-sources.nix { inherit pkgs; };
      };
      devPackages =
        pkgs: with pkgs; [
          cargo
          rustc
          rustfmt
          clippy
          ffmpeg-headless
          nixfmt
          just
        ];
    in
    {
      packages.${darwinSystem} = mediaPackages darwin // {
        media-tools-windows = (import ./nix/media-tools-windows.nix { pkgs = darwin; }).tools;
        media-notices-windows = import ./nix/media-notices.nix {
          pkgs = darwin;
          windows = true;
        };
        dmg-tools = darwin.python3.withPackages (ps: [ ps.dmgbuild ]);
      };
      packages.${linuxSystem} = mediaPackages linux;
      devShells.${darwinSystem}.default = darwin.mkShell {
        packages = devPackages darwin ++ [ darwin.nodejs ];
        MACOSX_DEPLOYMENT_TARGET = "14.0";
        DUBPLATE_FFMPEG = "${darwin.ffmpeg-headless}/bin";
      };
      devShells.${linuxSystem}.default = linux.mkShell {
        packages = devPackages linux ++ [ linux.jq ];
        DUBPLATE_FFMPEG = "${linux.ffmpeg-headless}/bin";
        DUBPLATE_PLOT_FONT = "${linux.dejavu_fonts.minimal}/share/fonts/truetype/DejaVuSans.ttf";
      };
    };
}
