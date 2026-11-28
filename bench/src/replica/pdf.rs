// smcstylus-varenum – replica of the craft-libs PDF content-stream types.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Replica of the PDF content-stream types of craft-libs (`pdf/src/cos/content.rs`, `object.rs`,
//! `writer.rs`; MIT OR Apache-2.0): `Op`, `Object`, `PdfString`, `Dict` (ordered entries plus a boxed key
//! index), `ObjRef`, the `Op` helpers and the serializer. The only additions are the varenum derives, the
//! hand-written `Pack` for `Dict`, and the view-side copies of the helpers and of the serializer.
//!
//! `Stream::raw` is `Bytes` in the original; a `Vec<u8>` here (a stream never occurs in a content stream).

use smcstylus_varenum::{Items, Pack, Reader, Writer};
use std::collections::HashMap;

pub type Name = Vec<u8>;

#[derive(Clone, Copy, Debug, PartialEq, Pack)]
#[varenum(copy)]
pub struct ObjRef {
    pub num: u32,
    pub generation: u16,
}

#[derive(Clone, Debug, PartialEq, Pack)]
pub struct PdfString {
    pub bytes: Vec<u8>,
    pub hex: bool,
}

/// Entries from which a `Dict` keeps a key index (as in the original).
const INDEX_FROM: usize = 32;

#[derive(Clone, Debug, Default)]
pub struct Dict {
    entries: Vec<(Name, Object)>,
    /// Key to position in `entries`; boxed so that every `Object` grows by one pointer only.
    #[allow(clippy::box_collection)]
    index: Option<Box<HashMap<Name, usize>>>,
}

impl PartialEq for Dict {
    fn eq(&self, other: &Self) -> bool {
        self.entries == other.entries
    }
}

impl Dict {
    pub fn iter(&self) -> impl Iterator<Item = (&Name, &Object)> {
        self.entries.iter().map(|(k, v)| (k, v))
    }
    pub fn push(&mut self, key: Name, value: Object) {
        if let Some(index) = &mut self.index {
            index.insert(key.clone(), self.entries.len());
        } else if self.entries.len() + 1 >= INDEX_FROM {
            let mut index: HashMap<Name, usize> = self.entries.iter().enumerate().map(|(i, (k, _))| (k.clone(), i)).collect();
            index.insert(key.clone(), self.entries.len());
            self.index = Some(Box::new(index));
        }
        self.entries.push((key, value));
    }
}

impl FromIterator<(Name, Object)> for Dict {
    fn from_iter<I: IntoIterator<Item = (Name, Object)>>(iter: I) -> Self {
        let mut d = Dict::default();
        for (k, v) in iter {
            d.push(k, v);
        }
        d
    }
}

/// Packed as its ordered entries; the key index is rebuilt when unpacking.
impl Pack for Dict {
    type View<'a> = Items<'a, (Name, Object)>;
    fn as_view(&self) -> Self::View<'_> {
        Items::from_slice(&self.entries)
    }
    fn pack(v: Self::View<'_>, w: &mut Writer<'_>) {
        <Vec<(Name, Object)> as Pack>::pack(v, w)
    }
    fn view<'a>(r: &mut Reader<'a>) -> Self::View<'a> {
        <Vec<(Name, Object)> as Pack>::view(r)
    }
    fn unpack(v: Self::View<'_>) -> Dict {
        v.to_vec().into_iter().collect()
    }
    fn skip(r: &mut Reader<'_>) {
        <Vec<(Name, Object)> as Pack>::skip(r)
    }
    fn shorten<'s, 'l: 's>(v: Self::View<'l>) -> Self::View<'s> {
        v
    }
}

/// Packed losslessly (its dictionary and raw bytes), although a content stream never holds one.
#[derive(Clone, Debug, PartialEq, Pack)]
pub struct Stream {
    pub dict: Dict,
    pub raw: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Pack)]
pub enum Object {
    Null,
    Bool(bool),
    Int(i64),
    Real(f64),
    String(PdfString),
    Name(Name),
    Array(Vec<Object>),
    Dict(Dict),
    Stream(Stream),
    Ref(ObjRef),
}

impl Object {
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Object::Int(i) => Some(*i as f64),
            Object::Real(r) => Some(*r),
            _ => None,
        }
    }
    pub fn as_name(&self) -> Option<&[u8]> {
        match self {
            Object::Name(n) => Some(n),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Pack)]
