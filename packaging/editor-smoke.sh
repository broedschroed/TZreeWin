#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Rauchtest des Konsolen-Editors im Fenster (editor = internal:...), nicht Teil
# von `cargo test`. Läuft in einem eigenen, verschachtelten X-Server (Xephyr
# :97): Tasten gehen nie an den echten Desktop. HOME, die XDG-Ordner und
# XDG_RUNTIME_DIR zeigen in einen temporären Ordner, TZreeWin läuft mit eigenem
# Sitzungsbus (dbus-run-session, falls vorhanden): die echte Sitzung und
# Konfiguration bleiben unberührt. Beendet nur die selbst gestarteten Prozesse.
#
# Prüft:
#  1. nano: E auf einer Datei, Text tippen, Strg-Umschalt-V fügt die
#     Zwischenablage ein, Strg-O Enter, Strg-X: die Datei hat beides, die Liste
#     ist wieder da (Bildvergleich) und Tasten gehen ohne Klick wieder an
#     TZreeWin (Pfeil runter wechselt die Datei im Fenstertitel). Solange nano
#     läuft, ändern Pfeil, Tab und Esc den Titel nicht.
#  2. Editor endet mit Status 3: zurück zur Liste, Meldung im Meldungsfeld.
#  3. Editor nicht vorhanden: Meldung im Meldungsfeld, Liste bleibt bedienbar.
#  4. Fenster schließen, während nano läuft: nano bekommt SIGHUP und endet,
#     der geänderte Puffer landet in NAME.save.
# Braucht: Xephyr, xdotool, xwininfo, ImageMagick (import, convert, compare),
# nano, python3 mit Xlib (Schließen-Anfrage ohne Fenstermanager) und GTK 3 über
# gi (Zwischenablage auf :97).
# Bilder: $SHOTS (Vorgabe: ein temporärer Ordner, der am Ende bleibt).
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${BIN:-$ROOT/target/debug/tzreewin}"
WORK="$(mktemp -d)"
SHOTS="${SHOTS:-$(mktemp -d)}"
mkdir -p "$SHOTS"
DATA="$WORK/daten"
PID=""; TZPID=""; XPID=""; CPID=""
cleanup() {
  [ -n "$CPID" ] && kill "$CPID" 2>/dev/null || true
  [ -n "$TZPID" ] && kill "$TZPID" 2>/dev/null || true
  [ -n "$PID" ] && kill "$PID" 2>/dev/null || true
  [ -n "$XPID" ] && kill "$XPID" 2>/dev/null || true
  rm -rf "$WORK"
}
trap cleanup EXIT
[ -x "$BIN" ] || { echo "erst bauen: cargo build -p tzreewin" >&2; exit 1; }
command -v nano >/dev/null || { echo "nano fehlt" >&2; exit 1; }
mkdir -p "$DATA" "$WORK/cfg/tzreewin" "$WORK/cache" "$WORK/home/.local/share" \
  "$WORK/home/.local/state" "$WORK/run"
chmod 700 "$WORK/run"
printf 'alt\n' > "$DATA/a-notiz.txt"
printf 'zwei\n' > "$DATA/b-zweite.txt"
printf '#!/bin/sh\nexit 3\n' > "$WORK/ende3"
chmod +x "$WORK/ende3"
BUS=()
command -v dbus-run-session >/dev/null && BUS=(dbus-run-session --)

FAILS=0
ok() { echo "ok   $*"; }
fail() { echo "FEHLER $*" >&2; FAILS=$((FAILS + 1)); }

DNUM=97
# Anzeige :97 gehört schon jemandem: nichts senden, nicht starten.
if [ -e "/tmp/.X$DNUM-lock" ] || [ -e "/tmp/.X11-unix/X$DNUM" ]; then
  echo "Anzeige :$DNUM ist belegt (/tmp/.X$DNUM-lock); abgebrochen" >&2; exit 1
fi
Xephyr ":$DNUM" -screen 1280x800 -ac >/dev/null 2>&1 &
XPID=$!
sleep 2
kill -0 "$XPID" 2>/dev/null || { echo "Xephyr startet nicht (Anzeige :$DNUM belegt?)" >&2; exit 1; }
export DISPLAY=":$DNUM"
export XDG_RUNTIME_DIR="$WORK/run"
# Kein Zugriff auf den echten Sitzungsbus und kein Autostart eines Busses über
# X11 (dbus-launch): ohne dbus-run-session zeigt die Adresse ins Leere.
export DBUS_SESSION_BUS_ADDRESS="unix:path=$WORK/run/kein-bus"
export NO_AT_BRIDGE=1

