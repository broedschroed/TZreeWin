#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Rauchtest des Archiv-Browsers (Shift-F5), nicht Teil von `cargo test`. Läuft
# in einem eigenen, verschachtelten X-Server (Xephyr :97): Tasten gehen nie an
# den echten Desktop. HOME, die XDG-Ordner und XDG_RUNTIME_DIR zeigen in einen
# temporären Ordner, TZreeWin läuft mit eigenem Sitzungsbus (dbus-run-session,
# falls vorhanden): die echte Sitzung und Konfiguration bleiben unberührt. Alle
# Dateien liegen in einem temporären Ordner. Beendet nur die selbst gestarteten
# Prozesse.
#
# Prüft mit einem zip und einem tar.gz (gebaut mit python3):
#  1. Shift-F5 öffnet das Archiv als Baum, Navigation in ein Unterverzeichnis.
#  2. Eine Datei markiert, Alt-C mit "Relative": genau diese Datei im Ziel (cmp).
#  3. Zwei Dateien markiert, Alt-C mit "Current": mit dem Namen des Ordners.
#  4. Ein Zweig (Branch-Fenster, alles markiert), Alt-C relativ (zip) und
#     current (tar.gz): genau diese Dateien, byteweise (find, cmp).
#  5. Eine verbotene Taste (D) zeigt die Meldung, das Archiv bleibt unverändert.
#  6. V auf einem Mitglied zeigt den Text; die private Kopie ist danach weg.
#  7. Esc verlässt das Archiv: die Liste ist wieder da, der Baum unverändert.
# Braucht: Xephyr, xdotool, xwininfo, python3, ImageMagick (import, convert,
# compare). Bilder: $SHOTS (Vorgabe: ein temporärer Ordner, der am Ende bleibt).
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
command -v python3 >/dev/null || { echo "python3 fehlt" >&2; exit 1; }
mkdir -p "$DATA" "$WORK/cfg/tzreewin" "$WORK/cache" "$WORK/home/.local/share" \
  "$WORK/home/.local/state" "$WORK/run" "$WORK/src"
chmod 700 "$WORK/run"
BUS=()
command -v dbus-run-session >/dev/null && BUS=(dbus-run-session --)

# Die Mitglieder: in.txt, d/e.txt, d/f/g.txt, d/f/h.dat, z.dat. Inhalte
# stehen in $WORK/src (Vergleich byteweise); g.txt ist ein gut erkennbarer Text.
python3 -I - "$WORK/src" "$DATA" <<'PY'
import os, sys, tarfile, zipfile
src, data = sys.argv[1], sys.argv[2]
members = {
    "in.txt": b"inside the archive\n",
    "d/e.txt": b"deep e\n" * 3,
    "d/f/g.txt": b"MEMBER TEXT OF G\nsecond line of g\n" * 4,
    "d/f/h.dat": bytes(range(256)) * 3,
    "z.dat": b"zz\x00\xff" * 10,
}
for name, body in members.items():
    p = os.path.join(src, name)
    os.makedirs(os.path.dirname(p), exist_ok=True)
    with open(p, "wb") as f:
        f.write(body)
with zipfile.ZipFile(os.path.join(data, "pack.zip"), "w", zipfile.ZIP_DEFLATED) as z:
    for name in members:
        z.write(os.path.join(src, name), name)
with tarfile.open(os.path.join(data, "pack.tar.gz"), "w:gz") as t:
    for name in members:
        t.add(os.path.join(src, name), name)
