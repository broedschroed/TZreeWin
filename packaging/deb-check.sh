#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Checks the .deb package. Usage: bash packaging/deb-check.sh [file.deb]
# Without an argument the package is built (if missing) and also built twice
# to compare the result. Exit 0 = all fine, otherwise one FAIL line per error.
# Nothing is installed; the program is only started with --version.
set -u
cd "$(dirname "$0")/.."
ROOT="$PWD"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

FAILS=0
fail() { echo "FAIL: $*"; FAILS=$((FAILS + 1)); }
ok() { echo "ok:   $*"; }

MAINTAINER='TZreeWin <TZreeWin@broed.de>'
VERSION=$(sed -n '/^\[workspace.package\]/,/^\[/{s/^version *= *"\(.*\)"/\1/p}' Cargo.toml)
[ -n "$VERSION" ] || { echo "FAIL: version not found in Cargo.toml"; exit 1; }

DEB=${1:-}
if [ -z "$DEB" ]; then
    DEB="$ROOT/target/deb/tzreewin_${VERSION}_amd64.deb"
    # Always build fresh: an old .deb in target/deb may come from another commit.
    bash packaging/deb.sh >/dev/null 2>&1 || { echo "FAIL: deb.sh failed"; exit 1; }
fi
[ -f "$DEB" ] || { echo "FAIL: $DEB not found"; exit 1; }

TMP=$(mktemp -d)
trap 'rm -rf "$TMP"' EXIT
X="$TMP/x"
dpkg-deb -x "$DEB" "$X" || { echo "FAIL: cannot unpack $DEB"; exit 1; }
CTRL=$(dpkg-deb -f "$DEB")
field() { dpkg-deb -f "$DEB" "$1" 2>/dev/null; }

# (1) control fields
[ "$(field Package)" = tzreewin ] || fail "Package is '$(field Package)'"
[ "$(field Version)" = "$VERSION" ] || fail "Version '$(field Version)' differs from Cargo.toml '$VERSION'"
[ "$(field Architecture)" = amd64 ] || fail "Architecture is '$(field Architecture)'"
[ "$(field Maintainer)" = "$MAINTAINER" ] || fail "Maintainer is '$(field Maintainer)'"
DEPENDS=$(field Depends)
case "$DEPENDS" in *libgtk-4-1*) ;; *) fail "Depends lacks libgtk-4-1: '$DEPENDS'" ;; esac
case "$DEPENDS" in *libvte-2.91-gtk4-0*) ;; *) fail "Depends lacks libvte-2.91-gtk4-0 (embedded editor): '$DEPENDS'" ;; esac
GLIBC=$(ldd --version 2>/dev/null | sed -n '1s/.* //p')
NEED=$(printf '%s' "$DEPENDS" | sed -n 's/.*libc6 (>= \([0-9.]*\)).*/\1/p')
if [ -z "$NEED" ] || [ -z "$GLIBC" ]; then
    fail "cannot compare libc6 requirement ('$NEED') with build glibc ('$GLIBC')"
elif [ "$(printf '%s\n%s\n' "$NEED" "$GLIBC" | sort -V | tail -1)" != "$GLIBC" ]; then
    fail "libc6 (>= $NEED) is above the build glibc $GLIBC"
fi
[ "$FAILS" -eq 0 ] && ok "control fields"