pub struct Op {
    pub op: Vec<u8>,
    pub operands: Vec<Object>,
    pub inline: Option<(Dict, Vec<u8>)>,
    pub span: std::ops::Range<usize>,
}

/// Replica of the `Op` helpers (`content.rs:31-80`).
impl Op {
    pub fn is(&self, op: &str) -> bool {
        self.op == op.as_bytes()
    }
    pub fn nums<const N: usize>(&self) -> Option<[f64; N]> {
        let k = self.operands.len().checked_sub(N)?;
        let mut out = [0.0; N];
        for (o, v) in out.iter_mut().zip(&self.operands[k..]) {
            *o = v.as_f64()?;
        }
        Some(out)
    }
    pub fn last_name(&self) -> Option<&[u8]> {
        self.operands.last().and_then(Object::as_name)
    }
    pub fn back(&self, k: usize) -> Option<&Object> {
        let i = self.operands.len().checked_sub(k)?.checked_sub(1)?;
        self.operands.get(i)
    }
}

/// The same helpers on the view, with the same names.
impl<'a> OpRef<'a> {
    pub fn is(&self, op: &str) -> bool {
        self.op.as_bytes() == op.as_bytes()
    }
    pub fn nums<const N: usize>(&self) -> Option<[f64; N]> {
        let k = self.operands.len().checked_sub(N)?;
        let mut out = [0.0; N];
        for (o, v) in out.iter_mut().zip(self.operands.iter().skip(k)) {
            *o = v.as_f64()?;
        }
        Some(out)
    }
    pub fn last_name(&self) -> Option<&'a [u8]> {
        self.operands.last().and_then(ObjectRef::as_name)
    }
    pub fn back(&self, k: usize) -> Option<ObjectRef<'a>> {
        self.operands.get(self.operands.len().checked_sub(k)?.checked_sub(1)?)
    }
}

