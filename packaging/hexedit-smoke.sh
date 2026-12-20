#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Rauchtest des Hex-Editors im Betrachter, nicht Teil von `cargo test`. Läuft
# in einem eigenen, verschachtelten X-Server (Xephyr :97): Tasten gehen nie an
# den echten Desktop. HOME, die XDG-Ordner und XDG_RUNTIME_DIR zeigen in einen
# temporären Ordner, TZreeWin läuft mit eigenem Sitzungsbus (dbus-run-session,
# falls vorhanden): die echte Sitzung und Konfiguration bleiben unberührt. Alle
# Dateien liegen in einem temporären Ordner. Beendet nur die selbst gestarteten
# Prozesse.
#
# Prüft (V, H, E im Betrachter auf einer Binärdatei):
#  1. Hex-Ziffern im Hex-Bereich, Tab, ein Zeichen im Textbereich, Enter: die
#     Datei hat genau diese Bytes (cmp), der Betrachter zeigt sie (Bildvergleich
#     mit einer Datei, die von Anfang an diese Bytes hat), die Meldungszeile
#     zeigt die Meldung (Bild unterscheidet sich von Menü und Editor-Menü).
#  2. F8 und dann Esc: Datei unverändert, Editor-Menü weg.
#  3. Esc ohne F8: Datei unverändert.
#  4. Schreibgeschützte Datei (chmod 444; entfällt als root): Enter meldet
#     "Not saved:", Datei unverändert, der Editor bleibt offen.
# Braucht: Xephyr, xdotool, xwininfo, ImageMagick (import, convert, compare).
# Bilder: $SHOTS (Vorgabe: ein temporärer Ordner, der am Ende bleibt).
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="${BIN:-$ROOT/target/debug/tzreewin}"
WORK="$(mktemp -d)"
SHOTS="${SHOTS:-$(mktemp -d)}"
mkdir -p "$SHOTS"
DATA="$WORK/daten"
PID=""; TZPID=""; XPID=""
cleanup() {
  [ -n "$TZPID" ] && kill "$TZPID" 2>/dev/null || true
  [ -n "$PID" ] && kill "$PID" 2>/dev/null || true
  [ -n "$XPID" ] && kill "$XPID" 2>/dev/null || true
  chmod -R u+w "$WORK" 2>/dev/null || true
  rm -rf "$WORK"
}
trap cleanup EXIT
[ -x "$BIN" ] || { echo "erst bauen: cargo build -p tzreewin" >&2; exit 1; }
mkdir -p "$DATA" "$WORK/cfg/tzreewin" "$WORK/cache" "$WORK/home/.local/share" \
  "$WORK/home/.local/state" "$WORK/run"
chmod 700 "$WORK/run"
BUS=()
command -v dbus-run-session >/dev/null && BUS=(dbus-run-session --)

