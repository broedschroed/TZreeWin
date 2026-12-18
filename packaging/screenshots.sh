#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Nimmt die Bilder der Webseite auf (site/bilder/). Legt Beispieldaten mit
# erfundenen Namen in einem temporären Ordner an, startet TZreeWin mit leerem
# Konfigurationsordner darauf, nimmt NUR dessen Fenster auf (import -window)
# und beendet nur den selbst gestarteten Prozess.
# Braucht: Xephyr, xdotool, xwininfo, xprop, ImageMagick (import, convert), optional optipng.
# Tastenfolgen (geteilter Bildschirm, Eingabezeile) brauchen xdotool; ohne
# xdotool laufen in einem eigenen, verschachtelten X-Server (Xephyr): Tasten
# gehen so nie an den echten Desktop.
set -eu
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
BIN="$ROOT/target/release/tzreewin"
OUT="$ROOT/site/bilder"
WORK="$(mktemp -d)"
DATA="$WORK/beispiel"
PID=""; XPID=""
cleanup() { [ -n "$PID" ] && kill "$PID" 2>/dev/null || true; [ -n "$XPID" ] && kill "$XPID" 2>/dev/null || true; rm -rf "$WORK"; }
trap cleanup EXIT
[ -x "$BIN" ] || { echo "erst bauen: cargo build --release -p tzreewin" >&2; exit 1; }
mkdir -p "$OUT" "$WORK/cfg" "$WORK/cache" "$WORK/home"

mk() { # Name, Größe in KiB, Zeitstempel
  mkdir -p "$(dirname "$DATA/$1")"
  head -c "$(( $2 * 1024 ))" /dev/zero | tr '\0' 'x' > "$DATA/$1"
  touch -d "$3" "$DATA/$1"
}
mk Urlaub/Strand-01.jpg 2300 "2025-08-03 10:12"
mk Urlaub/Strand-02.jpg 1900 "2025-08-03 10:40"
mk Urlaub/Reiseplan.txt 4 "2025-06-20 18:05"
mk Rechnungen/2025/Strom-Januar.pdf 86 "2025-02-02 09:00"
mk Rechnungen/2025/Strom-Februar.pdf 84 "2025-03-03 09:00"
mk Rechnungen/2025/Internet.pdf 61 "2025-04-11 14:30"
mk Musik/Album-Eins/01-Anfang.ogg 5100 "2024-11-05 20:15"
mk Musik/Album-Eins/02-Mitte.ogg 4700 "2024-11-05 20:15"
mk Musik/Album-Zwei/01-Ende.ogg 6200 "2024-12-24 08:00"
mk Projekte/Garten/Plan.odt 120 "2025-03-15 16:45"
mk Projekte/Garten/Pflanzen.csv 9 "2025-03-16 11:20"
mk Projekte/Umzug/Checkliste.md 3 "2025-09-01 07:55"
mk Musik/Album-Zwei/02-Lied.ogg 3900 "2024-12-24 08:00"
mk Musik/Playlist.m3u 1 "2025-01-09 19:00"
mk Rechnungen/2025/Versicherung.pdf 140 "2025-05-05 10:10"
mk Rechnungen/2024/Strom-Dezember.pdf 79 "2025-01-03 09:00"
mk Projekte/Garten/Skizze.png 410 "2025-03-18 13:05"
mk Projekte/Umzug/Kartons.csv 6 "2025-09-02 08:20"
mk Urlaub/Strand-03.jpg 2100 "2025-08-04 09:30"
mk Notizen.txt 2 "2025-10-10 12:00"
mk Einkaufsliste.txt 1 "2025-11-02 17:30"
mk Fotoalbum.zip 15400 "2025-09-14 21:00"
mkdir -p "$DATA/Vorlagen" "$DATA/Zum-Aufräumen"

# Verschachtelter X-Server: eigene Anzeige, kein Fenstermanager
DNUM=97
Xephyr ":$DNUM" -screen 1280x800 -ac >/dev/null 2>&1 &
XPID=$!
sleep 2
kill -0 "$XPID" 2>/dev/null || { echo "Xephyr startet nicht (Anzeige :$DNUM belegt?)" >&2; exit 1; }
export DISPLAY=":$DNUM"

# Der Pfad im Bild soll /home/beispiel heißen: in einem eigenen Mount-Namensraum
# (unshare, nur für diesen Prozess sichtbar) liegt ein leeres /home, darin die Daten.
cp "$BIN" "$WORK/tzreewin"   # /home wird im Namensraum verdeckt
BIN="$WORK/tzreewin"
export BIN DATA WORK
HOME=/home/beispiel XDG_CONFIG_HOME="$WORK/cfg" XDG_CACHE_HOME="$WORK/cache" \
  unshare -Urm bash -c 'mount -t tmpfs tmpfs /home && mkdir /home/beispiel \
    && cp -a "$DATA/." /home/beispiel/ && cd /home/beispiel && exec "$BIN" /home/beispiel' >/dev/null 2>&1 &
PID=$!

# Fenster-ID: nur ein sichtbares Fenster, das zu genau diesem Prozess gehört
WID=""
for _ in $(seq 1 50); do
  for id in $(xwininfo -root -tree | grep -o '0x[0-9a-f]\+' | sort -u); do
    p="$(xprop -id "$id" _NET_WM_PID 2>/dev/null | grep -o '[0-9]\+$' || true)"
    if [ "$p" = "$PID" ] && xwininfo -id "$id" | grep -q 'IsViewable'; then WID="$id"; break 2; fi
  done
  sleep 0.2
done
[ -n "$WID" ] || { echo "Fenster von Prozess $PID nicht gefunden" >&2; exit 1; }
sleep 3
xdotool windowfocus "$WID" 2>/dev/null || true

key() { # nur an die Anzeige des eigenen Xephyr, nur an das geprüfte Fenster
  [ "$DISPLAY" = ":$DNUM" ] || { echo "falsche Anzeige" >&2; exit 1; }
  xdotool key --clearmodifiers "$@"; sleep 0.5
}
shot() { # Name
  import -window "$WID" "$WORK/$1.png"
  convert "$WORK/$1.png" -strip -resize '1200x>' "$OUT/$1.png"
  command -v optipng >/dev/null && optipng -quiet "$OUT/$1.png" || true
  ls -l "$OUT/$1.png"
}

key asterisk; sleep 3                   # ganzen Zweig loggen
key Down Down Down Down Down            # Rechnungen
key t t t                               # Dateien markieren (weiter zum nächsten Verzeichnis)
key Up Up Up Up Up Up Up Up Up Up Up Up Up
shot start
key f; xdotool type --delay 80 '*.pdf'; sleep 0.5; shot eingabe
key Escape
key F8; sleep 1; shot geteilt
echo "Fertig."
