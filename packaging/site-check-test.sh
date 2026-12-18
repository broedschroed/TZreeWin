#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Mutationstests für site-check.sh: jede Änderung muss abgelehnt, das Original angenommen werden.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
mkdir -p "$T/docs/handbuch"
cp -r "$ROOT/packaging" "$ROOT/site" "$T/"; cp "$ROOT/Cargo.toml" "$T/"
cp "$ROOT/docs/safety-survey.md" "$T/docs/"; cp "$ROOT/docs/handbuch/TZreeWin-Handbuch.pdf" "$T/docs/handbuch/"
[ -d "$ROOT/.superpowers" ] && cp -r "$ROOT/.superpowers" "$T/"
R=https://github.com/broedschroed/TZreeWin
fail=0
run() { bash "$T/packaging/site-check.sh" >/dev/null 2>&1; }
run || { echo "FEHLER: unveränderte Seite wird abgelehnt"; fail=1; }
cp "$T/site/index.html" "$T/index.orig"
mut() {  # Name, Ersatz für den Quelltext-Link
  cp "$T/index.orig" "$T/site/index.html"
  python3 -I - "$T/site/index.html" "$2" <<'PY'
import sys
p, new = sys.argv[1:3]; t = open(p, encoding="utf-8").read()
old = '<a href="https://github.com/broedschroed/TZreeWin">Quelltext auf GitHub</a></p>'
assert old in t; open(p, "w", encoding="utf-8").write(t.replace(old, new + "</p>", 1))
PY
  if run; then echo "FEHLER: '$1' wurde nicht abgelehnt"; fail=1; else echo "ok: '$1' abgelehnt"; fi
}
mut "fremder https-Link" '<a href="https://example.com/x">x</a>'
mut "anderes GitHub-Projekt" '<a href="https://github.com/other/x">x</a>'
mut "http statt https" '<a href="http://github.com/broedschroed/TZreeWin">x</a>'
mut "Namensvorsatz" '<a href="https://github.com/broedschroed/TZreeWinX/y">x</a>'
mut "externes Bild" '<img src="https://github.com/broedschroed/TZreeWin/a.png" width="1" height="1" alt="x">'
mut "target ohne noopener" '<a href="https://github.com/broedschroed/TZreeWin" target="_blank">x</a>'
cp "$T/index.orig" "$T/site/index.html"
mut "Verweis mit mailto" '<a href="mailto:a@b.de">x</a>'
exit $fail
