#!/bin/sh
# Korr installer — POSIX sh
# Usage:
#   curl -fsSL https://raw.githubusercontent.com/alhussein-jamil/Korr/master/install.sh | sh
#   ./install.sh [--yes] [--prefix DIR] [--version TAG] [--from-source] [--uninstall]
set -eu

REPO="alhussein-jamil/Korr"
PREFIX="${PREFIX:-$HOME/.local}"
VERSION="latest"
YES=0
FROM_SOURCE=0
UNINSTALL=0

usage() {
  cat <<'EOF'
Korr installer

Usage:
  install.sh [options] [prefix]

Options:
  -y, --yes            Non-interactive mode (accept defaults)
  -p, --prefix DIR     Install prefix (default: $HOME/.local)
  -v, --version TAG    Release tag to install (default: latest, e.g. v0.3.0)
      --from-source    Build and install from source using cargo
      --uninstall      Remove installed korr binary from prefix
  -h, --help           Show this help
EOF
}

say() { printf '%s\n' "$*"; }
warn() { printf 'warning: %s\n' "$*" >&2; }
die() { printf 'error: %s\n' "$*" >&2; exit 1; }

confirm() {
  prompt=$1
  default=$2
  if [ "$YES" -eq 1 ] || [ ! -t 0 ]; then
    [ "$default" = "y" ]
    return
  fi
  if [ "$default" = "y" ]; then
    printf '%s [Y/n] ' "$prompt"
  else
    printf '%s [y/N] ' "$prompt"
  fi
  read -r ans || ans=""
  case "$ans" in
    y|Y|yes|YES) return 0 ;;
    n|N|no|NO) return 1 ;;
    "") [ "$default" = "y" ] ;;
    *) return 1 ;;
  esac
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    -y|--yes) YES=1 ;;
    -p|--prefix)
      shift
      [ "$#" -gt 0 ] || die "--prefix requires a directory"
      PREFIX=$1
      ;;
    --prefix=*) PREFIX=${1#--prefix=} ;;
    -v|--version)
      shift
      [ "$#" -gt 0 ] || die "--version requires a tag"
      VERSION=$1
      ;;
    --version=*) VERSION=${1#--version=} ;;
    --from-source) FROM_SOURCE=1 ;;
    --uninstall) UNINSTALL=1 ;;
    -h|--help)
      usage
      exit 0
      ;;
    -*)
      die "unknown option: $1 (try --help)"
      ;;
    *)
      PREFIX=$1
      ;;
  esac
  shift
done

bindir=$PREFIX/bin

if [ "$UNINSTALL" -eq 1 ]; then
  removed=0
  for bin in "$bindir/korr" "$bindir/korr.exe"; do
    if [ -f "$bin" ]; then
      rm -f "$bin"
      say "removed $bin"
      removed=1
    fi
  done
  if [ "$removed" -eq 0 ]; then
    say "korr not found in $bindir"
  fi
  if [ -f "$HOME/.local/share/korr/completion.bash" ]; then
    rm -f "$HOME/.local/share/korr/completion.bash"
    say "removed $HOME/.local/share/korr/completion.bash"
  fi
  exit 0
fi

os=$(uname -s)
arch=$(uname -m)
target=
ext=
name=korr

case "$os" in
  Linux)
    case "$arch" in
      x86_64|amd64) target=x86_64-unknown-linux-gnu; ext=tar.gz ;;
    esac
    ;;
  Darwin)
    case "$arch" in
      arm64|aarch64) target=aarch64-apple-darwin; ext=tar.gz ;;
    esac
    ;;
  MINGW*|MSYS*|CYGWIN*)
    case "$arch" in
      x86_64|amd64) target=x86_64-pc-windows-msvc; ext=zip; name=korr.exe ;;
    esac
    ;;
esac

fetch() {
  url=$1
  out=$2
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL -o "$out" "$url"
  elif command -v wget >/dev/null 2>&1; then
    wget -q -O "$out" "$url"
  else
    return 1
  fi
}

verify_sha256() {
  archive_path=$1
  asset_name=$2
  sums_path=$3
  expected=$(awk -v f="$asset_name" '$2 == f || $2 == "*" f { print $1; exit }' "$sums_path")
  [ -n "$expected" ] || die "SHA256SUMS has no entry for $asset_name"
  if command -v sha256sum >/dev/null 2>&1; then
    checksum=$(sha256sum "$archive_path") || die "could not hash $asset_name"
  elif command -v shasum >/dev/null 2>&1; then
    checksum=$(shasum -a 256 "$archive_path") || die "could not hash $asset_name"
  else
    die "sha256sum or shasum is required to verify $asset_name"
  fi
  actual=${checksum%% *}
  if [ "$actual" != "$expected" ]; then
    die "checksum mismatch for $asset_name (expected $expected, got $actual)"
  fi
  say "verified SHA256 checksum ($asset_name)"
}

install_from_source() {
  command -v cargo >/dev/null 2>&1 || die "cargo is required for --from-source (https://rustup.rs)"
  if [ "$VERSION" != latest ]; then
    say "building korr-cli at $VERSION from https://github.com/$REPO..."
    cargo install --git "https://github.com/$REPO" --tag "$VERSION" korr-cli --locked --root "$PREFIX" --force
  elif [ -f "./crates/korr-cli/Cargo.toml" ]; then
    say "building korr-cli from local checkout..."
    cargo install --path ./crates/korr-cli --locked --root "$PREFIX" --force
  else
    say "building korr-cli from https://github.com/$REPO..."
    cargo install --git "https://github.com/$REPO" korr-cli --locked --root "$PREFIX" --force
  fi
}

