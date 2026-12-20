# Third-party licences / Lizenzen von Drittmaterial

English first, then German in each section (the table is shared).
Englisch zuerst, dann Deutsch in jedem Abschnitt (die Tabelle gilt für beide).

TZreeWin is released under the GPL-3.0-or-later (see `LICENSE`, the full text
of the GPL-3). All licences of the libraries named below are compatible with
the GPL-3.0-or-later (MIT, Apache-2.0, BSD-style licences, Zlib, Unicode-3.0,
bzip2-1.0.6, CC0/MIT-0); Apache-2.0 is compatible with the GPL-3 but not with
the GPL-2.0-only, which does not occur here at all. Where a package offers
several licences to choose from, the licence used is named.

TZreeWin steht unter der GPL-3.0-or-later (siehe `LICENSE`, der volle Text der
GPL-3). Alle Lizenzen der unten genannten Bibliotheken lassen sich mit der
GPL-3.0-or-later vereinbaren (MIT, Apache-2.0, BSD-artige Lizenzen, Zlib,
Unicode-3.0, bzip2-1.0.6, CC0/MIT-0); Apache-2.0 ist mit der GPL-3 verträglich,
mit der GPL-2.0-only nicht, die hier nirgends vorkommt. Wo ein Paket mehrere
Lizenzen zur Wahl stellt, ist die verwendete Lizenz genannt.

## Built-in Rust libraries / Eingebaute Rust-Bibliotheken

The table is generated (`python3 packaging/licenses.py --markdown`) and lists
exactly the libraries that are compiled into the program (`cargo tree -e
normal`, without test and pure build tools). The script aborts if a licence is
unknown or not compatible with the GPL-3. The table uses SPDX terms only, so it
is the same for both languages.

Die Tabelle wird erzeugt (`python3 packaging/licenses.py --markdown`) und
enthält genau die Bibliotheken, die in das Programm einkompiliert werden
(`cargo tree -e normal`, ohne Test- und reine Bauwerkzeuge). Das Skript bricht
ab, wenn eine Lizenz unbekannt oder nicht GPL-3-verträglich ist. Die Tabelle
enthält nur SPDX-Begriffe und gilt daher für beide Sprachen.

