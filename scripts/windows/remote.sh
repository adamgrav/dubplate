#!/usr/bin/env bash
# Test, build and check the Windows app on a Windows PC over SSH, from the Mac.
#   test   Copy the working tree, then run Clippy and all tests.
#   build  Copy the committed source, build the programs and package them here.
#   check  Try the finished packages on the PC.
# DUBPLATE_WINDOWS_HOST names the SSH host. The PC needs Rust, the Visual Studio
# C++ tools and OpenSSH. Everything stays in dubplate-dev in the user's folder.
set -euo pipefail
cd "$(dirname "$0")/../.."
host="${DUBPLATE_WINDOWS_HOST:-windows-pc}"
version="$(sed -n 's/^version = "\(.*\)"$/\1/p' desktop/Cargo.toml | head -1)"
options=(-o BatchMode=yes -o ConnectTimeout=15 -o ServerAliveInterval=15)

remote() { ssh "${options[@]}" "$host" "$@"; }
run() {
  remote "powershell -NoProfile -ExecutionPolicy Bypass -File dubplate-dev\\src\\scripts\\windows\\remote.ps1 $*"
}
# Replace the source but keep target, so later builds are incremental.
receive() {
  remote 'powershell -NoProfile -Command "$s = \"$env:USERPROFILE\dubplate-dev\src\"; $null = New-Item -ItemType Directory -Force $s; Get-ChildItem -Force $s -Exclude target | Remove-Item -Recurse -Force"' </dev/null
  remote 'tar -xmf - -C dubplate-dev\src'
}

case "${1:-}" in
  test)
    media="$(nix build --no-link --print-out-paths .#media-tools-windows)"
    remote 'if not exist dubplate-dev\media mkdir dubplate-dev\media'
    scp -q "${options[@]}" "$media"/bin/ff{mpeg,probe}.exe "$host:dubplate-dev/media/"
    # Deleted files are still in the index until they are staged.
    { git ls-files -co --exclude-standard -- ':!.claude' | while read -r file; do
        if [[ -e "$file" ]]; then echo "$file"; fi
      done; find target/samples -type f; } |
      COPYFILE_DISABLE=1 tar --no-xattrs -cf - -T - | receive
    run test
    ;;
  build)
    if [[ -n "$(git status --porcelain --untracked-files=no)" ]]; then
      echo "Commit first. Release programs are built from the committed source." >&2
      exit 1
    fi
    git archive HEAD | receive
    run build
    programs="target/windows-programs"
    rm -rf "$programs"
    mkdir -p "$programs"
    scp -q "${options[@]}" "$host:dubplate-dev/src/target/packaged/dubplate-*.exe" "$programs/"
    just windows "$programs"
    # Notarizing checks that both platforms come from the same source.
    git rev-parse HEAD >"target/windows/$version.commit"
    ;;
  check)
    remote 'if not exist dubplate-dev\packages mkdir dubplate-dev\packages'
    scp -q "${options[@]}" "target/windows/$version"/Dubplate-* "$host:dubplate-dev/packages/"
    run check "$version"
    ;;
  *)
    echo "Usage: $0 test|build|check" >&2
    exit 2
    ;;
esac
