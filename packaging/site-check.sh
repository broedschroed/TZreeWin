#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Prüft die Projektwebseite in site/. Exit 0 = in Ordnung.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
exec python3 -I - "$ROOT" <<'PY'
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
FORBIDDEN = ["Plagiat", "Beobachtung des Verhaltens"]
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

# Einzige erlaubte externe Adresse: das eigene Repository (Quelltext, Releases, Issues).
ALLOWED = re.compile(r"https://github\.com/broedschroed/TZreeWin(?:[/?#][^\s]*)?$")

ALLOWED_ANY = re.compile(r'(?<=href=")https://github\.com/broedschroed/TZreeWin(?=[/?#"])')

class P(HTMLParser):
    def __init__(s):
        super().__init__(convert_charrefs=True)
        s.links = []; s.ids = set(); s.h1 = 0; s.script = False
        s.lang = False; s.viewport = False; s.nav = None; s.in_nav = False
        s.cur = []
    def handle_starttag(s, tag, a):
        d = dict(a)
        if tag == "html" and d.get("lang") == "de": s.lang = True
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

pages = sorted(site.glob("*.html"))
if not pages:
    errors.append("keine Seiten in site/*.html")
navs = {}
parsed = {}
for f in pages:
    txt = f.read_text(encoding="utf-8")
    p = P(); p.name = f.name; p.feed(txt); parsed[f.name] = (p, txt)
    if not p.lang: errors.append(f'{f.name}: lang="de" fehlt')
    if not p.viewport: errors.append(f"{f.name}: meta viewport fehlt")
    if p.h1 != 1: errors.append(f"{f.name}: {p.h1} <h1> statt 1")
    if p.script or re.search(r"<script", txt, re.I): errors.append(f"{f.name}: <script gefunden")
    plain = re.sub(r"\s+", " ", html.unescape(re.sub(r"<[^>]+>", " ", txt)))
    # Die erlaubte Repository-Adresse enthält den Benutzernamen; sie ist vom Wortverbot ausgenommen.
    txt_w = ALLOWED_ANY.sub("", txt)
    for w in FORBIDDEN:
        if w.lower() in txt_w.lower() or w.lower() in html.unescape(txt_w).lower() or w.lower() in plain.lower():
            errors.append(f"{f.name}: verbotenes Wort '{w}'")
    if re.search(r"/home/(?!beispiel)|/Users/|[A-Za-z]:\\Users", txt):
        errors.append(f"{f.name}: Pfad außerhalb von /home/beispiel")
    if re.search(r"[\w.+-]+\s*(@|\(at\)|\[at\]| at )\s*[\w-]+\.[a-z]{2,}", plain, re.I):
        errors.append(f"{f.name}: sieht nach einer E-Mail-Adresse aus")
    if re.search(r"wine.{0,80}beobacht|beobacht.{0,80}wine", plain, re.I):
        print(f"WARNUNG: {f.name}: Wine zusammen mit Beobachtung/Verhalten; Herkunft prüfen")
    plain1 = plain.replace(" ,", ",").replace(" .", ".")
    formel_da = FORMEL in plain1.replace("  ", " ")
    if re.search(r"Clean.?Room", plain, re.I) and not formel_da:
        errors.append(f"{f.name}: Herkunftsformel fehlt oder weicht ab")
    if re.search(r"Original|Clean.?Room|Herkunft", plain, re.I) and not formel_da \
            and not re.search(r'href="umsetzung\.html', txt):
        errors.append(f"{f.name}: erwähnt Original/Herkunft ohne Formel und ohne Link auf umsetzung.html")
    for v in re.findall(r"TZreeWin Version\s+(\d+\.\d+\.\d+)", plain):
        if VERSION and v != VERSION: errors.append(f"{f.name}: Version {v} statt {VERSION} (Cargo.toml)")
    if TESTS:
        for n in re.findall(r"(\d{3,})\s+Tests\b", plain):
            if n != TESTS[0]: errors.append(f"{f.name}: Testzahl {n} statt {TESTS[0]} (Durchsicht)")
    if f.name == "sicherheit.html" and TESTS:
        m1 = re.search(r"(\d{3,})\s+Tests\b", plain); m2 = re.search(r"(\d+)\s+Tests laufen nur auf Anfrage", plain)
        if not m1 or m1.group(1) != TESTS[0]: errors.append(f"{f.name}: Testzahl {m1 and m1.group(1)} statt {TESTS[0]} (Durchsicht)")
        if not m2 or m2.group(1) != TESTS[1]: errors.append(f"{f.name}: Zahl der selten laufenden Tests {m2 and m2.group(1)} statt {TESTS[1]}")
    m = re.search(r"<nav\b.*?</nav>", txt, re.S)
    if not m: errors.append(f"{f.name}: <nav> fehlt")
    else:
        n = re.sub(r'\s*aria-current="page"', "", m.group(0))
        navs[f.name] = re.sub(r"\s+", " ", n)
        if m.group(0).count('aria-current="page"') != 1:
            errors.append(f"{f.name}: aria-current=\"page\" muss genau einmal im Menü stehen")
        if p.cur != [f.name]: errors.append(f"{f.name}: aria-current steht auf {p.cur} statt auf der eigenen Seite")
        hrefs = [h for k, h in p.nav if k == "a"]
        if hrefs != PAGES: errors.append(f"{f.name}: Menülinks {hrefs} statt {PAGES}")
    for tag in ("header", "main", "footer"):
        if not re.search(rf"<{tag}\b", txt): errors.append(f"{f.name}: <{tag}> fehlt")
