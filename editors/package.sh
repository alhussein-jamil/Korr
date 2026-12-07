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
[ -f "$src/README.md" ] || missing "editors/vscode/README.md"
[ -f "$src/CHANGELOG.md" ] || missing "editors/vscode/CHANGELOG.md"
[ -f "$src/LICENSE" ] || missing "editors/vscode/LICENSE"
[ -f "$src/icon.png" ] || missing "editors/vscode/icon.png"
[ -f "$src/images/editor-overview.png" ] || missing "editors/vscode/images/editor-overview.png"
[ -f "$src/images/diagnostics-quickfix.png" ] || missing "editors/vscode/images/diagnostics-quickfix.png"
[ -f "$src/language-configuration.json" ] || missing "editors/vscode/language-configuration.json"
[ -f "$src/snippets/korr.json" ] || missing "editors/vscode/snippets/korr.json"
[ -f "$src/syntaxes/korr.tmLanguage.json" ] || missing "editors/vscode/syntaxes/korr.tmLanguage.json"
[ -d "$src/icons" ] || missing "editors/vscode/icons"
[ -f "$src/icons/korr.svg" ] || missing "editors/vscode/icons/korr.svg"

rm -rf "$dest"
mkdir -p "$dest"
cp -R "$src/." "$dest/"
echo "$dest"
