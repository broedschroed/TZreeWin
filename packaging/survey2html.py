#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Überführt die Sicherheitsdurchsicht docs/safety-survey.md in ein HTML-Fragment.

Aufruf:  python3 packaging/survey2html.py [--lang en] [DURCHSICHT] > fragment.html
         python3 packaging/survey2html.py [--lang en] --check SEITE [DURCHSICHT]
         python3 packaging/survey2html.py --check

--check SEITE vergleicht eine Seite mit der Durchsicht ihrer Sprache: dieselben
Kennungen in derselben Reihenfolge, je Eintrag dieselbe Zahl der Tests und der
nur auf Anfrage laufenden Tests („Kein eigener Test“ / „No dedicated test“ bei
null). Exit 0 = gleich.

--check ohne Seite prüft beides: site/sicherheit.html gegen
docs/safety-survey.md, site/en/sicherheit.html gegen docs/safety-survey.en.md,
und dass beide Durchsichten dieselben Kennungen in derselben Reihenfolge, je
Eintrag dieselben Fundstellen, Testnamen und Testzahlen, gleich viele Grenzen
und dieselbe Tabelle der Testzahlen haben (Pfade ab dem Repository dieses
Skripts). Die deutsche Durchsicht ist maßgeblich; die englische folgt ihr.

