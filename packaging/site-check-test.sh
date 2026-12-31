#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Mutationstests für site-check.sh: jede Änderung muss abgelehnt, das Original angenommen werden.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
T="$(mktemp -d)"; trap 'rm -rf "$T"' EXIT
mkdir -p "$T/docs/handbuch"
cp -r "$ROOT/packaging" "$ROOT/site" "$T/"; cp "$ROOT/Cargo.toml" "$T/"
cp "$ROOT/docs/safety-survey.md" "$ROOT/docs/safety-survey.en.md" "$T/docs/"; cp "$ROOT/docs/handbuch/TZreeWin-Handbuch.pdf" "$ROOT/docs/handbuch/TZreeWin-Manual.pdf" "$T/docs/handbuch/"
[ -d "$ROOT/.superpowers" ] && cp -r "$ROOT/.superpowers" "$T/"
cp -r "$T/site" "$T/site.orig"
R=https://github.com/broedschroed/TZreeWin
fail=0
run() { bash "$T/packaging/site-check.sh" >/dev/null 2>&1; }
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
mutf "deutscher Seitentitel auf englischer Seite" en/index.html '<title>TZreeWin – a file manager for Linux and macOS</title>' '<title>TZreeWin – der Dateimanager</title>'
mutf "deutscher alt-Text auf englischer Seite" en/index.html 'alt="The main window' 'alt="Das Hauptfenster, das nicht'
mutf "deutscher Satz auf englischer Seite" en/motivation.html '<h2>Goals</h2>' '<p>Das ist nicht der Fall und wird nicht geprüft.</p><h2>Goals</h2>'
mutf "deutsche Menübeschriftung auf englischer Seite" en/index.html '>Requirements</a>' '>Systemvoraussetzungen</a>'
mutf "Menübeschriftung weicht ab" en/motivation.html '>Features</a>' '>Functions</a>'
mutf "deutsche Fußzeile auf englischer Seite" en/index.html 'License: GPL' 'Lizenz: GPL'
mutf "falsche Version in englischer Fußzeile" en/index.html 'TZreeWin version 0.15.0 ·' 'TZreeWin version 0.14.0 ·'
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
# Handbücher: muts NAME MELDUNG verlangt, dass die Ablehnung die erwartete Meldung enthält
muts() {
  if bash "$T/packaging/site-check.sh" 2>&1 | grep -qF -- "$2"; then echo "ok: '$1' abgelehnt"
  else echo "FEHLER: '$1' ohne Meldung '$2'"; fail=1; fi
}
edit() { python3 -I -c 'import sys; p,o,n=sys.argv[1:4]; t=open(p,encoding="utf-8").read(); assert o in t, o; open(p,"w",encoding="utf-8").write(t.replace(o,n,1))' "$T/site/$1" "$2" "$3" || fail=1; }
reset; edit en/index.html '../TZreeWin-Manual.pdf' '../TZreeWin-Handbuch.pdf'
muts "englische Seite verlinkt deutsches Handbuch" "en/index.html: PDF-Link auf TZreeWin-Handbuch.pdf"
reset; edit index.html 'href="TZreeWin-Handbuch.pdf"' 'href="TZreeWin-Manual.pdf"'
muts "deutsche Seite verlinkt englisches Handbuch" "index.html: PDF-Link auf TZreeWin-Manual.pdf"
reset; edit en/index.html 'href="../TZreeWin-Manual.pdf"' 'href="funktionen.html"'
muts "englische Startseite ohne Handbuch-Link" "en/index.html: Link auf TZreeWin-Manual.pdf fehlt"
reset; edit index.html 'href="TZreeWin-Handbuch.pdf"' 'href="funktionen.html"'
muts "deutsche Startseite ohne Handbuch-Link" "index.html: Link auf TZreeWin-Handbuch.pdf fehlt"
reset; edit en/index.html 'PDF, 71 pages' 'PDF, 76 pages'
muts "englische Seitenzahl falsch" "stimmt nicht mit TZreeWin-Manual.pdf"
reset; edit index.html 'PDF, 77 Seiten' 'PDF, 70 Seiten'
muts "deutsche Seitenzahl falsch" "stimmt nicht mit TZreeWin-Handbuch.pdf"
reset; printf 'x' >> "$T/site/TZreeWin-Manual.pdf"
muts "englisches PDF weicht ab" "site/TZreeWin-Manual.pdf weicht von"
reset; rm "$T/site/TZreeWin-Manual.pdf"
muts "englisches PDF fehlt" "site/TZreeWin-Manual.pdf fehlt"
reset; printf '/Author (x)' >> "$T/site/TZreeWin-Manual.pdf"
muts "englisches PDF mit Autor" "TZreeWin-Manual.pdf enthält /Author"
reset; LC_ALL=C sed -i 's|/Lang(en-GB)|/Lang(de-DE)|g' "$T/site/TZreeWin-Manual.pdf"
muts "englisches PDF mit deutscher Sprache" "TZreeWin-Manual.pdf: Sprache de-DE statt en"
reset; LC_ALL=C sed -i 's|/Lang(de-DE)|/Lang(en-US)|g' "$T/site/TZreeWin-Handbuch.pdf"
muts "deutsches PDF mit englischer Sprache" "TZreeWin-Handbuch.pdf: Sprache en-US statt de"
reset; edit en/index.html '</main>' '<p>An English manual is planned.</p></main>'
muts "englisches Handbuch wieder angekündigt" "en/index.html: kündigt das englische Handbuch noch als geplant an"
reset; edit index.html '</main>' '<p>Ein englisches Handbuch ist geplant.</p></main>'
muts "englisches Handbuch wieder angekündigt (deutsch)" "index.html: kündigt das englische Handbuch noch als geplant an"
mutf "englische Reste auf deutscher Seite" motivation.html '<h2>Ziele</h2>' '<p>The goals and the rest are not clear and not final.</p><h2>Ziele</h2>'
mutf "deutsche Seite fehlt Umschalter" motivation.html '<p class="lang">' '<p class="x">'
# Sicherheitsseite englisch
mutf "englischer Eintrag mit anderer Testzahl" en/sicherheit.html '<span class="tests">2 tests.</span></li>
<li id="a2">' '<span class="tests">3 tests.</span></li>
<li id="a2">'
mutf "englischer Eintrag fehlt" en/sicherheit.html '<li id="k3">' '<li id="k4">'
mutf "englischer Eintrag ohne auf-Anfrage-Angabe" en/sicherheit.html '9 tests, of which 1 with' '9 tests, with'
mutf "englische Gesamtzahl der Tests" en/sicherheit.html '1647 tests passed' '1646 tests passed'
mutf "englische Zahl der Tests auf Anfrage" en/sicherheit.html '16 tests run only on request' '15 tests run only on request'
mutf "englische Grenze mit anderer Kernversion" en/sicherheit.html 'Before Linux 5.8, the collected' 'Before Linux 5.9, the collected'
mutf "englischer Anker grenzen fehlt" en/sicherheit.html '<h2 id="grenzen">' '<h2 id="limits">'
mutf "englische Grenze fehlt" en/sicherheit.html '<li><strong>No trash.</strong> Deleting, Prune and overwriting are final.</li>' ''
mutf "englisches Datum weicht ab" en/sicherheit.html 'all passed on 2026-12-31' 'all passed on 2026-12-18'
# Englische Durchsicht weicht von der deutschen ab
mutd() {
  reset; cp "$ROOT/docs/safety-survey.en.md" "$T/docs/safety-survey.en.md"
  python3 -I - "$T/docs/safety-survey.en.md" "$2" "$3" <<'PY2'
import sys
p, old, new = sys.argv[1:4]; t = open(p, encoding="utf-8").read()
assert old in t, old; open(p, "w", encoding="utf-8").write(t.replace(old, new, 1))
PY2
  if run; then echo "FEHLER: '$1' wurde nicht abgelehnt"; fail=1; else echo "ok: '$1' abgelehnt"; fi
  cp "$ROOT/docs/safety-survey.en.md" "$T/docs/safety-survey.en.md"
}
mutd "Durchsicht: Testname geändert" '`delete_needs_a_confirmation`' '`delete_needs_confirmation`'
mutd "Durchsicht: Test als ignoriert markiert" '`busy_app_only_accepts_quit`.' '`busy_app_only_accepts_quit` (ignored).'
mutd "Durchsicht: Fundstelle geändert" '`tzw-core/src/ops.rs:1438`' '`tzw-core/src/ops.rs:1439`'
mutd "Durchsicht: Eintrag fehlt" '**K3. Archive listings' 'K3. Archive listings'
mutd "Durchsicht: Gesamtzahl" '| **total** | **1647** |' '| **total** | **1646** |'
mutd "Durchsicht: Zahl im Text geändert" 'after every 1000 files or 256 MiB' 'after every 1000 files or 512 MiB'
mutd "Durchsicht: Backtick-Angabe in einer Grenze geändert" '(system crash, `kill -9`,' '(system crash, `kill -15`,'
mutd "Durchsicht: deutscher Satz in der englischen Fassung" 'Prevents: endless nesting; a file overwritten by its own copy.' 'Prevents: endless nesting; a file overwritten by its own copy. Das ist nicht der Fall und wird nicht geprüft.'
mutd "Durchsicht: Grenze fehlt" '- **No trash.** Deleting, Prune and overwriting are final.
' ''

# englische Seite ohne deutsche Gegenseite
reset; cp "$T/site/en/index.html" "$T/site/en/zusatz.html"
if run; then echo "FEHLER: 'englische Seite ohne Gegenseite' wurde nicht abgelehnt"; fail=1; else echo "ok: 'englische Seite ohne Gegenseite' abgelehnt"; fi
# eine fehlende englische Seite muss abgelehnt werden
reset
rm "$T/site/en/sicherheit.html"
if run; then echo "FEHLER: fehlende englische Seite nicht abgelehnt"; fail=1; else echo "ok: fehlende englische Seite abgelehnt"; fi
exit $fail
