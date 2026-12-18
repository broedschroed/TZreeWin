#!/usr/bin/env python3
# SPDX-License-Identifier: GPL-3.0-or-later
"""Prints the Debian copyright file (DEP-5) for the tzreewin package.

The Rust libraries that end up in the binary are read from
`cargo metadata --locked` (normal dependencies of `tzreewin` for
x86_64-unknown-linux-gnu, no dev or build-only crates). Exit 1 with a
message on stderr if a licence is unknown or not GPL-3 compatible.
"""
import json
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


def parse(expr):
    """Returns True if the SPDX expression can be satisfied with OK terms."""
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
        v = p_and()
        while peek() == "OR":
            take()
            r = p_and()
            v = v or r
        return v

    def p_and():
        v = p_atom()
        while peek() == "AND":
            take()
            r = p_atom()
            v = v and r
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
        return ok

    v = p_or()
    if pos != len(tokens):
        raise ValueError("trailing tokens")
    return v


def libraries():
    out = subprocess.run(
        ["cargo", "metadata", "--format-version", "1", "--locked",
         "--filter-platform", TARGET],
        check=True, capture_output=True, text=True).stdout
    meta = json.loads(out)
    pkgs = {p["id"]: p for p in meta["packages"]}
    nodes = {n["id"]: n for n in meta["resolve"]["nodes"]}
    root = next(i for i, p in pkgs.items() if p["name"] == ROOT_NAME)
    seen, todo = set(), [root]
    while todo:
        i = todo.pop()
        if i in seen:
            continue
        seen.add(i)
        for d in nodes[i]["deps"]:
            if any(k["kind"] is None for k in d["dep_kinds"]):
                todo.append(d["pkg"])
    workspace = set(meta["workspace_members"])
    return sorted(
        ((pkgs[i]["name"], pkgs[i]["version"], pkgs[i].get("license"))
         for i in seen if i not in workspace))


def main():
    libs = libraries()
    bad = []
    for name, version, lic in libs:
        try:
            good = bool(lic) and parse(lic)
        except (ValueError, IndexError):
            good = False
        if not good:
            bad.append(f"{name} {version}: licence {lic!r} unknown or not GPL-3 compatible")
    if bad:
        print("licenses.py: cannot build the copyright file:", file=sys.stderr)
        for b in bad:
            print("  " + b, file=sys.stderr)
        return 1
    w = sys.stdout.write
    w("Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/\n")
    w("Upstream-Name: TZreeWin\n")
    w("Comment:\n")
    w(" TZreeWin is a new implementation for Linux. The libraries listed below\n")
    w(" are compiled into /usr/bin/tzreewin; each is used under the licence\n")
    w(" shown (for a choice with OR, any one alternative of the expression).\n")
    w(" The full text of the GNU GPL version 3 is in\n")
    w(" /usr/share/common-licenses/GPL-3. The texts of the other licences\n")
    w(" (MIT, Apache-2.0, BSD, Zlib, Unlicense, CC0 and so on) are the standard\n")
    w(" texts published at https://spdx.org/licenses/ under the identifier\n")
    w(" given; Apache-2.0 is also in /usr/share/common-licenses/Apache-2.0.\n")
    w(" .\n")
    w(" Bundled Rust libraries (name, version, SPDX licence expression):\n")
    for name, version, lic in libs:
        w(f"  {name} {version}: {lic}\n")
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
    return 0


if __name__ == "__main__":
    sys.exit(main())