impl<'a> ObjectRef<'a> {
    pub fn as_f64(self) -> Option<f64> {
        match self {
            Self::Int(i) => Some(i as f64),
            Self::Real(r) => Some(r),
            _ => None,
        }
    }
    pub fn as_name(self) -> Option<&'a [u8]> {
        match self {
            Self::Name(n) => Some(n.as_bytes()),
            _ => None,
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Serializer: replica of `writer.rs`, once on the owned types and once on views
// ---------------------------------------------------------------------------------------------------------

const HEX: &[u8; 16] = b"0123456789ABCDEF";

fn write_digits(mut v: u64, out: &mut Vec<u8>) {
    let mut buf = [0u8; 20];
    let mut at = buf.len();
    loop {
        at -= 1;
        buf[at] = b'0' + (v % 10) as u8;
        v /= 10;
        if v == 0 {
            break;
        }
    }
    out.extend_from_slice(&buf[at..]);
}

fn write_int(i: i64, out: &mut Vec<u8>) {
    if i < 0 {
        out.push(b'-');
    }
    write_digits(i.unsigned_abs(), out);
}

fn hex_pair(b: u8) -> [u8; 2] {
    [HEX[usize::from(b >> 4)], HEX[usize::from(b & 15)]]
}

fn write_real(r: f64, out: &mut Vec<u8>) {
    if !r.is_finite() {
        out.push(b'0');
        return;
    }
    if r.fract() == 0.0 && r.abs() <= f64::from(i32::MAX) {
        write_int(i64::from(r as i32), out);
        return;
    }
    let s = format!("{r}");
    out.extend_from_slice(if s == "-0" { b"0" } else { s.as_bytes() });
    if !s.contains('.') && s != "-0" {
        out.push(b'.');
    }
}

fn write_name(n: &[u8], out: &mut Vec<u8>) {
    out.push(b'/');
    for &b in n {
        let regular =
            (b'!'..=b'~').contains(&b) && !matches!(b, b'(' | b')' | b'<' | b'>' | b'[' | b']' | b'{' | b'}' | b'/' | b'%' | b'#');
        if regular {
            out.push(b);
        } else {
            out.push(b'#');
            out.extend_from_slice(&hex_pair(b));
        }
    }
}

fn write_string(bytes: &[u8], hex: bool, out: &mut Vec<u8>) {
    let binary = bytes.iter().filter(|b| !(b' '..=b'~').contains(*b) && !matches!(b, b'\n' | b'\r' | b'\t')).count();
    if hex || binary * 4 > bytes.len().max(1) {
        out.reserve(bytes.len().saturating_mul(2).saturating_add(2));
        out.push(b'<');
        for &b in bytes {
            out.extend_from_slice(&hex_pair(b));
        }
        out.push(b'>');
        return;
    }
    out.push(b'(');
    for &b in bytes {
        match b {
            b'(' | b')' | b'\\' => {
                out.push(b'\\');
                out.push(b);
            }
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\t' => out.extend_from_slice(b"\\t"),
            0x08 => out.extend_from_slice(b"\\b"),
            0x0C => out.extend_from_slice(b"\\f"),
            b' '..=b'~' => out.push(b),
            _ => out.extend_from_slice(&[b'\\', b'0' + (b >> 6), b'0' + ((b >> 3) & 7), b'0' + (b & 7)]),
        }
    }
    out.push(b')');
}

/// Replica of `serialize` on the owned object.
pub fn serialize(o: &Object, out: &mut Vec<u8>) {
    match o {
        Object::Null => out.extend_from_slice(b"null"),
        Object::Bool(b) => out.extend_from_slice(if *b { b"true" } else { b"false" }),
        Object::Int(i) => write_int(*i, out),
        Object::Real(r) => write_real(*r, out),
        Object::String(s) => write_string(&s.bytes, s.hex, out),
        Object::Name(n) => write_name(n, out),
        Object::Array(a) => {
            out.push(b'[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(b' ');
                }
                serialize(x, out);
            }
            out.push(b']');
        }
        Object::Dict(d) => {
            out.extend_from_slice(b"<<");
            for (k, v) in d.iter() {
                write_name(k, out);
                out.push(b' ');
                serialize(v, out);
            }
            out.extend_from_slice(b">>");
        }
        Object::Stream(s) => {
            out.extend_from_slice(b"<<>>\nstream\n");
            out.extend_from_slice(&s.raw);
            out.extend_from_slice(b"\nendstream");
        }
        Object::Ref(r) => {
            write_digits(u64::from(r.num), out);
            out.push(b' ');
            write_digits(u64::from(r.generation), out);
            out.extend_from_slice(b" R");
        }
    }
}

/// The same serializer on a view.
pub fn serialize_view(o: ObjectRef<'_>, out: &mut Vec<u8>) {
    match o {
        ObjectRef::Null => out.extend_from_slice(b"null"),
        ObjectRef::Bool(b) => out.extend_from_slice(if b { b"true" } else { b"false" }),
        ObjectRef::Int(i) => write_int(i, out),
        ObjectRef::Real(r) => write_real(r, out),
        ObjectRef::String(s) => write_string(s.bytes.as_bytes(), s.hex, out),
        ObjectRef::Name(n) => write_name(n.as_bytes(), out),
        ObjectRef::Array(a) => {
            out.push(b'[');
            for (i, x) in a.iter().enumerate() {
                if i > 0 {
                    out.push(b' ');
                }
                serialize_view(x, out);
            }
            out.push(b']');
        }
        ObjectRef::Dict(d) => {
            out.extend_from_slice(b"<<");
            for (k, v) in d {
                write_name(k.as_bytes(), out);
                out.push(b' ');
                serialize_view(v, out);
            }
            out.extend_from_slice(b">>");
        }
        ObjectRef::Stream(s) => {
            out.extend_from_slice(b"<<>>\nstream\n");
            out.extend_from_slice(s.raw.as_bytes());
            out.extend_from_slice(b"\nendstream");
        }
        ObjectRef::Ref(r) => {
            write_digits(u64::from(r.num), out);
            out.push(b' ');
            write_digits(u64::from(r.generation), out);
            out.extend_from_slice(b" R");
        }
    }
}

/// Replica of `write_op` (`content.rs:593-613`).
pub fn write_op(op: &Op, out: &mut Vec<u8>) {
    if let Some((dict, img)) = &op.inline {
        out.extend_from_slice(b"BI");
        for (k, v) in dict.iter() {
            out.push(b' ');
            write_name(k, out);
            out.push(b' ');
            serialize(v, out);
        }
        out.extend_from_slice(b" ID ");
        out.extend_from_slice(img);
        out.extend_from_slice(b"\nEI\n");
        return;
    }
    for o in &op.operands {
        serialize(o, out);
        out.push(b' ');
    }
    out.extend_from_slice(&op.op);
    out.push(b'\n');
}

/// The same on a view: byte-identical output.
pub fn write_op_view(op: OpRef<'_>, out: &mut Vec<u8>) {
    if let Some((dict, img)) = op.inline {
        out.extend_from_slice(b"BI");
        for (k, v) in dict {
            out.push(b' ');
            write_name(k.as_bytes(), out);
            out.push(b' ');
            serialize_view(v, out);
        }
        out.extend_from_slice(b" ID ");
        out.extend_from_slice(img.as_bytes());
        out.extend_from_slice(b"\nEI\n");
        return;
    }
    for o in op.operands {
        serialize_view(o, out);
        out.push(b' ');
    }
    out.extend_from_slice(op.op.as_bytes());
    out.push(b'\n');
}

// ---------------------------------------------------------------------------------------------------------
// Pages: `.ops` fixtures (written by `tools/pdf_ops.py`) and synthetic generators
// ---------------------------------------------------------------------------------------------------------

fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(s.get(i..i + 2)?, 16).ok()).collect()
}

