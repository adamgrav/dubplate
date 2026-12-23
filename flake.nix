{
  description = "Dubplate audio workbench for Mac and Windows";
  inputs.nixpkgs.url = "https://channels.nixos.org/nixpkgs-unstable/nixexprs.tar.zst";

  outputs =
    { nixpkgs, ... }:
    let
      system = "aarch64-darwin";
      pkgs = import nixpkgs { inherit system; };
    in
    {
      packages.${system} = {
        dmg-tools = pkgs.python3.withPackages (ps: [ ps.dmgbuild ]);
        media-tools = import ./nix/media-tools.nix { inherit pkgs; };
        media-tools-windows = (import ./nix/media-tools-windows.nix { inherit pkgs; }).tools;
        media-notices = import ./nix/media-notices.nix { inherit pkgs; };
        media-notices-windows = import ./nix/media-notices.nix {
          inherit pkgs;
          windows = true;
        };
        media-sources = import ./nix/media-sources.nix { inherit pkgs; };
      };
      devShells.${system}.default = pkgs.mkShell {
        packages = with pkgs; [
          cargo
          rustc
          rustfmt
          clippy
          ffmpeg-headless
          nixfmt
          just
          nodejs
        ];
        MACOSX_DEPLOYMENT_TARGET = "14.0";
        DUBPLATE_FFMPEG = "${pkgs.ffmpeg-headless}/bin";
      };
    };
}
