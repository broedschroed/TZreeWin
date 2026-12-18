#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Überführt die Sicherheitsdurchsicht docs/safety-survey.md in ein HTML-Fragment.

Aufruf:  python3 packaging/survey2html.py [docs/safety-survey.md] > fragment.html
         python3 packaging/survey2html.py --check site/sicherheit.html [docs/safety-survey.md]

--check vergleicht die Seite mit der Durchsicht: dieselben Kennungen in derselben
Reihenfolge, je Eintrag dieselbe Zahl der Tests und der nur auf Anfrage
laufenden Tests („Kein eigener Test“ bei null). Exit 0 = gleich.

Ausgabe: je Gruppe A bis K ein <section id="gruppe-x"> mit Überschrift und je
Schutzmaßnahme ein Eintrag mit Kennung (A1 ...), Titel und Text. Fundstellen im
Code und Testnamen werden weggelassen; je Eintrag steht nur die Zahl der Tests.
Ein Absatz „Grenzen“ folgt als Liste.

Das Fragment ist der Ausgangspunkt für site/sicherheit.html. Die Seite wurde
einmalig daraus erzeugt und danach von Hand in Alltagssprache gebracht; das
Skript dient als Prüfung, dass keine Maßnahme verloren geht. Es bricht ab, wenn
die Durchsicht nicht genau EXPECTED Einträge enthält (bei späteren Änderungen
der Durchsicht die Zahl hier anpassen).
"""
import html
import pathlib
import re
import sys

EXPECTED = 92

GROUP_TITLES = {
    "A": "Rückfragen, Bestätigungen und veraltete Anzeigen",
    "B": "Kopieren und Verschieben von Dateien",
    "C": "Löschen von Dateien",
    "D": "Umbenennen von Dateien",
    "E": "Verzeichnisse anlegen, umbenennen, löschen, beschneiden, verpflanzen und spiegeln",
    "F": "Laufwerke, Einhängepunkte und Netzwerkfreigaben",
    "G": "Rechte und Datum ändern",
    "H": "Archive packen, entpacken und ansehen",
    "I": "Programme starten",
    "J": "Lesen und Anzeigen",
    "K": "Eigene Dateien von TZreeWin",
}

ENTRY = re.compile(r"^\*\*([A-K])(\d+)\.\s")
GROUP = re.compile(r"^## ([A-K])\. ")
# Beginn der Fundstellen: eine Zeile, die mit einem Pfad in Backticks beginnt,
# oder eine Zeile, die mit "Test:" beginnt.
LOCATION = re.compile(r"^(`tzw-|Test:)")


def inline(md: str) -> str:
    """Markdown-Auszeichnung (nur `code` und **fett**) nach HTML."""
    codes = []

    def keep(m):
        codes.append("<code>" + html.escape(m.group(1), quote=False) + "</code>")
        return f"\x00{len(codes) - 1}\x00"

    t = html.escape(re.sub(r"`([^`]*)`", keep, md), quote=False)
    t = re.sub(r"\*\*(.+?)\*\*", r"<strong>\1</strong>", t)
    return re.sub(r"\x00(\d+)\x00", lambda m: codes[int(m.group(1))], t)


def split_entry(lines):
    """Text und Fundstellen-Teil eines Eintrags trennen."""
    text, rest = [], []
    for ln in lines:
        if rest or LOCATION.match(ln.strip()):
            rest.append(ln)
        else:
            text.append(ln)
    return " ".join(l.strip() for l in text), " ".join(l.strip() for l in rest)


def tests_of(rest: str):
    """Zahl der genannten Tests und der davon ignorierten; Hinweise ohne Test."""
    _, _, tpart = rest.partition("Test:")
    names = re.findall(r"`([a-z0-9_]+)`", tpart)
    ignored = len(re.findall(r"`[a-z0-9_]+`\s*\(ignoriert\)", tpart))
    no_test = "kein Test" in rest
    partial = "(prüft nur" in rest
    return len(names), ignored, no_test, partial


def parse(md: str):
    groups, entries, limits = [], [], []
    cur_group = None
    lines = md.splitlines()
    i = 0
    in_limits = False
    while i < len(lines):
        ln = lines[i]
        m = GROUP.match(ln)
        if m:
            cur_group = m.group(1)
            groups.append(cur_group)
            in_limits = False
            i += 1
            continue
        if ln.startswith("## Grenzen"):
            in_limits = True
            cur_group = None
            i += 1
            continue
        if ln.startswith("## ") and in_limits:
            in_limits = False
        if in_limits and ln.startswith("- "):
            item = [ln[2:]]
            i += 1
            while i < len(lines) and lines[i].startswith("  "):
                item.append(lines[i].strip())
                i += 1
            limits.append(" ".join(item))
            continue
        m = ENTRY.match(ln)
        if m and cur_group:
            if m.group(1) != cur_group:
                sys.exit(f"Eintrag {m.group(1)}{m.group(2)} steht in Gruppe {cur_group}")
            block = []
            while i < len(lines) and lines[i].strip():
                block.append(lines[i])
                i += 1
            text, rest = split_entry(block)
            text = ENTRY.sub("**", text, count=1)
            entries.append((m.group(1), int(m.group(2)), text, tests_of(rest)))
            continue
        i += 1
    return groups, entries, limits


def render(groups, entries, limits) -> str:
    out = []
    for g in groups:
        out.append(f'<section id="gruppe-{g.lower()}">')
        out.append(f"<h3>{g}. {html.escape(GROUP_TITLES[g])}</h3>")
        out.append('<ol class="safety" role="list">')
        for eg, n, text, (count, ignored, no_test, partial) in entries:
            if eg != g:
                continue
            if count == 0:
                tests = "Kein eigener Test."
            else:
                tests = f"{count} Test" + ("s" if count != 1 else "") + (f", davon {ignored} nur auf Anfrage" if ignored else "") + "."
                if no_test:
                    tests += " Ein Teil ist ohne eigenen Test."
                if partial:
                    tests += " Der Test prüft nicht auf jedem System alles."
            out.append(f'<li id="{eg.lower()}{n}"><span class="sid">{eg}{n}</span> '
                       f"{inline(text)} <span class=\"tests\">{tests}</span></li>")
        out.append("</ol>")
        out.append("</section>")
    out.append('<ul class="limits">')
    for item in limits:
        out.append(f"<li>{inline(item)}</li>")
    out.append("</ul>")
    return "\n".join(out) + "\n"


def page_entries(page: str):
    """Kennung, Zahl der Tests und der nur auf Anfrage laufenden je Eintrag der Seite."""
    out = []
    for m in re.finditer(r'<li id="([a-k]\d+)">(.*?)</li>', page, re.S):
        span = re.search(r'<span class="tests">(.*?)</span>', m.group(2), re.S)
        if not span:
            sys.exit(f"Seite: Eintrag {m.group(1)} ohne Testangabe")
        s = span.group(1)
        if s.startswith("Kein eigener Test"):
            count = 0
        else:
            c = re.match(r"(\d+) Tests?\b", s)
            if not c:
                sys.exit(f"Seite: Eintrag {m.group(1)}: Testangabe nicht lesbar: {s}")
            count = int(c.group(1))
        d = re.search(r"davon (\d+)", s)
        out.append((m.group(1).upper(), count, int(d.group(1)) if d else 0))
    return out


def check(page_path: pathlib.Path, entries) -> None:
    want = [(f"{g}{n}", c[0], c[1]) for g, n, _, c in entries]
    have = page_entries(page_path.read_text(encoding="utf-8"))
    errors = []
    if [w[0] for w in want] != [h[0] for h in have]:
        errors.append(f"Kennungen/Reihenfolge: Seite {len(have)}, Durchsicht {len(want)}")
        ws, hs = {w[0] for w in want}, {h[0] for h in have}
        if ws - hs: errors.append("fehlen auf der Seite: " + ", ".join(sorted(ws - hs)))
        if hs - ws: errors.append("nicht in der Durchsicht: " + ", ".join(sorted(hs - ws)))
    hd = {h[0]: h for h in have}
    for w in want:
        h = hd.get(w[0])
        if h and h != w:
            errors.append(f"{w[0]}: Seite {h[1]} Tests/{h[2]} auf Anfrage, Durchsicht {w[1]}/{w[2]}")
    for e in errors:
        print("survey2html --check:", e, file=sys.stderr)
    if errors:
        sys.exit(1)
    print(f"survey2html --check: {len(have)} Einträge wie in der Durchsicht", file=sys.stderr)


def main():
    args = sys.argv[1:]
    page = None
    if args[:1] == ["--check"]:
        if len(args) < 2:
            sys.exit("--check braucht den Pfad der Seite")
        page = pathlib.Path(args[1])
        args = args[2:]
    src = pathlib.Path(args[0] if args else "docs/safety-survey.md")
    groups, entries, limits = parse(src.read_text(encoding="utf-8"))
    if len(entries) != EXPECTED:
        sys.exit(f"{len(entries)} Einträge statt {EXPECTED} gefunden: Durchsicht oder EXPECTED prüfen")
    if groups != list(GROUP_TITLES):
        sys.exit(f"Gruppen {groups} statt {list(GROUP_TITLES)}")
    for g in groups:
        nums = [n for eg, n, *_ in entries if eg == g]
        if nums != list(range(1, len(nums) + 1)):
            sys.exit(f"Gruppe {g}: Nummern {nums} nicht lückenlos")
    if not limits:
        sys.exit("Abschnitt „Grenzen“ fehlt oder ist leer")
    if page is not None:
        check(page, entries)
        return
    sys.stdout.write(render(groups, entries, limits))
    print(f"survey2html: {len(entries)} Einträge in {len(groups)} Gruppen, "
          f"{len(limits)} Grenzen", file=sys.stderr)


if __name__ == "__main__":
    main()
