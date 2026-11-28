// smcstylus-varenum – PDF scenarios of the benchmark.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! PDF scenarios i to o (spec section 10.2): `VarVec<Op>` against the retained `Vec<Op>`.
//!
//! The honest baseline for a retained list is `Vec<Op>` *after* the host has switched its forward-only
//! sites to streaming (`for op in ops(data)`), which needs no library; these scenarios are about the
//! sites that must keep the list.

use crate::alloc;
use crate::replica::pdf::*;
use crate::util::{Table, time, time_with};
use smcstylus_varenum::VarVec;
use std::hint::black_box;

const COLS: &[&str] = &["varenum", "nativ"];

struct Page {
    name: String,
    ops: Vec<Op>,
}

/// The pages measured: two synthetic real-shape pages, a hostile one, and every `.ops` fixture (the
/// committed ones, and the directory named by `VARENUM_PDF_OPS`, which is where private documents stay).
fn pages(hostile: bool) -> Vec<Page> {
    let mut pages = vec![
        Page { name: "text page, TJ-heavy (synthetic, 20k operators)".into(), ops: text_page(20_000) },
        Page { name: "vector page (synthetic, 46k operators)".into(), ops: vector_page(46_000) },
    ];
    if hostile {
        pages.push(Page { name: "hostile page (synthetic, 1M operators)".into(), ops: vector_page(1_000_000) });
    }
    let mut dirs = vec![crate::data::fixtures().join("pdf")];
    dirs.extend(std::env::var_os("VARENUM_PDF_OPS").map(Into::into));
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<_> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "ops")).collect();
        files.sort();
        for file in files {
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            let ops = load(&text);
            let name = file.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            if ops.len() < 100 {
                println!("skipped `{name}`: {} operators (too small to time)", ops.len());
                continue;
            }
            pages.push(Page { name: format!("{name} (real, {} operators)", ops.len()), ops });
        }
    }
    pages
}

fn packed(ops: &[Op]) -> VarVec<Op> {
    let mut v: VarVec<Op> = ops.iter().collect();
    v.shrink_to_fit();
    v
}

/// Memory of a retained page (gate: both real-shape pages at least 5x smaller than `Vec<Op>`).
pub fn mem() {
    println!("size_of::<Op>() = {} B, size_of::<Object>() = {} B", size_of::<Op>(), size_of::<Object>());
    let mut t = Table::new("retained page: heap bytes per operator (glibc chunks)", COLS);
    for page in pages(true) {
        let n = page.ops.len() as f64;
        let (p, hp) = alloc::measure(|| packed(&page.ops));
        // A clone gives every inner `Vec` its exact capacity: the best case for the nativ layout.
        let (v, hn) = alloc::measure(|| {
            let mut v = page.ops.clone();
            v.shrink_to_fit();
            v
        });
        t.values(format!("{}: bytes per operator", page.name), "B", &[Some(hp.chunks as f64 / n), Some(hn.chunks as f64 / n)]);
        t.values(format!("{}: allocations for the whole page", page.name), "", &[Some(hp.count as f64), Some(hn.count as f64)]);
        println!(
            "{}: byte_len {:.1} B/op, heap_bytes {:.1} B/op, operands {:.2}/op",
            page.name,
            p.byte_len() as f64 / n,
            p.heap_bytes() as f64 / n,
            page.ops.iter().map(|o| o.operands.len()).sum::<usize>() as f64 / n
        );
        drop((p, v));
    }
    t.print();
}

/// Scenario i: build from the operator stream. Each transient `Op` comes from a clone, standing in for the
/// parser's own allocations, which both layouts pay.
pub fn build() {
    let mut t = Table::new("build a retained page from the operator stream", COLS);
    for page in pages(true) {
        let p = time(|| {
            let mut v = VarVec::<Op>::new();
            for op in &page.ops {
                // The transient operator a parser would hand over, packed and then dropped.
                let transient = op.clone();
                v.push(&transient);
            }
            v.shrink_to_fit();
            v
        });
        let n = time(|| {
            let mut v: Vec<Op> = page.ops.to_vec();
            v.shrink_to_fit();
            v
        });
        t.times(format!("{}: collect + shrink_to_fit", page.name), &[Some(p), Some(n)]);
        let only = time(|| page.ops.iter().collect::<VarVec<Op>>());
        let fallible = time(|| {
            let mut v = VarVec::<Op>::new();
            for op in &page.ops {
                if v.try_push(op).is_err() {
                    break;
                }
            }
            v
        });
        t.times(format!("{}: packing alone, `push(&op)`", page.name), &[Some(only), None]);
        t.times(format!("{}: packing alone, `try_push(&op)`", page.name), &[Some(fallible), None]);
    }
    t.print();
}

