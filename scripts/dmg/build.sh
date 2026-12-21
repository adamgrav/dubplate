#!/usr/bin/env bash
# Run from the repository root with a dedicated staging directory.
set -euo pipefail
app=$1
work=$2
version=$(/usr/bin/plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
tools=$(nix build --no-link --print-out-paths .#dmg-tools)
fonts=$(cargo metadata --locked --format-version 1 | "$tools/bin/python3" -c '
import json, sys
from pathlib import Path
print(next(Path(p["manifest_path"]).parent / "assets"
           for p in json.load(sys.stdin)["packages"] if p["name"] == "rune-text-fonts"))')
/usr/bin/env -u DEVELOPER_DIR -u SDKROOT /usr/bin/xcrun swift scripts/dmg/background.swift "$version" "$fonts" "$work"
for scale in 1 2; do
  /usr/bin/sips -s format tiff "$work/sleeve-$scale.png" --out "$work/sleeve-$scale.tiff" >/dev/null
done
/usr/bin/tiffutil -cathidpicheck "$work/sleeve-1.tiff" "$work/sleeve-2.tiff" -out "$work/sleeve.tiff"
/usr/bin/env -u DEVELOPER_DIR -u SDKROOT "$tools/bin/python3" -I scripts/dmg/layout.py build "$app" "$work/Dubplate.dmg"
