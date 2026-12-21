#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Prüft die Projektwebseite in site/ (Deutsch) und site/en/ (Englisch). Exit 0 = in Ordnung.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
exec python3 -I - "$ROOT" "$@" <<'PY'
import re, sys, pathlib, html, subprocess
from html.parser import HTMLParser

root = pathlib.Path(sys.argv[1])
site = root / "site"
errors = []
PAGES = ["index.html", "motivation.html", "voraussetzungen.html",
         "funktionen.html", "sicherheit.html", "umsetzung.html"]
FORMEL = ("Clean-Room nach dem Handbuch, einigen Screenshots und meiner Erfahrung "
          "als langjähriger Nutzer, ohne verfügbares Programm, ohne Code oder "
          "Grafiken des Originals")
FORMEL_EN = ("Clean-room implementation based on the manual, a few screenshots and my own "
             "experience as a long-time user, without access to the program and without "
             "code or graphics of the original.")
FORBIDDEN = ["Plagiat", "Beobachtung des Verhaltens", "plagiarism", "black-box", "black box",
             "observation of the behaviour", "observation of the behavior"]
LABELS = {"de": ["Start", "Motivation/Idee", "Systemvoraussetzungen", "Funktionsumfang",
                 "Funktionssicherheit", "Umsetzung"],
          "en": ["Home", "Motivation/Idea", "Requirements", "Features", "Safety", "Implementation"]}
NAVLABEL = {"de": "Hauptmenü", "en": "Main menu"}
SWITCH = {"de": ("Deutsch", "English"), "en": ("Deutsch", "English")}
FOOTER_EN = ("TZreeWin version {v} · License: GPL-3.0-or-later · Independent project with no "
             "connection to the makers of ZTreeWin and XTGold; neither supported nor authorised "
             "by them. · Source code on GitHub")
# Handbuch je Sprache: Seiten verlinken nur das ihrer Sprache
PDFS = {"de": "TZreeWin-Handbuch.pdf", "en": "TZreeWin-Manual.pdf"}
# Stoppwörter zur Erkennung sprachlicher Reste (außerhalb von code, kbd, q, blockquote)
DE_STOP = {"und", "der", "die", "das", "nicht", "mit", "für", "ist", "ein", "eine",
           "dem", "auf", "von", "wird", "sind", "oder", "bei", "nur", "wie"}
UMLAUT_OK = {"aufräumen"}  # Beispieldaten (Ordnername Zum-Aufräumen)
DE_STRICT = (DE_STOP - {"nur", "wie", "bei", "auf", "dem"}) | {"zurückgestellt", "weggelassen", "taste", "erklärung", "funktion"}  # ein Treffer in einem Textstück genügt
EN_STOP = {"the", "and", "not", "with", "for", "is", "are", "this", "that", "or", "of", "to"}
# Private Wörter (Name, Benutzername, Adresse) stehen nicht im Repository, sondern in einer
# nicht versionierten Datei, ein Wort je Zeile.
_priv = root / ".superpowers" / "site-forbidden.txt"
if _priv.exists():
    FORBIDDEN += [w.strip() for w in _priv.read_text(encoding="utf-8").splitlines() if w.strip()]
else:
    print("HINWEIS: .superpowers/site-forbidden.txt fehlt; private Wörter werden nicht geprüft")
