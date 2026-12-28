#!/usr/bin/env bash
# Run the actual Cargo test executables as an unprivileged user on two fresh
# filesystems. No host disks or folders are attached to the guest.
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p target
suite=$(mktemp -d "$PWD/target/linux-tests.XXXXXXXX")
trap 'rm -rf "$suite"' EXIT
cargo test --locked -p dubplate-engine --no-run --message-format=json |
    jq -r 'select(.reason == "compiler-artifact" and .profile.test and .executable)
           | [.target.name, .executable] | @tsv' |
    while IFS=$'\t' read -r name executable; do
        cp "$executable" "$suite/$name"
    done
for test in linux_outputs linux_updates recovery edition; do test -x "$suite/$test"; done
nix build --impure --no-link -L -f nix/engine-vm.nix --argstr suite "$suite"
