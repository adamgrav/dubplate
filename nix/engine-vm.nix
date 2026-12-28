# Invocation through scripts/test-linux-vm.sh, after Cargo has resolved the
# locked workspace and fixtures have been generated with full FFmpeg.
{ suite }:
let
  # This is evaluated with -f so the two generated inputs below can be
  # imported explicitly. Never copy the whole working tree into the store.
  lock = builtins.fromJSON (builtins.readFile ../flake.lock);
  pkgs = import (builtins.fetchTree lock.nodes.nixpkgs.locked) { system = "x86_64-linux"; };
  tools = import ./media-tools.nix { inherit pkgs; };
  tests = builtins.path {
    path = suite;
    name = "engine-tests";
  };
  samples = builtins.path {
    path = ../target/samples;
    name = "samples";
    filter =
      path: type:
      type == "regular"
      && builtins.elem (baseNameOf path) [
        "01.flac"
        "02.flac"
        "03.m4a"
        "04.mp3"
        "05.flac"
        "cover.jpg"
      ];
  };
  # Tests refer to CARGO_MANIFEST_DIR/../target/samples at compile time.
  root = builtins.toJSON (toString ../.);
in
pkgs.testers.runNixOSTest {
  name = "dubplate-filesystems";
  nodes.machine = {
    virtualisation = {
      emptyDiskImages = [
        1024
        1024
      ];
      memorySize = 3072;
      cores = 4;
    };
    users.groups.album = { };
    users.users.editor = {
      isNormalUser = true;
      extraGroups = [ "album" ];
    };
    environment.systemPackages = [
      pkgs.e2fsprogs
      pkgs.btrfs-progs
      pkgs.acl
      pkgs.stdenv.cc.cc.lib
    ];
  };
  testScript = ''
    from datetime import timedelta
    import shlex
    machine.start()
    machine.wait_for_unit("multi-user.target")
    project = shlex.quote(${root})
    machine.succeed(f"mkdir -p /mnt {project}/engine {project}/target && cp -r ${samples} {project}/target/samples && chmod -R u+w {project}/target/samples")
    for fs, device in [("ext4", "/dev/vdb"), ("btrfs", "/dev/vdc")]:
        with subtest(fs):
            machine.succeed(f"mkfs.{fs} {device} && mount {device} /mnt")
            machine.succeed("install -d -o editor -m 700 /mnt/work")
            machine.succeed("touch /mnt/dubplate-test-disk")
            machine.succeed(f"install -m 644 {project}/target/samples/01.flac /mnt/work/foreign.flac")
            machine.succeed("cd /mnt/work && for track in flags acl group; do install -o editor -m 640 foreign.flac $track.flac; done")
            machine.succeed("cd /mnt/work && chgrp album group.flac && chattr +d flags.flac && setfacl -m u:nobody:r-- acl.flac")
            machine.succeed("cd /mnt/work && install -d -o editor -m 700 inherited && setfacl -m d:u:nobody:r-- inherited")
            machine.succeed("mkdir /mnt/work/bind /mnt/work/readonly")
            machine.succeed("mount --bind /mnt/work /mnt/work/bind")
            machine.succeed("mount --bind /mnt/work /mnt/work/readonly && mount -o remount,bind,ro /mnt/work/readonly")
            if fs == "btrfs":
                machine.succeed("btrfs subvolume create /mnt/work/sub && chown editor /mnt/work/sub")
            cmd = (
                "cd /mnt/work && export TMPDIR=/mnt/work DUBPLATE_VM_ROOT=/mnt/work "
                "DUBPLATE_FFMPEG=${tools}/bin "
                "DUBPLATE_PLOT_FONT=${pkgs.dejavu_fonts.minimal}/share/fonts/truetype/DejaVuSans.ttf; "
                "set -e; for bin in ${tests}/*; do echo $bin; $bin --test-threads=2; done; "
                "${tests}/linux_updates --ignored --test-threads=1; "
                "${tests}/linux_outputs --ignored --test-threads=1"
            )
            print(machine.succeed("su -s /bin/sh editor -c " + shlex.quote(cmd), timeout=timedelta(minutes=10)))
            machine.succeed("umount /mnt/work/readonly /mnt/work/bind && umount /mnt")
  '';
}