say "Korr installer"
say "  platform : $os $arch${target:+ ($target)}"
say "  version  : $VERSION"
say "  prefix   : $PREFIX"

if ! confirm "Proceed with installation?" "y"; then
  say "aborted"
  exit 0
fi

if [ "$FROM_SOURCE" -eq 1 ]; then
  install_from_source
else
  if [ -z "$target" ]; then
    warn "no prebuilt binary for $os $arch; falling back to cargo source install"
    install_from_source
  else
    asset="korr-$target.$ext"
    if [ "$VERSION" = "latest" ]; then
      base_url="https://github.com/$REPO/releases/latest/download"
    else
      base_url="https://github.com/$REPO/releases/download/$VERSION"
    fi
    tmpdir=$(mktemp -d)
    trap 'rm -rf "$tmpdir"' 0
    archive="$tmpdir/$asset"
    sums="$tmpdir/SHA256SUMS"

    say "downloading $asset..."
    if fetch "$base_url/$asset" "$archive" && [ -s "$archive" ]; then
      if fetch "$base_url/SHA256SUMS" "$sums" && [ -s "$sums" ]; then
        verify_sha256 "$archive" "$asset" "$sums"
      else
        die "could not fetch SHA256SUMS for $asset"
      fi

      case "$ext" in
        tar.gz) tar -xzf "$archive" -C "$tmpdir" ;;
        zip)
          if command -v unzip >/dev/null 2>&1; then
            unzip -q -o "$archive" -d "$tmpdir"
          else
            tar -xf "$archive" -C "$tmpdir"
          fi
          ;;
      esac

      src="$tmpdir/$name"
      if [ ! -f "$src" ]; then
        for candidate in "$tmpdir"/*/"$name"; do
          if [ -f "$candidate" ]; then
            src=$candidate
            break
          fi
        done
      fi
      [ -f "$src" ] || die "archive missing $name"

      mkdir -p "$bindir"
      cp "$src" "$bindir/$name"
      chmod +x "$bindir/$name"
    else
      warn "prebuilt download failed; falling back to cargo source install"
      install_from_source
    fi
  fi
fi

if [ -x "$bindir/$name" ]; then
  ver=$("$bindir/$name" --version) || die "cannot run $bindir/$name --version"
  say "installed $bindir/$name${ver:+ ($ver)}"
else
  die "installation completed but $bindir/$name is not executable"
fi

if [ "${SHELL:-}" != "" ]; then
  case "$SHELL" in
    */bash)
      completion_dir="$HOME/.local/share/korr"
      completion_file="$completion_dir/completion.bash"
      bashrc="$HOME/.bashrc"
      if mkdir -p "$completion_dir"; then
        completion_tmp="$completion_file.tmp.$$"
        if "$bindir/$name" completions bash > "$completion_tmp" && [ -s "$completion_tmp" ]; then
          if mv "$completion_tmp" "$completion_file"; then
            if [ ! -f "$bashrc" ] || ! grep -Fq '. "$HOME/.local/share/korr/completion.bash"' "$bashrc"; then
              if ! printf '\nif [ -r "$HOME/.local/share/korr/completion.bash" ]; then\n  . "$HOME/.local/share/korr/completion.bash"\nfi\n' >> "$bashrc"; then
                warn "could not enable Bash completion in $bashrc"
              fi
            fi
            say "installed Bash completion ($completion_file)"
          else
            rm -f "$completion_tmp"
            warn "could not install Bash completion; compiler installation is unaffected"
          fi
        else
          rm -f "$completion_tmp"
          warn "installed compiler does not provide Bash completions; skipping completion setup"
        fi
      else
        warn "could not create Bash completion directory; compiler installation is unaffected"
      fi
      ;;
  esac
fi

in_path=0
case ":${PATH:-}:" in
  *":$bindir:"*) in_path=1 ;;
esac

if [ "$in_path" -eq 0 ]; then
  rc_file=""
  case "${SHELL:-}" in
    */zsh) rc_file="$HOME/.zshrc" ;;
    */bash) rc_file="$HOME/.bashrc" ;;
  esac
  if [ -n "$rc_file" ] && [ -t 0 ] && [ "$YES" -eq 0 ]; then
    if confirm "Add $bindir to PATH in $rc_file?" "y"; then
      printf '\nexport PATH="%s:$PATH"\n' "$bindir" >> "$rc_file"
      say "updated $rc_file (restart shell or run: export PATH=\"$bindir:\$PATH\")"
    fi
  else
    say ""
    say "Add korr to your PATH:"
    say "  export PATH=\"$bindir:\$PATH\""
  fi
fi

if [ -x "./editors/install.sh" ] && [ -t 0 ] && [ "$YES" -eq 0 ]; then
  if confirm "Install Korr editor syntax highlighting (VS Code / Cursor)?" "n"; then
    ./editors/install.sh
  fi
fi

say ""
say "Get started:"
say "  korr doctor"
say "  korr new hello && cd hello && korr test && korr run"