_cargo = re.search(r'^version\s*=\s*"([^"]+)"', (root / "Cargo.toml").read_text(encoding="utf-8"), re.M)
VERSION = _cargo.group(1) if _cargo else None
if VERSION is None: errors.append("Version in Cargo.toml nicht gefunden")
_sv = (root / "docs/safety-survey.md").read_text(encoding="utf-8")
_tot = re.search(r"\*\*gesamt\*\*\s*\|\s*\*\*(\d+)\*\*\s*\|\s*\*\*(\d+)\*\*", _sv)
TESTS = _tot.groups() if _tot else None
if TESTS is None: errors.append("Testsumme in docs/safety-survey.md nicht gefunden")
_sv_en = root / "docs/safety-survey.en.md"
if _sv_en.exists():
    _tot_en = re.search(r"\*\*total\*\*\s*\|\s*\*\*(\d+)\*\*\s*\|\s*\*\*(\d+)\*\*", _sv_en.read_text(encoding="utf-8"))
    if not _tot_en or _tot_en.groups() != TESTS:
        errors.append(f"Testsumme in docs/safety-survey.en.md {_tot_en and _tot_en.groups()} statt {TESTS} (deutsche Durchsicht)")
else:
    errors.append("docs/safety-survey.en.md fehlt")

# Einzige erlaubte externe Adresse: das eigene Repository (Quelltext, Releases, Issues).
ALLOWED = re.compile(r"https://github\.com/broedschroed/TZreeWin(?:[/?#][^\s]*)?$")

ALLOWED_ANY = re.compile(r'(?<=href=")https://github\.com/broedschroed/TZreeWin(?=[/?#"])')

class P(HTMLParser):
    def __init__(s):
        super().__init__(convert_charrefs=True)
        s.links = []; s.ids = set(); s.h1 = 0; s.script = False
        s.lang = None; s.headings = []; s.alts = []; s.alts_bad = False; s.viewport = False; s.nav = None; s.in_nav = False
        s.cur = []
    def handle_starttag(s, tag, a):
        d = dict(a)
        if tag == "html": s.lang = d.get("lang")
        if tag in ("h1", "h2", "h3", "h4", "h5", "h6"): s.headings.append(tag)
        if tag == "link" and (d.get("rel") or "").lower() == "alternate": s.alts.append((d.get("hreflang"), d.get("href")))
        if tag == "meta" and d.get("name") == "viewport": s.viewport = True
        if tag == "h1": s.h1 += 1
        if tag == "img":
            if not (d.get("alt") or "").strip(): errors.append(f"{s.name}: <img> ohne alt-Text")
            for k in ("width", "height"):
                if not (d.get(k) or "").isdigit(): errors.append(f"{s.name}: <img> ohne {k}")
        if tag == "script": s.script = True
        if d.get("target") and not (d["target"] == "_self") and "noopener" not in (d.get("rel") or "").lower().split():
            errors.append(f"{s.name}: Link mit target ohne rel=\"noopener\"")
        if "id" in d:
            if d["id"] in s.ids: errors.append(f"{s.name}: doppelte id {d['id']}")
            s.ids.add(d["id"])
        if tag == "style" or "style" in d: errors.append(f"{s.name}: <style> oder style= nicht erlaubt (nur style.css)")
        for k in ("href", "src"):
            if k in d and d[k] is not None: s.links.append(d[k])
        for k, v in a:
            if k.lower().startswith("on"): errors.append(f"{s.name}: Ereignis-Attribut {k}")
            ok_ext = bool(v) and k == "href" and tag == "a" and ALLOWED.match(v) is not None
            if v and not ok_ext and re.match(r"\s*(https?:)?//", v, re.I): errors.append(f"{s.name}: externer Verweis im Attribut {k}: {v}")
            if v and not ok_ext and k in ("href", "src", "action", "poster", "srcset") and re.match(r"\s*[a-z][a-z0-9+.-]*:", v, re.I):
                errors.append(f"{s.name}: Verweis mit Schema im Attribut {k}: {v}")
        if tag == "nav":
            s.in_nav = True; s.nav = []
        if s.in_nav and tag == "a":
            s.nav.append(("a", d.get("href")))
            if "aria-current" in d: s.cur.append(d.get("href"))
    def handle_endtag(s, tag):
        if tag == "nav": s.in_nav = False
    def handle_data(s, t):
        if s.in_nav and t.strip(): s.nav.append(("t", t.strip()))