--lang en liest die englische Durchsicht (Standard docs/safety-survey.en.md,
Abschnitt „## Limits“, „(ignored)“, „no test“) und schreibt das Fragment
englisch.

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

EXPECTED = 102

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

GROUP_TITLES_EN = {
    "A": "Prompts, confirmations and stale displays",
    "B": "Copying and moving files",
    "C": "Deleting files",
    "D": "Renaming files",
    "E": "Making, renaming, deleting, pruning, grafting and mirroring directories",
    "F": "Drives, mount points and network shares",
    "G": "Changing permissions and dates",
    "H": "Packing, unpacking and viewing archives",
    "I": "Starting programs",
    "J": "Reading and displaying",
    "K": "TZreeWin's own files",
}

# Sprachabhängige Merkmale der Durchsicht und der Seite.
LANG = {
    "de": dict(survey="docs/safety-survey.md", page="site/sicherheit.html",
               titles=GROUP_TITLES, limits="## Grenzen", ignored="(ignoriert)",
               no_test="kein Test", partial="(prüft nur",
               none="Kein eigener Test.", one="Test", many="Tests",
               of_which="davon {n} nur auf Anfrage",
               part="Ein Teil ist ohne eigenen Test.",
               partial_text="Der Test prüft nicht auf jedem System alles.",
               page_none="Kein eigener Test", page_count=r"(\d+) Tests?\b",
               page_of_which=r"davon (\d+)", table_total="**gesamt**"),
    "en": dict(survey="docs/safety-survey.en.md", page="site/en/sicherheit.html",
               titles=GROUP_TITLES_EN, limits="## Limits", ignored="(ignored)",
               no_test="no test", partial="(checks only",
               none="No dedicated test.", one="test", many="tests",
               of_which="of which {n} only on request",
               part="Part of it has no dedicated test.",
               partial_text="The test does not check everything on every system.",
               page_none="No dedicated test", page_count=r"(\d+) tests?\b",
               page_of_which=r"of which (\d+)", table_total="**total**"),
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


def tests_of(rest: str, lang: str = "de"):
    """Zahl der genannten Tests und der davon ignorierten; Hinweise ohne Test."""
    L = LANG[lang]
    _, _, tpart = rest.partition("Test:")
    names = re.findall(r"`([a-z0-9_]+)`", tpart)
    ignored = len(re.findall(r"`[a-z0-9_]+`\s*" + re.escape(L["ignored"]), tpart))
    no_test = L["no_test"] in rest
    partial = L["partial"] in rest
    return len(names), ignored, no_test, partial


def parse(md: str, lang: str = "de"):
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
        if ln.startswith(LANG[lang]["limits"]):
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
            entries.append((m.group(1), int(m.group(2)), text, tests_of(rest, lang), rest))
            continue
        i += 1
    return groups, entries, limits


def render(groups, entries, limits, lang: str = "de") -> str:
    L = LANG[lang]
    out = []
    for g in groups:
        out.append(f'<section id="gruppe-{g.lower()}">')
        out.append(f"<h3>{g}. {html.escape(L['titles'][g])}</h3>")
        out.append('<ol class="safety" role="list">')
        for eg, n, text, (count, ignored, no_test, partial), _ in entries:
            if eg != g:
                continue
            if count == 0:
                tests = L["none"]
            else:
                tests = f"{count} " + (L["one"] if count == 1 else L["many"]) + (", " + L["of_which"].format(n=ignored) if ignored else "") + "."
                if no_test:
                    tests += " " + L["part"]
                if partial:
                    tests += " " + L["partial_text"]
            out.append(f'<li id="{eg.lower()}{n}"><span class="sid">{eg}{n}</span> '
                       f"{inline(text)} <span class=\"tests\">{tests}</span></li>")
        out.append("</ol>")
        out.append("</section>")
    out.append('<ul class="limits">')
    for item in limits:
        out.append(f"<li>{inline(item)}</li>")
    out.append("</ul>")
    return "\n".join(out) + "\n"


def page_entries(page: str, lang: str = "de"):
    """Kennung, Zahl der Tests und der nur auf Anfrage laufenden je Eintrag der Seite."""
    L = LANG[lang]
    out = []
    for m in re.finditer(r'<li id="([a-k]\d+)">(.*?)</li>', page, re.S):
        span = re.search(r'<span class="tests">(.*?)</span>', m.group(2), re.S)
        if not span:
            sys.exit(f"Seite: Eintrag {m.group(1)} ohne Testangabe")
        s = span.group(1)
        if s.startswith(L["page_none"]):
            count = 0
        else:
            c = re.match(L["page_count"], s)
            if not c:
                sys.exit(f"Seite: Eintrag {m.group(1)}: Testangabe nicht lesbar: {s}")
            count = int(c.group(1))
        d = re.search(L["page_of_which"], s)
        out.append((m.group(1).upper(), count, int(d.group(1)) if d else 0))
    return out


def check(page_path: pathlib.Path, entries, lang: str = "de", fatal: bool = True) -> list:
    want = [(f"{g}{n}", c[0], c[1]) for g, n, _, c, _ in entries]
    have = page_entries(page_path.read_text(encoding="utf-8"), lang)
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
    errors = [f"{page_path.name} ({lang}): {e}" for e in errors]
    if not fatal:
        return errors
    for e in errors:
        print("survey2html --check:", e, file=sys.stderr)
    if errors:
        sys.exit(1)
    print(f"survey2html --check: {len(have)} Einträge wie in der Durchsicht", file=sys.stderr)
    return []


def ticks(s: str):
    """Alle Angaben in Backticks (Pfade, Zeilen, Testnamen, Bezeichner) in ihrer Folge."""
    return re.findall(r"`([^`]*)`", s)


def table_of(md: str):
    """Die Zahlen der Tabelle im letzten Abschnitt (Testzahlen) und ihre Crate-Namen."""
    return re.findall(r"^\|\s*(\S+)\s*\|\s*\**(\d+)\**\s*\|\s*\**(\d+)\**\s*\|$", md, re.M)


# Übersetzte Platzhalter in Backticks (deutsch -> englisch), wie in site-check.sh
CODE_DE2EN = [("<Einstellungsdatei>", "<settings file>"), ("alt -> neu", "old -> new")]


def ticks_de2en(s: str):
    out = []
    for t in ticks(s):
        for d, e in CODE_DE2EN:
            t = t.replace(d, e)
        out.append(t)
    return out


def digits(s: str):
    """Ziffernfolgen im Text ohne Backticks; deutsches Datum 17.12.2026 als 2026-12-17."""
    s = re.sub(r"`[^`]*`", " ", s)
    s = re.sub(r"\b(\d{1,2})\.(\d{1,2})\.(\d{4})\b",
               lambda m: f"{m.group(3)}-{int(m.group(2)):02d}-{int(m.group(1)):02d}", s)
    return re.findall(r"\d+", s)


def compare_surveys(de, en) -> list:
    """Beide Durchsichten: Kennungen, Folge, Fundstellen, Testnamen, Testzahlen, Grenzen, Tabelle."""
    (dg, de_e, de_l, de_md), (eg, en_e, en_l, en_md) = de, en
    errors = []
    if dg != eg:
        errors.append(f"Gruppen: deutsch {dg}, englisch {eg}")
    ids_d = [f"{g}{n}" for g, n, *_ in de_e]
    ids_e = [f"{g}{n}" for g, n, *_ in en_e]
    if ids_d != ids_e:
        errors.append(f"Kennungen/Reihenfolge der Durchsichten weichen ab: deutsch {len(ids_d)}, englisch {len(ids_e)}")
    for a, b in zip(de_e, en_e):
        i = f"{a[0]}{a[1]}"
        if a[3] != b[3]:
            errors.append(f"{i}: Testangaben deutsch {a[3]}, englisch {b[3]}")
        if ticks(a[4]) != ticks(b[4]):
            errors.append(f"{i}: Fundstellen/Testnamen weichen ab")
        if ticks_de2en(a[2]) != ticks(b[2]):
            errors.append(f"{i}: Angaben in Backticks im Text weichen ab: {ticks(b[2])} statt {ticks_de2en(a[2])}")
        if digits(a[2]) != digits(b[2]):
            errors.append(f"{i}: Zahlen im Text weichen ab: {digits(b[2])} statt {digits(a[2])}")
    if len(de_l) != len(en_l):
        errors.append(f"Grenzen: deutsch {len(de_l)}, englisch {len(en_l)}")
    for k, (a, b) in enumerate(zip(de_l, en_l), 1):
        if ticks_de2en(a) != ticks(b):
            errors.append(f"Grenze {k}: Angaben in Backticks weichen ab: {ticks(b)} statt {ticks_de2en(a)}")
        if digits(a) != digits(b):
            errors.append(f"Grenze {k}: Zahlen weichen ab: {digits(b)} statt {digits(a)}")
    td = [(c, x, y) for c, x, y in table_of(de_md)]
    te = [(c, x, y) for c, x, y in table_of(en_md)]
    norm = lambda t: [(LANG["de"]["table_total"] if c == LANG["en"]["table_total"] else c, x, y) for c, x, y in t]
    if not td or norm(te) != td:
        errors.append(f"Tabelle der Testzahlen: deutsch {td}, englisch {te}")
    return errors


def load(src: pathlib.Path, lang: str):
    md = src.read_text(encoding="utf-8")
    groups, entries, limits = parse(md, lang)
    validate(groups, entries, limits, lang, src)
    return groups, entries, limits, md


def validate(groups, entries, limits, lang, src):
    L = LANG[lang]
    if len(entries) != EXPECTED:
        sys.exit(f"{src}: {len(entries)} Einträge statt {EXPECTED} gefunden: Durchsicht oder EXPECTED prüfen")
    if groups != list(L["titles"]):
        sys.exit(f"{src}: Gruppen {groups} statt {list(L['titles'])}")
    for g in groups:
        nums = [n for eg, n, *_ in entries if eg == g]
        if nums != list(range(1, len(nums) + 1)):
            sys.exit(f"{src}: Gruppe {g}: Nummern {nums} nicht lückenlos")
    if not limits:
        sys.exit(f"{src}: Abschnitt „{L['limits'][3:]}“ fehlt oder ist leer")


def check_all() -> None:
    root = pathlib.Path(__file__).resolve().parent.parent
    loaded = {lg: load(root / LANG[lg]["survey"], lg) for lg in LANG}
    errors = compare_surveys(loaded["de"], loaded["en"])
    for lg in LANG:
        errors += check(root / LANG[lg]["page"], loaded[lg][1], lg, fatal=False)
    for e in errors:
        print("survey2html --check:", e, file=sys.stderr)
    if errors:
        sys.exit(1)
    print(f"survey2html --check: beide Durchsichten gleich, beide Seiten mit je {EXPECTED} Einträgen "
          "wie in der Durchsicht", file=sys.stderr)


def main():
    args = sys.argv[1:]
    lang = "de"
    if args[:1] == ["--lang"]:
        if len(args) < 2 or args[1] not in LANG:
            sys.exit("--lang braucht de oder en")
        lang = args[1]
        args = args[2:]
    page = None
    if args[:1] == ["--check"]:
        if len(args) < 2:
            if lang != "de":
                sys.exit("--check ohne Seite prüft beide Sprachen; --lang dann weglassen")
            check_all()
            return
        page = pathlib.Path(args[1])
        args = args[2:]
    src = pathlib.Path(args[0] if args else LANG[lang]["survey"])
    groups, entries, limits, _ = load(src, lang)
    if page is not None:
        check(page, entries, lang)
        return
    sys.stdout.write(render(groups, entries, limits, lang))
    print(f"survey2html: {len(entries)} Einträge in {len(groups)} Gruppen, "
          f"{len(limits)} Grenzen", file=sys.stderr)


if __name__ == "__main__":
    main()
