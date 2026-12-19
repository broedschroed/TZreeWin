#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Rauchtest des Konsolen-Editors im Fenster (editor = internal:...), nicht Teil
# von `cargo test`. Läuft in einem eigenen, verschachtelten X-Server (Xephyr
# :97): Tasten gehen nie an den echten Desktop. HOME und die XDG-Ordner zeigen
# in einen temporären Ordner, die echte Konfiguration bleibt unberührt.
# Beendet nur die selbst gestarteten Prozesse.
#
# Prüft:
#  1. nano: E auf einer Datei, Text tippen, Strg-O Enter, Strg-X: die Datei hat
#     den Text, die Liste ist wieder da (Bildvergleich) und Tasten gehen wieder
#     an TZreeWin (Pfeil runter wechselt die Datei im Fenstertitel). Solange
#     nano läuft, ändern Pfeiltasten den Titel nicht.
#  2. Editor endet mit Status 3: zurück zur Liste, Meldungszeile geändert.
#  3. Editor nicht vorhanden: Meldung, Liste bleibt bedienbar.
#  4. Fenster schließen, während nano läuft: nano bekommt SIGHUP und endet,
#     der geänderte Puffer landet in NAME.save.
# Braucht: Xephyr, xdotool, xwininfo, ImageMagick (import, compare), nano,
# python3 mit Xlib (Schließen-Anfrage ohne Fenstermanager).
# Bilder: $SHOTS (Vorgabe: ein temporärer Ordner, der am Ende bleibt).
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${BIN:-$ROOT/target/debug/tzreewin}"
WORK="$(mktemp -d)"
SHOTS="${SHOTS:-$(mktemp -d)}"
DATA="$WORK/daten"
PID=""; XPID=""
cleanup() {
  [ -n "$PID" ] && kill "$PID" 2>/dev/null || true
  [ -n "$XPID" ] && kill "$XPID" 2>/dev/null || true
  rm -rf "$WORK"
}
trap cleanup EXIT
[ -x "$BIN" ] || { echo "erst bauen: cargo build -p tzreewin" >&2; exit 1; }
NANO="$(command -v nano)" || { echo "nano fehlt" >&2; exit 1; }
mkdir -p "$DATA" "$WORK/cfg/tzreewin" "$WORK/cache" "$WORK/home/.local/share" "$WORK/home/.local/state"
printf 'alt\n' > "$DATA/a-notiz.txt"
printf 'zwei\n' > "$DATA/b-zweite.txt"
printf '#!/bin/sh\nexit 3\n' > "$WORK/ende3"
chmod +x "$WORK/ende3"

FAILS=0
ok() { echo "ok   $*"; }
fail() { echo "FEHLER $*" >&2; FAILS=$((FAILS + 1)); }

DNUM=97
Xephyr ":$DNUM" -screen 1280x800 -ac >/dev/null 2>&1 &
XPID=$!
sleep 2
kill -0 "$XPID" 2>/dev/null || { echo "Xephyr startet nicht (Anzeige :$DNUM belegt?)" >&2; exit 1; }
export DISPLAY=":$DNUM"

start() { # Konfigurationszeile: startet TZreeWin auf $DATA, setzt WID
  printf '%s\n' "$1" > "$WORK/cfg/tzreewin/config"
  HOME="$WORK/home" XDG_CONFIG_HOME="$WORK/cfg" XDG_CACHE_HOME="$WORK/cache" \
    XDG_DATA_HOME="$WORK/home/.local/share" XDG_STATE_HOME="$WORK/home/.local/state" \
    VISUAL= EDITOR= "$BIN" "$DATA" >"$WORK/log" 2>&1 &
  PID=$!
  WID=""
  for _ in $(seq 1 50); do
    for id in $(xdotool search --pid "$PID" 2>/dev/null || true); do
      xwininfo -id "$id" | grep -q IsViewable && { WID="$id"; break 2; }
    done
    sleep 0.2
  done
  [ -n "$WID" ] || { echo "Fenster von Prozess $PID nicht gefunden" >&2; exit 1; }
  sleep 2
  xdotool windowfocus "$WID" 2>/dev/null || true
}
stop() { kill "$PID" 2>/dev/null || true; wait "$PID" 2>/dev/null || true; PID=""; }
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
wait_back() { # wartet, bis Tasten wieder an TZreeWin gehen (Titel folgt Pfeil runter)
  local before; before="$(title)"
  for _ in $(seq 1 10); do
    key Down
    [ "$(title)" != "$before" ] && return 0
    sleep 0.5
  done
  return 1
}

