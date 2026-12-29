#!/bin/sh
# Cases for install.sh. Runs inside the container that dev/test/install.sh starts.
set -eu
export HOME=/tmp/home
mkdir -p "$HOME" /tmp/fake
touch "$HOME/.profile" "$HOME/.bashrc"

# The image has Python and no curl: this stands in for it, with the same options.
cat > /tmp/fake/curl <<'PY'
#!/usr/bin/env python3
import sys, urllib.request
_, _, url, _, out = sys.argv
try:
    data = urllib.request.urlopen(url).read()
except Exception as e:
    sys.exit(f"curl: {e}")
open(out, "wb").write(data)
PY
chmod +x /tmp/fake/curl
PATH=/tmp/fake:$PATH

die() { echo "FAIL $1"; cat /tmp/out; exit 1; }
passes() { name=$1; shift; "$@" >/tmp/out 2>&1 || die "$name"; }
refuses() { name=$1; shift; if "$@" >/tmp/out 2>&1; then die "$name"; fi; }
says() { grep -qF -- "$1" /tmp/out || die "$name: does not say $1"; }
as() {
  cat > /tmp/fake/uname <<FAKE
#!/bin/sh
[ "\$1" = -s ] && echo "$1" || echo "$2"
FAKE
  chmod +x /tmp/fake/uname
}
install() { sh /w/install/install.sh "$@"; }
piped() { sh -s -- "$@" < /w/install/install.sh; }

passes "latest" install
says "installed in $HOME/.local/bin"
says "export PATH=\"$HOME/.local/bin:\$PATH\""
[ "$(ls -A "$HOME/.local/bin")" = cz-rs ] || die "installs something else than cz-rs"
"$HOME/.local/bin/cz-rs" --version >/dev/null
passes "again, already on PATH" env PATH="$HOME/.local/bin:$PATH" sh /w/install/install.sh
if grep -q PATH /tmp/out; then die "prints PATH when it is not needed"; fi
passes "pinned, piped, folder with a space" piped --version v0.1.0 --to "/tmp/my tools"
says "installed in /tmp/my tools"
test -x "/tmp/my tools/cz-rs"
passes "another cz-rs first" env PATH="$HOME/.local/bin:$PATH" sh /w/install/install.sh --to /tmp/other
says "comes first on your PATH"

echo old > /tmp/other/cz-rs
refuses "damaged archive" install --version 0.1.1 --to /tmp/other
says "does not match its checksum, nothing was installed"
[ "$(cat /tmp/other/cz-rs)" = old ] || die "damaged archive replaced the old file"
refuses "unlisted archive" install --version 0.1.2 --to /tmp/none
says "does not list"
refuses "missing version" install --version 9.9.9 --to /tmp/none
says "that 9.9.9 release exists"
refuses "unknown option" install --force
says "unknown option --force"
refuses "option without a value" install --to
says "--to needs a value"

as Linux riscv64
refuses "unsupported system" install --to /tmp/none
says "no build for Linux riscv64"
as MINGW64_NT-10.0 x86_64
refuses "Git Bash" install --to /tmp/none
says "install.ps1"
as Darwin arm64
passes "macOS picks its own archive" install --to /tmp/mac
as Darwin x86_64
refuses "no Intel archive on the test server" install --to /tmp/none
says "x86_64-apple-darwin.tar.gz"
rm /tmp/fake/uname

head -c 2500 /w/install/install.sh > /tmp/half.sh
sh /tmp/half.sh --to /tmp/none >/tmp/out 2>&1 || true
[ ! -e /tmp/none ] || die "something refused was still installed"
[ ! -s "$HOME/.profile" ] && [ ! -s "$HOME/.bashrc" ] || die "a shell profile changed"
[ -z "$(find /tmp -maxdepth 1 -name 'tmp.*')" ] || die "temporary files are left"
