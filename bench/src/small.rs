// smcstylus-varenum – small-shape scenarios of the benchmark.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Small shapes: the PostScript `Seg` path and the Affinity `Value` stream. Reported, no gate; expected to
//! lose on push and iterate time for `Seg` and to win on bytes and clone.

use crate::alloc;
use crate::replica::small::*;
use crate::util::{Table, time, time_with};
use smcstylus_varenum::VarVec;
use std::hint::black_box;

const COLS: &[&str] = &["varenum", "nativ"];

fn count() -> usize {
    std::env::var("VARENUM_SMALL").ok().and_then(|v| v.parse().ok()).unwrap_or(1_000_000)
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
}

/// A path of `n` segments. `curves` is the share of curves in percent; `glyph` gives the small integer
/// coordinates of Type 1 / CFF outlines instead of two-decimal page coordinates.
fn path(n: usize, curves: u64, glyph: bool) -> Vec<Seg> {
    let mut r = Rng(0xA11C_E000 + curves);
    let xy = |r: &mut Rng| if glyph { r.below(2000) as f64 - 500.0 } else { r.below(84_000) as f64 / 100.0 };
    (0..n)
        .map(|i| {
            if i % 12 == 0 {
                Seg::Move(xy(&mut r), xy(&mut r))
            } else if i % 12 == 11 {
                Seg::Close
            } else if r.below(100) < curves {
                Seg::Curve(xy(&mut r), xy(&mut r), xy(&mut r), xy(&mut r), xy(&mut r), xy(&mut r))
            } else {
                Seg::Line(xy(&mut r), xy(&mut r))
            }
        })
        .collect()
}

#[inline]
fn digest(s: Seg) -> f64 {
    match s {
        Seg::Move(x, y) | Seg::Line(x, y) => x + y,
        Seg::Curve(_, _, _, _, x, y) => x - y,
        Seg::Close => 1.0,
    }
}

fn seg_case(t: &mut Table, title: &str, owned: &[Seg]) {
    let n = owned.len() as f64;
    let (packed, hp) = alloc::measure(|| {
        let mut v: VarVec<Seg> = owned.iter().collect();
        v.shrink_to_fit();
        v
    });
    let (native, hn) = alloc::measure(|| owned.to_vec());
    let compact: VarVec<SegCompact> = owned.iter().map(|s| SegCompact::from(*s)).collect();
    t.values(format!("{title}: bytes per segment"), "B", &[Some(hp.chunks as f64 / n), Some(hn.chunks as f64 / n)]);
    t.values(
        format!("{title}: bytes per segment, compact coordinates"),
        "B",
        &[Some(compact.byte_len() as f64 / n), Some(hn.chunks as f64 / n)],
    );
    let push_p = time(|| {
        let mut v = VarVec::<Seg>::new();
        for s in owned {
            v.push(*s);
        }
        v
    });
    let push_n = time(|| {
        let mut v = Vec::<Seg>::new();
        for s in owned {
            v.push(*s);
        }
        v
    });
    t.times(format!("{title}: push {} segments", owned.len()), &[Some(push_p), Some(push_n)]);
    let a: f64 = packed.iter().map(digest).sum();
    let b: f64 = native.iter().map(|s| digest(*s)).sum();
    assert!(a == b);
    let it_p = time(|| packed.iter().map(digest).sum::<f64>());
    let it_n = time(|| native.iter().map(|s| digest(*s)).sum::<f64>());
    t.times(format!("{title}: forward scan"), &[Some(it_p), Some(it_n)]);
    let it_c = time(|| {
        compact
            .iter()
            .map(|s| match s {
                SegCompact::Move(x, y) | SegCompact::Line(x, y) => x + y,
                SegCompact::Curve(_, _, _, _, x, y) => x - y,
                SegCompact::Close => 1.0,
            })
            .sum::<f64>()
    });
    t.times(format!("{title}: forward scan, compact coordinates"), &[Some(it_c), Some(it_n)]);
    let cl_p = time(|| packed.clone());
    let cl_n = time(|| native.clone());
    t.times(format!("{title}: clone (gsave)"), &[Some(cl_p), Some(cl_n)]);
    // The interpreter's `last()` on most operators and `pop()` after a trailing `moveto`.
    let lp_p = time_with(
        || packed.clone(),
        |mut v| {
            let mut acc = 0.0;
            while let Some(s) = v.last() {
                acc += digest(s);
                v.pop();
            }
            acc
        },
    );
    let lp_n = time_with(
        || native.clone(),
        |mut v| {
            let mut acc = 0.0;
            while let Some(s) = v.last() {
                acc += digest(*s);
                v.pop();
            }
            acc
        },
    );
    t.times(format!("{title}: last() + pop() down to empty"), &[Some(lp_p), Some(lp_n)]);
    black_box((packed, native));
}

