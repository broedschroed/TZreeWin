#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Prints the Debian copyright file (DEP-5) for the tzreewin package.

The Rust libraries that end up in the binary are those of
`cargo tree -e normal --target x86_64-unknown-linux-gnu` (real feature
resolution, no dev or build-only crates); authors come from
`cargo metadata`. For each crate one licence is chosen (MIT or Apache-2.0
preferred) and its text is added: full texts from packaging/licenses/*.txt,
or a pointer to /usr/share/common-licenses for the ones Debian ships.
With `--markdown` it prints the table of bundled libraries (for
docs/third-party-licenses.md; language-neutral, SPDX terms only) instead of the
copyright file.
Exit 1 with a message on stderr if a licence is unknown, not GPL-3
compatible, or has no text.
"""
import json
import os
import re
import subprocess
import sys

TARGET = "x86_64-unknown-linux-gnu"
ROOT_NAME = "tzreewin"

# SPDX identifiers that may be combined into a GPL-3.0-or-later program.
OK = {
    "MIT", "MIT-0", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "ISC",
    "Zlib", "Unlicense", "CC0-1.0", "MPL-2.0", "0BSD", "BSL-1.0",
    "Unicode-3.0", "Unicode-DFS-2016", "bzip2-1.0.6",
    "LGPL-2.1-only", "LGPL-2.1-or-later", "LGPL-3.0-only",
    "LGPL-3.0-or-later", "GPL-3.0-only", "GPL-3.0-or-later",
}
EXCEPTIONS = {"LLVM-exception"}

# Licences whose text Debian ships in /usr/share/common-licenses.
COMMON = {
    "Apache-2.0": "Apache-2.0", "MPL-2.0": "MPL-2.0", "CC0-1.0": "CC0-1.0",
    "GPL-3.0-only": "GPL-3", "GPL-3.0-or-later": "GPL-3",
    "LGPL-2.1-only": "LGPL-2.1", "LGPL-2.1-or-later": "LGPL-2.1",
    "LGPL-3.0-only": "LGPL-3", "LGPL-3.0-or-later": "LGPL-3",
}
TEXTS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "licenses")
RANK = {"MIT": 0, "Apache-2.0": 1}


def choose(expr):
    """Returns the smallest set of licence ids that satisfies the SPDX
    expression with OK terms (MIT, Apache-2.0 preferred), or None."""
    expr = expr.replace("/", " OR ")
    tokens = re.findall(r"\(|\)|[^\s()]+", expr)
    pos = 0

    def peek():
        return tokens[pos] if pos < len(tokens) else None

    def take():
        nonlocal pos
        pos += 1
        return tokens[pos - 1]

    def p_or():
        best = p_and()
        while peek() == "OR":
            take()
            r = p_and()
            if best is None or (r is not None and score(r) < score(best)):
                best = r
        return best

    def p_and():
        v = p_atom()
        while peek() == "AND":
            take()
            r = p_atom()
            v = None if v is None or r is None else v | r
        return v

    def p_atom():
        t = take()
        if t == "(":
            v = p_or()
            if take() != ")":
                raise ValueError("missing )")
            return v
        ok = t in OK
        if peek() == "WITH":
            take()
            if take() not in EXCEPTIONS:
                ok = False
        return {t} if ok else None

    def score(ids):
        return (max(RANK.get(i, 2) for i in ids), len(ids))

    v = p_or()
    if pos != len(tokens):
        raise ValueError("trailing tokens")
    return v


def libraries():
    tree = subprocess.run(
        ["cargo", "tree", "-e", "normal", "--target", TARGET, "--prefix",
         "none", "--locked", "--format", "{p}|{l}"],
        check=True, capture_output=True, text=True).stdout
    crates = set()
    for line in tree.splitlines():
        pkg, _, lic = line.removesuffix(" (*)").partition("|")
        m = re.match(r"(\S+) v(\S+)( \(.*\))?$", pkg)
        if not m or m.group(3):  # workspace crates have a (path) suffix
            continue
        crates.add((m.group(1), m.group(2), lic))
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked",
         "--filter-platform", TARGET],
        check=True, capture_output=True, text=True).stdout
    authors = {(p["name"], p["version"]): p.get("authors") or []
               for p in json.loads(out)["packages"]}
    return sorted((n, v, lic, authors.get((n, v), [])) for n, v, lic in crates)


def text_lines(text):
    return "".join(" " + l.rstrip() + "\n" if l.strip() else " .\n"
                   for l in text.splitlines())


def main():
    libs = libraries()
    bad, used, rows = [], set(), []
    for name, version, lic, authors in libs:
        try:
            ids = choose(lic) if lic else None
        except (ValueError, IndexError):
            ids = None
        if not ids:
            bad.append(f"{name} {version}: licence {lic!r} unknown or not GPL-3 compatible")
            continue
        for i in ids:
            if i not in COMMON and not os.path.exists(os.path.join(TEXTS, i + ".txt")):
                bad.append(f"{name} {version}: no licence text for {i} (add packaging/licenses/{i}.txt)")
        used |= ids
        rows.append((name, version, lic, sorted(ids), authors))
    if bad:
        print("licenses.py: cannot build the copyright file:", file=sys.stderr)
        for b in bad:
            print("  " + b, file=sys.stderr)
        return 1
    w = sys.stdout.write
    if "--markdown" in sys.argv[1:]:
        w("| Crate | Version | SPDX declared (Cargo.toml) | SPDX used |\n")
        w("|---|---|---|---|\n")
        for name, version, lic, ids, authors in rows:
            w(f"| {name} | {version} | {lic.replace('|', '/')} | {' AND '.join(ids)} |\n")
        return 0
    w("Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n")
    w("Upstream-Name: TZreeWin\n")
    w("Comment:\n")
    w(" TZreeWin is a new implementation for Linux. The Rust libraries listed\n")
    w(" below are compiled into /usr/bin/tzreewin. For each one the licence\n")
    w(" actually used is named after the colon (where the crate offers a\n")
    w(" choice, MIT or Apache-2.0 is taken), followed by the copyright\n")
    w(" holders given in its Cargo.toml. The licence texts follow at the end\n")
    w(" of this file; the GPL-3 and Apache-2.0 texts are in\n")
    w(" /usr/share/common-licenses on every Debian system.\n")
    w(" .\n")
    w(" Bundled Rust libraries: name version, declared licence, used licence,\n")
    w(" copyright holders\n")
    for name, version, lic, ids, authors in rows:
        who = "; ".join(a.split("<")[0].strip() for a in authors if a.split("<")[0].strip())
        w(f"  {name} {version}: {lic}; used: {' and '.join(ids)}; "
          f"{who or 'the ' + name + ' authors'}\n")
    w("\n")
    w("Files: *\n")
    w("Copyright: The TZreeWin authors\n")
    w("License: GPL-3+\n")
    w(" This program is free software: you can redistribute it and/or modify\n")
    w(" it under the terms of the GNU General Public License as published by\n")
    w(" the Free Software Foundation, either version 3 of the License, or\n")
    w(" (at your option) any later version.\n")
    w(" .\n")
    w(" This program is distributed in the hope that it will be useful, but\n")
    w(" WITHOUT ANY WARRANTY; without even the implied warranty of\n")
    w(" MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the GNU\n")
    w(" General Public License for more details.\n")
    w(" .\n")
    w(" On Debian systems, the full text of the GNU General Public License\n")
    w(" version 3 can be found in the file /usr/share/common-licenses/GPL-3.\n")
    for i in sorted(used):
        w("\n")
        w(f"License: {i}\n")
        if i in COMMON:
            w(f" On Debian systems, the full text of this licence can be found in\n")
            w(f" /usr/share/common-licenses/{COMMON[i]}.\n")
        else:
            with open(os.path.join(TEXTS, i + ".txt"), encoding="utf-8") as f:
                body = f.read()
            if i == "MIT":
                body = "Copyright of each library: see the list above.\n\n" + body
            w(text_lines(body))
    return 0


if __name__ == "__main__":
    sys.exit(main())
