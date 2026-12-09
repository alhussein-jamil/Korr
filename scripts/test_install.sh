#!/bin/sh
set -eu
cd "$(dirname "$0")/.."

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' 0
mkdir -p "$tmp/bin" "$tmp/stage" "$tmp/home"
export PATH="$tmp/bin:$PATH" HOME="$tmp/home" SHELL=
export FIXTURES="$tmp"
asset=korr-x86_64-unknown-linux-gnu.tar.gz

cat > "$tmp/bin/uname" <<'EOF'
#!/bin/sh
case "$1" in
  -s) echo Linux ;;
  -m) echo x86_64 ;;
  *) exit 1 ;;
esac
EOF
cat > "$tmp/bin/curl" <<'EOF'
#!/bin/sh
cp "$FIXTURES/${4##*/}" "$3"
EOF
cat > "$tmp/bin/cargo" <<'EOF'
#!/bin/sh
printf '%s\n' "$@" > "$FIXTURES/cargo.args"
exit 1
EOF
cat > "$tmp/stage/korr" <<'EOF'
#!/bin/sh
test "$1" = --version || exit 1
echo 'korr fixture'
EOF
chmod +x "$tmp/bin/uname" "$tmp/bin/curl" "$tmp/bin/cargo" "$tmp/stage/korr"
tar -czf "$tmp/$asset" -C "$tmp/stage" korr

reject_unverified() {
  if sh install.sh --yes --prefix "$tmp/prefix" > "$tmp/output" 2>&1; then
    cat "$tmp/output" >&2
    echo "installer accepted an unverified archive" >&2
    exit 1
  fi
  grep -F "$1" "$tmp/output" >/dev/null
  test ! -e "$tmp/prefix/bin/korr"
  test ! -e "$tmp/cargo.args"
}

reject_unverified 'could not fetch SHA256SUMS'
printf 'not-in-this-release\n' > "$tmp/SHA256SUMS"
reject_unverified 'SHA256SUMS has no entry'
printf '%064d  %s\n' 0 "$asset" > "$tmp/SHA256SUMS"
reject_unverified 'checksum mismatch'

(cd "$tmp" && sha256sum "$asset" > SHA256SUMS)
sh install.sh --yes --prefix "$tmp/prefix" > "$tmp/output"
grep -F 'verified SHA256 checksum' "$tmp/output" >/dev/null
test "$("$tmp/prefix/bin/korr" --version)" = 'korr fixture'

rm "$tmp/$asset"
if sh install.sh --yes --version v0.3.0 --prefix "$tmp/prefix" > "$tmp/output" 2>&1; then
  echo 'installer ignored the failed source install' >&2
  exit 1
fi
grep -x -- '--tag' "$tmp/cargo.args" >/dev/null
grep -x -- 'v0.3.0' "$tmp/cargo.args" >/dev/null
