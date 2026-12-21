#!/usr/bin/env bash
# Verify the distributed image on a private, read-only mount.
set -euo pipefail
app=$1
image=$2
background=$3
tools=$(nix build --no-link --print-out-paths .#dmg-tools)
mount=$(mktemp -d "$PWD/target/mount.XXXXXXXX")
trap 'rmdir "$mount"' EXIT
/usr/bin/hdiutil verify "$image" -quiet
/usr/bin/hdiutil attach "$image" -readonly -nobrowse -noautoopen -mountpoint "$mount" -quiet
trap '/usr/bin/hdiutil detach "$mount" -quiet && rmdir "$mount"' EXIT
"$tools/bin/python3" -I scripts/dmg/layout.py verify "$background" "$mount"
diff -qr "$app" "$mount/Dubplate.app"
/usr/bin/codesign --verify --deep --strict "$mount/Dubplate.app"
echo "Verified mounted app, Applications link and Finder layout"
