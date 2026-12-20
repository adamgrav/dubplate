#!/usr/bin/env bash
# Run after just bundle. Extract the actual download and exercise its own helpers.
set -euo pipefail
cd "$(dirname "$0")/.."
app=target/Dubplate.app
version=$(/usr/bin/plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]]
zip="Dubplate-$version-macOS-arm64.zip"
sources="Dubplate-$version-media-sources.tar.gz"
stage=$(mktemp -d "$PWD/target/package.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
mkdir "$stage/download" "$stage/check" "$stage/home"
/usr/bin/ditto -c -k --norsrc --keepParent "$app" "$stage/download/$zip"
/usr/bin/ditto -x -k "$stage/download/$zip" "$stage/check"
copy="$stage/check/Dubplate.app"
diff -qr "$app" "$copy"
/usr/bin/codesign --verify --deep --strict "$copy"
(
  cd "$stage/home"
  /usr/bin/env -i HOME="$PWD" TMPDIR="$PWD/" PATH=/usr/bin:/bin LANG=en_US.UTF-8 \
    "$copy/Contents/MacOS/Dubplate" --self-check
)
archive=$(nix build --no-link --print-out-paths .#media-sources)
cp "$archive" "$stage/download/$sources"
(
  cd "$stage/download"
  tar -tzf "$sources" >/dev/null
  /usr/bin/shasum -a 256 "$zip" "$sources" > SHA256SUMS
  /usr/bin/shasum -a 256 -c SHA256SUMS
)
out="target/dist/$version"
mkdir -p "$out"
mv "$stage/download/$zip" "$stage/download/$sources" "$stage/download/SHA256SUMS" "$out/"
echo "Verified downloads in $out"
