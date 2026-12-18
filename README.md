# TZreeWin

TZreeWin ist ein freier Nachbau des Dateimanagers ZTreeWin für Linux: ein
tastaturgesteuerter, baumbasierter Dateimanager mit Split-Screen, geschrieben
in Rust mit GTK 4. Er soll sich wie das Original verhalten (das Handbuch ist
die Spezifikation), ist aber kein Teil davon.

**Status:** v0.11.1. Neu gegenüber v0.11.0: die Projektwebseite im Ordner `site/`
(`site/index.html` öffnen). Neu in v0.11.0 gegenüber v0.10.1: ein PDF-Handbuch im Programm
(`F1` öffnet es an der Stelle, die zur Ansicht oder zum aktiven Befehl passt),
Verschieben löscht die Quelle erst, wenn die Kopie auf dem Datenträger liegt,
Dateibefehle wirken nur auf Dateien, die eingelesen wurden, der Datumsfilter
rechnet in Ortszeit, `O` fragt vor dem Start von Programmen nach, Programme
starten mit absolutem Pfad, `N` (New date) steht in den Menüzeilen.
Neu in v0.10.1: Statusmeldungen stehen unten im
Statistikfeld, die erste Menüzeile bleibt sichtbar (in kleinen Fenstern, im
geteilten Bildschirm und in Vollbild-Ansichten wie bisher in der Menüzeile).
Neu in v0.10.0 gegenüber v0.9.1: Verzeichnisse und Zweige
vergleichen (`C`, `Alt-C`: Treffer werden getaggt), Duplikate in Zweig-,
Showall- und Global-Fenstern filtern (`Alt-D`) und zwei Dateien in einem
externen Programm vergleichen (`J`, `Strg-J`, `Alt-J`; Konfiguration
`compare`, `alt_compare`).
Neu in v0.9.1 gegenüber v0.9.0: Die Einzelfragen beim Löschen und
bei der Umbenennen-Vorschau bewegen die Markierung mit und zeigen die Antworten
in der Dateiliste (Ja: Alarmfarbe, Nein: wie ungetaggt).
Neu in v0.9.0 gegenüber v0.8.2: Einzelabfrage beim Löschen
getaggter Dateien (`Strg-D`, mit `F4` abschaltbar), Vorschau beim Umbenennen
(`F4`), Groß-/Kleinschreibung im Umbenennen-Prompt (`Tab`, `Strg-Tab`), neues
Datum für Dateien und Verzeichnisse (`N`, `Strg-N`), Dateimanager im
markierten Verzeichnis (`O`).
Neu in v0.8.2 gegenüber v0.8.1: Befehle ausführen (`X`, `Alt-X`),
Terminal im markierten Verzeichnis (`Alt-T`), Entpacken mit `Shift-F5`.
Neu in v0.8.1 gegenüber v0.8.0: Zweig taggen (Strg-F7/F8/F9),
Filtervorschläge per Tab, Suche in getaggten Dateien (Strg-S), mitwandernde
Markierung bei Dateiaktionen, keine leeren Dateifenster, Zeichensatz im
Viewer (`C`).

## Bauen und starten

Voraussetzungen: Rust-Toolchain (rustup), ein C-Compiler als Linker und
`pkg-config` sowie die Systempakete
`build-essential pkg-config libgtk-4-dev libglib2.0-dev libpango1.0-dev libcairo2-dev`.

```
cargo run -p tzreewin -- VERZEICHNIS
cargo build --release -p tzreewin
cargo test --workspace
```

Für den Alltag installiert `packaging/install.sh` das Programm nach
`~/.local/bin/tzreewin` und legt einen Menüeintrag an. Zum Entfernen die
beiden Dateien löschen (`~/.local/share/applications/tzreewin.desktop`).

