# TZreeWin

English version: [README.md](README.md)

TZreeWin ist ein freier, tastaturgesteuerter Dateimanager für Linux und macOS mit
Verzeichnisbaum und geteiltem Bildschirm, geschrieben in Rust mit GTK 4. Er ist
ein unabhängiger Nachbau des Windows-Dateimanagers ZTreeWin und wird von den
Herstellern von ZTreeWin weder unterstützt noch autorisiert. Entstanden ist er
„Clean-Room nach dem Handbuch, einigen Screenshots und meiner Erfahrung als
langjähriger Nutzer, ohne verfügbares Programm, ohne Code oder Grafiken des
Originals“.

Projektwebseite: https://broedschroed.github.io/TZreeWin/  
Debian-Paket: [Releases](https://github.com/broedschroed/TZreeWin/releases)

**Status:** v0.15.0. Die Änderungen je Version stehen in `CHANGELOG.de.md`.

## Was er kann

- Verzeichnisbaum, Dateifenster für ein Verzeichnis, einen Zweig, ein Laufwerk
  oder alle Laufwerke, geteilter Bildschirm, Filter, Taggen und Suchen in
  getaggten Dateien.
- Kopieren, Verschieben, Löschen, Umbenennen (mit Vorschau, Nummerierung und
  Umschalten der Schreibung), Datum und Attribute ändern. Kopieren und
  Verschieben fragen zuerst nach einem optionalen neuen Namen oder einer Maske
  (`Copy NAME as:`; der vorbelegte Text ist ausgewählt, Tippen ersetzt ihn).
- Verzeichnisse anlegen, umbenennen, löschen, Zweige löschen (Prune),
  verschieben (Graft) und spiegeln (Mirror).
- Verzeichnisse, Zweige und Dateien vergleichen, Duplikate finden.
- Archive packen und als Baum öffnen (`Shift-F5`), um einzelne Dateien,
  markierte Dateien oder ganze Zweige zu entpacken; interner Betrachter mit
  Hex-Editor (UTF-8, Latin-1, Windows-1252), Befehle und Programme starten, Laufwerke und Netzwerkziele
  ein- und aushängen, Farben einstellen (`Strg-F10`).
- Sicherheit: Löschen nur nach Rückfrage, Verschieben löscht die Quelle erst,
  wenn die Kopie auf dem Datenträger liegt, Dateibefehle wirken nur auf Dateien,
  die eingelesen wurden (Einzelheiten und Grenzen in `docs/safety-survey.md`).
- Ein Handbuch auf Deutsch und Englisch, ins Programm eingebaut: `F1` öffnet
  das zur Sprache des Systems passende (oder `manual = de|en` in der
  Einstellungsdatei).

## Bauen und starten

Unter Linux sind die Voraussetzungen die Rust-Toolchain (rustup), ein C-Compiler als Linker und
`pkg-config` sowie die Systempakete
`build-essential pkg-config libgtk-4-dev libglib2.0-dev libpango1.0-dev libcairo2-dev libvte-2.91-gtk4-dev`.
Das letzte ist für den Editor im Fenster (Cargo-Funktion `embedded-editor`,
standardmäßig an); `cargo build --no-default-features -p tzreewin` baut ohne
sie und ohne die Bibliothek VTE.

```
cargo run -p tzreewin -- VERZEICHNIS
cargo build --release -p tzreewin
cargo test --workspace
```

Für den Alltag installiert `packaging/install.sh` das Programm nach
`~/.local/bin/tzreewin` und legt einen Menüeintrag an. Zum Entfernen die
beiden Dateien löschen, `~/.local/bin/tzreewin` und
`~/.local/share/applications/tzreewin.desktop`.

Für Ubuntu 24.04 und neuer, Linux Mint 22 und neuer und Debian 13 und neuer
(amd64) entsteht mit `bash packaging/deb.sh` ein Paket
`target/deb/tzreewin_<Version>_amd64.deb`; installiert wird es mit
`sudo apt install ./tzreewin_<Version>_amd64.deb`, entfernt mit
`sudo apt remove tzreewin`. Auf anderen Systemen baut man selbst (siehe oben).

Editor im Fenster: Mit `editor = internal` (oder `internal:NAME ARGS`, auch für
`alt_editor`) in `~/.config/tzreewin/config` öffnet `E` einen Konsoleneditor
(`$VISUAL`, `$EDITOR`, nano, vim, vi) im ganzen Fenster statt des Editors des
Desktops; danach ist die Dateiliste wieder da. Das Paket hängt von
`libvte-2.91-gtk4-0` ab. Ohne die Einstellung ändert sich nichts.

## macOS

TZreeWin baut und läuft auch auf macOS, mit GTK 4 aus Homebrew. Der Autor
hat es mit Homebrew installiert und auf zwei Macs betrieben, einem mit
Intel-Prozessor und einem mit Apple Silicon. Ein `cargo test`-Lauf auf einem
Mac ist festgehalten (1491 Tests bestanden, laut diesem Lauf; es ist nicht
festgehalten, auf welchem der beiden Macs er lief). Der
macOS-Läufe von GitHub standen für dieses Projekt nicht zur Verfügung, es gibt
also kein macOS-CI; auf macOS wird nichts automatisch getestet. Belegt ist es
durch die eigene Nutzung des Autors auf den beiden Macs und den festgehaltenen
Testlauf. macOS ist neuer und weniger
geprüft als Linux.

Voraussetzungen: Rust-Toolchain (rustup), ein C-Compiler als Linker (die
Xcode Command Line Tools) und die Homebrew-Pakete `pkg-config` und `gtk4`
(`brew install pkg-config gtk4`). Die Bibliotheken VTE, libadwaita und librsvg
werden nicht gebraucht.

```
cargo build --release -p tzreewin
./target/release/tzreewin VERZEICHNIS
```

Findet `pkg-config` GTK 4 nicht, hilft `PKG_CONFIG_PATH` auf
`$(brew --prefix)/lib/pkgconfig`, dem Ort, an dem Homebrew die `.pc`-Dateien
ablegt. Der Weg mit cargo ist der
erprobte: belegt ist ein Testlauf, nicht ausdrücklich ein `--release`-Bau.

Installation mit Homebrew: Das Repository selbst ist der Tap, weil es die
Formel `Formula/tzreewin.rb` enthält; ein eigenes `homebrew-...`-Repository
gibt es nicht. Der Autor hat diesen Weg auf beiden Macs benutzt, einem
Intel- und einem Apple-Silicon-Mac. Zuerst die Xcode Command Line Tools
installieren (`xcode-select --install`), dann:

```
brew tap broedschroed/TZreeWin https://github.com/broedschroed/TZreeWin
brew trust broedschroed/TZreeWin
brew install tzreewin
```

Die Formel baut das getaggte Release v0.15.0 aus dem Quelltext mit Rust und
cargo (Bau-Abhängigkeiten `rust` und `pkg-config`, Laufzeit-Abhängigkeit
`gtk4`); die Formel installiert diese selbst. Der Autor hat `brew trust`
benutzt; laut dem Homebrew-Handbuch vertraut es Formeln, Casks oder Befehlen
inoffizieller Taps, damit Homebrew sie laden darf (die Einträge stehen in
`~/.homebrew/trust.json` oder unter `$XDG_CONFIG_HOME/homebrew/`). Diese
Befehle wurden für diesen Text nicht erneut ausgeführt. Die Alternative ist der Bau mit cargo
wie oben.

Was anders ist als unter Linux:

- Kein .deb-Paket und kein Menüeintrag über `packaging/install.sh`.
- Kein Editor im Fenster (VTE gibt es nur unter Linux): mit
  `editor = internal` antwortet `E` „This build has no embedded editor“. Nimm
  eine andere Editor-Einstellung.
- Befehle, die ein Terminal brauchen (etwa `Alt-X`), laufen, wenn kein
  Terminal eingestellt ist, über eine Datei `tzw-launch.command`, die das
  Programm in den temporären Ordner schreibt und öffnet; die für
  `.command`-Dateien eingetragene Anwendung (normalerweise Terminal.app)
  führt sie aus.
- Einige Schutzmaßnahmen sind schwächer, weil macOS kein `O_PATH`, kein
  `openat2` und kein `/proc` hat: Rechte und Datum ändern, Prunes Prüfung auf
  ein anderes Dateisystem und das Schreiben des Hex-Editors.
- Andere Grenzen haben andere Ursachen. Die Frage „Run <Name>?“ beim Öffnen
  (I7) wirkt nur für Dateien mit `#!`- oder Mach-O-Kopf: die Programmtypen
  und Starter-Namen sind Linux-Namen, die GLib auf macOS nicht trifft; ein
  Java-Archiv oder eine `.command`-Datei ohne `#!` kann also ohne die Frage
  öffnen; das bereinigte `PATH` (I3) erreicht Anwendungen des Desktops nicht.
  Die Mount-Liste lässt Einhängepunkte mit Leerzeichen im Pfad aus, und ein
  Leerzeichen im Gerätenamen (etwa `map auto_home`) kann den Eintrag von `/`
  überschreiben. Der Schutz des Betrachters vor einer zwischenzeitlich
  gekürzten Datei ist auf macOS nicht getestet. `F1` springt nur in Xreader
  und Evince an die richtige Stelle. Die Einzelheiten mit Fundstellen im Code
  stehen unter „Grenzen“ in `docs/safety-survey.md`. Diese Angaben stammen aus
  dem Lesen des Codes (und von GLib), nicht aus Tests auf einem Mac.
- Einstellungen liegen wie unter Linux in `~/.config/tzreewin/`. Für die
  Tasten Command und Option gibt es keine besondere Abbildung; wie sie in GTK
  ankommen, wurde nicht untersucht (Tasten: `docs/keymap-v1.md`).

## Dokumentation

- Projektwebseite: Ordner `site/`, `site/index.html` im Browser öffnen.
- Handbuch: `docs/handbuch/TZreeWin-Handbuch.pdf` (deutsch) und
  `docs/handbuch/TZreeWin-Manual.pdf` (englisch); im Programm öffnet `F1` es an
  der passenden Stelle, `Shift-F1` zeigt Version und Lizenz. Die Sprache folgt
  dem System (`LC_ALL`, `LC_MESSAGES`, `LANG`), sofern nicht `manual = de` oder
  `en` in der Einstellungsdatei steht. Quellen sind die `.fodt`-Dateien neben den
  PDFs (LibreOffice Writer); nach Änderungen `packaging/handbuch.sh` ausführen
  (braucht LibreOffice und `python3-uno`). Einstellungen
  (`~/.config/tzreewin/config`, `colors`) stehen im Kapitel „Konfiguration“.
- `docs/keymap-v1.md`: alle Tasten und ihr Stand.
- `docs/safety-survey.md`: alle Schutzmaßnahmen mit Fundstelle und Test, und
  ihre Grenzen.
- `docs/behaviour-notes.md`: wo das Handbuch Lücken ließ oder TZreeWin bewusst
  abweicht (auf Englisch).
- `docs/third-party-licenses.md`: Lizenzen der eingebauten Bibliotheken.

## Bekannte Lücken

Die ausführliche Liste steht im Handbuch (Kapitel „Grenzen“) und auf der Seite
„Funktionssicherheit“ der Webseite. Kurz:

- Es gibt keinen Papierkorb; Löschen ist endgültig.
- RAR-Archive werden nicht unterstützt (die verwendeten Rust-Bibliotheken lesen kein RAR). Ein
  geöffnetes Archiv ist ein Baum, der nur gelesen wird und nur wenige Befehle
  kennt (Entpacken, ein Mitglied ansehen oder öffnen); Archive in Archiven
  lassen sich nicht als Baum öffnen, und ein Archiv kann nicht eine Seite des
  geteilten Bildschirms einnehmen. Links und Spezialdateien in Archiven werden
  übersprungen.
- Der Betrachter ist nur lesend, außer im Hex-Editor (kein Bearbeiten mit einem
  Editor, Gather, Autoview);
  `Strg-V` (getaggte Dateien ansehen) fehlt.
- Es fehlen unter anderem die Sync-Modi von Mirror,
  Verzeichnis-Lesezeichen (`F11`), einige Split-Screen-Optionen und beim
  Umbenennen `%v` und der Umbenennschutz.
- Graft auf ein anderes Dateisystem übernimmt Eigentümer, erweiterte Attribute
  und Hardlinks nicht.
- Keine Maus; Windows-spezifische Funktionen sind nicht vorgesehen.
- Auf macOS sind einige Schutzmaßnahmen schwächer, und der Editor im Fenster
  fehlt (Abschnitt „macOS“); macOS wird nicht automatisch getestet.
- `Alt-F5` fängt GNOME ab; `Shift-F5` öffnet ein Archiv überall.
- Der Betrachter nutzt Memory-Mapping mit einem SIGBUS-Handler (`unsafe`).

## Lizenz

GPL-3.0-or-later (siehe `LICENSE`).
