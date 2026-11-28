#!/usr/bin/env python3
# smcstylus-varenum – dumps PDF content streams as operator lines.
#
# @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
# @copyright Copyright (c) 2026 Mihai Calin Simion
# @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
# @link      https://github.com/smcstylus/smcstylus-varenum

"""Dump the page content streams of a PDF as one operator per line (.ops).

Usage: pdf_ops.py INPUT.pdf OUTPUT.ops [--licence TEXT]

Line format (tokens separated by one space):
  <span_start> <span_end> k<hex keyword> <operand tokens...> [I d<n> <pairs...> x<hex data>]
Operand tokens: n | b0 | b1 | i<int> | r<float> | s<hex> | h<hex> | /<hex> |
                [<count> + operands | d<npairs> + (/<hex> operand)* | R<num>,<gen>
"""
import argparse
import os
import re
import sys
import zlib

WS = b"\x00\t\n\x0c\r "
DELIM = b"()<>[]{}/%"
NUM = re.compile(rb"^[+-]?(\d+\.?\d*|\.\d+)([eE][+-]?\d+)?$")
KNOWN = set(
    b"b B b* B* BDC BI BMC BT BX c cm CS cs d d0 d1 Do DP EI EMC ET EX f F f* G g gs h i ID j J K k l m M "
    b"MP n q Q re RG rg ri s S SC sc SCN scn sh T* Tc Td TD Tf Tj TJ TL Tm Tr Ts Tw Tz v w W W* y ' \"".split()
)
I64 = 1 << 63

# operand values: None | bool | ("i", int) | ("r", float) | ("s", bytes) | ("h", bytes)
#                 | ("/", bytes) | ("[", list) | ("d", list) | ("R", num, gen) | ("kw", bytes)


class Tok:
    def __init__(self, d):
        self.d = d
        self.n = len(d)

    def skip(self, p):
        d, n = self.d, self.n
        while p < n:
            if d[p] in WS:
                p += 1
            elif d[p] == 0x25:  # % comment
                while p < n and d[p] not in b"\r\n":
                    p += 1
            else:
                break
        return p

    def name(self, p):  # p points after '/'
        d, n, out = self.d, self.n, bytearray()
        while p < n and d[p] not in WS and d[p] not in DELIM:
            if d[p] == 0x23 and re.match(rb"[0-9A-Fa-f]{2}", d[p + 1:p + 3]):
                out.append(int(d[p + 1:p + 3], 16))
                p += 3
            else:
                out.append(d[p])
                p += 1
        return bytes(out), p

    def lit(self, p):  # p points after '('
        d, n, out, depth = self.d, self.n, bytearray(), 1
        while p < n:
            c = d[p]
            if c == 0x5C:  # backslash
                p += 1
                if p >= n:
                    break
                e = d[p]
                m = re.match(rb"[0-7]{1,3}", d[p:p + 3])
                if m:
                    out.append(int(m.group(), 8) & 0xFF)
                    p += m.end()
                    continue
                if e in b"\r\n":  # line continuation
                    p += 2 if d[p:p + 2] == b"\r\n" else 1
                    continue
                out.append({0x6E: 10, 0x72: 13, 0x74: 9, 0x62: 8, 0x66: 12}.get(e, e))
                p += 1
            elif c == 0x28:
                depth += 1
                out.append(c)
                p += 1
            elif c == 0x29:
                depth -= 1
                p += 1
                if depth == 0:
                    break
                out.append(c)
            elif c == 0x0D:  # raw EOL is read as \n
                out.append(10)
                p += 2 if d[p:p + 2] == b"\r\n" else 1
            else:
                out.append(c)
                p += 1
        return bytes(out), p

    def hexs(self, p):  # p points after '<'
        e = self.d.find(b">", p)
        e = self.n if e < 0 else e
        h = re.sub(rb"[^0-9A-Fa-f]", b"", self.d[p:e])
        if len(h) % 2:
            h += b"0"
        return bytes.fromhex(h.decode()), min(e + 1, self.n)

    def container(self, p, end):  # parse operands until `end` (b"]" or b">>")
        vals = []
        while True:
            p = self.skip(p)
            if p >= self.n:
                return vals, p
            if self.d.startswith(end, p):
                return vals, p + len(end)
            v, p = self.operand(p)
            if isinstance(v, tuple) and v[0] == "kw":
                if v[1] == b"R" and len(vals) >= 2 and all(isinstance(x, tuple) and x[0] == "i" and x[1] >= 0 for x in vals[-2:]):
                    vals[-2:] = [("R", vals[-2][1], vals[-1][1])]
                continue  # other keywords inside containers are dropped
            vals.append(v)

    def operand(self, p):
        """Parse one operand (or keyword) at p (whitespace already skipped)."""
        d = self.d
        c = d[p]
        if c == 0x2F:
            b, p = self.name(p + 1)
            return ("/", b), p
        if c == 0x28:
            b, p = self.lit(p + 1)
            return ("s", b), p
        if d.startswith(b"<<", p):
            vals, p = self.container(p + 2, b">>")
            pairs, i = [], 0
            while i + 1 < len(vals):
                if isinstance(vals[i], tuple) and vals[i][0] == "/":
                    pairs.append((vals[i][1], vals[i + 1]))
                    i += 2
                else:
                    i += 1
            return ("d", pairs), p
        if c == 0x3C:
            b, p = self.hexs(p + 1)
            return ("h", b), p
        if c == 0x5B:
            vals, p = self.container(p + 1, b"]")
            return ("[", vals), p
        if c in b")]>{}":  # stray delimiter: swallow
            return ("kw", b""), p + 1
        q = p
        while q < self.n and d[q] not in WS and d[q] not in DELIM:
            q += 1
        w = d[p:q]
        if w == b"true":
            return True, q
        if w == b"false":
            return False, q
        if w == b"null":
            return None, q
        if NUM.match(w):
            if re.match(rb"^[+-]?\d+$", w) and abs(int(w)) < I64:
                return ("i", int(w)), q
            f = float(w)
            return ("r", f if f == f and abs(f) != float("inf") else 0.0), q
        return ("kw", w), q


