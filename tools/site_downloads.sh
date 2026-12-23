#!/usr/bin/env bash
# Points the site's download buttons (data-get="windows" / "mac") straight at the installer and the
# disk image of the newest release that has both. In site/ they lead to the release page.
# Usage, on a copy of the site: tools/site_downloads.sh index.html uk/index.html   (needs gh)
set -euo pipefail

urls=$(gh api 'repos/byun1u/clawdy/releases?per_page=20' --jq '
  [.[] | select((.draft or .prerelease) | not)
    | [.assets[].browser_download_url] as $all
    | {exe: ($all | map(select(test("/Clawdy-Setup-[0-9.]+\\.exe$"))) | first),
       dmg: ($all | map(select(test("/Clawdy-[0-9.]+\\.dmg$"))) | first)}
    | select(.exe and .dmg)] | first // empty | "\(.exe) \(.dmg)"')
read -r exe dmg <<< "$urls" || true
[ -n "$exe" ] && [ -n "$dmg" ] || { echo "no release with both files"; exit 1; }

for page in "$@"; do
  sed -i -E \
    -e "s#(data-get=\"windows\" href=\")[^\"]*#\1$exe#" \
    -e "s#(data-get=\"mac\" href=\")[^\"]*#\1$dmg#" "$page"
  for url in "$exe" "$dmg"; do
    [ "$(grep -cF "href=\"$url\"" "$page")" = 2 ] || { echo "$page: buttons not found"; exit 1; }
  done
done
echo "$exe"
echo "$dmg"
