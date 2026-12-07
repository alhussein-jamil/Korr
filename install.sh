#!/bin/sh
# prefix: argument, else PREFIX, else $HOME/.local
set -eu

prefix=${1:-${PREFIX:-$HOME/.local}}
os=$(uname -s)
arch=$(uname -m)
target=
ext=

case "$os" in
  Linux)
    case "$arch" in
      x86_64|amd64)
        target=x86_64-unknown-linux-gnu
        ext=tar.gz
        ;;
    esac
    ;;
  Darwin)
    case "$arch" in
      arm64|aarch64)
        target=aarch64-apple-darwin
        ext=tar.gz
        ;;
    esac
    ;;
  MINGW*|MSYS*|CYGWIN*)
    case "$arch" in
      x86_64|amd64)
        target=x86_64-pc-windows-msvc
        ext=zip
        ;;
    esac
    ;;
esac

if [ -z "$target" ]; then
  echo "unsupported platform: $os $arch" >&2
  exit 1
fi

asset=korr-$target.$ext
url=https://github.com/alhussein-jamil/Korr/releases/latest/download/$asset
tmpdir=$(mktemp -d)
trap 'rm -rf "$tmpdir"' 0
archive=$tmpdir/$asset
fetched=0

if command -v curl >/dev/null 2>&1; then
  if curl -fsSL -o "$archive" "$url"; then
    fetched=1
  fi
elif command -v wget >/dev/null 2>&1; then
  if wget -q -O "$archive" "$url"; then
    fetched=1
  fi
fi

if [ "$fetched" -eq 1 ] && [ ! -s "$archive" ]; then
  fetched=0
fi

if [ "$fetched" -ne 1 ]; then
  echo "download failed; installing korr-cli from git" >&2
  # Virtual workspace: the package name selects korr-cli.
  cargo install --git https://github.com/alhussein-jamil/Korr korr-cli
  exit 0
fi

case "$ext" in
  tar.gz)
    tar -xzf "$archive" -C "$tmpdir"
    name=korr
    ;;
  zip)
    if command -v unzip >/dev/null 2>&1; then
      unzip -q -o "$archive" -d "$tmpdir"
    else
      tar -xf "$archive" -C "$tmpdir"
    fi
    name=korr.exe
    ;;
esac

src=$tmpdir/$name
if [ ! -f "$src" ]; then
  for candidate in "$tmpdir"/*/"$name"; do
    if [ -f "$candidate" ]; then
      src=$candidate
      break
    fi
  done
fi
if [ ! -f "$src" ]; then
  echo "archive missing $name" >&2
  exit 1
fi

bindir=$prefix/bin
mkdir -p "$bindir"
cp "$src" "$bindir/$name"
chmod +x "$bindir/$name"
echo "installed $bindir/$name"

case :${PATH:-}: in
  *:"$HOME/.local/bin":*)
    ;;
  *)
    echo "$HOME/.local/bin is not on PATH" >&2
    ;;
esac
if [ "$bindir" != "$HOME/.local/bin" ]; then
  case :${PATH:-}: in
    *:"$bindir":*)
      ;;
    *)
      echo "$bindir is not on PATH" >&2
      ;;
  esac
fi