/// PostScript path segments.
pub fn seg() {
    let n = count();
    let mut t = Table::new(format!("PostScript `Seg`, {n} segments"), COLS);
    seg_case(&mut t, "line-heavy page path", &path(n, 15, false));
    seg_case(&mut t, "curve-heavy glyph outlines", &path(n, 70, true));
    t.print();
}

fn field(r: &mut Rng, depth: u32) -> (Tag, Value) {
    let tag = r.next() as u32;
    let v = match r.below(if depth == 0 { 13 } else { 14 }) {
        0 | 1 => Value::Int(r.below(1000) as i64 - 500),
        2 => Value::UInt(r.below(1 << 20)),
        3 | 4 => Value::Float(r.below(100_000) as f64 / 100.0),
        5 => Value::Bool(r.below(2) == 0),
        6 => Value::Enum { id: r.below(300) as u16, version: r.below(4) as u16 },
        7 => Value::Str((0..r.below(24)).map(|_| (b'a' + r.below(26) as u8) as char).collect()),
        8 => Value::Ints((0..r.below(6)).map(|_| r.below(5000) as i64).collect()),
        9 => Value::Floats((0..r.below(8)).map(|_| r.below(10_000) as f64 / 10.0).collect()),
        10 => Value::Bytes((0..r.below(16)).map(|_| r.next() as u8).collect()),
        11 => Value::Flags(r.below(256)),
        12 => Value::Obj((r.below(4) != 0).then(|| r.below(100_000) as usize)),
        _ => Value::Array((0..r.below(4)).map(|_| field(r, depth - 1).1).collect()),
    };
    (tag, v)
}

#[inline]
fn value_digest(v: ValueRef<'_>) -> u64 {
    match v {
        ValueRef::Int(i) => i as u64,
        ValueRef::UInt(u) | ValueRef::Flags(u) => u,
        ValueRef::Float(f) => f as u64,
        ValueRef::Bool(b) => u64::from(b),
        ValueRef::Enum { id, version } => u64::from(id) + u64::from(version),
        ValueRef::Str(s) | ValueRef::Entry(s) => s.len() as u64,
        ValueRef::Ints(a) => a.len() as u64,
        ValueRef::Floats(a) => a.len() as u64,
        ValueRef::Bytes(b) | ValueRef::Blob(b) => b.len() as u64,
        ValueRef::Obj(o) => o.map_or(1, |i| i as u64),
        ValueRef::Array(a) => a.len() as u64,
    }
}

#[inline]
fn value_digest_owned(v: &Value) -> u64 {
    match v {
        Value::Int(i) => *i as u64,
        Value::UInt(u) | Value::Flags(u) => *u,
        Value::Float(f) => *f as u64,
        Value::Bool(b) => u64::from(*b),
        Value::Enum { id, version } => u64::from(*id) + u64::from(*version),
        Value::Str(s) | Value::Entry(s) => s.len() as u64,
        Value::Ints(a) => a.len() as u64,
        Value::Floats(a) => a.len() as u64,
        Value::Bytes(b) | Value::Blob(b) => b.len() as u64,
        Value::Obj(o) => o.map_or(1, |i| i as u64),
        Value::Array(a) => a.len() as u64,
    }
}

