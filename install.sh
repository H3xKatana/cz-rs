#!/bin/sh
# Installs cz-rs and cz for this user on Linux or macOS. No sudo, no change to shell profiles.
#   sh install.sh [--version 0.1.0] [--to <folder>]
# CZ_RS_RELEASES replaces the releases URL, for a mirror or a test.
set -eu

fail() {
  echo "error: $*" >&2
  exit 1
}

fetch() { # <url> <file>
  if command -v curl >/dev/null 2>&1; then
    curl -fsSL "$1" -o "$2"
  elif command -v wget >/dev/null 2>&1; then
    wget -q "$1" -O "$2"
  else
    fail "curl or wget is needed. Install one and run this again"
  fi
}

sha256() {
  if command -v sha256sum >/dev/null 2>&1; then
    sha256sum <"$1"
  elif command -v shasum >/dev/null 2>&1; then
    shasum -a 256 <"$1"
  else
    fail "sha256sum or shasum is needed to verify the download. Install one and run this again"
  fi
}

target() {
  system=$(uname -s) machine=$(uname -m)
  # A shell under Rosetta reports x86_64 on an Apple Silicon Mac.
  if [ "$system" = Darwin ] && [ "$(sysctl -n sysctl.proc_translated 2>/dev/null)" = 1 ]; then
    machine=arm64
  fi
  case "$system $machine" in
    "Linux x86_64" | "Linux amd64") echo x86_64-unknown-linux-musl ;;
    "Linux aarch64" | "Linux arm64") echo aarch64-unknown-linux-musl ;;
    "Darwin x86_64") echo x86_64-apple-darwin ;;
    "Darwin arm64") echo aarch64-apple-darwin ;;
    MINGW* | MSYS* | CYGWIN*) fail "this is Windows. Run install.ps1 in PowerShell" ;;
    *) fail "no build for $system $machine. Build it: cargo install --locked --git https://github.com/H3xKatana/cz-rs cz-rs" ;;
  esac
}

# A function, so a download of this script that stops halfway runs nothing.
main() {
  version='' to=''
  while [ $# -gt 0 ]; do
    case "$1" in
      --version | --to)
        [ $# -ge 2 ] || fail "$1 needs a value"
        if [ "$1" = --to ]; then to=$2; else version=${2#v}; fi
        shift 2
        ;;
      *) fail "unknown option $1. Use --version <version> or --to <folder>" ;;
    esac
  done
  [ -n "$to" ] || to="${HOME:?HOME is not set, use --to <folder>}/.local/bin"

  archive="cz-rs-$(target).tar.gz"
  releases=${CZ_RS_RELEASES:-https://github.com/H3xKatana/cz-rs/releases}
  if [ -n "$version" ]; then
    url="$releases/download/v$version"
  else
    url="$releases/latest/download"
  fi

  work=$(mktemp -d)
  trap 'rm -rf "$work"' EXIT
  trap 'exit 1' HUP INT TERM
  fetch "$url/SHA256SUMS" "$work/SHA256SUMS" ||
    fail "cannot download $url/SHA256SUMS. Check your network, and that ${version:-a} release exists: $releases"
  want=$(awk -v name="$archive" '$2 == name || $2 == "*" name { print $1 }' "$work/SHA256SUMS")
  [ -n "$want" ] || fail "SHA256SUMS does not list $archive, nothing was installed"
  fetch "$url/$archive" "$work/$archive" || fail "cannot download $url/$archive"
  got=$(sha256 "$work/$archive")
  got=${got%% *}
  [ "$got" = "$want" ] ||
    fail "$archive does not match its checksum, nothing was installed. Expected $want, got $got"

  mkdir "$work/new"
  tar -xzf "$work/$archive" -C "$work/new" cz cz-rs
  shown=$("$work/new/cz-rs" --version) || fail "the downloaded cz-rs does not run here, nothing was installed"
  mkdir -p "$to"
  to=$(cd "$to" && pwd)
  # Written beside the old file, then renamed over it, so a running cz-rs is not disturbed.
  for name in cz cz-rs; do
    cp "$work/new/$name" "$to/.$name.new"
    chmod 755 "$to/.$name.new"
    mv -f "$to/.$name.new" "$to/$name"
  done
  echo "ok $shown installed in $to"

  found=$(command -v cz-rs || true)
  if [ "$found" != "$to/cz-rs" ]; then
    [ -z "$found" ] || echo "note: $found comes first on your PATH"
    echo "Add this line to your shell profile, then open a new terminal:"
    echo "  export PATH=\"$to:\$PATH\""
  fi
  echo "next: run cz-rs setup in a repository"
}

main "$@"