def flat(v, out):
    if v is None:
        out.append("n")
    elif v is True or v is False:
        out.append("b1" if v else "b0")
    else:
        t = v[0]
        if t == "i":
            out.append("i%d" % v[1])
        elif t == "r":
            out.append("r" + repr(float(v[1])))
        elif t in "sh/":
            out.append(t + v[1].hex())
        elif t == "[":
            out.append("[%d" % len(v[1]))
            for x in v[1]:
                flat(x, out)
        elif t == "d":
            out.append("d%d" % len(v[1]))
            for k, x in v[1]:
                out.append("/" + k.hex())
                flat(x, out)
        elif t == "R":
            out.append("R%d,%d" % (v[1], v[2]))


def parse_stream(d, base):
    """Return [(start, end, keyword, operands, inline_or_None)] with spans offset by base."""
    t = Tok(d)
    ops, operands, first, p = [], [], None, 0
    while True:
        p = t.skip(p)
        if p >= t.n:
            return ops
        s = p
        v, p = t.operand(p)
        if isinstance(v, tuple) and v[0] == "kw":
            kw = v[1]
            if not kw:
                continue
            if kw == b"R" and len(operands) >= 2 and all(isinstance(x, tuple) and x[0] == "i" and x[1] >= 0 for x in operands[-2:]):
                operands[-2:] = [("R", operands[-2][1], operands[-1][1])]
                continue
            if kw == b"BI":
                pairs, p = [], t.skip(p)
                while p < t.n:
                    p = t.skip(p)
                    k, p2 = t.operand(p)
                    if isinstance(k, tuple) and k[0] == "kw":
                        p = p2
                        if k[1] == b"ID":
                            break
                        continue
                    p = t.skip(p2)
                    if p >= t.n:
                        break
                    val, p = t.operand(p)
                    if isinstance(k, tuple) and k[0] == "/" and not (isinstance(val, tuple) and val[0] == "kw"):
                        pairs.append((k[1], val))
                # a single whitespace byte follows ID (CRLF counted as one)
                if d[p:p + 2] == b"\r\n":
                    p += 2
                elif p < t.n and d[p] in WS:
                    p += 1
                m = re.compile(rb"(?<![^\x00\t\n\x0c\r ])EI(?=[\x00\t\n\x0c\r ]|$)").search(d, p)
                if m:
                    data_end = m.start() if m.start() == p else m.start() - 1
                    data, p = d[p:data_end], m.end()
                else:
                    data, p = d[p:], t.n
                ops.append((base + s, base + p, b"BI", [], (pairs, data)))
            else:
                ops.append((base + (first if first is not None else s), base + p, kw, operands, None))
            operands, first = [], None
        else:
            if first is None:
                first = s
            operands.append(v)