| Crate | Version | SPDX declared (Cargo.toml) | SPDX used |
|---|---|---|---|
| adler2 | 2.0.1 | 0BSD OR MIT OR Apache-2.0 | MIT |
| bitflags | 2.13.2 | MIT OR Apache-2.0 | MIT |
| block-buffer | 0.12.2 | MIT OR Apache-2.0 | MIT |
| bzip2 | 0.6.1 | MIT OR Apache-2.0 | MIT |
| cairo-rs | 0.20.12 | MIT | MIT |
| cairo-sys-rs | 0.20.10 | MIT | MIT |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 | MIT |
| const-oid | 0.10.3 | Apache-2.0 OR MIT | MIT |
| constant_time_eq | 0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 | Apache-2.0 |
| cpufeatures | 0.3.2 | MIT OR Apache-2.0 | MIT |
| crc32fast | 1.5.6 | MIT OR Apache-2.0 | MIT |
| crypto-common | 0.2.2 | MIT OR Apache-2.0 | MIT |
| digest | 0.11.3 | MIT OR Apache-2.0 | MIT |
| equivalent | 1.0.3 | Apache-2.0 OR MIT | MIT |
| field-offset | 0.3.6 | MIT OR Apache-2.0 | MIT |
| filetime | 0.2.30 | MIT/Apache-2.0 | MIT |
| flate2 | 1.1.11 | MIT OR Apache-2.0 | MIT |
| futures-channel | 0.3.34 | MIT OR Apache-2.0 | MIT |
| futures-core | 0.3.34 | MIT OR Apache-2.0 | MIT |
| futures-executor | 0.3.34 | MIT OR Apache-2.0 | MIT |
| futures-io | 0.3.34 | MIT OR Apache-2.0 | MIT |
| futures-task | 0.3.34 | MIT OR Apache-2.0 | MIT |
| futures-util | 0.3.34 | MIT OR Apache-2.0 | MIT |
| gdk-pixbuf | 0.20.10 | MIT | MIT |
| gdk-pixbuf-sys | 0.20.10 | MIT | MIT |
| gdk4 | 0.9.6 | MIT | MIT |
| gdk4-sys | 0.9.6 | MIT | MIT |
| getrandom | 0.4.4 | MIT OR Apache-2.0 | MIT |
| gio | 0.20.12 | MIT | MIT |
| gio-sys | 0.20.10 | MIT | MIT |
| glib | 0.20.12 | MIT | MIT |
| glib-sys | 0.20.10 | MIT | MIT |
| gobject-sys | 0.20.10 | MIT | MIT |
| graphene-rs | 0.20.10 | MIT | MIT |
| graphene-sys | 0.20.10 | MIT | MIT |
| gsk4 | 0.9.6 | MIT | MIT |
| gsk4-sys | 0.9.6 | MIT | MIT |
| gtk4 | 0.9.7 | MIT | MIT |
| gtk4-sys | 0.9.6 | MIT | MIT |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 | MIT |
| heck | 0.5.0 | MIT OR Apache-2.0 | MIT |
| hybrid-array | 0.4.16 | MIT OR Apache-2.0 | MIT |
| indexmap | 2.15.0 | Apache-2.0 OR MIT | MIT |
| io-lifetimes | 2.0.4 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | MIT |
| libbz2-rs-sys | 0.2.7 | bzip2-1.0.6 | bzip2-1.0.6 |
| libc | 0.2.191 | MIT OR Apache-2.0 | MIT |
| lzma-rust2 | 0.26.1 | Apache-2.0 | Apache-2.0 |
| memchr | 2.8.4 | Unlicense OR MIT | MIT |
| memmap2 | 0.9.12 | MIT OR Apache-2.0 | MIT |
| memoffset | 0.9.1 | MIT | MIT |
| miniz_oxide | 0.9.1 | MIT OR Zlib OR Apache-2.0 | MIT |
| pango | 0.20.12 | MIT | MIT |
| pango-sys | 0.20.10 | MIT | MIT |
| pin-project-lite | 0.2.19 | Apache-2.0 OR MIT | MIT |
| proc-macro-crate | 3.5.0 | MIT OR Apache-2.0 | MIT |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | MIT |
| quote | 1.0.47 | MIT OR Apache-2.0 | MIT |
| sevenz-rust2 | 0.28.0 | Apache-2.0 | Apache-2.0 |
| sha2 | 0.11.3 | MIT OR Apache-2.0 | MIT |
| simd-adler32 | 0.3.10 | MIT | MIT |
| slab | 0.4.12 | MIT | MIT |
| smallvec | 1.16.6 | MIT OR Apache-2.0 | MIT |
| syn | 2.0.119 | MIT OR Apache-2.0 | MIT |
| syn | 3.0.10 | MIT OR Apache-2.0 | MIT |
| tar | 0.4.46 | MIT OR Apache-2.0 | MIT |
| toml_datetime | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 | MIT |
| toml_edit | 0.25.21+spec-1.1.0 | MIT OR Apache-2.0 | MIT |
| toml_parser | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 | MIT |
| typed-path | 0.13.0 | MIT OR Apache-2.0 | MIT |
| typenum | 1.20.1 | MIT OR Apache-2.0 | MIT |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | MIT AND Unicode-3.0 |
| vte4 | 0.8.0 | MIT | MIT |
| vte4-sys | 0.8.0 | MIT | MIT |
| winnow | 1.0.5 | MIT | MIT |
| zeroize | 1.9.2 | Apache-2.0 OR MIT | MIT |
| zip | 9.9.0 | MIT | MIT |

## Dynamically linked system libraries / Dynamisch gebundene Systembibliotheken

They are not part of the package but are supplied by the system (the .deb
lists them as dependencies):

