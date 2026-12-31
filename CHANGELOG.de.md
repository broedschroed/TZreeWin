# Änderungen

English version: [CHANGELOG.md](CHANGELOG.md)

Was in welcher Version neu ist, die neueste zuerst. Die Einträge bis v0.7.0
sind aus dem Verlauf der Versionsverwaltung zusammengefasst.

## Nicht veröffentlicht

- **TAR-Mitglieder über 8 GiB**, mit `tar --format=posix` gepackt (die Größe
  steht nur in einem pax-Kopf), werden jetzt vollständig aufgelistet und
  entpackt; vorher zeigten sie Größe 0 und die folgenden Mitglieder fehlten.
  Das Lesen von TAR schreitet jetzt selbst von Kopf zu Kopf.
- **Strengere Größenprüfung bei TAR:** eine ungültige pax-Größe, eine Größe in
  einem globalen pax-Kopf, ein zweiter pax-Kopf nach einem mit `size`- oder
  `GNU.sparse.*`-Eintrag (sonst ersetzt der zweite den ersten, wie bei GNU tar),
  ein Größenfeld über
  `i64::MAX` und Daten, die kürzer als die Größe sind, sind Fehler, und es wird
  nichts geschrieben. Links, Geräte, Verzeichnisse und FIFOs mit einer Größe im
  Kopf, aber ohne Daten, zählen wie bei GNU tar als Größe 0.
- **GNU-Sparse-Mitglieder verdecken die folgenden Mitglieder nicht mehr** (die
  Erweiterungsblöcke der Karte werden überlesen). Sparse-Mitglieder, altes GNU
  und pax (`tar --format=posix -S`), werden unter ihrem echten Namen
  aufgelistet und mit „special file not extracted“ übersprungen; vorher wurde
  eine pax-Sparse-Datei mit falschem Inhalt entpackt und als Erfolg gemeldet.
- **Nicht behandelt (Grenzen):** ein pax-Eintrag `linkpath` (ein Hardlink
  behält das Ziel seines Kopfes), `path` und `mtime` in einem globalen
  pax-Kopf und Mitglieder der Typen 1 bis 6, die Daten ohne pax-`size`
  mitführen (meist ein Fehler; beginnen die Daten mit einem Nullblock, fehlen
  die folgenden Mitglieder ohne Meldung, wie bei GNU tar).
- **Dokumentation:** die Verweise der Sicherheitsübersicht wurden nach Inhalt
  neu gelesen, und Aussagen, die Code oder Tests nicht belegen, wurden entfernt
  oder eingegrenzt; neuer Eintrag H19 (TAR-Lesen); Handbücher,
  Sicherheitsseiten und Testzahlen folgen.

## v0.16.1 (31.12.2026)

- **Kopieren und Verschieben fragen zuerst nach einem optionalen neuen Namen**
  („As:“). `C` / `M` zeigen `Copy NAME as:` / `Move NAME as:`, mit dem Namen
  vorbelegt und ausgewählt (die erste Zeichentaste ersetzt ihn, Backspace
  löscht ihn, Cursortasten heben die Auswahl auf und behalten den Text): Enter
  behält ihn, ein Text ohne Platzhalter ist der neue Name,
  eine Maske funktioniert wie bei `R` (`*` `?` `/` `<>`). `Tab` ändert die
  Schreibung eines einzelnen Namens, `F3` holt die letzte Eingabe zurück,
  Auf/Ab öffnen das Verlaufsfenster (eigener Verlauf `copyas`), `Esc` bricht
  den ganzen Befehl ab. `Strg-C` / `Strg-M` fragen `Copy N tagged files as:`
  mit der Maske `*.*` (zum Beispiel `*.bak` für jede Datei); `Alt-C` /
  `Alt-M` wenden die Maske nur auf die Dateinamen an, die Verzeichnisstruktur
  bleibt, wie die Pfadart sie macht. Danach folgen die bekannten Fragen
  (`To:`, „File exists“, „Rename seq“); die Fragen nennen jetzt das Ziel.
- Sicherheit: Der neue Name muss ein schlichter Dateiname sein (nicht leer,
  nicht `.` oder `..`, kein `/`); bei neuen Namen werden zwei Dateien, die
  denselben Zielpfad bekämen, vor dem ersten Schreiben abgelehnt („Cannot copy: two files
  would get the same name (PFAD)“); ein vorhandenes Ziel unter dem neuen
  Namen bleibt wie bisher unberührt und markiert. Die Sicherheitsdurchsicht
  hat die neuen Einträge A12 und B18 bis B20.