fn object<'t>(tokens: &mut impl Iterator<Item = &'t str>) -> Option<Object> {
    let t = tokens.next()?;
    let (kind, rest) = t.split_at(1);
    Some(match kind {
        "n" => Object::Null,
        "b" => Object::Bool(rest == "1"),
        "i" => Object::Int(rest.parse().ok()?),
        "r" => Object::Real(rest.parse().ok()?),
        "s" => Object::String(PdfString { bytes: unhex(rest)?, hex: false }),
        "h" => Object::String(PdfString { bytes: unhex(rest)?, hex: true }),
        "/" => Object::Name(unhex(rest)?),
        "[" => {
            let n: usize = rest.parse().ok()?;
            Object::Array((0..n).map(|_| object(tokens)).collect::<Option<_>>()?)
        }
        "d" => Object::Dict(dict(rest, tokens)?),
        "R" => {
            let (num, generation) = rest.split_once(',')?;
            Object::Ref(ObjRef { num: num.parse().ok()?, generation: generation.parse().ok()? })
        }
        _ => return None,
    })
}

fn dict<'t>(count: &str, tokens: &mut impl Iterator<Item = &'t str>) -> Option<Dict> {
    let n: usize = count.parse().ok()?;
    (0..n)
        .map(|_| {
            let key = unhex(tokens.next()?.strip_prefix('/')?)?;
            Some((key, object(tokens)?))
        })
        .collect()
}

/// Parses one line of an `.ops` file: `start end k<hex keyword> operands.. [I d<n> pairs.. x<hex data>]`.
pub fn parse_line(line: &str) -> Option<Op> {
    let mut tokens = line.split(' ').peekable();
    let start: usize = tokens.next()?.parse().ok()?;
    let end: usize = tokens.next()?.parse().ok()?;
    let op = unhex(tokens.next()?.strip_prefix('k')?)?;
    let mut operands = Vec::new();
    let mut inline = None;
    while let Some(&t) = tokens.peek() {
        if t == "I" {
            tokens.next();
            let d = dict(tokens.next()?.strip_prefix('d')?, &mut tokens)?;
            let data = unhex(tokens.next()?.strip_prefix('x')?)?;
            inline = Some((d, data));
        } else {
            operands.push(object(&mut tokens)?);
        }
    }
    Some(Op { op, operands, inline, span: start..end })
}

/// The text of an `.ops` file as its operator lines.
pub fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.lines().filter(|l| !l.starts_with('#') && !l.is_empty())
}

/// A page as retained today: every operator of an `.ops` text.
pub fn load(text: &str) -> Vec<Op> {
    lines(text).map(|l| parse_line(l).unwrap_or_else(|| panic!("bad .ops line: {l}"))).collect()
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    /// A page coordinate with two decimals, as PDF producers write them.
    fn coord(&mut self) -> Object {
        Object::Real(self.below(84_000) as f64 / 100.0)
    }
    fn small(&mut self) -> Object {
        if self.below(3) == 0 { Object::Int(self.below(20) as i64) } else { Object::Real(self.below(1000) as f64 / 1000.0) }
    }
}