/// The forward scan of an interpreter: keyword match, numeric operands, names, strings.
fn scan_owned(ops: &[Op]) -> f64 {
    let mut acc = 0.0;
    for op in ops {
        match op.op.as_slice() {
            b"cm" | b"c" => {
                if let Some(m) = op.nums::<6>() {
                    acc += m[4] + m[5];
                }
            }
            b"m" | b"l" | b"Td" => {
                if let Some([x, y]) = op.nums::<2>() {
                    acc += x - y;
                }
            }
            b"re" => {
                if let Some([x, y, w, h]) = op.nums::<4>() {
                    acc += x + y + w * h * 1e-6;
                }
            }
            b"Tf" => {
                if let (Some(name), Some(size)) = (op.back(1).and_then(Object::as_name), op.back(0).and_then(Object::as_f64)) {
                    acc += size + name.len() as f64;
                }
            }
            b"Tj" => {
                if let Some(Object::String(s)) = op.operands.first() {
                    acc += s.bytes.len() as f64;
                }
            }
            b"TJ" => {
                if let Some(Object::Array(a)) = op.operands.first() {
                    for x in a {
                        match x {
                            Object::String(s) => acc += s.bytes.len() as f64,
                            o => acc -= o.as_f64().unwrap_or(0.0) * 1e-3,
                        }
                    }
                }
            }
            b"gs" | b"Do" => acc += op.last_name().map_or(0, <[u8]>::len) as f64,
            _ => {}
        }
        acc += op.span.start as f64 * 1e-9;
    }
    acc
}

fn scan_packed(ops: &VarVec<Op>) -> f64 {
    let mut acc = 0.0;
    for op in ops {
        match op.op.as_bytes() {
            b"cm" | b"c" => {
                if let Some(m) = op.nums::<6>() {
                    acc += m[4] + m[5];
                }
            }
            b"m" | b"l" | b"Td" => {
                if let Some([x, y]) = op.nums::<2>() {
                    acc += x - y;
                }
            }
            b"re" => {
                if let Some([x, y, w, h]) = op.nums::<4>() {
                    acc += x + y + w * h * 1e-6;
                }
            }
            b"Tf" => {
                if let (Some(name), Some(size)) = (op.back(1).and_then(ObjectRef::as_name), op.back(0).and_then(ObjectRef::as_f64)) {
                    acc += size + name.len() as f64;
                }
            }
            b"Tj" => {
                if let Some(ObjectRef::String(s)) = op.operands.first() {
                    acc += s.bytes.len() as f64;
                }
            }
            b"TJ" => {
                if let Some(ObjectRef::Array(a)) = op.operands.first() {
                    for x in a {
                        match x {
                            ObjectRef::String(s) => acc += s.bytes.len() as f64,
                            o => acc -= o.as_f64().unwrap_or(0.0) * 1e-3,
                        }
                    }
                }
            }
            b"gs" | b"Do" => acc += op.last_name().map_or(0, <[u8]>::len) as f64,
            _ => {}
        }
        acc += op.span.start as f64 * 1e-9;
    }
    acc
}

/// Scenario j (gate: at most 1.5x the `Vec<Op>` time).
pub fn scan() {
    let mut t = Table::new("forward scan with keyword match and operand reads", COLS);
    for page in pages(true) {
        let p = packed(&page.ops);
        assert!(scan_packed(&p) == scan_owned(&page.ops), "{}: scans disagree", page.name);
        t.times(page.name.clone(), &[Some(time(|| scan_packed(&p))), Some(time(|| scan_owned(&page.ops)))]);
    }
    // One operator with thousands of surplus operands: `last()` and `back(k)` scan the operand list.
    let fat = fat_operator(5000);
    let p = packed(std::slice::from_ref(&fat));
    let a = time(|| (0..1000).filter_map(|_| p.get(0)?.operands.last()?.as_f64()).sum::<f64>());
    let b = time(|| (0..1000).filter_map(|_| black_box(&fat).operands.last()?.as_f64()).sum::<f64>());
    t.times("one operator with 5,000 operands: `operands.last()` x1000", &[Some(a), Some(b)]);
    t.print();
}

fn lookups(n: usize, len: usize) -> Vec<usize> {
    let mut s = 0x9E37_79B9_7F4A_7C15u64;
    (0..n)
        .map(|_| {
            s ^= s >> 12;
            s ^= s << 25;
            s ^= s >> 27;
            (s.wrapping_mul(0x2545_F491_4F6C_DD1D) % len as u64) as usize
        })
        .collect()
}