- Der vorbelegte Text von `R`, `Strg-R` (zurückgeholte Einträge), `R` im
  Verzeichnisfenster und der `To:`-Zeile von Kopieren und Verschieben ist jetzt
  ebenfalls ausgewählt: Tippen ersetzt ihn, zum Anhängen zuerst `End` bzw.
  `Right` drücken (vorher wurde an den Vorgabetext angehängt). Graft, Mirror,
  Vergleich, Verzeichnis anlegen, die Filterzeilen und das `To:` des Entpackens
  bleiben unverändert.
- `Alt-C` / `Alt-M` in den Quellzweig (Ziel gleich dem Quellverzeichnis oder
  darin) sind jetzt erlaubt, wenn die Dateien neue Namen bekommen, zum
  Beispiel `*.bak`-Kopien neben den Originalen; ein Ziel, das seine eigene
  Quelle wäre, wird abgelehnt („Cannot copy: PFAD is its own target“). Mit
  unveränderten Namen (`*.*`) bleibt die alte Ablehnung.
- Rund 1664 Tests unter Linux (16 davon standardmäßig übersprungen).

## v0.15.2 (24.12.2026)

- **macOS-Korrektur:** Die Taste Option wirkt jetzt als Alt. Alt-Befehle
  (`Alt-X`, `Alt-F`, `Alt-F5` usw.) wurden zuvor stillschweigend ignoriert,
  weil GTK4 auf macOS das Unicode-Zeichen liefert, das die Kombination
  Option+Taste im aktuellen Tastaturlayout erzeugt (z. B. `≈` für Option+X
  auf einem US-Layout), statt des einfachen Basiszeichens. Die
  Tastennormalisierung sucht jetzt bei gesetztem Alt-Modifier über den
  Hardware-Tastencode das unmodifizierte Zeichen nach.

## v0.15.1 (24.12.2026)

- **macOS-Korrektur:** Einhängepunkte und Gerätenamen mit Leerzeichen (etwa
  `map auto_home`) werden in der Mount-Tabelle jetzt als `\040` kodiert, damit
  der Parser sie korrekt verarbeitet. In v0.15.0 wurden Einhängepunkte mit
  Leerzeichen im Pfad stillschweigend ausgelassen, und ein Leerzeichen im
  Gerätenamen konnte den Eintrag von `/` überschreiben.

## v0.15.0 (23.12.2026)

- **macOS-Port:** TZreeWin baut und läuft auf macOS (Apple Silicon und Intel)
  mit GTK4 aus Homebrew. Installation über die mitgelieferte Homebrew-Formel
  (`Formula/tzreewin.rb`). Einige Schutzmaßnahmen, die auf Linux-spezifischen
  Schnittstellen beruhen (`O_PATH`, `openat2`, `SIGBUS` bei `MAP_PRIVATE`),
  sind schwächer oder nicht vorhanden; die Sicherheitsdurchsicht dokumentiert
  die Unterschiede.
- Interner Umbau: Die Systemaufrufe liegen in einem neuen Crate `tzw-sys`, die
  systemabhängigen Teile der Oberfläche im Modul `platform` von `tzw-ui`;
  `vte4` (der eingebettete Editor) ist nur noch unter Linux eine Abhängigkeit.
  Tasten, Meldungen, Einstellungen und die .deb-Abhängigkeiten bleiben gleich.
  Rund 1550 Tests unter Linux (16 davon standardmäßig übersprungen),
  rund 1491 unter macOS.
- Die Dateibefehle bilden keine Pfade `/proc/self/fd/...` mehr: Sie arbeiten
  mit dem geöffneten Verzeichnis über Deskriptor und Namen. Attribute, Datum
  und das Speichern im Hex-Editor laufen intern weiter über `/proc/self/fd`
  (der Hex-Editor fällt ohne `/proc` wie bisher auf den Pfad zurück).
- Ohne lesbare Mount-Liste (`/proc/self/mountinfo`, z. B. `/proc` nicht
  eingehängt) lehnt jeder schreibende Befehl jetzt ab mit „Not done: the mount
  list cannot be read (/proc/self/mountinfo; /proc not mounted?)”. In 0.14.0
  lehnten Copy, Move, Delete und Rename Datei für Datei ab, aber
  Verzeichnisbefehle, Pack und Extract liefen mit leerer Mount-Liste, also ohne
  den Schutz davor, dass sich unter dem Befehl ein Mount ändert (F2).
- Eine Mount-Liste, die im Lauf einer Sitzung unlesbar wird, behält die zuletzt
  gelesene Liste (sie gilt nicht mehr als „alle Mounts weg”); geschrieben wird
  erst wieder, wenn sie lesbar ist.

## v0.14.0 (2026-12-21)