PY
cp "$DATA/pack.zip" "$WORK/pack.zip.orig"
cp "$DATA/pack.tar.gz" "$WORK/pack.tar.gz.orig"
mkdir -p "$WORK/dest1" "$WORK/dest2" "$WORK/dest3" "$WORK/dest4"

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
  xdotool key --clearmodifiers "$@"; sleep 0.25
}
title() { xdotool getwindowname "$WID"; }
# Wartet (höchstens 6 s), bis der Fenstertitel auf $1 endet.
wait_title() {
  for _ in $(seq 1 30); do
    case "$(title)" in *"$1") return 0 ;; esac
    sleep 0.2
  done
  return 1
}
shot() { import -window "$WID" "$SHOTS/$1.png"; }
# Listenbereich links (10..90 % Höhe, 60 % Breite) ohne Uhr; unten mit Menü.
crop() { # Bild Name Bereich(list|low)
  local h w
  w="$(identify -format '%w' "$SHOTS/$1.png")"; h="$(identify -format '%h' "$SHOTS/$1.png")"
  case "$3" in
    list) convert "$SHOTS/$1.png" -crop "$((w * 60 / 100))x$((h * 80 / 100))+0+$((h * 10 / 100))" +repage "$SHOTS/$2.png" ;;
    low) convert "$SHOTS/$1.png" -crop "${w}x$((h * 90 / 100))+0+$((h * 10 / 100))" +repage "$SHOTS/$2.png" ;;
  esac
}
px() { # Bild1 Bild2: Anzahl unterschiedlicher Bildpunkte
  local n
  n="$(compare -metric AE -fuzz 5% "$SHOTS/$1.png" "$SHOTS/$2.png" null: 2>&1 || true)"
  n="${n%% *}"; echo "${n%.*}"
}
same() { [ "$(px "$1" "$2")" -lt 30 ]; } # kleine Toleranz
# Wartet, bis der Ausschnitt $3 von Bild $1 gleich/ungleich dem Bild $2 ist.
wait_shot() { # Name Vergleichsbild Bereich same|differ
  for _ in $(seq 1 25); do
    shot "$1"; crop "$1" "$1-c" "$3"
    if [ "$4" = same ]; then same "$1-c" "$2" && return 0; else same "$1-c" "$2" || return 0; fi
    sleep 0.2
  done
  return 1
}
# Gibt den Inhalt eines Ordners als sortierte Liste "Pfad Prüfsumme" aus.
tree_of() { (cd "$1" && find . -type f | LC_ALL=C sort | while read -r f; do echo "$f $(cksum < "$f")"; done); }
expect_tree() { # Ordner Beschreibung Dateien...  (Pfade relativ zu $WORK/src/$prefix)
  local dir="$1" desc="$2" prefix="$3"; shift 3
  local want got f
  want="$(for f in "$@"; do echo "./${f#"$prefix"} $(cksum < "$WORK/src/$f")"; done | LC_ALL=C sort)"
  for _ in $(seq 1 30); do
    got="$(tree_of "$dir")"
    [ "$got" = "$want" ] && break
    sleep 0.2
  done
  got="$(tree_of "$dir")"
  if [ "$got" = "$want" ]; then
    for f in "$@"; do cmp -s "$dir/${f#"$prefix"}" "$WORK/src/$f" || { fail "$desc: $f weicht ab"; return; }; done
    ok "$desc"
  else
    fail "$desc: erwartet
$want
gefunden
$got"
  fi
}
extract_to() { # Ordner Paths-Taste (r|c)
  key alt+c
  key ctrl+BackSpace
  xdotool type --delay 20 "$1"; sleep 0.2
  key Return
  key "$2"
  key Return
}
copies() { find "$WORK/run" -type f \( -name 'g.txt' -o -name 'e.txt' -o -name 'in.txt' \) 2>/dev/null; }

start
for _ in $(seq 1 25); do
  case "$(title)" in */daten) break ;; esac; sleep 0.2
done
key Return
wait_title "/daten/pack.zip" && ok "Dateifenster, pack.zip oben" || fail "Titel: $(title)"
shot list0; crop list0 list0-c list; crop list0 list0-low low

# 1. Archiv öffnen, in den Zweig d/f gehen
key shift+F5
shot top; crop top top-c list
same top-c list0-c && fail "Archivansicht gleich der Liste" || ok "Archivansicht unterscheidet sich von der Liste"
key Down
wait_title "/daten/pack.zip/d" && ok "Verzeichnis d im Archiv" || fail "Titel: $(title)"
key Down
wait_title "/daten/pack.zip/d/f" && ok "Verzeichnis d/f im Archiv" || fail "Titel: $(title)"
shot dirview
key Return
wait_title "/daten/pack.zip/d/f/g.txt" && ok "Dateifenster d/f (g.txt)" || fail "Titel: $(title)"
shot files; crop files files-low low

# 5. Verbotene Taste
key d
sleep 0.3
shot refused; crop refused refused-low low
same refused-low files-low && fail "keine Meldung nach der verbotenen Taste" || ok "verbotene Taste zeigt eine Meldung"
wait_title "/daten/pack.zip/d/f/g.txt" && ok "Archivansicht nach der verbotenen Taste unverändert" || fail "Titel: $(title)"
cmp -s "$DATA/pack.zip" "$WORK/pack.zip.orig" && ok "Archiv unverändert" || fail "Archiv verändert"

