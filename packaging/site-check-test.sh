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
cp -r "$T/site" "$T/site.orig"
R=https://github.com/broedschroed/TZreeWin
fail=0
# --allow-missing-en ist vorläufig (Aufbau der englischen Seiten); Task 4 entfernt die Option.
run() { bash "$T/packaging/site-check.sh" --allow-missing-en >/dev/null 2>&1; }
reset() { rm -rf "$T/site"; cp -r "$T/site.orig" "$T/site"; }
run || { echo "FEHLER: unveränderte Seite wird abgelehnt"; fail=1; }

# mutf NAME DATEI ALT NEU: ersetzt ALT durch NEU (erstes Vorkommen) und erwartet Ablehnung
mutf() {
  reset
  python3 -I - "$T/site/$2" "$3" "$4" <<'PY'
import sys
p, old, new = sys.argv[1:4]; t = open(p, encoding="utf-8").read()
assert old in t, old; open(p, "w", encoding="utf-8").write(t.replace(old, new, 1))
PY
  if run; then echo "FEHLER: '$1' wurde nicht abgelehnt"; fail=1; else echo "ok: '$1' abgelehnt"; fi
}
LINK='<a href="https://github.com/broedschroed/TZreeWin">Quelltext auf GitHub</a></p>'
mut() { mutf "$1" index.html "$LINK" "$2</p>"; }
mut "fremder https-Link" '<a href="https://example.com/x">x</a>'
mut "anderes GitHub-Projekt" '<a href="https://github.com/other/x">x</a>'
mut "http statt https" '<a href="http://github.com/broedschroed/TZreeWin">x</a>'
mut "Namensvorsatz" '<a href="https://github.com/broedschroed/TZreeWinX/y">x</a>'
mut "externes Bild" '<img src="https://github.com/broedschroed/TZreeWin/a.png" width="1" height="1" alt="x">'
mut "target ohne noopener" '<a href="https://github.com/broedschroed/TZreeWin" target="_blank">x</a>'
mut "Verweis mit mailto" '<a href="mailto:a@b.de">x</a>'