if len(set(navs.values())) > 1:
    errors.append("Menü ist nicht in allen Seiten identisch: " + ", ".join(sorted(navs)))

for name, (p, txt) in parsed.items():
    for l in p.links:
        if "@" in l or l.lower().startswith(("mailto:", "tel:")):
            errors.append(f"{name}: mailto/tel/@ im Link {l}")
            continue
        if re.match(r"[a-z][a-z0-9+.-]*:", l, re.I):
            if l.lower().startswith(("http:", "https:")): pass  # erlaubt oder schon gemeldet
            continue
        path, _, frag = l.partition("#")
        target = site / path if path else site / name
        if path and not target.exists():
            errors.append(f"{name}: Link auf fehlende Datei {l}")
            continue
        if frag:
            tp = parsed.get(target.name)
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

a = site / "TZreeWin-Handbuch.pdf"; b = root / "docs/handbuch/TZreeWin-Handbuch.pdf"
if not a.exists(): errors.append("site/TZreeWin-Handbuch.pdf fehlt")
elif not b.exists() or a.read_bytes() != b.read_bytes():
    errors.append("site/TZreeWin-Handbuch.pdf weicht von docs/handbuch/TZreeWin-Handbuch.pdf ab")

if a.exists():
    raw = a.read_bytes(); n = None
    try:
        out = subprocess.run(["pdfinfo", str(a)], capture_output=True, text=True).stdout
        m = re.search(r"^Pages:\s*(\d+)", out, re.M); n = int(m.group(1)) if m else None
    except OSError:
        pass
    if n is None: n = len(re.findall(rb"/Type\s*/Page\b", raw))
    for name, (p, txt) in parsed.items():
        for m in re.finditer(r"(\d+)\s+Seiten", txt):
            if int(m.group(1)) != n: errors.append(f"{name}: '{m.group(0)}' stimmt nicht mit PDF ({n} Seiten)")

sp = site / "sicherheit.html"
if sp.exists():
    r = subprocess.run([sys.executable, "-I", str(root / "packaging/survey2html.py"), "--check",
                        str(sp), str(root / "docs/safety-survey.md")], capture_output=True, text=True)
    if r.returncode != 0:
        errors.append("sicherheit.html weicht von docs/safety-survey.md ab: " + (r.stderr or r.stdout).strip())

for png in sorted((site / "bilder").glob("*.png")):
    raw = png.read_bytes(); i = 8; kinds = []
    while i + 8 <= len(raw):
        ln = int.from_bytes(raw[i:i+4], "big"); kinds.append(raw[i+4:i+8].decode("latin1")); i += 12 + ln
    bad = [k for k in kinds if k in ("tEXt", "iTXt", "zTXt", "eXIf", "tIME")]
    if bad: errors.append(f"bilder/{png.name}: Metadaten-Chunks {bad}")
if a.exists() and re.search(rb"/Author\s*[(<]", a.read_bytes()):
    errors.append("PDF enthält /Author")

for e in errors: print("FEHLER:", e)
if not errors: print(f"site-check: {len(pages)} Seite(n) in Ordnung")
sys.exit(1 if errors else 0)
PY
