// smcstylus-varenum – totality tests of the read APIs.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Totality: every read API on arbitrary bytes returns within a bound, without panicking.
//!
//! Arbitrary buffers are reachable in practice only through an inconsistent hand-written `Pack` impl
//! (that side is covered through the public API in `tests/totality.rs`). Here random bytes, and valid
//! buffers with bit flips, replaced bytes, truncations and appended garbage, are wrapped directly as
//! buffers and every read path is driven over them.

use crate::{BuildError, Pack, Reader, Rewriter, Tree, TreeBuilder, TreeNode, VarVec};
use std::collections::hash_map::DefaultHasher;
use std::fmt::Write;
use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq, Pack)]
#[varenum(crate = crate, copy)]
enum Kind {
    Cell(u32, bool),
    Range(u32, u32, #[varenum(compact)] f32),
    All,
}

#[derive(Clone, Debug, PartialEq, Pack)]
#[varenum(crate = crate)]
enum Data {
    None,
    Text(String),
    List(Vec<Data>),
    Nums(Vec<f64>, Option<Box<str>>),
    Pair { a: (u16, char), b: [i32; 2], c: core::ops::Range<usize> },
    Kind(Kind),
}

#[derive(Clone, Debug, PartialEq, TreeNode)]
#[varenum(crate = crate)]
enum N {
    // Variant 0 has a child on purpose: an unknown tag decodes as it and must fall back to a leaf.
    Neg(Box<N>),
    Num(#[varenum(compact)] f64),
    Leaf(Data),
    Bin(Kind, Box<N>, Box<N>),
    Call(String, Vec<N>),
    Table(Vec<Vec<N>>, u8),
    Maybe(Option<Box<N>>),
    Mixed { name: Data, head: Box<N>, args: Vec<N>, tail: Option<Box<N>>, more: Vec<N> },
}

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    fn bytes(&mut self, max: usize) -> Vec<u8> {
        let n = self.below(max + 1);
        // Small values dominate, so that headers, counts and links often look plausible.
        (0..n).map(|_| if self.below(3) == 0 { self.next() as u8 } else { self.below(12) as u8 }).collect()
    }
}

fn data(r: &mut Rng, depth: usize) -> Data {
    match r.below(if depth == 0 { 3 } else { 6 }) {
        0 => Data::None,
        1 => Data::Text("é".repeat(r.below(5))),
        2 => Data::Kind(match r.below(3) {
            0 => Kind::Cell(r.next() as u32, true),
            1 => Kind::Range(1, r.below(300) as u32, 0.5),
            _ => Kind::All,
        }),
        3 => Data::List((0..r.below(4)).map(|_| data(r, depth - 1)).collect()),
        4 => Data::Nums(vec![1.5; r.below(4)], Some("x".into())),
        _ => Data::Pair { a: (7, 'ș'), b: [-1, r.next() as i32], c: 3..r.below(1000) },
    }
}

fn node(r: &mut Rng, depth: usize) -> N {
    if depth == 0 {
        return if r.below(2) == 0 { N::Num(r.below(9) as f64) } else { N::Leaf(data(r, 2)) };
    }
    let d = depth - 1;
    let list = |r: &mut Rng| -> Vec<N> { (0..r.below(4)).map(|_| node(r, d)).collect() };
    match r.below(7) {
        0 => N::Neg(Box::new(node(r, d))),
        1 => N::Bin(Kind::All, Box::new(node(r, d)), Box::new(node(r, d))),
        2 => N::Call("f".repeat(r.below(3)), list(r)),
        3 => N::Table((0..r.below(3)).map(|_| list(r)).collect(), 9),
        4 => N::Maybe((r.below(2) == 0).then(|| Box::new(node(r, d)))),
        5 => N::Mixed {
            name: data(r, 1),
            head: Box::new(node(r, d)),
            args: list(r),
            tail: (r.below(2) == 0).then(|| Box::new(node(r, d))),
            more: list(r),
        },
        _ => N::Leaf(data(r, 2)),
    }
}

/// A buffer derived from a valid one: bit flips, replaced bytes, truncation, appended garbage.
fn mutate(r: &mut Rng, mut bytes: Vec<u8>) -> Vec<u8> {
    for _ in 0..1 + r.below(4) {
        match r.below(5) {
            0 if !bytes.is_empty() => {
                let i = r.below(bytes.len());
                bytes[i] ^= 1 << r.below(8);
            }
            1 if !bytes.is_empty() => {
                let i = r.below(bytes.len());
                bytes[i] = r.next() as u8;
            }
            2 => bytes.truncate(r.below(bytes.len() + 1)),
            3 => bytes.extend(r.bytes(6)),
            _ if !bytes.is_empty() => {
                let i = r.below(bytes.len());
                bytes.remove(i);
            }
            _ => {}
        }
    }
    bytes
}

struct Sink(usize);

impl Write for Sink {
    fn write_str(&mut self, s: &str) -> core::fmt::Result {
        self.0 += s.len();
        Ok(())
    }
}

fn hash_of<T: Hash>(v: &T) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// Drives every read path of a tree over `bytes`. The assertions are the step bounds: a walk or a scan
/// never yields more nodes than the buffer has bytes.
fn drive_tree(bytes: &[u8], scratch: &mut Rewriter<N>, builder: &mut TreeBuilder<N>) {
    let tree = Tree::<N>::__from_raw(bytes);
    let bound = bytes.len().max(1);
    let root = tree.root();
    let _ = root.get();
    assert!(tree.walk().count() <= bound);
    assert!(tree.nodes().count() <= bound);
    assert!(root.walk().count() <= bound);
    assert!(root.nodes().count() <= bound);
    assert!(root.byte_len() <= bytes.len());
    let _owned: N = tree.unpack();
    let _owned: N = root.unpack();
    assert!(tree == tree.clone());
    let _ = hash_of(&tree);
    let mut out = Sink(0);
    let _ = write!(out, "{tree:?}");
    for n in tree.nodes().chain(tree.walk()) {
        let view = n.get();
        let _ = write!(out, "{view:?} {n:?}");
        // Views compare by value, so a decoded NaN makes a view differ from itself: only run the comparison.
        let _ = view == n.get();
        let kids = n.children();
        assert!(kids.len() <= bytes.len());
        for k in kids.iter().chain(kids.iter().rev()) {
            let _ = k.get();
            assert!(k.byte_len() <= bytes.len());
        }
        let _ = (kids.first(), kids.last(), kids.split_first(), kids.split_last(), kids.as_array::<2>());
        assert!(kids.chunks(2).count() <= kids.len());
        assert!(kids == kids.slice(..));
        // Lists inside the view are bounded by the bytes they cover.
        match view {
            NRef::Call(name, args) => assert!(name.len() <= bytes.len() && args.len() <= bytes.len()),
            NRef::Table(rows, _) => {
                assert!(rows.len() <= bytes.len());
                assert!(rows.iter().map(|row| row.len()).sum::<usize>() <= bytes.len());
                let same = rows;
                assert!(rows == same, "rows compare by bytes");
            }
            NRef::Leaf(DataRef::List(items)) => {
                assert!(items.len() <= bytes.len());
                assert!(items.to_vec().len() <= bytes.len());
                assert!(items.iter().count() == items.len());
                let _ = (items.get(3), items.last());
            }
            NRef::Leaf(DataRef::Nums(items, _)) => assert!(items.to_vec().len() <= bytes.len()),
            _ => {}
        }
        assert!(n.byte_len() <= bytes.len());
        let same = n;
        assert!(n == same && hash_of(&n) == hash_of(&same));
        let copy = n.to_tree();
        assert!(copy.byte_len() <= bytes.len() + 10);
        let _ = copy.root().get();
        let _owned: N = n.unpack();
        assert!(n.walk().count() <= bound && n.nodes().count() <= bound);
        // Grafting and keeping a corrupted node never panics; the builder may report an error.
        builder.clear();
        let id = builder.push_tree(n);
        let kept = builder.keep(n, &[]);
        let _ = builder.node(kept).map(|k| k.get());
        match builder.finish(id) {
            Ok(t) => assert!(t.nodes().count() <= t.byte_len()),
            Err(e) => assert!(matches!(e, BuildError::InvalidId | BuildError::ChildCount)),
        }
    }
    // Rewrites: keep everything, and replace every node by a leaf.
    let mut calls = 0;
    let _ = tree.rewrite(scratch, |_, _, _| {
        calls += 1;
        None
    });
    assert!(calls <= bytes.len());
    let _ = tree.rewrite(scratch, |b, _, kids| kids.first().copied().or_else(|| Some(b.push(NNew::Num(1.0)))));
    let _ = tree.rewrite(scratch, |b, n, kids| Some(b.keep(n, kids)));
}

#[test]
fn trees_from_random_bytes() {
    let mut r = Rng(0x1234_5678_9ABC_DEF1);
    let (mut scratch, mut builder) = (Rewriter::new(), TreeBuilder::new());
    for _ in 0..4000 {
        let bytes = r.bytes(60);
        drive_tree(&bytes, &mut scratch, &mut builder);
    }
    drive_tree(&[], &mut scratch, &mut builder);
    // Buffers shaped like a graph instead of a tree: every node claims the same two children.
    for size in [50usize, 500] {
        let mut bytes = vec![0u8; 3];
        for _ in 0..size {
            bytes.extend([0x08, 0x01, 0x01, 0x03]); // two links of 1 byte, both to the byte before
        }
        bytes.push(4);
        let tree = Tree::<N>::__from_raw(&bytes);
        assert!(tree.walk().count() <= bytes.len(), "a walk over a link graph is bounded by the bytes");
        assert!(tree.nodes().count() <= bytes.len());
        let _ = tree.unpack();
    }
}

#[test]
fn trees_from_mutated_buffers() {
    let mut r = Rng(0xFEED_F00D_0000_0001);
    let (mut scratch, mut builder) = (Rewriter::new(), TreeBuilder::new());
    for round in 0..1500 {
        let owned = node(&mut r, 1 + round % 4);
        let tree = Tree::pack(&owned);
        // The untouched buffer is valid: it must round trip.
        assert!(tree.unpack() == owned);
        let valid = tree.buf_for_tests();
        drive_tree(&valid, &mut scratch, &mut builder);
        for _ in 0..4 {
            let bytes = mutate(&mut r, valid.clone());
            drive_tree(&bytes, &mut scratch, &mut builder);
        }
    }
}

/// Drives every read path of a vector over arbitrary bytes, length, checkpoints and last offset.
fn drive_vec<T: Pack + PartialEq + core::fmt::Debug>(bytes: &[u8], len: usize, marks: Vec<usize>, last: usize) {
    let v = VarVec::<T>::__from_raw(bytes, len, marks, last);
    assert_eq!(v.iter().count(), len);
    assert_eq!(v.iter().rev().count(), len);
    let _ = (v.first(), v.last(), v.get(len / 2), v.get(len));
    for i in 0..len {
        let _ = v.get(i);
    }
    let mut it = v.iter();
    while it.len() > 0 {
        let _ = it.nth(3);
        let _ = it.nth_back(17);
    }
    assert_eq!(v.range(3..40).count(), len.min(40).saturating_sub(3));
    let owned = v.to_vec();
    assert_eq!(owned.len(), len);
    let mut out = Sink(0);
    let _ = write!(out, "{v:?}");
    assert!(v == v.clone());
    let _ = hash_of(&v);
    // Every mutation keeps going on the corrupted index.
    let mut w = v.clone();
    w.extend_from(v.range(1..9));
    assert_eq!(w.len(), len + len.min(9).saturating_sub(1));
    if let Some(x) = owned.first() {
        assert_eq!(w.set(len / 2, x), len > 0);
        w.push(x);
    }
    w.retain(|_| true);
    w.truncate(len / 2);
    while w.pop() {}
    assert!(w.is_empty());
    let mut w = v.clone();
    let mut k = 0;
    w.retain(|_| {
        k += 1;
        k % 2 == 0
    });
    assert_eq!(w.len(), len / 2);
}

#[test]
fn vectors_from_random_bytes() {
    let mut r = Rng(0x0DDB_A11C_0FFE_E001);
    for _ in 0..3000 {
        let bytes = r.bytes(120);
        let len = r.below(70);
        let marks: Vec<usize> = (0..r.below(6)).map(|_| r.below(200)).collect();
        let last = r.below(200);
        drive_vec::<Data>(&bytes, len, marks.clone(), last);
        drive_vec::<Kind>(&bytes, len, marks.clone(), last);
        drive_vec::<String>(&bytes, len, marks.clone(), last);
        drive_vec::<Vec<Vec<u32>>>(&bytes, len, marks.clone(), last);
        drive_vec::<(f64, Option<char>)>(&bytes, len, marks, last);
    }
}

/// The encoding layer alone: `view`, `skip` and `unpack` of every kind of type on arbitrary bytes.
#[test]
fn values_from_random_bytes() {
    fn one<T: Pack + core::fmt::Debug>(bytes: &[u8]) {
        let mut r = Reader::new(bytes);
        let v = T::view(&mut r);
        let mut s = Reader::new(bytes);
        T::skip(&mut s);
        assert!(r.remaining() <= bytes.len() && s.remaining() <= bytes.len());
        let owned = T::unpack(v);
        // Whatever was decoded can be packed again, and that encoding is then stable.
        let mut a = Vec::new();
        T::pack(owned.as_view(), &mut crate::Writer::new(&mut a));
        let again = T::unpack(T::view(&mut Reader::new(&a)));
        let mut b = Vec::new();
        T::pack(again.as_view(), &mut crate::Writer::new(&mut b));
        assert_eq!(a, b, "re-encoding a decoded value is stable");
    }
    let mut r = Rng(0xABCD_EF01_2345_6789);
    for _ in 0..20_000 {
        let bytes = r.bytes(40);
        one::<Data>(&bytes);
        one::<Kind>(&bytes);
        one::<Vec<Data>>(&bytes);
        one::<Vec<String>>(&bytes);
        one::<(u64, i64, char, bool, f32)>(&bytes);
        one::<Option<Box<[u16]>>>(&bytes);
        one::<[Option<String>; 3]>(&bytes);
        one::<std::sync::Arc<[Vec<u8>]>>(&bytes);
    }
}