start() { # Konfigurationszeile: startet TZreeWin auf $DATA, setzt TZPID und WID
  printf '%s\n' "$1" > "$WORK/cfg/tzreewin/config"
  HOME="$WORK/home" XDG_CONFIG_HOME="$WORK/cfg" XDG_CACHE_HOME="$WORK/cache" \
    XDG_DATA_HOME="$WORK/home/.local/share" XDG_STATE_HOME="$WORK/home/.local/state" \
    VISUAL= EDITOR= "${BUS[@]+"${BUS[@]}"}" "$BIN" "$DATA" >"$WORK/log" 2>&1 &
  PID=$!
  TZPID=""; WID=""
  for _ in $(seq 1 50); do
    if [ ${#BUS[@]} -gt 0 ]; then TZPID="$(pgrep -P "$PID" -x tzreewin || true)"; else TZPID="$PID"; fi
    for id in $( [ -n "$TZPID" ] && xdotool search --pid "$TZPID" 2>/dev/null || true); do
      xwininfo -id "$id" | grep -q IsViewable && { WID="$id"; break 2; }
    done
    sleep 0.2
  done
  [ -n "$WID" ] || { echo "Fenster von Prozess $PID nicht gefunden" >&2; exit 1; }
  xdotool windowfocus "$WID" 2>/dev/null || true
}
stop() {
  kill "$TZPID" 2>/dev/null || true
  wait "$PID" 2>/dev/null || true
  PID=""; TZPID=""
}
key() { # nur an die Anzeige des eigenen Xephyr
  [ "$DISPLAY" = ":$DNUM" ] || { echo "falsche Anzeige" >&2; exit 1; }
  xdotool key --clearmodifiers "$@"; sleep 0.4
}
title() { xdotool getwindowname "$WID"; }
shot() { import -window "$WID" "$SHOTS/$1.png"; }
# Anteil unterschiedlicher Bildpunkte in Promille
differ() { # Bild1 Bild2
  local px total
  px="$(compare -metric AE -fuzz 10% "$SHOTS/$1.png" "$SHOTS/$2.png" null: 2>&1 || true)"
  px="${px%% *}"
  total="$(identify -format '%[fx:w*h]' "$SHOTS/$1.png")"
  echo $(( ${px%.*} * 1000 / total ))
}
# Unterschiedliche Bildpunkte im Meldungsfeld (unten rechts, über den
# Befehlszeilen; ohne Uhr)
panel_differ() { # Bild1 Bild2
  local i
  for i in "$1" "$2"; do
    convert "$SHOTS/$i.png" -gravity SouthEast -crop 236x110+4+44 +repage "$WORK/p-$i.png"
  done
  local px
  px="$(compare -metric AE -fuzz 10% "$WORK/p-$1.png" "$WORK/p-$2.png" null: 2>&1 || true)"
  px="${px%% *}"
  echo "${px%.*}"
}
shot_until() { # Name Vergleichsbild Prüfung(differ|panel_differ) Mindestwert
  for _ in $(seq 1 25); do
    shot "$1"
    [ "$($3 "$2" "$1")" -ge "$4" ] && return 0
    sleep 0.2
  done
  return 1
}
files() { # ins Dateifenster, sobald der Zweig geloggt ist
  for _ in $(seq 1 25); do
    case "$(title)" in */a-notiz.txt) return 0 ;; esac
    case "$(title)" in */daten) key Return ;; esac
    sleep 0.2
  done
  return 1
}
wait_nano() { # setzt NPID, sobald nano läuft
  NPID=""
  for _ in $(seq 1 25); do
    NPID="$(pgrep -P "$TZPID" -x nano || true)"
    [ -n "$NPID" ] && { sleep 0.5; return 0; }
    sleep 0.2
  done
  return 1
}
wait_back() { # wartet, bis Tasten wieder an TZreeWin gehen (Titel folgt Pfeil runter)
  local before; before="$(title)"
  for _ in $(seq 1 10); do
    key Down
    [ "$(title)" != "$before" ] && return 0
    sleep 0.5
  done
  return 1
}

# Zwischenablage auf :97 (gehört einem eigenen kleinen GTK-3-Prozess)
python3 -I -c '
import gi
gi.require_version("Gtk", "3.0")
from gi.repository import Gtk, Gdk
c = Gtk.Clipboard.get(Gdk.SELECTION_CLIPBOARD)
c.set_text("EINGEFUEGT-77", -1)
Gtk.main()' >/dev/null 2>&1 &
CPID=$!

