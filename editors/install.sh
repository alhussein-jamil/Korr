#!/bin/sh
# Install the Korr language extension into Cursor/Grok Build and VS Code.
set -eu
root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
src=$root/editors/korr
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

install_one() {
  dest=$1
  mkdir -p "$dest"
  rm -rf "$dest/korr.korr-0.1.0"
  mkdir -p "$dest/korr.korr-0.1.0"
  cp -a "$src/." "$dest/korr.korr-0.1.0/"
}

install_one "$HOME/.cursor/extensions"
mkdir -p "$HOME/.vscode/extensions"
install_one "$HOME/.vscode/extensions"

python3 - << 'PY'
import json
from pathlib import Path
ext = Path.home() / ".cursor/extensions/extensions.json"
entry = {
    "identifier": {"id": "korr.korr"},
    "version": "0.1.0",
    "location": {"$mid": 1, "path": str(Path.home() / ".cursor/extensions/korr.korr-0.1.0"), "scheme": "file"},
    "relativeLocation": "korr.korr-0.1.0",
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

def set_theme(path: Path):
    path.parent.mkdir(parents=True, exist_ok=True)
    data = json.loads(path.read_text()) if path.is_file() else {}
    data.setdefault("workbench.iconTheme", "korr-seti")
    path.write_text(json.dumps(data, indent=4) + "\n")

set_theme(Path.home() / ".config/Cursor/User/settings.json")
set_theme(Path.home() / ".config/Code/User/settings.json")
print("installed")
PY
