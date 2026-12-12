# TZreeWin

TZreeWin is a free, GPL-licensed clone of ZTreeWin for Linux: a dual-pane, tree-based file manager written in Rust with GTK 4.

## Bekannte Lücken

- **RAR-Archive** werden nicht unterstützt: Es gibt keine freie (GPL-kompatible)
  RAR-Bibliothek (`unrar` hat eine unfreie Lizenz). TZreeWin erkennt RAR-Dateien
  und meldet „RAR archives are not supported“, statt sie zu öffnen.
- Archive werden in v1 nicht wie im Original mit Alt-F5 als Verzeichnisbaum
  geöffnet; Alt-F5 entpackt stattdessen (siehe `docs/keymap-v1.md`).
