#!/usr/bin/env python3
# smcstylus-varenum – extracts formula literals from the GridCraft sources.
#
# @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
# @copyright Copyright (c) 2026 Mihai Calin Simion
# @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
# @link      https://github.com/smcstylus/smcstylus-varenum

"""Extract spreadsheet-formula string literals from the gridcraft Rust sources.

Usage: gridcraft_formulas.py SRC_DIR [OUT_FILE]

SRC_DIR is the `crates/` directory of a GridCraft checkout (https://github.com/storytold/gridcraft).
"""
import os
import re
import sys

DEF_OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "fixtures", "formulas-gridcraft.txt")

FORMULA = re.compile(r'=[A-Za-z0-9(\-+"{$]')
# format! placeholders: {} {name} {:spec} {name:spec}; array constants like {1,2;3,4} do not match
# a positional {0} glued to a cell/name character is a template; ={1} or ({1} is an array constant
PLACEHOLDER = re.compile(r"[A-Za-z0-9$]\{\d+\}|\{\}|\{[A-Za-z_]\w*\}|\{[A-Za-z_]\w*?:[^}]*\}|\{:[^}]*\}")
ESC = {"n": "\n", "r": "\r", "t": "\t", "\\": "\\", "0": "\0", "'": "'", '"': '"'}


def unescape(body):
    out, i, n = [], 0, len(body)
    while i < n:
        c = body[i]
        if c != "\\":
            out.append(c)
            i += 1
            continue
        i += 1
        e = body[i]
        if e in ESC:
            out.append(ESC[e])
            i += 1
        elif e == "x":
            out.append(chr(int(body[i + 1:i + 3], 16)))
            i += 3
        elif e == "u":
            j = body.index("}", i)
            out.append(chr(int(body[i + 2:j].replace("_", ""), 16)))
            i = j + 1
        elif e in "\r\n":  # line continuation: skip newline and leading whitespace
            while i < n and body[i] in " \t\r\n":
                i += 1
        else:
            raise ValueError("bad escape \\" + e)
    return "".join(out)


def literals(src):
    """Yield string literal contents (decoded) in source order."""
    i, n = 0, len(src)
    while i < n:
        c = src[i]
        if src.startswith("//", i):
            j = src.find("\n", i)
            i = n if j < 0 else j
        elif src.startswith("/*", i):  # nested block comments
            depth, i = 1, i + 2
            while i < n and depth:
                if src.startswith("/*", i):
                    depth, i = depth + 1, i + 2
                elif src.startswith("*/", i):
                    depth, i = depth - 1, i + 2
                else:
                    i += 1
        elif c == "r" and (i == 0 or not (src[i - 1].isalnum() or src[i - 1] == "_")) \
                and re.match(r'r#*"', src[i:i + 40]):
            m = re.match(r'r(#*)"', src[i:i + 40])
            hashes = m.group(1)
            start = i + m.end()
            end = src.find('"' + hashes, start)
            yield src[start:end]
            i = end + 1 + len(hashes)
        elif c == "b" and src.startswith('b"', i) and (i == 0 or not src[i - 1].isalnum()):
            i += 1  # byte string: handled as a normal string below, but not yielded as text
            j = i + 1
            while src[j] != '"':
                j += 2 if src[j] == "\\" else 1
            i = j + 1
        elif c == '"':
            j = i + 1
            while src[j] != '"':
                j += 2 if src[j] == "\\" else 1
            try:
                yield unescape(src[i + 1:j])
            except (ValueError, IndexError):
                pass
            i = j + 1
        elif c == "'":
            # char literal ('"', '\'', '\n', 'a') or lifetime ('a)
            m = re.match(r"'(\\u\{[0-9a-fA-F_]+\}|\\x[0-9a-fA-F]{2}|\\.|[^\\'])'", src[i:i + 16])
            i += m.end() if m else 1
        else:
            i += 1


def keep(s):
    return (len(s) >= 3 and "\n" not in s and FORMULA.match(s)
            and not PLACEHOLDER.search(s))


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    src_dir = sys.argv[1]
    out = sys.argv[2] if len(sys.argv) > 2 else DEF_OUT
    files = sorted(os.path.join(d, f) for d, _, fs in os.walk(src_dir) for f in fs if f.endswith(".rs"))
    seen, res = set(), []
    for p in files:
        with open(p, encoding="utf-8") as fh:
            for s in literals(fh.read()):
                if keep(s) and s not in seen:
                    seen.add(s)
                    res.append(s)
    with open(out, "w", encoding="utf-8", newline="\n") as fh:
        fh.write("# origin: storytold gridcraft sources (gridcraft/crates/**/*.rs)\n")
        fh.write("# licence: MIT OR Apache-2.0\n")
        fh.write("# test literals extracted by tools/gridcraft_formulas.py\n")
        fh.write("# date: 2026-11-28\n")
        fh.write("# count: %d\n" % len(res))
        for s in res:
            fh.write(s + "\n")
    print("files: %d, distinct formulas: %d" % (len(files), len(res)))


if __name__ == "__main__":
    main()