/// The Affinity-like object stream: one stream-wide vector, and one vector per object.
pub fn value() {
    let n = count();
    let mut r = Rng(0xAFF1_0001);
    let fields: Vec<(Tag, Value)> = (0..n).map(|_| field(&mut r, 2)).collect();
    let nf = n as f64;
    let mut t = Table::new(format!("Affinity-like `(Tag, Value)` stream, {n} fields"), COLS);

    let (packed, hp) = alloc::measure(|| {
        let mut v: VarVec<(Tag, Value)> = fields.iter().collect();
        v.shrink_to_fit();
        v
    });
    let (native, hn) = alloc::measure(|| fields.clone());
    t.values("stream-wide vector: bytes per field", "B", &[Some(hp.chunks as f64 / nf), Some(hn.chunks as f64 / nf)]);
    t.values("stream-wide vector: allocations per field", "", &[Some(hp.count as f64 / nf), Some(hn.count as f64 / nf)]);

    // The layout a host really has: `Object.fields`, a few fields per object.
    let mut sizes = Vec::new();
    let mut left = n;
    while left > 0 {
        let k = (2 + r.below(6) as usize).min(left);
        sizes.push(k);
        left -= k;
    }
    let objects = sizes.len() as f64;
    let (per_p, hpo) = alloc::measure(|| {
        let mut at = 0;
        sizes
            .iter()
            .map(|k| {
                let mut v: VarVec<(Tag, Value)> = fields[at..at + k].iter().collect();
                v.shrink_to_fit();
                at += k;
                v
            })
            .collect::<Vec<_>>()
    });
    let (per_n, hno) = alloc::measure(|| {
        let mut at = 0;
        sizes
            .iter()
            .map(|k| {
                let v = fields[at..at + k].to_vec();
                at += k;
                v
            })
            .collect::<Vec<_>>()
    });
    t.values(
        format!("one vector per object ({:.1} fields each): bytes per object, handle included", nf / objects),
        "B",
        &[Some(hpo.chunks as f64 / objects), Some(hno.chunks as f64 / objects)],
    );
    t.values("one vector per object: allocations per object", "", &[Some(hpo.count as f64 / objects), Some(hno.count as f64 / objects)]);
    println!(
        "handle sizes: VarVec = {} B, Vec = {} B (both counted above, inside the outer vector)",
        size_of::<VarVec<(Tag, Value)>>(),
        size_of::<Vec<(Tag, Value)>>()
    );

    let push_p = time(|| fields.iter().collect::<VarVec<(Tag, Value)>>());
    let push_n = time(|| fields.to_vec());
    t.times("build the stream-wide vector from parsed fields (nativ: clone)", &[Some(push_p), Some(push_n)]);
    let a: u64 = packed.iter().map(|(tag, v)| u64::from(tag) ^ value_digest(v)).fold(0, u64::wrapping_add);
    let b: u64 = native.iter().map(|(tag, v)| u64::from(*tag) ^ value_digest_owned(v)).fold(0, u64::wrapping_add);
    assert!(a == b);
    let it_p = time(|| packed.iter().map(|(tag, v)| u64::from(tag) ^ value_digest(v)).fold(0, u64::wrapping_add));
    let it_n = time(|| native.iter().map(|(tag, v)| u64::from(*tag) ^ value_digest_owned(v)).fold(0, u64::wrapping_add));
    t.times("forward scan", &[Some(it_p), Some(it_n)]);
    let rv_p = time(|| packed.iter().rev().filter(|(tag, _)| tag % 97 == 0).count());
    let rv_n = time(|| native.iter().rev().filter(|(tag, _)| tag % 97 == 0).count());
    t.times("reverse search by tag", &[Some(rv_p), Some(rv_n)]);
    let cl_p = time(|| packed.clone());
    let cl_n = time(|| native.clone());
    t.times("clone", &[Some(cl_p), Some(cl_n)]);
    black_box((per_p, per_n));
    t.print();
}
