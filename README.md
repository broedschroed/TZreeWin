# TZreeWin

TZreeWin is a free, GPL-licensed clone of ZTreeWin for Linux: a dual-pane, tree-based file manager written in Rust with GTK 4.

## Bekannte Lücken

- **RAR-Archive** werden nicht unterstützt: Es gibt keine freie (GPL-kompatible)
  RAR-Bibliothek (`unrar` hat eine unfreie Lizenz). TZreeWin erkennt RAR-Dateien
  und meldet „RAR archives are not supported“, statt sie zu öffnen.
- Archive werden in v1 nicht wie im Original mit Alt-F5 als Verzeichnisbaum
  geöffnet; Alt-F5 entpackt stattdessen (siehe `docs/keymap-v1.md`). Eine
  Datei, die kein Archiv ist, öffnet Alt-F5 wie im Original im Viewer.
- ZIP-Namen mit Backslash (`ordner\datei.txt`, unter Windows erzeugt) werden
  als eine Datei mit `\` im Namen entpackt, nicht als Unterverzeichnis.
- TAR-Hardlinks werden als unabhängige Kopien entpackt (nur wenn das Ziel im
  selben Lauf entpackt wurde), symbolische Links und Gerätedateien gar nicht.
- Beim Entpacken bleiben mindestens max(5 %, 1 GiB) des Dateisystems frei (jede
  Datei und jedes Verzeichnis zählt mindestens einen Block) und max(5 %, 10.000)
  der Inodes;
  sonst bricht es mit „not enough free space left for extraction, stopped“ ab.
- Zeiten vor 1970 werden in Archiven als 0 bzw. DOS-1980 gespeichert; eine
  plain-TAR-Datei, die genau an einer Mitgliedsgrenze abgeschnitten ist, wird
  nicht als beschädigt erkannt; Mitglieder über 8 GiB (pax-Größe) werden
  abgelehnt; Mitglieder aus der Liste ansehen und eine Baumansicht eines
  Archivs fehlen noch.
