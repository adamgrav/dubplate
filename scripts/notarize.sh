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
id=$(field id "$work/submission.json")
echo "Submission $id. Resume with: just notarize-resume $work"
notary wait "$id" --timeout 30m >"$work/result.json"
if [[ $(field status "$work/result.json") != Accepted ]]; then
  echo "Notarization unsuccessful. See $work/result.json and $work/log.json" >&2
  notary log "$id" >"$work/log.json"
  exit 1
fi
apple_tool stapler staple "$app"
bash scripts/package.sh --notarized "$app"