# 1. nano
start "editor = internal:nano"
key Return                                    # ins Dateifenster
case "$(title)" in */a-notiz.txt) ok "Dateifenster auf a-notiz.txt" ;; *) fail "Titel: $(title)" ;; esac
shot liste
key e; sleep 1.5
shot nano
[ "$(differ liste nano)" -gt 50 ] && ok "Editorseite sichtbar" || fail "Editorseite nicht sichtbar"
key Down; key Tab; key Escape
case "$(title)" in */a-notiz.txt) ok "Tasten gehen an nano, nicht an TZreeWin" ;; *) fail "TZreeWin-Taste während nano: $(title)" ;; esac
key ctrl+End
xdotool type --delay 30 'MARKE-im-Fenster-42'; sleep 0.3
key ctrl+o; key Return; key ctrl+x; sleep 1
grep -q 'MARKE-im-Fenster-42' "$DATA/a-notiz.txt" && ok "Datei gespeichert" || fail "Text fehlt in der Datei"
shot zurueck
[ "$(differ liste zurueck)" -lt 30 ] && ok "Liste wieder sichtbar" || fail "Liste nicht wieder sichtbar"
wait_back && ok "Tasten gehen wieder an TZreeWin ($(title))" || fail "TZreeWin reagiert nicht"
stop

# 2. Editor endet mit Status 3
start "editor = internal:$WORK/ende3"
key Return
shot liste3
key e; sleep 1.5
shot status3
d="$(differ liste3 status3)"
[ "$d" -gt 0 ] && [ "$d" -lt 30 ] && ok "Liste mit Meldung (Status 3)" || fail "Status 3: Unterschied $d"
wait_back && ok "Tasten gehen nach Status 3 an TZreeWin" || fail "TZreeWin reagiert nach Status 3 nicht"
stop

# 3. Editor nicht vorhanden
start "editor = internal:gibt-es-nicht-tzw"
key Return
shot liste4
key e; sleep 1
shot fehlt
d="$(differ liste4 fehlt)"
[ "$d" -gt 0 ] && [ "$d" -lt 30 ] && ok "Meldung: kein Editor" || fail "kein Editor: Unterschied $d"
wait_back && ok "Tasten gehen nach der Meldung an TZreeWin" || fail "TZreeWin reagiert nach der Meldung nicht"
stop

# 4. Fenster schließen, während nano läuft
start "editor = internal:nano"
key Return; key e; sleep 1.5
xdotool type --delay 30 'ungespeichert'; sleep 0.3
NPID="$(pgrep -P "$PID" -x nano || true)"
[ -n "$NPID" ] && ok "nano läuft ($NPID)" || fail "nano läuft nicht"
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
for _ in $(seq 1 25); do kill -0 "$PID" 2>/dev/null || break; sleep 0.2; done
kill -0 "$PID" 2>/dev/null && fail "Fenster schließt nicht" || ok "Fenster geschlossen"
wait "$PID" 2>/dev/null || true; PID=""
if [ -n "$NPID" ]; then
  for _ in $(seq 1 25); do kill -0 "$NPID" 2>/dev/null || break; sleep 0.2; done
  kill -0 "$NPID" 2>/dev/null && { fail "nano läuft weiter"; kill "$NPID" 2>/dev/null || true; } || ok "nano beendet"
fi
ls "$DATA"/a-notiz.txt*.save >/dev/null 2>&1 && ok "Puffer in $(cd "$DATA" && ls a-notiz.txt*.save)" || fail "keine .save-Datei"

echo "Bilder: $SHOTS"
[ "$FAILS" -eq 0 ] && echo "Alles in Ordnung." || { echo "$FAILS Fehler" >&2; exit 1; }