def segments(txt, strip_quotes=True):
    """Textstücke einer Seite ohne code/kbd/q/blockquote, dazu alt-Texte (für die Spracherkennung)."""
    t = re.sub(r"<(code|kbd|q|blockquote|pre)\b.*?</\1>", " ", txt, flags=re.S | re.I)
    segs = [html.unescape(m) for m in re.findall(r'\b(?:alt|data-label|title|aria-label)="([^"]*)"', t)]
    if strip_quotes:
        t = re.sub(r"„[^“]*“|“[^”]*”|&bdquo;.*?&ldquo;", " ", t)  # wörtliche Zitate (z. B. Meldungen des Programms)
    t = re.sub(r"<head\b.*?</head>", lambda m: " ".join(re.findall(r"<title>(.*?)</title>", m.group(0), re.S)) + "\n", t, flags=re.S)
    segs += [html.unescape(s) for s in re.split(r"<[^>]+>", t)]
    return [s.strip() for s in segs if s.strip()]

def words(s):
    return re.findall(r"[a-zäöüß]+", s.lower())

de_files = sorted(site.glob("*.html"))
en_dir = site / "en"
en_files = sorted(en_dir.glob("*.html")) if en_dir.is_dir() else []
if not de_files:
    errors.append("keine Seiten in site/*.html")