# 1. nano
start "editor = internal:nano"
files && ok "Dateifenster auf a-notiz.txt" || fail "Titel: $(title)"
shot liste
key e
wait_nano && ok "nano läuft" || fail "nano startet nicht"
shot_until nano liste differ 50 && ok "Editorseite sichtbar" || fail "Editorseite nicht sichtbar"
key Down; key Tab; key Escape
case "$(title)" in */a-notiz.txt) ok "Tasten gehen an nano, nicht an TZreeWin" ;; *) fail "TZreeWin-Taste während nano: $(title)" ;; esac
key ctrl+End
xdotool type --delay 30 'MARKE-im-Fenster-42 '; sleep 0.3
key ctrl+shift+v; sleep 0.5
key ctrl+o; key Return; key ctrl+x
for _ in $(seq 1 25); do kill -0 "$NPID" 2>/dev/null || break; sleep 0.2; done
grep -q 'MARKE-im-Fenster-42' "$DATA/a-notiz.txt" && ok "Datei gespeichert" || fail "Text fehlt in der Datei"
grep -q 'EINGEFUEGT-77' "$DATA/a-notiz.txt" && ok "Strg-Umschalt-V fügt ein" || fail "Einfügen fehlt in der Datei"
for _ in $(seq 1 25); do shot zurueck; [ "$(differ liste zurueck)" -lt 30 ] && break; sleep 0.2; done
[ "$(differ liste zurueck)" -lt 30 ] && ok "Liste wieder sichtbar" || fail "Liste nicht wieder sichtbar"
# Ohne Klick: die erste Listentaste muss wirken (Fokus wieder bei TZreeWin)
before="$(title)"; key Down
[ "$(title)" != "$before" ] && ok "Pfeil runter wirkt sofort ($(title))" || fail "TZreeWin reagiert nicht"
stop

# 2. Editor endet mit Status 3
start "editor = internal:$WORK/ende3"
files || fail "Titel: $(title)"
shot liste3
key e
shot_until status3 liste3 panel_differ 300 && ok "Meldung im Meldungsfeld (Status 3)" || fail "Status 3: keine Meldung"
[ "$(differ liste3 status3)" -lt 30 ] && ok "Liste wieder sichtbar" || fail "Liste nach Status 3 nicht sichtbar"
wait_back && ok "Tasten gehen nach Status 3 an TZreeWin" || fail "TZreeWin reagiert nach Status 3 nicht"
stop

# 3. Editor nicht vorhanden
start "editor = internal:gibt-es-nicht-tzw"
files || fail "Titel: $(title)"
shot liste4
key e
shot_until fehlt liste4 panel_differ 300 && ok "Meldung: kein Editor" || fail "kein Editor: keine Meldung"
wait_back && ok "Tasten gehen nach der Meldung an TZreeWin" || fail "TZreeWin reagiert nach der Meldung nicht"
stop

# 4. Fenster schließen, während nano läuft
start "editor = internal:nano"
files || fail "Titel: $(title)"
key e
wait_nano && ok "nano läuft ($NPID)" || fail "nano läuft nicht"
xdotool type --delay 30 'ungespeichert'; sleep 0.3
python3 -I - "$WID" <<'EOF'
import sys
from Xlib import X, display, protocol
d = display.Display()
w = d.create_resource_object("window", int(sys.argv[1], 0))
proto, delete = d.intern_atom("WM_PROTOCOLS"), d.intern_atom("WM_DELETE_WINDOW")
ev = protocol.event.ClientMessage(window=w, client_type=proto, data=(32, [delete, X.CurrentTime, 0, 0, 0]))
w.send_event(ev)
d.flush()
EOF
for _ in $(seq 1 25); do kill -0 "$TZPID" 2>/dev/null || break; sleep 0.2; done
kill -0 "$TZPID" 2>/dev/null && fail "Fenster schließt nicht" || ok "Fenster geschlossen"
wait "$PID" 2>/dev/null || true; PID=""; TZPID=""
if [ -n "$NPID" ]; then
  for _ in $(seq 1 25); do kill -0 "$NPID" 2>/dev/null || break; sleep 0.2; done
  kill -0 "$NPID" 2>/dev/null && { fail "nano läuft weiter"; kill "$NPID" 2>/dev/null || true; } || ok "nano beendet"
fi
ls "$DATA"/a-notiz.txt*.save >/dev/null 2>&1 && ok "Puffer in $(cd "$DATA" && ls a-notiz.txt*.save)" || fail "keine .save-Datei"

echo "Bilder: $SHOTS"
[ "$FAILS" -eq 0 ] && echo "Alles in Ordnung." || { echo "$FAILS Fehler" >&2; exit 1; }