Für Ubuntu 24.04 und neuer, Linux Mint 22 und neuer und Debian 13 und neuer
(amd64) entsteht mit `bash packaging/deb.sh` ein Paket
`target/deb/tzreewin_<Version>_amd64.deb`; installiert wird es mit
`sudo apt install ./tzreewin_<Version>_amd64.deb`, entfernt mit
`sudo apt remove tzreewin`. Auf anderen Systemen baut man selbst (siehe oben).

## Editor

`E` öffnet den Standard-Texteditor des Desktops. Andere Programme stehen in
`~/.config/tzreewin/config` (gelesen beim Start; alle Schlüssel im Handbuch,
Kapitel Konfiguration):

```
editor = xed
alt_editor = x-terminal-emulator -e nano
terminal = gnome-terminal
```

`X` fragt nach einer Befehlszeile und führt sie im Verzeichnis der markierten
Datei bzw. des markierten Verzeichnisses aus (ohne Terminal; eine markierte
ausführbare Datei steht schon in der Zeile). `Alt-X` tut das in einem
Terminalfenster, das danach auf Enter wartet; mit leerer Zeile öffnet es nur
das Terminal. Im Verzeichnisfenster öffnet `Alt-T` ein Terminal im markierten
Verzeichnis. Welches Terminal: `terminal` in der Datei oben, sonst
`$TERMINAL`, die Einstellung des Desktops und zuletzt ein installiertes
(gnome-terminal, konsole, xterm ...). Ein Archiv entpackt `Shift-F5`.

`O` öffnet eine Datei mit der Anwendung des Desktops; ein Programm (oder eine
Datei, die der Desktop ausführen würde) startet erst nach der Frage
`Run <Name>?` und `Y`. Programme werden nur über absolute `PATH`-Einträge
gefunden und mit vollem Pfad gestartet; ein relativer Pfad wie `./x` in der
Konfiguration wird abgelehnt.

## Baum und Anzeige

`F6` klappt die Unterverzeichnisse des aktuellen Verzeichnisses zu und wieder
auf, `F5` tut das erst unterhalb der ersten Ebene; freigegeben wird dabei
nichts. In den Dateifenstern stehen die Endungen in einer eigenen Spalte,
`Shift-Links` und `Shift-Rechts` verschieben sie, am rechten Anschlag
entfällt sie. `?` oder `/` zeigt die erweiterte Statistik zum Laufwerk. Das
Fenster startet mit 110x40 Zeichen.

## Löschen, Umbenennen, Datum

`Strg-D` fragt bei getaggten Dateien (nach der Bestätigung) für jede Datei
einzeln nach: `Y` löscht sie, `N` lässt sie aus, `A` nimmt sie und alle
übrigen, `Esc` bricht alles ab. `F4` in der ersten Frage schaltet das für die
laufende Sitzung ab. Beim Umbenennen einer einzelnen Datei oder eines
Verzeichnisses wechselt `Tab` die Schreibung des Namens (`Strg-Tab` der
Endung): GROSS, klein, Wortanfänge, Original. `F4` zeigt vorab für jede Datei,
deren Name sich ändert, `alt → neu` und fragt nach. `N` (Dateifenster und
Verzeichnisfenster) und `Strg-N` (getaggte Dateien) setzen Datum und Uhrzeit:
neu setzen, verschieben (`+1d -2h e`) oder, bei `Strg-N`, durchzählen
(`F9` wechselt, `F7` wählt Schreib-, Zugriffs- oder beide Zeiten). Die
Erstellungszeit lässt sich unter Linux nicht setzen.

## Taggen und Suchen

Im Verzeichnisfenster taggt `Strg-F7` alle zum Filter passenden Dateien des
Verzeichnisses samt Unterverzeichnissen (zugeklappte ja, nicht eingelesene und
ausgeblendete nicht), `Strg-F8` enttaggt, `Strg-F9` kehrt um. In der
Filterzeile (`F`) eines Dateifensters setzt `Tab` reihum Filter aus der
markierten Datei ein: Name, Name mit beliebiger Endung, Endung, Größe,
Änderungsdatum (`Shift-Tab` rückwärts). Datumsangaben versteht der Filter als
`MM-TT-JJJJ` und als `JJJJ-MM-TT`, immer in Ortszeit; ein Filter mit `TODAY`
folgt dem Tageswechsel.