pages = de_files + en_files
navs = {}
parsed = {}
LANGOF = {}
for f in pages:
    rel = f.relative_to(site).as_posix()
    lg = "en" if f.parent == en_dir else "de"
    LANGOF[rel] = lg
    txt = f.read_text(encoding="utf-8")
    p = P(); p.name = rel; p.feed(txt); parsed[rel] = (p, txt)
    name = rel
    if p.lang != lg: errors.append(f'{name}: lang="{lg}" fehlt (gefunden: {p.lang})')
    if not p.viewport: errors.append(f"{name}: meta viewport fehlt")
    if p.h1 != 1: errors.append(f"{name}: {p.h1} <h1> statt 1")
    if p.script or re.search(r"<script", txt, re.I): errors.append(f"{name}: <script gefunden")
    plain = re.sub(r"\s+", " ", html.unescape(re.sub(r"<[^>]+>", " ", txt)))
    # Die erlaubte Repository-Adresse enthält den Benutzernamen; sie ist vom Wortverbot ausgenommen.
    txt_w = ALLOWED_ANY.sub("", txt)
    for w in FORBIDDEN:
        if w.lower() in txt_w.lower() or w.lower() in html.unescape(txt_w).lower() or w.lower() in plain.lower():
            errors.append(f"{name}: verbotenes Wort '{w}'")
    if re.search(r"/home/(?!beispiel)|/Users/|[A-Za-z]:\\Users", txt):
        errors.append(f"{name}: Pfad außerhalb von /home/beispiel")
    if re.search(r"[\w.+-]+\s*(@|\(at\)|\[at\]| at )\s*[\w-]+\.[a-z]{2,}", plain, re.I):
        errors.append(f"{name}: sieht nach einer E-Mail-Adresse aus")
    if re.search(r"wine.{0,80}beobacht|beobacht.{0,80}wine", plain, re.I):
        print(f"WARNUNG: {name}: Wine zusammen mit Beobachtung/Verhalten; Herkunft prüfen")
    if re.search(r"English manual is planned|englisches Handbuch\b.{0,40}geplant", plain, re.I):
        errors.append(f"{name}: kündigt das englische Handbuch noch als geplant an")
    plain1 = plain.replace(" ,", ",").replace(" .", ".").replace("  ", " ")
    umsetzung_link = re.search(r'href="(\.\./)?umsetzung\.html', txt)
    formel_da = FORMEL in plain1
    formel_en = FORMEL_EN in plain1
    if lg == "de":
        if re.search(r"Clean.?Room", plain, re.I) and not formel_da:
            errors.append(f"{name}: Herkunftsformel fehlt oder weicht ab")
        if re.search(r"Original|Clean.?Room|Herkunft", plain, re.I) and not formel_da and not umsetzung_link:
            errors.append(f"{name}: erwähnt Original/Herkunft ohne Formel und ohne Link auf umsetzung.html")
        if formel_en: errors.append(f"{name}: englische Herkunftsformel auf deutscher Seite")
    else:
        if re.search(r"clean.?room", plain, re.I) and not formel_en:
            errors.append(f"{name}: Herkunftsformel (englisch) fehlt oder weicht ab")
        if re.search(r"origin|clean.?room|original", plain, re.I) and not formel_en and not umsetzung_link:
            errors.append(f"{name}: erwähnt original/origin ohne Formel und ohne Link auf umsetzung.html")
        if formel_da or re.search(r"Clean-Room nach dem Handbuch", plain):
            errors.append(f"{name}: deutsche Herkunftsformel auf englischer Seite")
        want = FOOTER_EN.format(v=VERSION)
        fm = re.search(r"<footer\b.*?</footer>", txt, re.S)
        ftxt = re.sub(r"\s+", " ", html.unescape(re.sub(r"<[^>]+>", " ", fm.group(0)))).strip() if fm else ""
        if ftxt != want: errors.append(f"{name}: Fußzeile weicht ab: '{ftxt}'")
    # Sprachreste
    segs = segments(txt, strip_quotes=(lg == "de"))
    if lg == "en":
        total = 0
        for s in segs:
            for w in words(s):
                if re.search(r"[äöüß]", w) and w not in UMLAUT_OK:
                    errors.append(f"{name}: deutsches Wort mit Umlaut '{w}' in '{s[:60]}'")
                    break
            hit = [w for w in words(s) if w in DE_STOP]
            total += len(hit)
            if hit and any(w in DE_STRICT for w in hit):
                errors.append(f"{name}: deutsche Reste in '{s[:60]}'")
        if total >= 3: errors.append(f"{name}: {total} deutsche Stoppwörter")
    else:
        total = sum(1 for s in segs for w in words(s) if w in EN_STOP)
        if total >= 3: errors.append(f"{name}: {total} englische Stoppwörter")
    ver_re = r"TZreeWin Version\s+(\d+\.\d+\.\d+)" if lg == "de" else r"TZreeWin version\s+(\d+\.\d+\.\d+)"
    for v in re.findall(ver_re, plain):
        if VERSION and v != VERSION: errors.append(f"{name}: Version {v} statt {VERSION} (Cargo.toml)")
    if TESTS:
        for n in re.findall(r"(\d{3,})\s+" + ("Tests" if lg == "de" else "tests") + r"\b", plain):
            if n != TESTS[0]: errors.append(f"{name}: Testzahl {n} statt {TESTS[0]} (Durchsicht)")
    if pathlib.PurePosixPath(name).name == "sicherheit.html" and TESTS:
        if lg == "de":
            m1 = re.search(r"(\d{3,})\s+Tests\b", plain); m2 = re.search(r"(\d+)\s+Tests laufen nur auf Anfrage", plain)
        else:
            m1 = re.search(r"(\d{3,})\s+tests passed\b", plain); m2 = re.search(r"(\d+)\s+tests run only on request", plain)
        if not m1 or m1.group(1) != TESTS[0]: errors.append(f"{name}: Testzahl {m1 and m1.group(1)} statt {TESTS[0]} (Durchsicht)")
        if not m2 or m2.group(1) != TESTS[1]: errors.append(f"{name}: Zahl der selten laufenden Tests {m2 and m2.group(1)} statt {TESTS[1]}")
    # PDF-Links: nur das Handbuch der eigenen Sprache, auf der Startseite muss es verlinkt sein
    pdfs = [l.partition("#")[0].rsplit("/", 1)[-1] for l in p.links if l.partition("#")[0].lower().endswith(".pdf")]
    for x in pdfs:
        if x != PDFS[lg]: errors.append(f"{name}: PDF-Link auf {x} statt {PDFS[lg]}")
    if pathlib.PurePosixPath(name).name == "index.html" and PDFS[lg] not in pdfs:
        errors.append(f"{name}: Link auf {PDFS[lg]} fehlt")
    # Menü
    m = re.search(r"<nav\b.*?</nav>", txt, re.S)
    if not m: errors.append(f"{name}: <nav> fehlt")
    else:
        n = re.sub(r'\s*aria-current="page"', "", m.group(0))
        navs.setdefault(lg, {})[name] = re.sub(r"\s+", " ", n)
        if m.group(0).count('aria-current="page"') != 1:
            errors.append(f"{name}: aria-current=\"page\" muss genau einmal im Menü stehen")
        own = pathlib.PurePosixPath(rel).name
        if p.cur != [own]: errors.append(f"{name}: aria-current steht auf {p.cur} statt auf der eigenen Seite")
        hrefs = [h for k, h in p.nav if k == "a"]
        if hrefs != PAGES: errors.append(f"{name}: Menülinks {hrefs} statt {PAGES}")
        labels = [h for k, h in p.nav if k == "t"]
        if labels != LABELS[lg]: errors.append(f"{name}: Menübeschriftungen {labels} statt {LABELS[lg]}")
        if f'aria-label="{NAVLABEL[lg]}"' not in m.group(0): errors.append(f"{name}: Menü ohne aria-label \"{NAVLABEL[lg]}\"")
    # Umschalter
    own = pathlib.PurePosixPath(rel).name
    other = "en" if lg == "de" else "de"
    ls = re.findall(r'<p class="lang">(.*?)</p>', txt, re.S)
    if len(ls) != 1: errors.append(f"{name}: Umschalter <p class=\"lang\" fehlt oder mehrfach")
    else:
        blk = ls[0]
        if re.sub(r"\s+", " ", html.unescape(re.sub(r"<[^>]+>", "", blk))).strip() != "Deutsch | English":
            errors.append(f"{name}: Umschalter muss 'Deutsch | English' zeigen")
        cur_lbl = "Deutsch" if lg == "de" else "English"
        oth_lbl = "English" if lg == "de" else "Deutsch"
        if not re.fullmatch(r'\s*' + (rf'<span aria-current="true">{cur_lbl}</span> \| <a href="[^"]+" hreflang="en" lang="en">English</a>'
                                      if lg == "de" else
                                      rf'<a href="[^"]+" hreflang="de" lang="de">Deutsch</a> \| <span aria-current="true">{cur_lbl}</span>') + r'\s*', blk):
            errors.append(f"{name}: Umschalter hat nicht die vorgeschriebene Form (aktuelle Sprache span aria-current=\"true\", andere Sprache Link mit hreflang)")
        hm = re.search(r'<a href="([^"]+)"', blk)
        want = ("en/" + own) if lg == "de" else ("../" + own)
        if not hm or hm.group(1) != want: errors.append(f"{name}: Umschalter zeigt auf {hm and hm.group(1)} statt {want}")
    if txt.count('aria-current="true"') != 1: errors.append(f"{name}: aria-current=\"true\" muss genau einmal vorkommen")
    # hreflang-Alternativen
    wantalts = sorted([("de", own if lg == "de" else "../" + own), ("en", "en/" + own if lg == "de" else own)])
    if sorted(p.alts) != wantalts: errors.append(f"{name}: hreflang-Alternativen {sorted(p.alts)} statt {wantalts}")
    for tag in ("header", "main", "footer"):
        if not re.search(rf"<{tag}\b", txt): errors.append(f"{name}: <{tag}> fehlt")
