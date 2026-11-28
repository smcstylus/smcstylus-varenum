// smcstylus-varenum – fuzz target for decode totality.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Decode totality: arbitrary bytes wrapped as a `Tree`, as a `VarVec` and as plain values must be readable
//! through every API without a panic, a hang or a result larger than the input allows.
#![no_main]

#[cfg(not(varenum_fuzz))]
compile_error!("build the fuzz target with RUSTFLAGS=\"--cfg varenum_fuzz\" (see fuzz/Cargo.toml)");

use libfuzzer_sys::fuzz_target;
use smcstylus_varenum::{Pack, Rewriter, Tree, TreeBuilder, TreeNode, VarVec};
use std::fmt::Write;

#[derive(Clone, Copy, Debug, PartialEq, Pack)]
#[varenum(copy)]
enum Kind {
    Cell(u32, bool),
    Range(u32, u32, #[varenum(compact)] f32),
    All,
}

#[derive(Clone, Debug, PartialEq, Pack)]
enum Data {
    None,
    Text(String),
    List(Vec<Data>),
    Nums(Vec<f64>, Option<Box<str>>),
    Pair { a: (u16, char), b: [i32; 2], c: std::ops::Range<usize> },
    Kind(Kind),
    Bytes(Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, TreeNode)]
enum N {
    Neg(Box<N>),
    Num(#[varenum(compact)] f64),
    Leaf(Data),
    Bin(Kind, Box<N>, Box<N>),
    Call(String, Vec<N>),
    Table(Vec<Vec<N>>, u8),
    Maybe(Option<Box<N>>),
    Mixed { name: Data, head: Box<N>, args: Vec<N>, tail: Option<Box<N>>, more: Vec<N> },
}

struct Sink(usize);

impl Write for Sink {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0 += s.len();
        Ok(())
    }
}

fn tree(bytes: &[u8]) {
    let tree = Tree::<N>::__from_raw(bytes);
    let bound = bytes.len().max(1);
    assert!(tree.walk().count() <= bound);
    assert!(tree.nodes().count() <= bound);
    let _ = tree.unpack();
    let mut out = Sink(0);
    let _ = write!(out, "{tree:?}");
    let mut builder = TreeBuilder::new();
    for n in tree.nodes().take(64) {
        let view = n.get();
        let _ = write!(out, "{view:?}");
        let kids = n.children();
        assert!(kids.len() <= bytes.len());
        for k in kids.iter().rev().take(64) {
            let _ = k.get();
        }
        match view {
            NRef::Table(rows, _) => assert!(rows.iter().map(|r| r.len()).sum::<usize>() <= bytes.len()),
            NRef::Leaf(DataRef::List(items)) => assert!(items.to_vec().len() <= bytes.len()),
            NRef::Leaf(DataRef::Nums(items, _)) => assert!(items.to_vec().len() <= bytes.len()),
            _ => {}
        }
        assert!(n.byte_len() <= bytes.len());
        let copy = n.to_tree();
        assert!(copy.byte_len() <= bytes.len() + 10);
        let _ = n.unpack();
        assert!(n.walk().count() <= bound);
        let id = builder.push_tree(n);
        let _ = builder.keep(n, &[]);
        if let Ok(t) = builder.finish(id) {
            assert!(t.nodes().count() <= t.byte_len());
        }
    }
    let mut scratch = Rewriter::new();
    let mut calls = 0usize;
    let _ = tree.rewrite(&mut scratch, |b, n, kids| {
        calls += 1;
        match calls % 4 {
            0 => Some(b.push(NNew::Num(1.0))),
            1 => kids.first().copied(),
            2 => Some(b.keep(n, kids)),
            _ => None,
        }
    });
    assert!(calls <= bytes.len());
}

fn vector<T: Pack + PartialEq + std::fmt::Debug>(bytes: &[u8], len: usize, marks: &[usize], last: usize) {
    let v = VarVec::<T>::__from_raw(bytes, len, marks.to_vec(), last);
    assert_eq!(v.iter().count(), len);
    assert_eq!(v.iter().rev().count(), len);
    let _ = (v.first(), v.last(), v.get(len / 2), v.get(len));
    let mut it = v.range(1..);
    while it.len() > 0 {
        let _ = (it.nth(1), it.nth_back(5));
    }
    let owned = v.to_vec();
    assert_eq!(owned.len(), len);
    let mut out = Sink(0);
    let _ = write!(out, "{v:?}");
    let mut w = v.clone();
    w.extend_from(v.range(1..7));
    if let Some(x) = owned.first() {
        let _ = w.set(len / 2, x);
        w.push(x);
    }
    let mut k = 0usize;
    w.retain(|_| {
        k += 1;
        k % 3 != 0
    });
    w.truncate(len / 2);
    while w.pop() {}
}

fn value<T: Pack + std::fmt::Debug>(bytes: &[u8]) {
    let mut probe = VarVec::<T>::__from_raw(bytes, 1, Vec::new(), 0);
    if let Some(view) = probe.get(0) {
        let owned = T::unpack(view);
        // Whatever was decoded packs again, and that encoding is then stable.
        let a: VarVec<T> = [&owned].into_iter().collect();
        let again = a.to_vec();
        let b: VarVec<T> = again.iter().collect();
        assert!(a == b);
        probe.push(&owned);
    }
}

fuzz_target!(|data: &[u8]| {
    let Some((&mode, rest)) = data.split_first() else { return };
    match mode % 4 {
        0 => tree(rest),
        1 | 2 => {
            // Three header bytes choose the length, the checkpoints and the last offset.
            let (head, bytes) = rest.split_at(rest.len().min(3));
            let len = usize::from(head.first().copied().unwrap_or(0)) % 80;
            let seed = usize::from(head.get(1).copied().unwrap_or(0));
            let marks: Vec<usize> = (0..seed % 9).map(|i| (seed * (i + 3)) % (bytes.len() + 5)).collect();
            let last = usize::from(head.get(2).copied().unwrap_or(0));
            if mode % 4 == 1 {
                vector::<Data>(bytes, len, &marks, last);
                vector::<Kind>(bytes, len, &marks, last);
            } else {
                vector::<String>(bytes, len, &marks, last);
                vector::<Vec<Vec<u32>>>(bytes, len, &marks, last);
                vector::<(f64, Option<char>)>(bytes, len, &marks, last);
            }
        }
        _ => {
            value::<Data>(rest);
            value::<Vec<Data>>(rest);
            value::<(u64, i64, char, bool, f32)>(rest);
            value::<[Option<String>; 3]>(rest);
        }
    }
});