- Englisches Handbuch (70 Seiten) mit denselben Kapiteln wie das deutsche.
- Beide Handbücher sind ins Programm eingebaut: `F1` öffnet das deutsche, wenn
  die Sprache des Systems (`LC_ALL`, `LC_MESSAGES`, `LANG`) Deutsch ist, sonst
  das englische.
- Neuer Schlüssel `manual = de|en` in der Einstellungsdatei legt die Sprache
  des Handbuchs fest.

## v0.13.0 (2026-12-21)

- Archive öffnen sich als Baum: `Shift-F5` (auch `Alt-F5`, `Alt-Shift-F5`)
  auf einem Archiv (zip, tar, tar.gz, tar.xz, tar.bz2, 7z) zeigt es wie einen
  Verzeichnisbaum in allen Fenstern, mit Markieren, Filter, Sortieren und
  Statistik. `Esc` verlässt es. Es gelten nur die Befehle, die in einem Archiv
  sinnvoll sind; alles andere antwortet „Not available inside an archive“.
  Ein geteilter Bildschirm ruht, solange ein Archiv offen ist.
- Entpacken aus dem Baum: `C`, `Strg-C` und `Alt-C` (mit Pfaden: Current oder
  Relative) entpacken eine Datei, markierte Dateien oder im Verzeichnisfenster
  einen ganzen Zweig. Unzulässige Namen werden übersprungen und gezählt, nie
  geschrieben.
- `V` und `O` auf einem Mitglied zeigen oder öffnen eine private,
  schreibgeschützte Kopie (bis 256 MiB), die wieder entfernt wird; der
  Hex-Editor wird dafür nicht angeboten.
- Entfernt: das sofortige Entpacken eines ganzen Archivs mit `Shift-F5` und
  `Strg-Shift-F5`. Ein ganzes Archiv entpackt man mit `C` auf der Spitze seines
  Baums oder mit `B`, alles markieren und `Alt-C`.
- Sicherheitsdurchsicht: 9 neue Einträge (insgesamt 102). Handbuch, Webseite
  und README sind angepasst.

## v0.12.0 (2026-12-20)

- Ein eingebauter Konsoleneditor: Mit `editor = internal` oder
  `internal:NAME ARGS` (auch `alt_editor`) öffnen `E`, `Alt-E` und `Strg-E`
  nano, vim, vi oder den Editor aus `$VISUAL`/`$EDITOR` im ganzen Fenster;
  danach ist die Dateiliste wieder da und die bearbeiteten Dateien sind neu
  eingelesen. Die Vorgabe (Editor des Desktops) bleibt unverändert.
- Ein Hex-Editor im Betrachter: `E` im Modus Hex bearbeitet die sichtbare
  Seite an Ort und Stelle (Bytes überschreiben, nie einfügen oder löschen; die
  Größe ändert sich nicht). `Tab` wechselt zwischen Hex- und Textbereich,
  `Enter` speichert, `PgUp`/`PgDn` speichern und blättern, `F8` macht
  rückgängig, `Esc` verwirft. Gespeichert werden nur die geänderten Bytes, und
  nur wenn die Datei noch die gelesene ist; sonst wird nichts geschrieben, und
  die Änderungen bleiben im Editor. Das Speichern ändert alle harten
  Verknüpfungen einer Datei. Siehe Handbuch (Kapitel Betrachter).
- Das Paket braucht jetzt `libvte-2.91-gtk4-0`; zum Bauen braucht man
  `libvte-2.91-gtk4-dev` (Cargo-Funktion `embedded-editor`, standardmäßig an;
  `cargo build --no-default-features` baut ohne sie).

## v0.11.1 (2026-12-18)

- Die Projektwebseite im Ordner `site/` (`site/index.html` öffnen).
- Ein Debian-Paket (`bash packaging/deb.sh`) mit Symbol, Menüeintrag und der
  Liste der eingebauten Bibliotheken samt Lizenzen.

## v0.11.0 (2026-12-17)

- Ein PDF-Handbuch im Programm: `F1` öffnet es an der Stelle, die zur Ansicht
  oder zum aktiven Befehl passt.
- Verschieben löscht die Quelle erst, wenn die Kopie auf dem Datenträger liegt.
- Dateibefehle wirken nur auf Dateien, die eingelesen wurden.
- Der Datumsfilter rechnet in Ortszeit; ein Filter mit `TODAY` folgt dem
  Tageswechsel.
- `O` fragt vor dem Start von Programmen nach; Programme starten mit
  absolutem Pfad.
- `N` (New date) steht in den Menüzeilen.

## v0.10.1 (2026-12-16)

- Statusmeldungen stehen unten im Statistikfeld, die erste Menüzeile bleibt
  sichtbar (in kleinen Fenstern, im geteilten Bildschirm und in
  Vollbild-Ansichten wie bisher in der Menüzeile).