- GTK 4 (`libgtk-4`), GLib/GIO/GObject, Pango, Cairo, HarfBuzz, GdkPixbuf,
  Graphene, Fontconfig, FreeType, Fribidi and other graphics libraries:
  LGPL-2.1 or later, or MIT/BSD-style; linking against free software under
  the GPL is permitted.
- VTE (`libvte-2.91-gtk4`, the terminal widget of the embedded console
  editor; the .deb lists it as a dependency): LGPL-3.0 or later. It is used
  as a shared system library and is not part of the package; the Rust
  bindings `vte4` and `vte4-sys` in the table above are MIT-licensed. A build
  without the feature `embedded-editor` does not link it.
- C library (glibc): LGPL-2.1 or later.

Sie liegen nicht im Paket, sondern werden vom System geliefert (das .deb
trägt sie als Abhängigkeiten ein):

- GTK 4 (`libgtk-4`), GLib/GIO/GObject, Pango, Cairo, HarfBuzz, GdkPixbuf,
  Graphene, Fontconfig, FreeType, Fribidi und weitere Grafikbibliotheken:
  LGPL-2.1 oder neuer bzw. MIT/BSD-artig; das Binden an freie Software unter
  der GPL ist erlaubt.
- VTE (`libvte-2.91-gtk4`, das Terminal-Element des eingebauten
  Konsoleneditors; das .deb trägt sie als Abhängigkeit ein): LGPL-3.0 oder
  neuer. Sie wird als gemeinsam genutzte Systembibliothek verwendet und liegt
  nicht im Paket; die Rust-Anbindungen `vte4` und `vte4-sys` in der Tabelle
  oben stehen unter MIT. Ein Bau ohne die Funktion `embedded-editor` bindet
  sie nicht.
- C-Bibliothek (glibc): LGPL-2.1 oder neuer.

## Other material in the repository / Weiteres Material im Repository

- The icon `packaging/tzreewin.svg` was drawn by the author.
- The pictures in `site/bilder/` are screenshots of TZreeWin with example
  data.
- The website uses no embedded fonts and no third-party scripts or styles; it
  uses the fonts of the system.
- The PDF manual embeds subsets of the fonts Liberation Sans and Liberation
  Mono (SIL Open Font License 1.1) and Nimbus Mono PS (URW, licence with a
  font exception); embedding in documents is permitted by these licences.
- Texts and program code are original work; nothing was taken from the
  original.

- Das Symbol `packaging/tzreewin.svg` ist selbst gezeichnet.
- Die Bilder in `site/bilder/` sind Aufnahmen von TZreeWin mit Beispieldaten.
- Die Webseite nutzt keine eingebundenen Schriften und keine fremden
  Skripte oder Stile; sie verwendet die Schriften des Systems.
- Das PDF-Handbuch bettet Teilmengen der Schriften Liberation Sans und
  Liberation Mono (SIL Open Font License 1.1) und Nimbus Mono PS (URW,
  Lizenz mit Schriftausnahme) ein; das Einbetten in Dokumente ist durch diese
  Lizenzen erlaubt.
- Texte und Programmcode sind eigene Arbeit; es wurde nichts aus dem Original
  übernommen.

## In the .deb package / Im .deb-Paket

The Debian package contains, in `/usr/share/doc/tzreewin/copyright`, the
complete list of built-in libraries with licence and copyright holders, as
well as the licence texts (`packaging/licenses/`). The GPL-3, Apache-2.0 and
other standard texts are in `/usr/share/common-licenses` on every Debian
system.

Das Debian-Paket enthält unter `/usr/share/doc/tzreewin/copyright` die
vollständige Liste der eingebauten Bibliotheken mit Lizenz und
Urheberrechtsinhabern sowie die Lizenztexte (`packaging/licenses/`). Die
GPL-3, Apache-2.0 und andere Standardtexte liegen auf jedem Debian-System in
`/usr/share/common-licenses`.