# 64 druckbare Bytes 0x30..0x6F; ORIG ist die Ausgangsdatei, NEU das Ergebnis.
mkbytes() { # Datei Hex-Bytes...
  local f="$1"; shift
  local b; : > "$f"
  for b in "$@"; do printf "\\x$b" >> "$f"; done
}
ALL=(); for i in $(seq 48 111); do ALL+=("$(printf '%02x' "$i")"); done
NEU=("${ALL[@]}"); NEU[0]=41; NEU[1]=42; NEU[2]=5a
mkbytes "$WORK/orig.bin" "${ALL[@]}"
mkbytes "$WORK/neu.bin" "${NEU[@]}"
# a-edit.bin wird je Lauf neu aus orig.bin kopiert; b-ref.bin hat von Anfang an
# die neuen Bytes (Vergleichsbild); c-ro.bin ist schreibgeschützt.
reset_files() {
  chmod u+w "$DATA"/*.bin 2>/dev/null || true
  cp "$WORK/orig.bin" "$DATA/a-edit.bin"
  cp "$WORK/neu.bin" "$DATA/b-ref.bin"
  cp "$WORK/orig.bin" "$DATA/c-ro.bin"
  chmod 444 "$DATA/c-ro.bin"
}
reset_files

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
for _ in $(seq 1 25); do
  kill -0 "$XPID" 2>/dev/null || break
  DISPLAY=":$DNUM" xdotool getmouselocation >/dev/null 2>&1 && break
  sleep 0.2
done
kill -0 "$XPID" 2>/dev/null || { echo "Xephyr startet nicht (Anzeige :$DNUM belegt?)" >&2; exit 1; }
export DISPLAY=":$DNUM"
export XDG_RUNTIME_DIR="$WORK/run"
# Kein Zugriff auf den echten Sitzungsbus und kein Autostart eines Busses über
# X11 (dbus-launch): ohne dbus-run-session zeigt die Adresse ins Leere.
export DBUS_SESSION_BUS_ADDRESS="unix:path=$WORK/run/kein-bus"
export NO_AT_BRIDGE=1

start() { # startet TZreeWin auf $DATA, setzt TZPID und WID
  : > "$WORK/cfg/tzreewin/config"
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
  xdotool key --clearmodifiers "$@"; sleep 0.3
}
title() { xdotool getwindowname "$WID"; }
shot() { import -window "$WID" "$SHOTS/$1.png"; }
# Bildausschnitte: die ersten Hex-Zeilen (64 Bytes = 4 Zeilen) und
# die zwei Menüzeilen unten. Fenster: 24 Zeilen sind nicht garantiert, daher
# nach Anteilen der Fensterhöhe: Text 4..18 %, Menüs untere 10 %.
crop() { # Bild Name Bereich(text|menu)
  local h w
  w="$(identify -format '%w' "$SHOTS/$1.png")"; h="$(identify -format '%h' "$SHOTS/$1.png")"
  case "$3" in
    text) convert "$SHOTS/$1.png" -crop "${w}x$((h * 14 / 100))+0+$((h * 4 / 100))" +repage "$SHOTS/$2.png" ;;
    menu) convert "$SHOTS/$1.png" -crop "${w}x$((h * 10 / 100))+0+$((h * 90 / 100))" +repage "$SHOTS/$2.png" ;;
  esac
}
px() { # Bild1 Bild2: Anzahl unterschiedlicher Bildpunkte
  local n
  n="$(compare -metric AE -fuzz 5% "$SHOTS/$1.png" "$SHOTS/$2.png" null: 2>&1 || true)"
  n="${n%% *}"; echo "${n%.*}"
}
same() { [ "$(px "$1" "$2")" -lt 30 ]; } # Uhr/Rauschen: kleine Toleranz
# Wartet, bis der Ausschnitt $3 von Bild $1 gleich/ungleich dem Bild $2 ist.
wait_shot() { # Name Vergleichsbild Bereich same|differ
  for _ in $(seq 1 25); do
    shot "$1"; crop "$1" "$1-c" "$3"
    if [ "$4" = same ]; then same "$1-c" "$2" && return 0; else same "$1-c" "$2" || return 0; fi
    sleep 0.2
  done
  return 1
}
files() { # ins Dateifenster, sobald der Zweig geloggt ist
  for _ in $(seq 1 25); do
    case "$(title)" in */a-edit.bin) return 0 ;; esac
    case "$(title)" in */daten) key Return ;; esac
    sleep 0.2
  done
  return 1
}
in_viewer() { # wartet auf Hex-Anzeige (Fenstertitel bleibt der Dateiname)
  key v; key h
}
same_file() { cmp -s "$1" "$2"; }

start
files && ok "Dateifenster auf a-edit.bin" || fail "Titel: $(title)"

# Vergleichsbild: b-ref.bin (die neuen Bytes von Anfang an) im Hex-Betrachter
key Down; in_viewer; shot ref; crop ref ref-text text; crop ref ref-menu menu
key Escape
key Up; in_viewer
shot orig; crop orig orig-text text; crop orig orig-menu menu
same orig-text ref-text && fail "Ausgangs- und Vergleichsbild gleich" || ok "Vergleichsbild unterscheidet sich"

