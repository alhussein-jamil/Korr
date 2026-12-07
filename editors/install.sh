#!/bin/sh
# Install the Korr language extension into Cursor/Grok Build and VS Code.
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
src=$root/editors/vscode
seti_json=/usr/share/cursor/resources/app/extensions/theme-seti/icons/vs-seti-icon-theme.json
seti_font=/usr/share/cursor/resources/app/extensions/theme-seti/icons/seti.woff
if [ ! -f "$seti_json" ] && [ -n "${VSCODE_SETI:-}" ]; then
  seti_json=$VSCODE_SETI
fi
python3 - "$src" "$seti_json" "$seti_font" << 'PY'
import json, shutil, sys
from pathlib import Path
src, seti_json, seti_font = map(Path, sys.argv[1:4])
icons = src / "icons"
icons.mkdir(exist_ok=True)
if seti_json.is_file() and seti_font.is_file():
    theme = json.loads(seti_json.read_text())
    shutil.copyfile(seti_font, icons / "seti.woff")
    theme["iconDefinitions"]["_korr"] = {"iconPath": "./korr.svg"}
    theme.setdefault("fileExtensions", {})["kr"] = "_korr"
    theme.setdefault("languageIds", {})["korr"] = "_korr"
    theme["showLanguageModeIcons"] = True
    (icons / "korr-seti.json").write_text(json.dumps(theme, separators=(",", ":")))
else:
    theme = {
        "iconDefinitions": {"_korr": {"iconPath": "./korr.svg"}},
        "fileExtensions": {"kr": "_korr"},
        "languageIds": {"korr": "_korr"},
        "showLanguageModeIcons": True,
    }
    (icons / "korr-seti.json").write_text(json.dumps(theme, separators=(",", ":")))
print("theme", icons / "korr-seti.json")
PY

ver=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["version"])' "$src/package.json")
folder=korr.korr-$ver

install_one() {
  dest=$1
  mkdir -p "$dest"
  rm -rf "$dest"/korr.korr-*
  mkdir -p "$dest/$folder"
  cp -a "$src/." "$dest/$folder/"
}

install_one "$HOME/.cursor/extensions"
mkdir -p "$HOME/.vscode/extensions"
install_one "$HOME/.vscode/extensions"

KORR_EXT_VER=$ver python3 - << 'PY'
import json, os
from pathlib import Path
ver = os.environ["KORR_EXT_VER"]
ext = Path.home() / ".cursor/extensions/extensions.json"
folder = Path.home() / ".cursor/extensions" / f"korr.korr-{ver}"
entry = {
    "identifier": {"id": "korr.korr"},
    "version": ver,
    "location": {"$mid": 1, "path": str(folder), "scheme": "file"},
    "relativeLocation": f"korr.korr-{ver}",
    "metadata": {
        "installedTimestamp": 1790000000000,
        "pinned": True,
        "source": "local",
        "id": "f3a1c0de-4b17-4a11-9e2d-6b8c0ffee001",
        "publisherDisplayName": "korr",
    },
}
rows = json.loads(ext.read_text()) if ext.is_file() else []
rows = [r for r in rows if r.get("identifier", {}).get("id") != "korr.korr"]
rows.append(entry)
ext.write_text(json.dumps(rows, indent=2) + "\n")

print("installed")
PY