# (2) contents: owners, modes, allowed files
F2=$FAILS
ALLOWED='./usr/bin/tzreewin
./usr/share/applications/tzreewin.desktop
./usr/share/icons/hicolor/scalable/apps/tzreewin.svg
./usr/share/doc/tzreewin/copyright
./usr/share/doc/tzreewin/changelog.gz'
while read -r mode owner _size _date _time name rest; do
    [ -n "$mode" ] || continue
    name=${name%% -> *}
    [ "$owner" = root/root ] || fail "owner of $name is $owner"
    [ "${mode:5:1}" = w ] && fail "group-writable mode $mode on $name"
    [ "${mode:8:1}" = w ] && fail "world-writable mode $mode on $name"
    case "$mode" in
        d*) case "$name" in ./|./usr|./usr/*) ;; *) fail "directory outside usr/: $name" ;; esac
            [ "$mode" = drwxr-xr-x ] || fail "directory mode $mode on $name" ;;
        -*) printf '%s\n' "$ALLOWED" | grep -qxF -- "$name" || fail "unexpected file $name"
            if [ "$name" = ./usr/bin/tzreewin ]; then [ "$mode" = -rwxr-xr-x ] || fail "binary mode $mode"
            else [ "$mode" = -rw-r--r-- ] || fail "file mode $mode on $name"; fi ;;
        *) fail "unexpected entry type $mode on $name" ;;
    esac
done < <(dpkg-deb -c "$DEB")
for f in $ALLOWED; do
    dpkg-deb -c "$DEB" | awk '{print $6}' | grep -qxF -- "$f" || fail "missing file $f"
done
[ "$FAILS" -eq "$F2" ] && ok "contents, owners, modes"

# (3) no private or build-machine strings anywhere
F3=$FAILS
SCAN="$TMP/scan"; mkdir -p "$SCAN/ctl"
dpkg-deb -e "$DEB" "$SCAN/ctl"
words=(/home/)
if [ -f .superpowers/site-forbidden.txt ]; then
    while IFS= read -r w; do [ -n "$w" ] && words+=("$w"); done < .superpowers/site-forbidden.txt
fi
{ find "$X" "$SCAN/ctl" -type f | while read -r f; do
      case "$f" in *.gz) zcat "$f" ;; *) strings -a "$f" ;; esac
  done; echo "$CTRL"; } > "$SCAN/all.txt" 2>/dev/null
for w in "${words[@]}"; do
    if [ "$w" = /home/ ]; then opt=-F; else opt=-iF; fi   # "Tab/Home/End" is not a path
    grep -q $opt -- "$w" "$SCAN/all.txt" && fail "forbidden text '$w' found in the package"
done
[ "$FAILS" -eq "$F3" ] && ok "no forbidden strings"

# (4) libraries and start
F4=$FAILS
BIN="$X/usr/bin/tzreewin"
if [ -x "$BIN" ]; then
    ldd "$BIN" | grep -i "not found" && fail "missing library (see above)"
    OUTV=$("$BIN" --version 2>&1) || fail "tzreewin --version failed: $OUTV"
    case "$OUTV" in *"$VERSION"*) ;; *) fail "--version prints '$OUTV', not $VERSION" ;; esac
else
    fail "binary missing or not executable"
fi
[ "$FAILS" -eq "$F4" ] && ok "libraries, --version"

# (5) desktop file and icon
F5=$FAILS
DESK="$X/usr/share/applications/tzreewin.desktop"
if command -v desktop-file-validate >/dev/null; then
    desktop-file-validate "$DESK" || fail "desktop-file-validate"
fi
grep -qx 'Icon=tzreewin' "$DESK" || fail "desktop file lacks Icon=tzreewin"
grep -qx 'Exec=tzreewin %f' "$DESK" || fail "desktop file lacks Exec=tzreewin %f"
[ -f "$X/usr/share/icons/hicolor/scalable/apps/tzreewin.svg" ] || fail "icon svg missing"
[ "$FAILS" -eq "$F5" ] && ok "desktop file, icon"

# (6) licences: every library listed, every licence has a text or a real reference
F6=$FAILS
COPY="$X/usr/share/doc/tzreewin/copyright"
if [ -f "$COPY" ]; then
    # Libraries in the binary: cargo tree, minus workspace members and
    # proc-macro crates (they run at build time and are not linked in).
    cargo metadata --format-version 1 --locked 2>/dev/null | python3 -I -c '
import json, sys
m = json.load(sys.stdin)
ws = set(m["workspace_members"])
for p in m["packages"]:
    if p["id"] in ws or any("proc-macro" in t["kind"] for t in p["targets"]):
        print(p["name"])' > "$TMP/skip.txt"
    cargo tree --locked -e normal --prefix none --target x86_64-unknown-linux-gnu 2>/dev/null |
        sed 's/ (.*//' | sort -u > "$TMP/tree.txt"
    [ -s "$TMP/tree.txt" ] && [ -s "$TMP/skip.txt" ] || fail "cargo tree/metadata gave nothing"
    while read -r name ver; do
        [ -n "$name" ] || continue
        grep -qxF "$name" "$TMP/skip.txt" && continue
        grep -qF "  $name ${ver#v}:" "$COPY" || fail "library $name ${ver#v} missing in copyright"
    done < "$TMP/tree.txt"
    grep -q '^License: GPL-3+' "$COPY" || fail "copyright lacks the GPL-3+ stanza"
    # licence names used by the libraries (split at " and ")
    grep -o '; used: [^;]*' "$COPY" | sed 's/^; used: //; s/ and /\n/g' | sort -u > "$TMP/used.txt"
    [ -s "$TMP/used.txt" ] || fail "no 'used:' licences found in copyright"
    while read -r lic; do
        [ -n "$lic" ] || continue
        body=$(awk -v l="License: $lic" '$0==l{f=1;next} /^$/{f=0} /^[A-Za-z]/{f=0} f' "$COPY")
        if ! grep -qxF "License: $lic" "$COPY"; then fail "no 'License: $lic' stanza"
        elif ref=$(printf '%s\n' "$body" | grep -o '/usr/share/common-licenses/[A-Za-z0-9+-]*\(\.[0-9]\+\)*' | head -1) && [ -n "$ref" ]; then
            [ -f "$ref" ] || fail "licence $lic points to $ref, which does not exist here"
        elif [ "$(printf '%s\n' "$body" | wc -l)" -lt 5 ]; then
            fail "licence $lic has neither a text nor a reference"
        fi
    done < "$TMP/used.txt"
else
    fail "copyright file missing"
fi
[ "$FAILS" -eq "$F6" ] && ok "licences"

# (7) reproducibility (only when this script builds the package itself)
if [ -z "${1:-}" ]; then
    F7=$FAILS
    dpkg-deb -c "$DEB" > "$TMP/list1.txt"
    SUM1=$(sha256sum < "$DEB")
    bash packaging/deb.sh >/dev/null 2>&1 || fail "second build failed"
    dpkg-deb -c "$DEB" > "$TMP/list2.txt"
    cmp -s "$TMP/list1.txt" "$TMP/list2.txt" || fail "file list or sizes differ between two builds"
    [ "$SUM1" = "$(sha256sum < "$DEB")" ] || fail "sha256 of the two builds differs"
    [ "$FAILS" -eq "$F7" ] && ok "two builds, same file list, sizes and sha256"
fi

if [ "$FAILS" -eq 0 ]; then echo "ALL OK"; exit 0; fi
echo "$FAILS check(s) failed"
exit 1
