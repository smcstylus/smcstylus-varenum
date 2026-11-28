#!/usr/bin/env python3
# smcstylus-varenum – dumps the formulas of an .xlsx workbook.
#
# @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
# @copyright Copyright (c) 2026 Mihai Calin Simion
# @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
# @link      https://github.com/smcstylus/smcstylus-varenum

"""Dump the <f> formulas of every worksheet of an .xlsx, one per line.

Usage: xlsx_formulas.py INPUT.xlsx OUTPUT.txt
"""
import os
import sys
import zipfile
import xml.etree.ElementTree as ET


def main():
    src, out = sys.argv[1], sys.argv[2]
    formulas = []
    with zipfile.ZipFile(src) as z:
        for name in sorted(n for n in z.namelist() if n.startswith("xl/worksheets/") and n.endswith(".xml")):
            for el in ET.fromstring(z.read(name)).iter():
                # tag is namespaced ({...}f); skip empty <f/> (shared-formula followers)
                if el.tag.rsplit("}", 1)[-1] == "f" and el.text and el.text.strip():
                    formulas.append("=" + el.text.strip())
    with open(out, "w", encoding="utf-8", newline="\n") as fh:
        fh.write("# origin: %s\n# formulas: %d\n" % (os.path.basename(src), len(formulas)))
        for f in formulas:
            fh.write(f.replace("\n", " ") + "\n")
    print("%s: %d formulas" % (os.path.basename(src), len(formulas)))


if __name__ == "__main__":
    main()