for lg, d in navs.items():
    if len(set(d.values())) > 1:
        errors.append(f"Menü ist nicht in allen {lg}-Seiten identisch: " + ", ".join(sorted(d)))

# Paare Deutsch <-> Englisch: Aufbau, Zahlen, Tasten, Statusangaben und Verweise je Abschnitt und Tabellenzeile
# (nicht der Fließtext: Übersetzungen dürfen abweichen).
DE2EN_KEYS = [("Shift-Buchstabe", "Shift-letter"), ("Strg", "Ctrl")]
# Platzhalter in <code>, die übersetzt werden (keine Programmausgaben)
DE2EN_CODE = [("<Einstellungsdatei>", "<settings file>"), ("alt -> neu", "old -> new")]
STATUS = [("zurückgestellt", "deferred"), ("bewusst weggelassen", "deliberately left out")]
LABEL = {"Taste": "Key", "Erklärung": "Explanation", "Funktion": "Function"}
def chunks(txt):
    m = re.search(r"<main\b.*?</main>", txt, re.S)
    return re.split(r"(?=<tr>|<h[1-6]\b)", m.group(0) if m else "")
def facts(chunk, lg):
    c = re.sub(r"<pre\b.*?</pre>", " ", chunk, flags=re.S)
    keys = [html.unescape(x[1]) for x in re.findall(r"<(kbd|code)>(.*?)</\1>", c, re.S)]
    if lg == "de":
        for d, e in DE2EN_KEYS + DE2EN_CODE: keys = [k.replace(d, e) for k in keys]
    vis = html.unescape(re.sub(r"<[^>]+>", " ", c))
    vis = re.sub(r"\(PDF, \d+ (?:Seiten|pages)\)", " ", vis)  # Seitenzahl je Handbuch, unten gegen das PDF geprüft
    if lg == "de":  # deutsches Datum 17.12.2026 = englisch 2026-12-17
        vis = re.sub(r"\b(\d{1,2})\.(\d{1,2})\.(\d{4})\b", lambda m: f"{m.group(3)}-{int(m.group(2)):02d}-{int(m.group(1)):02d}", vis)
    nums = re.findall(r"\d+", vis)
    low = vis.lower()
    st = [low.count(d if lg == "de" else e) for d, e in STATUS]
    refs = [r.replace("../", "") for r in re.findall(r'\b(?:href|src)="([^"]*)"', c)]
    if lg == "de": refs = [PDFS["en"] if r == PDFS["de"] else r for r in refs]
    labs = re.findall(r'data-label="([^"]*)"', c)
    ths = re.findall(r"<th\b[^>]*>(.*?)</th>", c)
    lis = len(re.findall(r"<li\b", c))  # Zahl der Listeneinträge (keine Grenze, kein Punkt darf fehlen)
    if lg == "de": labs = [LABEL.get(x, x) for x in labs]
    ths = [LABEL.get(x, x) if lg == "de" else x for x in ths if x in LABEL or x in LABEL.values()] + [None] * sum(
        1 for x in ths if x not in LABEL and x not in LABEL.values())
    return keys, nums, st, refs, labs, ths, lis