# 1. Hex-Ziffern, Tab, Zeichen, Enter
key e
wait_shot edit1 orig-menu menu differ && ok "Editor-Menü sichtbar" || fail "Editor-Menü fehlt"
crop edit1 edit-menu menu; crop edit1 edit1-text text
xdotool type --delay 80 '4142'; sleep 0.3
key Tab
xdotool type --delay 80 'Z'; sleep 0.3
shot typed; crop typed typed-text text
same typed-text orig-text && fail "Änderungen nicht markiert" || ok "geänderte Bytes sind markiert"
same_file "$DATA/a-edit.bin" "$WORK/orig.bin" && ok "Datei vor Enter unverändert" || fail "Datei vor Enter verändert"
key Return
for _ in $(seq 1 25); do same_file "$DATA/a-edit.bin" "$WORK/neu.bin" && break; sleep 0.2; done
same_file "$DATA/a-edit.bin" "$WORK/neu.bin" && ok "Datei hat genau die neuen Bytes (cmp)" || fail "Dateiinhalt falsch: $(od -An -tx1 -N6 "$DATA/a-edit.bin")"
wait_shot saved edit-menu menu differ && ok "Editor-Menü weg" || fail "Editor-Menü bleibt"
crop saved saved-menu menu; crop saved saved-text text
same saved-menu orig-menu && fail "keine Meldung nach dem Speichern" || ok "Meldungszeile zeigt die Meldung"
same saved-text ref-text && ok "Betrachter zeigt die neuen Bytes" || fail "Betrachter zeigt andere Bytes ($(px saved-text ref-text) Bildpunkte)"
key Escape

# 2. F8, dann Esc: unverändert
reset_files; key F3; key v; key h
key e
xdotool type --delay 80 '4142'; sleep 0.3
key F8
key Escape
sleep 0.3
same_file "$DATA/a-edit.bin" "$WORK/orig.bin" && ok "F8, Esc: Datei unverändert" || fail "F8, Esc: Datei verändert"
shot f8; crop f8 f8-text text
same f8-text orig-text && ok "Anzeige wie vorher" || fail "Anzeige nach F8, Esc anders"

# 3. Esc ohne F8: unverändert
key e
xdotool type --delay 80 '4142'; sleep 0.3
key Escape
sleep 0.3
same_file "$DATA/a-edit.bin" "$WORK/orig.bin" && ok "Esc: Datei unverändert" || fail "Esc: Datei verändert"
shot esc; crop esc esc-text text
same esc-text orig-text && ok "Anzeige wie vorher" || fail "Anzeige nach Esc anders"
key Escape # Betrachter schließen

# 4. Schreibgeschützt
if [ "$(id -u)" -eq 0 ]; then
  echo "skip schreibgeschützte Datei (läuft als root)"
else
  key Down; key Down; in_viewer
  shot ro0; crop ro0 ro0-menu menu
  key e
  xdotool type --delay 80 '4142'; sleep 0.3
  shot ro1; crop ro1 ro1-menu menu; crop ro1 ro1-text text
  key Return
  wait_shot ro2 ro1-menu menu differ && ok "Meldung nach Enter (schreibgeschützt)" || fail "keine Meldung"
  same_file "$DATA/c-ro.bin" "$WORK/orig.bin" && ok "schreibgeschützte Datei unverändert" || fail "schreibgeschützte Datei verändert"
  crop ro2 ro2-text text
  same ro2-text ro1-text && ok "Editor bleibt offen mit den Änderungen" || fail "Anzeige nach Fehler anders"
  key Escape; key Escape
fi
stop

echo "Bilder: $SHOTS"
[ "$FAILS" -eq 0 ] && echo "Alles in Ordnung." || { echo "$FAILS Fehler" >&2; exit 1; }
