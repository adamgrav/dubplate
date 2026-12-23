#!/usr/bin/env bash
# Run after just bundle. Extract the actual download and exercise its own helpers.
set -euo pipefail
cd "$(dirname "$0")/.."
root=target/dist
app=target/Dubplate.app
if [[ $# == 2 && "$1" == --notarized ]]; then
  app=$2
  root=target/notarized
elif [[ $# != 0 ]]; then
  exit 2
fi
version=$(/usr/bin/plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
zip="Dubplate-$version-macOS-arm64.zip"
dmg="Dubplate-$version-macOS-arm64.dmg"
sources="Dubplate-$version-media-sources.tar.gz"
stage=$(mktemp -d "$PWD/target/package.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/download" "$stage/check" "$stage/home"
/usr/bin/ditto -c -k --keepParent "$app" "$stage/download/$zip"
/usr/bin/ditto -x -k "$stage/download/$zip" "$stage/check"
copy="$stage/check/Dubplate.app"
diff -qr "$app" "$copy"
/usr/bin/codesign --verify --deep --strict "$copy"
if [[ "$root" == target/notarized ]]; then
  /usr/bin/env -u DEVELOPER_DIR /usr/bin/xcrun stapler validate "$copy"
  /usr/sbin/spctl --assess --type execute --verbose=2 "$copy"
  /usr/bin/syspolicy_check distribution "$copy"
fi
(
  cd "$stage/home"
  /usr/bin/env -i HOME="$PWD" TMPDIR="$PWD/" PATH=/usr/bin:/bin LANG=en_US.UTF-8 \
    "$copy/Contents/MacOS/Dubplate" --self-check
)
if [[ "$root" == target/notarized ]]; then
  work=$(dirname "$app")
  /usr/bin/codesign --verify --strict "$work/Dubplate.dmg"
  /usr/bin/env -u DEVELOPER_DIR /usr/bin/xcrun stapler validate "$work/Dubplate.dmg"
  /usr/sbin/spctl --assess --type open --context context:primary-signature -vv "$work/Dubplate.dmg"
else
  work=$stage
  bash scripts/dmg/build.sh "$app" "$work"
fi
cp "$work/Dubplate.dmg" "$stage/download/$dmg"
bash scripts/dmg/verify.sh "$copy" "$stage/download/$dmg" "$work/sleeve.tiff"
archive=$(nix build --no-link --print-out-paths .#media-sources)
cp "$archive" "$stage/download/$sources"
set -- "$zip" "$dmg" "$sources"
if [[ "$root" == target/notarized ]]; then
  build=$(/usr/bin/plutil -extract CFBundleVersion raw "$copy/Contents/Info.plist")
  platforms=all
  if [[ "${DUBPLATE_MACOS_ONLY:-}" == 1 ]]; then
    platforms=macos
  else
    for f in "Dubplate-$version-Windows-x64.zip" "Dubplate-$version-Windows-x64-Setup.exe"; do
      cp "target/windows/$version/$f" "$stage/download/"
      set -- "$@" "$f"
    done
  fi
  cargo run --locked -p dubplate-update-sign -- "$version" "$build" "$stage/download" "$platforms"
  set -- "$@" latest.json
fi
(
  cd "$stage/download"
  tar -tzf "$sources" >/dev/null
  /usr/bin/shasum -a 256 "$@" > SHA256SUMS
  /usr/bin/shasum -a 256 -c SHA256SUMS
)
out="$root/$version"
mkdir -p "$out"
mv "$stage/download/"* "$out/"
echo "Verified downloads in $out"
