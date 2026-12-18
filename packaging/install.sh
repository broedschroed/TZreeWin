#!/bin/sh
# SPDX-License-Identifier: GPL-3.0-or-later
# Builds TZreeWin and installs it for the current user:
#   ~/.local/bin/tzreewin, a menu entry and its icon.
set -eu
cd "$(dirname "$0")/.."
[ -f "$HOME/.cargo/env" ] && . "$HOME/.cargo/env"
cargo build --release -p tzreewin
bin="$HOME/.local/bin/tzreewin"
apps="${XDG_DATA_HOME:-$HOME/.local/share}/applications"
# install(1) replaces the file, so a running TZreeWin keeps working.
install -D -m 755 target/release/tzreewin "$bin"
icons="${XDG_DATA_HOME:-$HOME/.local/share}/icons/hicolor/scalable/apps"
mkdir -p "$apps"
install -D -m 644 packaging/tzreewin.svg "$icons/tzreewin.svg"
sed "s|@BIN@|\"$bin\"|" packaging/tzreewin.desktop > "$apps/tzreewin.desktop"
echo "Installed $bin, $apps/tzreewin.desktop and $icons/tzreewin.svg"
