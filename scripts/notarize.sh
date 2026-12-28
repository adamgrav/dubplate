#!/usr/bin/env bash
# Keep signed inputs and Apple's submission ID together so a wait can be resumed.
set -euo pipefail
cd "$(dirname "$0")/.."
profile=${DUBPLATE_NOTARY_PROFILE:-apple-notary}
# Nix provides its own xcrun and points DEVELOPER_DIR at an SDK.
apple_tool() {
  /usr/bin/env -u DEVELOPER_DIR /usr/bin/xcrun "$@"
}
notary() {
  apple_tool notarytool "$@" --keychain-profile "$profile" --output-format json
}
field() {
  /usr/bin/plutil -extract "$1" raw "$2"
}

version=$(/usr/bin/plutil -extract CFBundleShortVersionString raw target/Dubplate.app/Contents/Info.plist)
if [[ "${DUBPLATE_MACOS_ONLY:-}" != 1 && ! -s "target/windows/$version/Dubplate-$version-Windows-x64.zip" ]]; then
  echo "Run just windows-remote build first, or set DUBPLATE_MACOS_ONLY=1 to release without Windows." >&2
  exit 1
fi
if [[ "${DUBPLATE_MACOS_ONLY:-}" != 1 && -e "target/windows/$version.commit" ]] &&
  ! git diff --quiet "$(<"target/windows/$version.commit")" -- . ':!*.md'; then
  echo "The Windows programs come from different source. Run just windows-remote build again." >&2
  exit 1
fi
if [[ $# == 0 ]]; then
  identities=$(/usr/bin/security find-identity -v -p codesigning |
    awk '/"Developer ID Application: / {print $2}')
  identity=${DUBPLATE_SIGNING_IDENTITY:-$identities}
  if ! [[ "$identity" =~ ^[[:xdigit:]]{40}$ ]] || ! grep -Fxq "$identity" <<<"$identities"; then
    echo "Select one valid Developer ID Application fingerprint with DUBPLATE_SIGNING_IDENTITY." >&2
    exit 1
  fi
  notary history >/dev/null
  work=$(mktemp -d target/notary.XXXXXXXX)
  echo "$identity" >"$work/identity"
  app="$work/Dubplate.app"
  /usr/bin/ditto target/Dubplate.app "$app"
  # Sign nested code first. Signing the bundle signs its main executable.
  for item in "$app"/Contents/Frameworks/*.dylib "$app"/Contents/Helpers/{ffmpeg,ffprobe} "$app"; do
    /usr/bin/codesign --force --sign "$identity" --timestamp --options runtime "$item"
  done
  /usr/bin/codesign --verify --deep --strict --verbose=2 "$app"
  /usr/bin/ditto -c -k --keepParent "$app" "$work/Dubplate.zip"
  notary submit "$work/Dubplate.zip" >"$work/submission.json"
elif [[ $# == 1 && "$1" =~ ^target/notary\.[a-zA-Z0-9]+$ ]]; then
  work=$1
  app="$work/Dubplate.app"
else
  echo "Usage: bash scripts/notarize.sh [target/notary.XXXXXXXX]" >&2
  exit 2
fi
finish_submission() {
  local asset=$1 prefix=$2 id
  id=$(field id "$work/${prefix}submission.json")
  echo "Submission $id. Resume with: just notarize-resume $work"
  notary wait "$id" --timeout 30m >"$work/${prefix}result.json"
  if [[ $(field status "$work/${prefix}result.json") != Accepted ]]; then
    notary log "$id" >"$work/${prefix}log.json"
    echo "Notarization unsuccessful. See $work/${prefix}log.json" >&2
    exit 1
  fi
  apple_tool stapler staple "$asset"
  apple_tool stapler validate "$asset"
}

# The updater needs its own stapled app. Build the installer from that same copy.
image="$work/Dubplate.dmg"
if [[ ! -s "$work/dmg-submission.json" ]]; then
  finish_submission "$app" ""
  identity=$(cat "$work/identity")
  bash scripts/dmg/build.sh "$app" "$work"
  /usr/bin/codesign --force --timestamp --sign "$identity" --identifier io.github.adamgrav.Dubplate.dmg "$image"
  notary submit "$image" >"$work/dmg-submission.json"
fi
finish_submission "$image" "dmg-"
bash scripts/package.sh --notarized "$app"