def compare_pair(name, de_txt, en_txt):
    a, b = chunks(de_txt), chunks(en_txt)
    if len(a) != len(b):
        errors.append(f"en/{name}: {len(b)} Abschnitte/Tabellenzeilen statt {len(a)} wie in {name}"); return
    for i, (x, y) in enumerate(zip(a, b), 1):
        for what, u, v in zip(("Tasten/Code", "Zahlen", "Statusangaben", "Verweise", "data-label", "Tabellenköpfe", "Listeneinträge"),
                              facts(x, "de"), facts(y, "en")):
            if u != v:
                lead = re.sub(r"\s+", " ", re.sub(r"<[^>]+>", " ", y)).strip()[:50]
                errors.append(f"en/{name}: {what} weichen von {name} ab (Abschnitt {i}, '{lead}'): {v} statt {u}")

# Paare
for name in PAGES:
    de_ok = name in parsed; en_ok = "en/" + name in parsed
    if not de_ok: errors.append(f"deutsche Seite {name} fehlt")
    if not en_ok:
        errors.append(f"englische Seite en/{name} fehlt")
        continue
    if not de_ok: continue
    a_, b_ = parsed[name][0], parsed["en/" + name][0]
    if a_.headings != b_.headings: errors.append(f"en/{name}: Folge der Überschriftenebenen weicht von {name} ab: {b_.headings} statt {a_.headings}")
    if a_.ids != b_.ids: errors.append(f"en/{name}: id-Menge weicht von {name} ab: {sorted(a_.ids ^ b_.ids)}")
    compare_pair(name, parsed[name][1], parsed["en/" + name][1])