# 6. V auf einem Mitglied
[ -z "$(copies)" ] && ok "vor V keine private Kopie" || fail "Kopie vorab: $(copies)"
key v
for _ in $(seq 1 30); do [ -n "$(copies)" ] && break; sleep 0.2; done
[ "$(copies | wc -l)" -eq 1 ] && ok "V legt eine private Kopie an" || fail "Kopien: $(copies)"
sleep 0.5; shot view
crop view view-low low
same view-low files-low && fail "Betrachter zeigt nichts Neues" || ok "Betrachter sichtbar (Bild: view.png)"
key Escape
for _ in $(seq 1 30); do [ -z "$(copies)" ] && break; sleep 0.2; done
[ -z "$(copies)" ] && ok "Kopie nach dem Schließen des Betrachters weg" || fail "Kopie bleibt: $(copies)"
wait_title "/daten/pack.zip/d/f/g.txt" && ok "zurück im Dateifenster" || fail "Titel: $(title)"

# 2. Eine Datei markiert, Alt-C relativ
key t
extract_to "$WORK/dest1" r
expect_tree "$WORK/dest1" "zip: eine Datei, relativ" "d/f/" d/f/g.txt
# 3. Beide markiert (Ctrl-T), Alt-C current: mit dem Namen "f"
key ctrl+t
extract_to "$WORK/dest2" c
expect_tree "$WORK/dest2" "zip: zwei Dateien, current" "d/" d/f/g.txt d/f/h.dat

# 4. Zweig d im Branch-Fenster, alles markiert, relativ
key Escape
wait_title "/daten/pack.zip/d/f" && ok "Esc: Verzeichnisfenster im Archiv" || fail "Titel: $(title)"
key Up
wait_title "/daten/pack.zip/d" || fail "Titel: $(title)"
key b
for _ in $(seq 1 25); do case "$(title)" in */pack.zip/d/*) break ;; esac; sleep 0.2; done
key ctrl+t
shot branch
extract_to "$WORK/dest3" r
expect_tree "$WORK/dest3" "zip: Zweig d, relativ" "d/" d/e.txt d/f/g.txt d/f/h.dat

# 7. Verlassen: Dateifenster und Baum
key Escape # Dateifenster zu
key Escape # Archiv verlassen
sleep 0.3
shot left; crop left left-c list
wait_shot left2 list0-c list same && ok "Esc: die Liste ist wieder da, unverändert" || fail "Liste nach dem Verlassen anders (Bilder: left2.png)"
key Down
wait_title "/daten/pack.tar.gz" && ok "Echter Baum: Navigation in der Liste geht wieder" || fail "Titel: $(title)"
[ -z "$(copies)" ] && ok "keine private Kopie nach dem Verlassen" || fail "Kopie bleibt: $(copies)"

# tar.gz: Zweig d, current
key shift+F5
key Down
wait_title "/daten/pack.tar.gz/d" && ok "tar.gz: Verzeichnis d" || fail "Titel: $(title)"
key b
for _ in $(seq 1 25); do case "$(title)" in */pack.tar.gz/d/*) break ;; esac; sleep 0.2; done
key ctrl+t
extract_to "$WORK/dest4" c
expect_tree "$WORK/dest4" "tar.gz: Zweig d, current" "" d/e.txt d/f/g.txt d/f/h.dat
shot targz
key Escape; key Escape
sleep 0.3
key Up
wait_title "/daten/pack.zip" && ok "tar.gz verlassen, echte Liste" || fail "Titel: $(title)"
cmp -s "$DATA/pack.tar.gz" "$WORK/pack.tar.gz.orig" && cmp -s "$DATA/pack.zip" "$WORK/pack.zip.orig" \
  && ok "Archive unverändert" || fail "Archive verändert"
[ "$(ls "$DATA" | wc -l)" -eq 2 ] && ok "Ordner enthält nur die zwei Archive" || fail "Ordner: $(ls "$DATA")"
stop

echo "Bilder: $SHOTS"
[ "$FAILS" -eq 0 ] && echo "Alles in Ordnung." || { echo "$FAILS Fehler" >&2; exit 1; }