# Zweisprachigkeit
mutf "Umschalter deutsch zeigt auf falsche Seite" index.html 'href="en/index.html" hreflang="en"' 'href="en/motivation.html" hreflang="en"'
mutf "Umschalter englisch zeigt auf falsche Seite" en/index.html 'href="../index.html" hreflang="de"' 'href="../motivation.html" hreflang="de"'
mutf "Umschalter ohne aria-current" en/index.html '<span aria-current="true">English</span>' '<span>English</span>'
mutf "Umschalter: aktuelle Sprache als Link" index.html '<span aria-current="true">Deutsch</span>' '<a href="index.html" aria-current="true">Deutsch</a>'
mutf "Umschalter fehlt" en/motivation.html '<p class="lang">' '<p class="x">'
mutf "Umschalter zeigt falsche Sprachnamen" en/index.html '>Deutsch</a> |' '>German</a> |'
mutf "lang-Attribut falsch" en/index.html '<html lang="en">' '<html lang="de">'
mutf "hreflang fehlt" en/index.html '<link rel="alternate" hreflang="de" href="../index.html">' ''
mutf "hreflang falsches Ziel" index.html 'hreflang="en" href="en/index.html"' 'hreflang="en" href="en/motivation.html"'
mutf "englische Überschriftenebene weicht ab" en/motivation.html '<h2>Goals</h2>' '<h3>Goals</h3>'
mutf "englische id-Menge weicht ab" en/index.html '<figure id="screenshot">' '<figure id="screenshot2">'
mutf "deutsche Herkunftsformel auf englischer Seite" en/motivation.html '<h2>Goals</h2>' '<p>Clean-Room nach dem Handbuch, einigen Screenshots und meiner Erfahrung als langjähriger Nutzer, ohne verfügbares Programm, ohne Code oder Grafiken des Originals</p><h2>Goals</h2>'
mutf "abweichende englische Herkunftsformel" en/motivation.html '<h2>Goals</h2>' '<p>Clean-room implementation based on the manual and my own experience, without code of the original.</p><h2>Goals</h2>'
mutf "deutsche Überschrift auf englischer Seite" en/motivation.html '<h2>Goals</h2>' '<h2>Ziele und Rest</h2>'
mutf "deutscher Seitentitel auf englischer Seite" en/index.html '<title>TZreeWin – a Linux file manager</title>' '<title>TZreeWin – der Dateimanager</title>'
mutf "deutscher alt-Text auf englischer Seite" en/index.html 'alt="The main window' 'alt="Das Hauptfenster, das nicht'
mutf "deutscher Satz auf englischer Seite" en/motivation.html '<h2>Goals</h2>' '<p>Das ist nicht der Fall und wird nicht geprüft.</p><h2>Goals</h2>'
mutf "deutsche Menübeschriftung auf englischer Seite" en/index.html '>Requirements</a>' '>Systemvoraussetzungen</a>'
mutf "Menübeschriftung weicht ab" en/motivation.html '>Features</a>' '>Functions</a>'
mutf "deutsche Fußzeile auf englischer Seite" en/index.html 'License: GPL' 'Lizenz: GPL'
mutf "falsche Version in englischer Fußzeile" en/index.html 'TZreeWin version 0.11.1 ·' 'TZreeWin version 0.11.0 ·'
mutf "englische Fußzeile ohne XTGold" en/motivation.html 'ZTreeWin and XTGold; neither' 'ZTreeWin; neither'
mutf "Zahl in einer Zeile geändert" en/funktionen.html 'jump to 10 % to 90 %' 'jump to 20 % to 90 %'
mutf "Zahl in Code geändert" en/funktionen.html '(<code>644</code>)' '(<code>755</code>)'
mutf "Tabellenzeile fehlt" en/funktionen.html '<tr><td>Mouse</td>' '<tr hidden="x"><td>Mouse</td>'
mutf "Taste geändert" en/funktionen.html '<kbd>Ctrl-H</kbd>' '<kbd>Ctrl-K</kbd>'
mutf "Status geändert" en/funktionen.html 'is operated only from the keyboard. Deliberately left out.' 'is operated only from the keyboard. Deferred.'
mutf "deutsches Statuswort" en/funktionen.html 'Bookmarks for directories</td><td data-label="Key"><kbd>[</kbd> <kbd>]</kbd> <kbd>Alt-Left</kbd> <kbd>Alt-Right</kbd> <kbd>F11</kbd></td><td data-label="Explanation">Deferred.' 'Bookmarks for directories</td><td data-label="Key"><kbd>[</kbd> <kbd>]</kbd> <kbd>Alt-Left</kbd> <kbd>Alt-Right</kbd> <kbd>F11</kbd></td><td data-label="Explanation">Zurückgestellt.'
mutf "deutsches data-label" en/funktionen.html '<td data-label="Key"><kbd>Q</kbd>' '<td data-label="Taste"><kbd>Q</kbd>'
mutf "Verweis auf anderen Anker" en/funktionen.html '<a href="#angepasst">' '<a href="#neu">'
mutf "deutscher Satz in Anführungszeichen" en/motivation.html '<h2>Goals</h2>' '<p>“Das ist nicht der Fall und wird nicht geprüft.”</p><h2>Goals</h2>'
mutf "deutsches Wort mit Umlaut" en/motivation.html '<h2>Goals</h2>' '<p>Gelöscht.</p><h2>Goals</h2>'
mutf "Einschränkung entfernt (Zahl der Zeilen)" en/funktionen.html '<h3>Viewer</h3>' '<h3>Viewer</h3><table><tr><td>x</td></tr></table>'
mutf "PDF-Link ohne (German)" en/index.html '(German, PDF' '(PDF'
mutf "englische Reste auf deutscher Seite" motivation.html '<h2>Ziele</h2>' '<p>The goals and the rest are not clear and not final.</p><h2>Ziele</h2>'
mutf "deutsche Seite fehlt Umschalter" motivation.html '<p class="lang">' '<p class="x">'
# englische Seite ohne deutsche Gegenseite
reset; cp "$T/site/en/index.html" "$T/site/en/zusatz.html"
if run; then echo "FEHLER: 'englische Seite ohne Gegenseite' wurde nicht abgelehnt"; fail=1; else echo "ok: 'englische Seite ohne Gegenseite' abgelehnt"; fi
# ohne --allow-missing-en müssen die noch fehlenden englischen Seiten abgelehnt werden
reset
if bash "$T/packaging/site-check.sh" >/dev/null 2>&1; then echo "FEHLER: fehlende englische Seiten ohne Option nicht abgelehnt"; fail=1; else echo "ok: fehlende englische Seiten ohne Option abgelehnt"; fi
exit $fail