for rel in parsed:
    if LANGOF[rel] == "en" and pathlib.PurePosixPath(rel).name not in PAGES:
        errors.append(f"{rel}: englische Seite ohne deutsche Gegenseite / nicht im Menü")

for name, (p, txt) in parsed.items():
    base = (site / name).parent
    for l in p.links:
        if "@" in l or l.lower().startswith(("mailto:", "tel:")):
            errors.append(f"{name}: mailto/tel/@ im Link {l}")
            continue
        if re.match(r"[a-z][a-z0-9+.-]*:", l, re.I):
            if l.lower().startswith(("http:", "https:")): pass  # erlaubt oder schon gemeldet
            continue
        path, _, frag = l.partition("#")
        target = (base / path).resolve() if path else (site / name)
        try:
            trel = target.relative_to(site.resolve()).as_posix() if path else name
        except ValueError:
            errors.append(f"{name}: Link {l} verlässt site/"); continue
        if path and not target.exists():
            errors.append(f"{name}: Link auf fehlende Datei {l}")
            continue
        if frag:
            tp = parsed.get(trel)
            if tp is None:
                errors.append(f"{name}: Anker {l} nicht prüfbar")
            elif frag not in tp[0].ids: errors.append(f"{name}: Anker {l} ohne passende id")

for css in site.glob("*.css"):
    c = css.read_text(encoding="utf-8")
    if re.search(r"https?://|@import|url\(\s*['\"]?//", c, re.I): errors.append(f"{css.name}: externer Verweis oder @import")
    for w in FORBIDDEN:
        if w.lower() in c.lower(): errors.append(f"{css.name}: verbotenes Wort '{w}'")
    for u in re.findall(r"url\(\s*['\"]?([^)'\"]+)", c):
        if not u.startswith("data:") and not (site / u).exists():
            errors.append(f"{css.name}: url({u}) zeigt ins Leere")

for lg, pdf in PDFS.items():
    a = site / pdf; b = root / "docs/handbuch" / pdf
    if not a.exists():
        errors.append(f"site/{pdf} fehlt")
        continue
    if not b.exists() or a.read_bytes() != b.read_bytes():
        errors.append(f"site/{pdf} weicht von docs/handbuch/{pdf} ab")
    raw = a.read_bytes(); n = None
    m = re.search(rb"/Type\s*/Catalog.*?/Lang\(([^)]*)\)", raw, re.S)
    found = m.group(1).decode("latin1") if m else None
    if not found or not found.startswith(lg + "-"): errors.append(f"{pdf}: Sprache {found} statt {lg}")
    try:
        out = subprocess.run(["pdfinfo", str(a)], capture_output=True, text=True).stdout
        m = re.search(r"^Pages:\s*(\d+)", out, re.M); n = int(m.group(1)) if m else None
    except OSError:
        pass
    if n is None: n = len(re.findall(rb"/Type\s*/Page\b", raw))
    for name, (p, txt) in parsed.items():
        if LANGOF[name] != lg: continue
        for m in re.finditer(r"(\d+)\s+" + ("pages" if lg == "en" else "Seiten"), txt):
            if int(m.group(1)) != n: errors.append(f"{name}: '{m.group(0)}' stimmt nicht mit {pdf} ({n} Seiten)")
    if re.search(rb"/Author\s*[(<]", raw):
        errors.append(f"{pdf} enthält /Author")

