#!/bin/sh
set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
src=$root/editors/vscode
dest=$root/target/korr-editor

missing() {
  echo "missing: $1" >&2
  exit 1
}

[ -f "$src/package.json" ] || missing "editors/vscode/package.json"
[ -f "$src/extension.js" ] || missing "editors/vscode/extension.js"
[ -f "$src/syntaxes/korr.tmLanguage.json" ] || missing "editors/vscode/syntaxes/korr.tmLanguage.json"
[ -d "$src/icons" ] || missing "editors/vscode/icons"
[ -f "$src/icons/korr.svg" ] || missing "editors/vscode/icons/korr.svg"

rm -rf "$dest"
mkdir -p "$dest"
cp -R "$src/." "$dest/"
echo "$dest"