/// Scenario k (gate: random lookups at most 2x; sequential `get(i)` is reported, and migrates to
/// `range()`, measured in scenario l).
pub fn get() {
    let mut t = Table::new("positional access, 1M lookups", COLS);
    for page in pages(false) {
        let p = packed(&page.ops);
        let idx = lookups(1_000_000, page.ops.len());
        let read_p = |i: usize| p.get(i).map_or(0, |o| o.span.start + o.op.len());
        let read_n = |i: usize| page.ops.get(i).map_or(0, |o| o.span.start + o.op.len());
        assert!(idx.iter().all(|&i| read_p(i) == read_n(i)));
        let a = time(|| idx.iter().map(|&i| read_p(i)).sum::<usize>());
        let b = time(|| idx.iter().map(|&i| read_n(i)).sum::<usize>());
        t.times(format!("{}: random `get(i)`", page.name), &[Some(a), Some(b)]);
        let n = page.ops.len();
        let a = time(|| (0..1_000_000).map(|k| read_p(k % n)).sum::<usize>());
        let b = time(|| (0..1_000_000).map(|k| read_n(k % n)).sum::<usize>());
        t.times(format!("{}: sequential `get(i)` (not gated: use `range`)", page.name), &[Some(a), Some(b)]);
    }
    t.print();
}

/// Scenario l: sub-ranges, a 4-operator look-ahead, the reverse scan.
pub fn range() {
    let mut t = Table::new("range scans", COLS);
    for page in pages(false) {
        let p = packed(&page.ops);
        let n = page.ops.len();
        // Look-ahead: at every `q`, inspect the next four operators (a clone of the iterator).
        let ahead_p = || {
            let mut hits = 0usize;
            let mut it = p.iter();
            while let Some(op) = it.next() {
                if op.is("q") {
                    hits += it.clone().take(4).filter(|o| o.is("cm") || o.is("re")).count();
                }
            }
            hits
        };
        let ahead_n = || {
            let mut hits = 0usize;
            for (i, op) in page.ops.iter().enumerate() {
                if op.is("q") {
                    hits += page.ops[i + 1..].iter().take(4).filter(|o| o.is("cm") || o.is("re")).count();
                }
            }
            hits
        };
        assert_eq!(ahead_p(), ahead_n());
        t.times(format!("{}: scan with a 4-operator look-ahead", page.name), &[Some(time(ahead_p)), Some(time(ahead_n))]);
        // Index loops migrated to `range(a..b).enumerate()`: windows of 64 operators at many offsets.
        let starts = lookups(2_000, n);
        let win_p = || {
            starts
                .iter()
                .map(|&a| p.range(a..a + 64).enumerate().map(|(k, o)| a + k + o.operands.len()).sum::<usize>())
                .sum::<usize>()
        };
        let win_n = || {
            starts
                .iter()
                .map(|&a| (a..(a + 64).min(n)).map(|i| i + page.ops[i].operands.len()).sum::<usize>())
                .sum::<usize>()
        };
        assert_eq!(win_p(), win_n());
        t.times(format!("{}: 2,000 windows of 64 operators by position", page.name), &[Some(time(win_p)), Some(time(win_n))]);
        let rev_p = || p.iter().rev().map(|o| o.span.start + o.op.len()).sum::<usize>();
        let rev_n = || page.ops.iter().rev().map(|o| o.span.start + o.op.len()).sum::<usize>();
        assert_eq!(rev_p(), rev_n());
        t.times(format!("{}: reverse scan", page.name), &[Some(time(rev_p)), Some(time(rev_n))]);
        // A backward walk from a position: `ops.range(..q).rev()`.
        let back_p = || starts.iter().map(|&q| p.range(..q).rev().take(8).filter(|o| o.is("cm")).count()).sum::<usize>();
        let back_n = || starts.iter().map(|&q| page.ops[..q].iter().rev().take(8).filter(|o| o.is("cm")).count()).sum::<usize>();
        assert_eq!(back_p(), back_n());
        t.times(format!("{}: 2,000 backward walks of 8 operators", page.name), &[Some(time(back_p)), Some(time(back_n))]);
    }
    t.print();
}

