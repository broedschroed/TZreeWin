#!/usr/bin/env bash
# Prüft die Projektwebseite in site/. Exit 0 = in Ordnung.
# Option --allow-missing-pages: Links auf die sechs Seitendateien dürfen noch ins Leere zeigen.
set -u
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
ALLOW=0
[ "${1:-}" = "--allow-missing-pages" ] && ALLOW=1
exec python3 -I - "$ROOT" "$ALLOW" <<'PY'
import re, sys, pathlib, html, subprocess
from html.parser import HTMLParser

root = pathlib.Path(sys.argv[1]); allow = sys.argv[2] == "1"
site = root / "site"
errors = []
PAGES = ["index.html", "motivation.html", "voraussetzungen.html",
         "funktionen.html", "sicherheit.html", "umsetzung.html"]
FORMEL = ("Clean-Room nach dem Handbuch, einigen Screenshots und meiner Erfahrung "
          "als langjähriger Nutzer, ohne verfügbares Programm, ohne Code, Texte oder "
          "Grafiken des Originals.")
FORBIDDEN = ["Plagiat", "Beobachtung des Verhaltens"]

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
        if "id" in d:
            if d["id"] in s.ids: errors.append(f"{s.name}: doppelte id {d['id']}")
            s.ids.add(d["id"])
        if tag == "style" or "style" in d: errors.append(f"{s.name}: <style> oder style= nicht erlaubt (nur style.css)")
        for k in ("href", "src"):
            if k in d and d[k] is not None: s.links.append(d[k])
        for k, v in a:
            if v and re.match(r"\s*(https?:)?//", v, re.I): errors.append(f"{s.name}: externer Verweis im Attribut {k}: {v}")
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
    for w in FORBIDDEN:
        plain = html.unescape(re.sub(r"<[^>]+>", "", txt)).lower()
        if w.lower() in txt.lower() or w.lower() in html.unescape(txt).lower() or w.lower() in plain:
            errors.append(f"{f.name}: verbotenes Wort '{w}'")
    if "Clean-Room" in txt and FORMEL not in re.sub(r"\s+", " ", re.sub(r"<[^>]+>", "", txt)):
        errors.append(f"{f.name}: Herkunftsformel fehlt oder weicht ab")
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
            if l.lower().startswith(("http:", "https:")): pass  # schon gemeldet
            continue
        path, _, frag = l.partition("#")
        target = site / path if path else site / name
        if path and not target.exists():
            if allow and path in PAGES: continue
            errors.append(f"{name}: Link auf fehlende Datei {l}")
            continue
        if frag:
            tp = parsed.get(target.name)
            if tp is None:
                if not (allow and path in PAGES): errors.append(f"{name}: Anker {l} nicht prüfbar")
            elif frag not in tp[0].ids: errors.append(f"{name}: Anker {l} ohne passende id")

for css in site.glob("*.css"):
    c = css.read_text(encoding="utf-8")
    if re.search(r"https?://|@import", c): errors.append(f"{css.name}: externer Verweis oder @import")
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

for e in errors: print("FEHLER:", e)
if not errors: print(f"site-check: {len(pages)} Seite(n) in Ordnung")
sys.exit(1 if errors else 0)
PY