## v0.10.0 (2026-12-16)

- Verzeichnisse und Zweige vergleichen (`C`, `Alt-C`); Treffer werden getaggt.
- Duplikate in Zweig-, Showall- und Global-Fenstern filtern (`Alt-D`).
- Zwei Dateien in einem externen Programm vergleichen (`J`, `Strg-J`,
  `Alt-J`; Konfiguration `compare`, `alt_compare`).

## v0.9.1 (2026-12-15)

- Die Einzelfragen beim Löschen und bei der Umbenennen-Vorschau bewegen die
  Markierung mit und zeigen die Antworten in der Dateiliste (Ja: Alarmfarbe,
  Nein: wie ungetaggt).

## v0.9.0 (2026-12-15)

- Einzelabfrage beim Löschen getaggter Dateien (`Strg-D`, mit `F4`
  abschaltbar).
- Vorschau beim Umbenennen (`F4`).
- Groß-/Kleinschreibung im Umbenennen-Prompt (`Tab`, `Strg-Tab`).
- Neues Datum für Dateien und Verzeichnisse (`N`, `Strg-N`).
- Dateimanager im markierten Verzeichnis (`O`).

## v0.8.2 (2026-12-15)

- Befehle ausführen (`X`, `Alt-X`).
- Terminal im markierten Verzeichnis (`Alt-T`).
- Entpacken mit `Shift-F5`.

## v0.8.1 (2026-12-15)

- Zweig taggen (`Strg-F7`, `Strg-F8`, `Strg-F9`).
- Filtervorschläge per `Tab`.
- Suche in getaggten Dateien (`Strg-S`).
- Mitwandernde Markierung bei Dateiaktionen; keine leeren Dateifenster.
- Zeichensatz im Viewer (`C`).

## v0.8.0 (2026-12-14)

(Der Stand ist im Verlauf als Commit „version 0.8.0“ markiert, nicht als Tag.)

- Fenster startet mit 110x40 Zeichen.
- `F5` und `F6` klappen den Baum zu und auf.
- Sprünge zu eingelesenen und nicht eingelesenen Verzeichnissen, Tasten zum
  Scrollen und Zentrieren.
- Endungen in einer eigenen Spalte, verschiebbar mit `Shift-Links` und
  `Shift-Rechts`.
- Erweiterte Statistik.

## v0.7.0 (2026-12-14)

- Farben je Bereich, einstellbar auf dem Farbbildschirm (`Strg-F10`).

## v0.6.0 (2026-12-14)

- `F2` in der Filterzeile beachtet die Schreibung.
- History-Fenster mit Markierungen und Lesezeichen.
- Umbenennen mit Nummerierung, Datum und Uhrzeit, Verzeichnisnamen und
  Ketten.
- `F1` öffnet ein PDF-Handbuch (zunächst als Gerüst), `Shift-F1` zeigt
  Version und Lizenz.

## v0.5.0 (2026-12-13)

- Laufwerksliste, Ein- und Aushängen über GIO, Netzwerkfreigaben als
  Laufwerke.
- `L` im Browse-Fenster auf Einhängepunkten, weniger blockierendes Lesen auf
  Freigaben.

## v0.4.0 (2026-12-13)

- Mehrere Laufwerke mit lokalen Pfaden, Einhängepunkte als Grenzen.

## v0.3.0 (2026-12-13)

- `F3` und `Shift-F3` lesen Verzeichnisse neu ein, die Tags bleiben.
- `Strg-H` blendet Punktdateien ein und aus.
- `Alt-F`: Anzeigeformate und Dateiattribute in den Fenstern.
- Attribute ändern mit `A`, `Strg-A` und `Alt-A`.
- `F2` wählt das Verzeichnis einer Eingabezeile im Browse-Fenster.

## v0.2.0 (2026-12-13)

- Dateien öffnen und bearbeiten.
- Verzeichnisse anlegen, umbenennen und löschen.
- Zweig löschen (Prune, `Alt-P`), Zweig verschieben (Graft, `Alt-G`),
  Zweig spiegeln (Mirror, `Alt-M`).

## v0.1.0 (2026-12-13)

Erste Version: eingelesener Verzeichnisbaum, Filter, Taggen, Datei- und
Verzeichnisfenster, Kopieren, Verschieben, Löschen und Umbenennen getaggter
Dateien, Statistiken, Eingabezeilen mit History, interner Viewer, geteilter
Bildschirm, Archive (Packen und Entpacken), GTK-4-Fenster mit Rasteranzeige,
Treespec, Eingabe-Verläufe über Neustarts.