/// Scenario m (gate: clone at least 10x faster).
pub fn clone_eq() {
    let mut t = Table::new("clone and equality of a page of operators", COLS);
    for page in pages(true) {
        let p = packed(&page.ops);
        let (p2, v2) = (p.clone(), page.ops.clone());
        t.times(format!("{}: clone", page.name), &[Some(time(|| p.clone())), Some(time(|| page.ops.clone()))]);
        t.times(format!("{}: drop of the clone", page.name), &[Some(time_with(|| p.clone(), drop)), Some(time_with(|| page.ops.clone(), drop))]);
        t.times(format!("{}: equality (whole page, bytes)", page.name), &[Some(time(|| p == p2)), Some(time(|| page.ops == v2))]);
        // By value, operator by operator: `span` is part of it.
        let by_view = || p.iter().zip(p2.iter()).filter(|(a, b)| a == b).count();
        let by_ref = || page.ops.iter().zip(&v2).filter(|(a, b)| a == b).count();
        assert_eq!(by_view(), by_ref());
        t.times(format!("{}: equality, operator by operator", page.name), &[Some(time(by_view)), Some(time(by_ref))]);
    }
    t.print();
}

/// Scenario n: filter in place, and raw copies of ranges.
pub fn retain() {
    let mut t = Table::new("retain and range copies", COLS);
    for page in pages(false) {
        let p = packed(&page.ops);
        let keep_p = |mut v: VarVec<Op>| {
            v.retain(|op| !op.is("q") && !op.is("Q"));
            v
        };
        let keep_n = |mut v: Vec<Op>| {
            v.retain(|op| !op.is("q") && !op.is("Q"));
            v
        };
        assert!(keep_p(p.clone()).to_vec() == keep_n(page.ops.clone()));
        t.times(format!("{}: `retain` (drop q / Q)", page.name), &[Some(time_with(|| p.clone(), keep_p)), Some(time_with(|| page.ops.clone(), keep_n))]);
        let n = page.ops.len();
        let starts = lookups(200, n);
        let copy_p = || {
            let mut out = VarVec::<Op>::new();
            for &a in &starts {
                out.extend_from(p.range(a..a + 500));
            }
            out
        };
        let copy_n = || {
            let mut out = Vec::<Op>::new();
            for &a in &starts {
                out.extend(page.ops[a..(a + 500).min(n)].iter().cloned());
            }
            out
        };
        assert!(copy_p().to_vec() == copy_n());
        t.times(format!("{}: copy 200 ranges of 500 operators (`extend_from`)", page.name), &[Some(time(copy_p)), Some(time(copy_n))]);
    }
    t.print();
}

/// Scenario o: serialize from views; the output must equal the owned serializer's, byte for byte.
pub fn write() {
    let mut t = Table::new("serialize a page (`write_op`)", COLS);
    for page in pages(true) {
        let p = packed(&page.ops);
        let (mut a, mut b) = (Vec::new(), Vec::new());
        p.iter().for_each(|op| write_op_view(op, &mut a));
        page.ops.iter().for_each(|op| write_op(op, &mut b));
        assert!(a == b, "{}: the two serializers disagree", page.name);
        let mut out = Vec::with_capacity(a.len());
        let from_views = time(|| {
            out.clear();
            p.iter().for_each(|op| write_op_view(op, &mut out));
            out.len()
        });
        let from_owned = time(|| {
            out.clear();
            page.ops.iter().for_each(|op| write_op(op, &mut out));
            out.len()
        });
        t.times(format!("{} ({} output bytes, identical)", page.name, a.len()), &[Some(from_views), Some(from_owned)]);
    }
    t.print();
}

/// Diagnostic: what one operator costs to reach, decode and read, in nanoseconds (minimum of the runs).
pub fn hot() {
    for page in pages(false) {
        let p = packed(&page.ops);
        let n = page.ops.len() as f64;
        let per = |(min, _): (f64, f64)| min / n;
        let count = per(time(|| p.iter().count()));
        let span = per(time(|| p.iter().map(|o| o.span.start).sum::<usize>()));
        let key = per(time(|| p.iter().filter(|o| o.is("cm")).count()));
        let key_n = per(time(|| page.ops.iter().filter(|o| o.is("cm")).count()));
        let first = per(time(|| p.iter().filter_map(|o| o.operands.first()?.as_f64()).sum::<f64>()));
        let first_n = per(time(|| page.ops.iter().filter_map(|o| o.operands.first()?.as_f64()).sum::<f64>()));
        let full = per(time(|| scan_packed(&p)));
        let full_n = per(time(|| scan_owned(&page.ops)));
        let last_span = page.ops.last().map_or(0, |o| o.span.end);
        println!(
            "{}: last span end {last_span}\n  per operator: decode {count:.1} ns, +span {span:.1} ns, keyword {key:.1} / nativ {key_n:.1} ns, \
             first operand {first:.1} / nativ {first_n:.1} ns, full scan {full:.1} / nativ {full_n:.1} ns",
            page.name
        );
    }
}
