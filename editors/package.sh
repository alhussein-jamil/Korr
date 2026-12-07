#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
src=$root/editors/korr
dest=$root/target/korr-editor

missing() {
  echo "missing: $1" >&2
  exit 1
}

[ -f "$src/package.json" ] || missing "editors/korr/package.json"
[ -f "$src/extension.js" ] || missing "editors/korr/extension.js"
[ -f "$src/syntaxes/korr.tmLanguage.json" ] || missing "editors/korr/syntaxes/korr.tmLanguage.json"
[ -d "$src/icons" ] || missing "editors/korr/icons"
[ -f "$src/icons/korr.svg" ] || missing "editors/korr/icons/korr.svg"

rm -rf "$dest"
mkdir -p "$dest"
cp -R "$src/." "$dest/"
echo "$dest"