# ---------------------------------------------------------------- PDF scanning
OBJ = re.compile(rb"(\d+)\s+(\d+)\s+obj\b")
STREAM = re.compile(rb"endobj|(?<!end)stream(?:\r\n|\n)")
EXCLUDE = re.compile(
    rb"/Subtype\s*/(Image|XML|Type1C|CIDFontType0C|OpenType)\b|/Type\s*/(XRef|ObjStm|Metadata|EmbeddedFile)\b"
    rb"|/Length[123]\b|/FontFile")


def pdf_streams(d):
    """Yield (dict_bytes, raw_stream_bytes) for every stream object, in file order."""
    pos = 0
    while True:
        m = OBJ.search(d, pos)
        if not m:
            return
        s = STREAM.search(d, m.end())
        if not s or s.group() == b"endobj":
            pos = m.end() if not s else s.end()
            continue
        dic, body_start = d[m.end():s.start()], s.end()
        lm = re.search(rb"/Length(?![0-9A-Za-z])\s+(\d+)(?!\s+\d+\s+R)", dic)
        end = None
        if lm:
            e = body_start + int(lm.group(1))
            if d[e:e + 24].lstrip(b"\r\n ").startswith(b"endstream"):
                end = e
        if end is None:
            e = d.find(b"endstream", body_start)
            end = len(d) if e < 0 else e
            body = d[body_start:end]
            body = body[:-2] if body.endswith(b"\r\n") else body[:-1] if body.endswith(b"\n") else body
            yield dic, body
        else:
            yield dic, d[body_start:end]
        pos = end


def inflate(dic, raw):
    """Return decoded bytes, or None when the filter chain is not plain FlateDecode."""
    fm = re.search(rb"/Filter\s*(\[[^\]]*\]|/\w+)", dic)
    if not fm:
        return raw
    names = re.findall(rb"/(\w+)", fm.group(1))
    if names not in ([b"FlateDecode"], [b"Fl"]):
        return None
    o = zlib.decompressobj()
    try:
        return o.decompress(raw)
    except zlib.error:
        return None


def convert(d):
    """Return (all_ops, kept_streams, skipped)."""
    ops, kept, skipped, base = [], 0, 0, 0
    for dic, raw in pdf_streams(d):
        if EXCLUDE.search(dic):
            continue
        dec = inflate(dic, raw)
        if dec is None:
            skipped += 1
            continue
        got = parse_stream(dec, base)
        known = sum(1 for o in got if o[2] in KNOWN)
        if not got or known == 0 or known < 0.9 * len(got):
            continue
        ops += got
        kept += 1
        base += len(dec)
    return ops, kept, skipped


def render(op):
    s, e, kw, operands, inline = op
    out = [str(s), str(e), "k" + kw.hex()]
    for v in operands:
        flat(v, out)
    if inline is not None:
        pairs, data = inline
        out += ["I", "d%d" % len(pairs)]
        for k, v in pairs:
            out.append("/" + k.hex())
            flat(v, out)
        out.append("x" + data.hex())
    return " ".join(out)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("input")
    ap.add_argument("output")
    ap.add_argument("--licence", default="MIT OR Apache-2.0 (storytold test data)")
    a = ap.parse_args()
    with open(a.input, "rb") as f:
        ops, kept, skipped = convert(f.read())
    with open(a.output, "w", encoding="utf-8", newline="\n") as f:
        f.write("# origin: %s\n# licence: %s\n# streams: %d, skipped (other filters): %d\n# operators: %d\n"
                % (os.path.basename(a.input), a.licence, kept, skipped, len(ops)))
        for op in ops:
            f.write(render(op) + "\n")
    print("%s: streams %d, skipped %d, operators %d" % (os.path.basename(a.input), kept, skipped, len(ops)))


if __name__ == "__main__":
    main()