/// Appends `op` with a span as a parser would give it.
fn emit(ops: &mut Vec<Op>, at: &mut usize, op: &str, operands: Vec<Object>) {
    let len = op.len() + 1 + operands.len() * 6;
    ops.push(Op { op: op.as_bytes().to_vec(), operands, inline: None, span: *at..*at + len });
    *at += len + 1;
}

/// A vector page: the operator mix measured on the three local documents (curves, lines, fills, state
/// changes, matrices, rectangles), about 2.7 operands per operator.
pub fn vector_page(n: usize) -> Vec<Op> {
    let mut r = Rng(0x5EED_0001);
    let (mut ops, mut at) = (Vec::with_capacity(n), 0usize);
    while ops.len() < n {
        match r.below(100) {
            0..=27 => {
                let c = (0..6).map(|_| r.coord()).collect();
                emit(&mut ops, &mut at, "c", c);
            }
            28..=43 => {
                let p = vec![r.coord(), r.coord()];
                emit(&mut ops, &mut at, "l", p);
            }
            44..=54 => emit(&mut ops, &mut at, if r.below(4) == 0 { "S" } else { "f" }, vec![]),
            55..=61 => emit(&mut ops, &mut at, "q", vec![]),
            62..=68 => emit(&mut ops, &mut at, "Q", vec![]),
            69..=75 => {
                let m = vec![Object::Int(1), Object::Int(0), Object::Int(0), Object::Int(1), r.coord(), r.coord()];
                emit(&mut ops, &mut at, "cm", m);
            }
            76..=82 => {
                let p = vec![r.coord(), r.coord()];
                emit(&mut ops, &mut at, "m", p);
            }
            83..=88 => {
                let p = (0..4).map(|_| r.coord()).collect();
                emit(&mut ops, &mut at, "re", p);
            }
            89..=93 => {
                let c = (0..3).map(|_| r.small()).collect();
                emit(&mut ops, &mut at, if r.below(2) == 0 { "rg" } else { "RG" }, c);
            }
            94..=96 => {
                let w = vec![r.small()];
                emit(&mut ops, &mut at, "w", w);
            }
            97 => emit(&mut ops, &mut at, "h", vec![]),
            _ => {
                let name = vec![Object::Name(format!("GS{}", r.below(9)).into_bytes())];
                emit(&mut ops, &mut at, "gs", name);
            }
        }
    }
    ops
}

/// A text page: `BT .. ET` blocks with `Tf`, `Td`, kerned `TJ` arrays and plain `Tj`.
pub fn text_page(n: usize) -> Vec<Op> {
    let mut r = Rng(0x5EED_0002);
    let (mut ops, mut at) = (Vec::with_capacity(n), 0usize);
    let word = |r: &mut Rng| -> Object {
        let len = 1 + r.below(9) as usize;
        Object::String(PdfString { bytes: (0..len).map(|_| b'a' + r.below(26) as u8).collect(), hex: r.below(8) == 0 })
    };
    while ops.len() < n {
        emit(&mut ops, &mut at, "BT", vec![]);
        let font = vec![Object::Name(format!("F{}", 1 + r.below(6)).into_bytes()), Object::Real(8.0 + r.below(16) as f64 / 2.0)];
        emit(&mut ops, &mut at, "Tf", font);
        for _ in 0..3 + r.below(12) {
            let p = vec![r.coord(), r.coord()];
            emit(&mut ops, &mut at, "Td", p);
            if r.below(4) == 0 {
                let w = vec![word(&mut r)];
                emit(&mut ops, &mut at, "Tj", w);
            } else {
                // Kerned text: strings separated by small adjustments.
                let parts = 2 + r.below(9);
                let mut arr = Vec::new();
                for _ in 0..parts {
                    arr.push(word(&mut r));
                    arr.push(Object::Int(-(r.below(120) as i64)));
                }
                emit(&mut ops, &mut at, "TJ", vec![Object::Array(arr)]);
            }
            if r.below(10) == 0 {
                let c = (0..3).map(|_| r.small()).collect();
                emit(&mut ops, &mut at, "rg", c);
            }
        }
        emit(&mut ops, &mut at, "ET", vec![]);
    }
    ops
}

/// One operator with `n` surplus operands (a hostile stream).
pub fn fat_operator(n: usize) -> Op {
    Op { op: b"SCN".to_vec(), operands: (0..n).map(|i| Object::Real(i as f64 / 7.0)).collect(), inline: None, span: 0..n * 6 }
}