sp = site / "sicherheit.html"; sp_en = site / "en" / "sicherheit.html"
SURVEY_N = 102
for rel in ("sicherheit.html", "en/sicherheit.html"):
    if rel in parsed:
        ids = re.findall(r'<li id="([a-k]\d+)">', parsed[rel][1])
        if len(ids) != SURVEY_N or len(set(ids)) != SURVEY_N:
            errors.append(f"{rel}: {len(ids)} Schutzmaßnahmen statt {SURVEY_N}")
if "sicherheit.html" in parsed and "en/sicherheit.html" in parsed:
    da = re.findall(r'<li id="([a-k]\d+)">.*?<span class="tests">(\d*)', parsed["sicherheit.html"][1])
    ea = re.findall(r'<li id="([a-k]\d+)">.*?<span class="tests">(\d*)', parsed["en/sicherheit.html"][1])
    if da != ea: errors.append("en/sicherheit.html: Kennungen, Reihenfolge oder Testzahlen weichen von sicherheit.html ab")
if sp.exists() and sp_en.exists():
    # beide Seiten gegen ihre Durchsicht und beide Durchsichten gegeneinander
    r = subprocess.run([sys.executable, "-I", str(root / "packaging/survey2html.py"), "--check"],
                       capture_output=True, text=True)
    if r.returncode != 0:
        errors.append("Sicherheitsseiten/Durchsichten weichen ab: " + (r.stderr or r.stdout).strip())
elif sp.exists():
    r = subprocess.run([sys.executable, "-I", str(root / "packaging/survey2html.py"), "--check",
                        str(sp), str(root / "docs/safety-survey.md")], capture_output=True, text=True)
    if r.returncode != 0:
        errors.append("sicherheit.html weicht von docs/safety-survey.md ab: " + (r.stderr or r.stdout).strip())
    errors.append("en/sicherheit.html fehlt")

for png in sorted((site / "bilder").glob("*.png")):
    raw = png.read_bytes(); i = 8; kinds = []
    while i + 8 <= len(raw):
        ln = int.from_bytes(raw[i:i+4], "big"); kinds.append(raw[i+4:i+8].decode("latin1")); i += 12 + ln
    bad = [k for k in kinds if k in ("tEXt", "iTXt", "zTXt", "eXIf", "tIME")]
    if bad: errors.append(f"bilder/{png.name}: Metadaten-Chunks {bad}")

# Deutsche Reste in der englischen Durchsicht (außerhalb von Backticks und Codeblöcken)
if _sv_en.exists():
    _t = re.sub(r"```.*?```", " ", _sv_en.read_text(encoding="utf-8"), flags=re.S)
    _t = re.sub(r"`[^`]*`", " ", _t)
    _total = 0
    for _ln in _t.splitlines():
        _ws = words(_ln)
        _um = [w for w in _ws if re.search(r"[äöüß]", w)]
        if _um: errors.append(f"docs/safety-survey.en.md: deutsches Wort mit Umlaut '{_um[0]}' in '{_ln.strip()[:60]}'")
        _hit = [w for w in _ws if w in DE_STOP]
        _total += len(_hit)
        if any(w in DE_STRICT for w in _hit): errors.append(f"docs/safety-survey.en.md: deutsche Reste in '{_ln.strip()[:60]}'")
    if _total >= 3: errors.append(f"docs/safety-survey.en.md: {_total} deutsche Stoppwörter")

for e in errors: print("FEHLER:", e)
if not errors: print(f"site-check: {len(pages)} Seite(n) in Ordnung")
sys.exit(1 if errors else 0)
PY
