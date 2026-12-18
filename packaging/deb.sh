#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds target/deb/tzreewin_<version>_amd64.deb (needs cargo, dpkg-dev,
# fakeroot, python3). Prints the path of the package. Nothing is installed.
set -eu
cd "$(dirname "$0")/.."
ROOT="$PWD"
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"

MAINTAINER='TZreeWin <TZreeWin@broed.de>'
VERSION=$(sed -n '/^\[workspace.package\]/,/^\[/{s/^version *= *"\(.*\)"/\1/p}' Cargo.toml)
[ -n "$VERSION" ] || { echo "deb.sh: version not found in Cargo.toml" >&2; exit 1; }

# Same inputs, same package: file times come from the last commit.
SOURCE_DATE_EPOCH=$(git log -1 --format=%ct 2>/dev/null || echo 0)
export SOURCE_DATE_EPOCH

# Build paths of this machine must not end up in the binary (panic
# messages carry source paths): remap them, and build in a separate target
# folder so the flags do not disturb the normal build cache.
SYSROOT=$(rustc --print sysroot)
US=$(printf '\037')   # cargo splits CARGO_ENCODED_RUSTFLAGS on 0x1f, so paths may contain spaces
unset RUSTFLAGS
export CARGO_ENCODED_RUSTFLAGS="--remap-path-prefix=${CARGO_HOME:-$HOME/.cargo}=/cargo${US}--remap-path-prefix=$SYSROOT=/rustc${US}--remap-path-prefix=$ROOT=/build"
export CARGO_TARGET_DIR="$ROOT/target/deb-build"
cargo build --release --locked -p tzreewin

OUT="$ROOT/target/deb"
STAGE="$OUT/stage"
WORK="$OUT/work"
rm -rf "$STAGE" "$WORK"
mkdir -p "$STAGE/DEBIAN" "$WORK/debian"
DOC="$STAGE/usr/share/doc/tzreewin"
install -d -m 755 "$STAGE/usr/bin" "$STAGE/usr/share/applications" \
    "$STAGE/usr/share/icons/hicolor/scalable/apps" "$DOC"

install -m 755 "$CARGO_TARGET_DIR/release/tzreewin" "$STAGE/usr/bin/tzreewin"
strip --strip-unneeded "$STAGE/usr/bin/tzreewin"
sed 's|@BIN@|tzreewin|' packaging/tzreewin.desktop > "$STAGE/usr/share/applications/tzreewin.desktop"
chmod 644 "$STAGE/usr/share/applications/tzreewin.desktop"
install -m 644 packaging/tzreewin.svg "$STAGE/usr/share/icons/hicolor/scalable/apps/tzreewin.svg"
python3 -I packaging/licenses.py > "$DOC/copyright"
chmod 644 "$DOC/copyright"

# Changelog in Debian format; the date is the commit date, so repeated
# builds are identical.
DATE=$(date -R -u -d "@$SOURCE_DATE_EPOCH")
{
    echo "tzreewin ($VERSION) unstable; urgency=low"
    echo
    echo "  * Release."
    echo
    echo " -- $MAINTAINER  $DATE"
} | gzip -9n > "$DOC/changelog.gz"
chmod 644 "$DOC/changelog.gz"

# Depends from the shared libraries (the "Umleitungen"/diversion warnings about
# ld-linux on usr-merged systems are expected and harmless) of the binary. dpkg-shlibdeps wants a
# debian/control and debian/substvars in the current directory.
cat > "$WORK/debian/control" <<CTL
Source: tzreewin
Section: utils
Priority: optional
Maintainer: $MAINTAINER
Standards-Version: 4.6.2

Package: tzreewin
Architecture: amd64
Description: stub
CTL
(cd "$WORK" && dpkg-shlibdeps -O -e"$STAGE/usr/bin/tzreewin" > substvars.out)
DEPENDS=$(sed -n 's/^shlibs:Depends=//p' "$WORK/substvars.out")
[ -n "$DEPENDS" ] || { echo "deb.sh: dpkg-shlibdeps gave no Depends" >&2; exit 1; }

# Installed-Size like dpkg-gencontrol: KiB per file rounded up, 1 per directory
# (independent of the build filesystem).
SIZE=$(find "$STAGE" -path "$STAGE/DEBIAN" -prune -o -printf '%y %s\n' |
       awk '$1=="f"{s+=int(($2+1023)/1024)} $1=="d"{s+=1} END{print s}')
cat > "$STAGE/DEBIAN/control" <<CTL
Package: tzreewin
Version: $VERSION
Architecture: amd64
Maintainer: $MAINTAINER
Installed-Size: $SIZE
Depends: $DEPENDS
Suggests: xreader | evince | okular, x-terminal-emulator, meld | kdiff3
Section: utils
Priority: optional
Description: Keyboard-driven two-pane file manager
 Tastaturgesteuerter Dateimanager mit Verzeichnisbaum.
 .
 TZreeWin shows a directory tree and a file list side by side and is
 operated entirely from the keyboard: copy, move, rename, compare, pack
 and unpack, log several drives at once.
 .
 TZreeWin zeigt Verzeichnisbaum und Dateiliste nebeneinander und wird
 vollständig mit der Tastatur bedient. Das Handbuch steckt im Programm (F1).
CTL
chmod 644 "$STAGE/DEBIAN/control"

find "$STAGE" -type d -exec chmod 755 {} +
find "$STAGE" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +

DEB="$OUT/tzreewin_${VERSION}_amd64.deb"
rm -f "$DEB"
fakeroot dpkg-deb --root-owner-group --build "$STAGE" "$DEB" >&2
echo "$DEB"