`Strg-S` im Dateifenster durchsucht die getaggten Dateien (Text, Hex oder
Unicode; ganze Datei, Anfang oder Ende) und enttaggt die ohne Treffer. „Any
case“ gilt auch für Umlaute (`ä` findet `Ä`). Nicht lesbare Dateien, auch
solche, die sich währenddessen in der Größe ändern oder nicht per
Memory-Mapping zu öffnen sind, bleiben getaggt und werden gezählt.

Im Viewer wählt `C` zwischen UTF-8, Latin-1 und Windows-1252 (`Shift-C`
rückwärts); `Strg-S` nimmt dieselbe Wahl, `F7` schaltet dort um.

Bei Suchen, Kopieren, Löschen und den anderen Dateiaktionen aus einem
Dateifenster bleibt die Liste stehen und die Markierung wandert mit; bedienbar
sind nur `Esc`, `Q` und `F1`. Bleibt danach keine Datei übrig, geht es zurück zum
Verzeichnisfenster; `Enter`, `B`, `S` und `G` öffnen kein leeres Dateifenster.

## Farben

`Strg-F10` öffnet den Farbbildschirm: Bereich wählen, `F5`/`F6` für Text- und
Hintergrundfarbe, `F3` speichert. Beliebige Farbwerte lassen sich in
`~/.config/tzreewin/colors` eintragen.

## Dokumentation

`F1` öffnet das Handbuch an der Stelle, die zur aktuellen Ansicht oder zum
offenen Befehl passt (Xreader und Evince springen dorthin), `Shift-F1` zeigt
Version und Lizenz. Die Quelle ist `docs/handbuch/TZreeWin-Handbuch.fodt` (LibreOffice
Writer); nach Änderungen `packaging/handbuch.sh` ausführen, dann neu
installieren. Das Skript braucht LibreOffice und dessen Python-Anbindung
(Debian: `python3-uno`). Das PDF ist im Programm enthalten.

- `docs/keymap-v1.md`: alle Tasten und ihr Stand.
- `docs/safety-survey.md`: alle Schutzmaßnahmen mit Fundstelle und Test, und
  ihre Grenzen.
- `docs/behaviour-notes.md`: wo das Handbuch Lücken ließ oder TZreeWin
  bewusst abweicht, bekannte Lücken, Sicherheitsentscheidungen und offene
  Punkte für den Alltagstest (auf Englisch).

## Lizenz und Herkunft

TZreeWin steht unter der GPL-3.0-or-later (siehe `LICENSE`).

Herkunft: „Clean-Room nach dem Handbuch, einigen Screenshots und meiner Erfahrung als langjähriger Nutzer, ohne verfügbares Programm, ohne Code oder Grafiken des Originals“.

Die Hilfedatei `ZTW.HLP` ist nicht Teil des
Repositorys und darf nicht eingecheckt werden (sie steht in `.gitignore`).
Weder Text noch Code noch Grafiken des Originals sind enthalten.

„ZTreeWin“ ist der Name eines Produkts von ZEDTEK. TZreeWin ist weder mit
ZEDTEK verbunden noch von ihr unterstützt oder autorisiert.

## Bekannte Lücken

- **RAR-Archive** werden nicht unterstützt: Es gibt keine freie (GPL-kompatible)
  RAR-Bibliothek (`unrar` hat eine unfreie Lizenz). TZreeWin erkennt RAR-Dateien
  und meldet „RAR archives are not supported“, statt sie zu öffnen.
- Archive werden in v1 nicht wie im Original mit Alt-F5 als Verzeichnisbaum
  geöffnet; Shift-F5 (und Alt-F5) entpackt stattdessen (siehe
  `docs/keymap-v1.md`). Eine Datei, die kein Archiv ist, öffnet es wie im
  Original im Viewer.
