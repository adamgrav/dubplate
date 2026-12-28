#!/usr/bin/env bash
# Publish the notarized release: push main, attach every file to a draft, make it
# public, then compare the public downloads. Running it again continues a release
# that stopped halfway. Use --dry-run to only check that everything is ready.
set -euo pipefail
cd "$(dirname "$0")/.."
repo=adamgrav/dubplate
fail() {
  echo "$*" >&2
  exit 1
}
case "$*" in
  "") dry= ;;
  --dry-run) dry=1 ;;
  *) echo "Usage: bash scripts/publish.sh [--dry-run]" >&2; exit 2 ;;
esac

version=$(sed -n 's/^version = "\(.*\)"$/\1/p' desktop/Cargo.toml | head -1)
build=$(/usr/bin/plutil -extract CFBundleVersion raw scripts/Info.plist)
tag="v$version"
folder="target/notarized/$version"
notes="target/release-$version.md"
commit=$(git rev-parse HEAD)

[[ $(git branch --show-current) == main ]] || fail "Switch to main first."
[[ -z $(git status --porcelain --untracked-files=no) ]] || fail "Commit first."
[[ -s "$notes" ]] || fail "Write the release notes in $notes."
[[ -s "$folder/SHA256SUMS" ]] || fail "Run just notarize first."

names=("Dubplate-$version-macOS-arm64.dmg" "Dubplate-$version-macOS-arm64.zip"
  "Dubplate-$version-media-sources.tar.gz" latest.json)
if [[ "${DUBPLATE_MACOS_ONLY:-}" != 1 ]]; then
  names+=("Dubplate-$version-Windows-x64.zip" "Dubplate-$version-Windows-x64-Setup.exe")
  # Notarizing compared the Mac source with this same commit.
  windows=$(cat "target/windows/$version.commit") || fail "Run just windows-remote build first."
  git diff --quiet "$windows" "$commit" -- . ':!*.md' ||
    fail "The source changed after the programs were built. Build and notarize again."
  for name in "${names[@]:4}"; do
    cmp "target/windows/$version/$name" "$folder/$name" || fail "Notarize again with the current Windows packages."
  done
fi
for name in "${names[@]}"; do
  grep -q "  $name\$" "$folder/SHA256SUMS" || fail "$name is missing from SHA256SUMS."
done
[[ $(find "$folder" -type f ! -name .DS_Store | wc -l) -eq $((${#names[@]} + 1)) ]] ||
  fail "$folder holds unexpected files."
(cd "$folder" && shasum -a 256 --quiet -c SHA256SUMS)
names+=(SHA256SUMS)

manifest() { /usr/bin/plutil -extract "$1" raw -o - "$2"; }
[[ $(manifest release.version "$folder/latest.json") == "$version" &&
  $(manifest sequence "$folder/latest.json") == "$build" ]] ||
  fail "latest.json does not match version $version, build $build."
while read -r name; do
  [[ " ${names[*]} " == *" $name "* ]] || fail "The notes link to $name, which is not in this release."
done < <(grep -oE "releases/download/[^)]*" "$notes" | sed -E "s|releases/download/$tag/||" | sort -u)

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
git fetch -q origin main
git merge-base --is-ancestor origin/main "$commit" || fail "GitHub has commits that this checkout lacks."
tagged=$(git ls-remote origin "refs/tags/$tag" | cut -f1)
[[ -z "$tagged" || "$tagged" == "$commit" ]] || fail "$tag already points to $tagged."

# The state is none, draft or public.
drafts=$(gh release list -R "$repo" --limit 100 --json tagName,isDraft \
  --jq ".[] | select(.tagName == \"$tag\") | .isDraft")
case "$drafts" in
  "") state=none ;;
  true) state=draft ;;
  false) state=public ;;
  *) fail "GitHub has several releases for $tag. Remove the extra drafts first." ;;
esac
if [[ $state != public ]]; then
  curl -fsSL -o "$work/previous.json" "https://github.com/$repo/releases/latest/download/latest.json"
  previous=$(manifest sequence "$work/previous.json")
  ((build > previous)) || fail "Build $build is not newer than the public build $previous."
fi

echo "Dubplate $version, build $build, commit ${commit:0:7}. Release on GitHub: $state."
git log --oneline "origin/main..$commit"
if [[ -n "$dry" ]]; then
  echo "Ready. Nothing was pushed or published."
  exit 0
fi

if [[ $state != public ]]; then
  git push origin "$commit:refs/heads/main"
  if [[ $state == none ]]; then
    gh release create "$tag" -R "$repo" --draft --target "$commit" --title "Dubplate $version" --notes-file "$notes"
  else
    gh release edit "$tag" -R "$repo" --target "$commit" --title "Dubplate $version" --notes-file "$notes"
  fi
  (cd "$folder" && gh release upload "$tag" -R "$repo" --clobber "${names[@]}")
  # Nobody sees the release until every file is there.
  gh release view "$tag" -R "$repo" --json assets --jq '.assets[] | "\(.size) \(.name)"' | sort >"$work/uploaded"
  (cd "$folder" && for name in "${names[@]}"; do echo "$(wc -c <"$name" | tr -d ' ') $name"; done) |
    sort >"$work/expected"
  diff "$work/expected" "$work/uploaded" || fail "The draft is incomplete. It is not public. Run this again."
  gh release edit "$tag" -R "$repo" --draft=false --latest
fi

echo "Comparing the public downloads."
mkdir "$work/public"
jobs=()
for name in "${names[@]}"; do
  curl -fsSL --retry 5 --retry-all-errors -o "$work/public/$name" \
    "https://github.com/$repo/releases/download/$tag/$name" &
  jobs+=($!)
done
for job in "${jobs[@]}"; do wait "$job"; done
for name in "${names[@]}"; do cmp "$folder/$name" "$work/public/$name"; done
# The app reads this address, which can take a moment to follow a new release.
for attempt in 1 2 3 4 5 6; do
  curl -fsSL -o "$work/latest.json" "https://github.com/$repo/releases/latest/download/latest.json" || true
  if cmp -s "$folder/latest.json" "$work/latest.json"; then
    echo "Published and verified: https://github.com/$repo/releases/tag/$tag"
    exit 0
  fi
  if ((attempt < 6)); then sleep 5; fi
done
fail "The files are public, but copies are not offered $version yet. Run this again to check."