- ZIP-Namen mit Backslash (`ordner\datei.txt`, unter Windows erzeugt) werden
  als eine Datei mit `\` im Namen entpackt, nicht als Unterverzeichnis.
- TAR-Hardlinks werden als unabhängige Kopien entpackt (nur wenn das Ziel im
  selben Lauf entpackt wurde), symbolische Links und Gerätedateien gar nicht.
- Beim Entpacken bleiben mindestens min(max(5 %, 1 GiB), 10 %) des Dateisystems frei (jede
  Datei und jedes Verzeichnis zählt mindestens einen Block) und max(5 %, 10.000)
  der Inodes;
  sonst bricht es mit „not enough free space left for extraction, stopped“ ab.
- Zeiten vor 1970 werden in Archiven als 0 bzw. DOS-1980 gespeichert; eine
  plain-TAR-Datei, die genau an einer Mitgliedsgrenze abgeschnitten ist, wird
  nicht als beschädigt erkannt; Mitglieder über 8 GiB (pax-Größe) werden
  abgelehnt; Mitglieder aus der Liste ansehen und eine Baumansicht eines
  Archivs fehlen noch.
- Verzeichnisse: Anlegen (M), Umbenennen (R), Löschen leerer Verzeichnisse
  (D), Prune (Alt-P), Graft (Alt-G) und Mirror (Alt-M) gehen. Es fehlen die
  Zusatzoptionen von Alt-Prune sowie Alt-Copy/Alt-Move für Verzeichnisse.
- Graft auf ein anderes Dateisystem übernimmt Inhalt, Rechte und
  Änderungszeiten, aber nicht Eigentümer, erweiterte Attribute/ACLs, die
  Zeiten symbolischer Links und setuid/setgid/sticky von Dateien; Hardlinks
  werden zu einzelnen Dateien.
- Umbenennen: `%v` (Datenträgername), F5 „vorheriger Name“ und der
  Umbenennschutz fehlen.
- Nicht geplant: die Sync-Modi (F8) von Alt-Mirror, „As:“ (Umbenennen beim
  Kopieren), die Rückfrage je Datei bei vorhandenem Ziel (vorhandene Ziele
  bleiben getaggt und werden als Konflikt gemeldet), die Attribut-Optionen
  (F5/F6) beim Kopieren und das Einlesen/Freigeben während der Navigation
  (Ctrl-Links/Rechts).
- Ctrl-V (getaggte Dateien ansehen) fehlt.
- Viewer: nur lesend. Bearbeiten, Gather, Hex-Editor,
  Auto-Scroll, eXecute und Autoview fehlen.
- Split Screen: Shift-F8 (Tausch/Statistik), Ctrl-F6 (Tags zusammenführen)
  und die Optionen Same/Diff und Tab-Tausch fehlen.
- Archive: Mitglieder aus der Liste ansehen und die Baumansicht fehlen.
- Die Maus wird nicht unterstützt. Windows-spezifische Funktionen
  (Laufwerksbuchstaben, ZAAP, Drucken usw.) sind nicht vorgesehen.
- Die Eingabe-Verläufe liegen in `~/.config/tzreewin/history/` und bleiben
  über Neustarts erhalten. Im History-Fenster fehlen Suchen, Filtern und
  Sortieren.
- Die Verzeichnis-Lesezeichen (F11, `[` `]`) fehlen.
- Alt-F5 (Entpacken) fängt GNOME/Mutter ab (Fenster wird
  verkleinert), die Taste kommt dort nie im Programm an; Shift-F5 (und
  Alt-Shift-F5) tun dasselbe und funktionieren überall.
- Der Viewer nutzt Memory-Mapping mit einem process-weiten SIGBUS-Handler
  (unsafe); eine pread-basierte Alternative ist zurückgestellt.
