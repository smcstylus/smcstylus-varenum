// smcstylus-varenum – tests of VarVec and Items against Vec.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! `VarVec` and `Items` against `Vec<T>`: random scripts, compared element by element after every step.

mod common;

use common::*;
use smcstylus_varenum::{Items, Pack, VarVec, check};
use std::collections::hash_map::DefaultHasher;
use std::fmt::Debug;
use std::hash::{Hash, Hasher};

fn hash_of<T: Hash>(v: &T) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// Everything readable about `v` equals the model.
fn assert_same<T: Pack + Clone + PartialEq + Debug>(v: &VarVec<T>, m: &[T], step: &str) {
    assert_eq!(v.len(), m.len(), "{step}: len");
    assert_eq!(v.is_empty(), m.is_empty(), "{step}");
    assert_eq!(v.to_vec(), m, "{step}: to_vec");
    assert_eq!(v.iter().len(), m.len(), "{step}");
    let rev: Vec<T> = v.iter().rev().map(T::unpack).collect();
    let mut expect = m.to_vec();
    expect.reverse();
    assert_eq!(rev, expect, "{step}: reverse iteration");
    for (i, item) in m.iter().enumerate() {
        assert_eq!(v.get(i).map(T::unpack).as_ref(), Some(item), "{step}: get({i})");
    }
    assert!(v.get(m.len()).is_none() && v.get(usize::MAX).is_none(), "{step}");
    assert_eq!(v.first().map(T::unpack), m.first().cloned(), "{step}: first");
    assert_eq!(v.last().map(T::unpack), m.last().cloned(), "{step}: last");
    // A view equals the view of the owned value.
    if let (Some(a), Some(b)) = (v.last(), m.last()) {
        assert!(T::shorten(a) == T::shorten(b.as_view()), "{step}: view equality");
    }
    let bytes: usize = m.iter().map(|x| VarVec::<T>::from_iter([x]).byte_len()).sum();
    assert_eq!(v.byte_len(), bytes, "{step}: byte_len");
    assert!(v.heap_bytes() >= v.byte_len(), "{step}");
    // Rebuilding from scratch gives an equal vector with an equal hash (canonical bytes, exact index).
    let fresh: VarVec<T> = m.iter().collect();
    assert!(*v == fresh, "{step}: equality with a fresh build");
    assert_eq!(hash_of(v), hash_of(&fresh), "{step}: hash");
    assert_eq!(format!("{v:?}"), format!("{fresh:?}"), "{step}: debug");
}

fn script<T: Pack + Clone + PartialEq + Debug>(seed: u64, steps: usize, make: fn(&mut Rng) -> T) {
    let mut r = Rng::new(seed);
    let mut v = VarVec::<T>::new();
    let mut m: Vec<T> = Vec::new();
    assert_eq!(v.heap_bytes(), 0);
    for step in 0..steps {
        let op = r.below(24);
        let what = format!("seed {seed} step {step} op {op}");
        match op {
            0..=3 => {
                let x = make(&mut r);
                assert_eq!(v.push(&x), m.len(), "{what}");
                m.push(x);
            }
            4 => {
                let x = make(&mut r);
                assert_eq!(v.push(x.clone()), m.len(), "{what}");
                m.push(x);
            }
            5 => {
                let x = make(&mut r);
                assert_eq!(v.push_view(x.as_view()), m.len(), "{what}");
                m.push(x);
            }
            6 => {
                let x = make(&mut r);
                assert_eq!(v.try_push(&x).ok(), Some(m.len()), "{what}");
                m.push(x);
            }
            7 => {
                let xs: Vec<T> = (0..r.below(40)).map(|_| make(&mut r)).collect();
                if r.chance(50) {
                    v.extend(xs.iter());
                } else {
                    v.extend(xs.clone());
                }
                m.extend(xs);
            }
            8 => {
                let xs: Vec<T> = (0..r.below(20)).map(|_| make(&mut r)).collect();
                v.extend_views(xs.iter().map(T::as_view));
                m.extend(xs);
            }
            9 | 10 => {
                // Raw copy of a range of another vector (a snapshot of this one).
                let src = v.clone();
                let (a, b) = (r.below(m.len() + 2), r.below(m.len() + 2));
                v.extend_from(src.range(a..b));
                let (a, b) = (a.min(m.len()), b.min(m.len()));
                let part: Vec<T> = if a < b { m[a..b].to_vec() } else { Vec::new() };
                m.extend(part);
                // A partly consumed iterator copies only what it still has to yield.
                let mut it = src.iter();
                it.next();
                it.next_back();
                v.extend_from(it);
                let n = src.len();
                if n > 2 {
                    let part: Vec<T> = src.to_vec()[1..n - 1].to_vec();
                    m.extend(part);
                }
            }
            11 | 12 => {
                let i = r.below(m.len() + 1);
                // Same value (same size) half of the time, a fresh one (usually another size) otherwise.
                let x = if r.chance(50) && i < m.len() { m[i].clone() } else { make(&mut r) };
                assert_eq!(v.set(i, &x), i < m.len(), "{what}");
                if i < m.len() {
                    m[i] = x;
                }
            }
            13 => {
                let n = r.below(m.len() + 3);
                v.truncate(n);
                m.truncate(n);
            }
            14 | 15 => {
                assert_eq!(v.pop(), m.pop().is_some(), "{what}");
            }
            16 => {
                if r.chance(15) {
                    v.clear();
                    m.clear();
                }
            }
            17 => {
                let modulus = 2 + r.below(4);
                let mut k = 0usize;
                v.retain(|_| {
                    k += 1;
                    k % modulus != 0
                });
                let mut k = 0usize;
                m.retain(|_| {
                    k += 1;
                    k % modulus != 0
                });
            }
            18 => {
                let (a, b) = (r.below(m.len() + 2), r.below(m.len() + 2));
                let got: Vec<T> = v.range(a..b).map(T::unpack).collect();
                let (lo, hi) = (a.min(m.len()), b.min(m.len()));
                let want: Vec<T> = if lo < hi { m[lo..hi].to_vec() } else { Vec::new() };
                assert_eq!(got, want, "{what}: range({a}..{b})");
                let got: Vec<T> = v.range(a..b).rev().map(T::unpack).collect();
                assert_eq!(got, want.iter().rev().cloned().collect::<Vec<_>>(), "{what}: range rev");
                assert_eq!(v.range(a..).len(), m.len() - lo, "{what}");
                assert_eq!(v.range(..=a).len(), (a + 1).min(m.len()), "{what}");
            }
            19 => {
                // nth and nth_back, repeated, against the model's iterator.
                let (mut it, mut mi) = (v.iter(), m.iter());
                for _ in 0..6 {
                    let n = r.below(40);
                    if r.chance(50) {
                        assert_eq!(it.nth(n).map(T::unpack).as_ref(), mi.nth(n), "{what}: nth({n})");
                    } else {
                        assert_eq!(it.nth_back(n).map(T::unpack).as_ref(), mi.nth_back(n), "{what}: nth_back({n})");
                    }
                    assert_eq!(it.len(), mi.len(), "{what}");
                }
            }
            20 => {
                // Both ends interleaved, with a clone used as a look-ahead.
                let (mut it, mut mi) = (v.iter(), m.iter());
                loop {
                    let ahead = it.clone().next().map(T::unpack);
                    let (a, b) = if r.chance(50) { (it.next(), mi.next()) } else { (it.next_back(), mi.next_back()) };
                    assert_eq!(a.map(T::unpack).as_ref(), b, "{what}");
                    if b.is_none() {
                        assert!(it.next().is_none() && it.next_back().is_none(), "{what}: fused");
                        break;
                    }
                    let _ = ahead;
                }
            }
            21 => {
                let c = v.clone();
                assert!(c == v && hash_of(&c) == hash_of(&v), "{what}");
                let via_iter: Vec<T> = (&c).into_iter().map(T::unpack).collect();
                assert_eq!(via_iter, m, "{what}");
            }
            22 => {
                v.shrink_to_fit();
                v.reserve_bytes(r.below(100));
                assert!(v.try_reserve_bytes(r.below(100)).is_ok());
            }
            _ => {
                if let Some(x) = m.last() {
                    assert!(check(x), "{what}: check({x:?})");
                }
            }
        }
        // Keep the script on small vectors (around the checkpoint boundaries): `extend_from` of a snapshot
        // doubles the length, and the comparison below is quadratic.
        if m.len() > 120 {
            let n = r.below(70);
            v.truncate(n);
            m.truncate(n);
        }
        assert_same(&v, &m, &what);
    }
}

#[test]
fn seg_copy_type() {
    for seed in 0..6 {
        script(seed, 400, seg);
    }
}

#[test]
fn fixed_size_type() {
    for seed in 10..14 {
        script(seed, 400, pt);
    }
    // No checkpoint is ever stored for a fixed-size element.
    let v: VarVec<Pt> = (0..1000).map(|i| Pt { x: i as f32, y: 0.0, on: true }).collect();
    assert_eq!(v.byte_len(), 9000);
    let mut tight = v.clone();
    tight.shrink_to_fit();
    assert_eq!(tight.heap_bytes(), 9000);
}

#[test]
fn affinity_like_value() {
    for seed in 20..26 {
        script(seed, 300, value);
    }
}

#[test]
fn pdf_op() {
    for seed in 30..36 {
        script(seed, 300, op);
    }
}

#[test]
fn strings_and_options() {
    script(40, 400, |r| r.chance(80).then(|| r.string(200)));
    script(41, 400, |r| (r.next() as u16, r.string(3), [r.float(), r.float()]));
}

/// Lengths on both sides of every checkpoint boundary, with every way of shrinking back.
#[test]
fn checkpoint_boundaries() {
    let mut r = Rng::new(7);
    // Around every multiple of the stride in use (4), and of the strides tried before (8, 16).
    for n in [0usize, 1, 3, 4, 5, 7, 8, 9, 11, 12, 13, 15, 16, 17, 31, 32, 33, 47, 48, 49, 64, 65] {
        let m: Vec<Value> = (0..n).map(|_| value(&mut r)).collect();
        let v: VarVec<Value> = m.iter().collect();
        assert_same(&v, &m, &format!("n = {n}"));
        for cut in 0..=n {
            let mut t = v.clone();
            t.truncate(cut);
            assert_same(&t, &m[..cut], &format!("n = {n}, truncate({cut})"));
            let mut p = v.clone();
            for _ in cut..n {
                assert!(p.pop());
            }
            assert_same(&p, &m[..cut], &format!("n = {n}, pop down to {cut}"));
            // Growing again after shrinking restores the checkpoints.
            p.extend(m[cut..].iter());
            assert_same(&p, &m, &format!("n = {n}, regrown from {cut}"));
        }
        for i in 0..n {
            let mut s = v.clone();
            let x = value(&mut r);
            assert!(s.set(i, &x));
            let mut ms = m.clone();
            ms[i] = x;
            assert_same(&s, &ms, &format!("n = {n}, set({i})"));
        }
    }
    let mut empty = VarVec::<Value>::new();
    assert!(!empty.pop());
    assert!(!empty.set(0, Value::Null));
    assert!(empty.last().is_none() && empty.first().is_none());
}

/// The checkpoint of element 0 is not stored, so a small vector is one allocation.
#[test]
fn small_vectors_keep_no_checkpoint() {
    let mut v = VarVec::<String>::with_capacity_bytes(256);
    let before = v.heap_bytes();
    for i in 0..4 {
        v.push(format!("{i}"));
    }
    assert_eq!(v.heap_bytes(), before, "a first block of elements: no checkpoint allocation");
    for i in 4..100 {
        v.push(format!("{i}"));
    }
    // The index stays a small share of the vector: at most one offset per stored block.
    assert!(v.heap_bytes() > before, "later blocks store checkpoints");
    v.shrink_to_fit();
    assert!(v.heap_bytes() - v.byte_len() <= 100 * size_of::<usize>() / 2);
}

#[test]
fn worklist_and_position_marker() {
    // Push between reads, by index; `len()` marks a position to come back to.
    let mut v: VarVec<String> = ["a", "bb"].iter().map(|s| s.to_string()).collect();
    let mut cursor = 0;
    while let Some(s) = v.get(cursor) {
        let more = (s.len() < 4).then(|| format!("{s}{s}"));
        v.extend(more);
        cursor += 1;
    }
    assert_eq!(v.to_vec(), ["a", "bb", "aa", "bbbb", "aaaa"]);
    let mark = v.len();
    v.push(String::from("tmp"));
    assert_eq!(v.range(mark..).collect::<Vec<_>>(), ["tmp"]);
    v.truncate(mark);
    assert_eq!(v.len(), 5);
    // Searching from the end.
    assert_eq!(v.iter().rev().find(|s| s.starts_with('a')), Some("aaaa"));
}

#[test]
fn retain_that_panics_leaves_an_empty_vector() {
    let mut v: VarVec<u32> = (0..100).collect();
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        v.retain(|x| if x == 50 { panic!("boom") } else { x % 2 == 0 })
    }));
    assert!(r.is_err());
    assert!(v.is_empty() && v.get(0).is_none() && v.last().is_none());
    v.push(7u32);
    assert_eq!(v.to_vec(), [7]);
}

/// `Items` in both representations against a `Vec` model.
#[test]
fn items_differential() {
    let mut r = Rng::new(99);
    for round in 0..300 {
        let m: Vec<Value> = (0..r.below(if round % 10 == 0 { 60 } else { 7 })).map(|_| value(&mut r)).collect();
        let holder: VarVec<Vec<Value>> = [&m].into_iter().collect();
        let packed: Items<'_, Value> = holder.get(0).unwrap();
        let slice = Items::from_slice(&m);
        for items in [packed, slice] {
            assert_eq!(items.len(), m.len());
            assert_eq!(items.is_empty(), m.is_empty());
            assert_eq!(items.to_vec(), m);
            assert_eq!(items.first().map(Value::unpack).as_ref(), m.first());
            assert_eq!(items.last().map(Value::unpack).as_ref(), m.last());
            for i in 0..m.len() + 2 {
                assert_eq!(items.get(i).map(Value::unpack).as_ref(), m.get(i));
                assert_eq!(items.iter().nth(i).map(Value::unpack).as_ref(), m.get(i));
            }
            assert_eq!(items.iter().len(), m.len());
            assert_eq!(items.into_iter().map(Value::unpack).collect::<Vec<_>>(), m);
            assert!(!format!("{items:?}").is_empty());
        }
        assert!(packed == slice && slice == packed);
        if let Some(x) = m.first() {
            let mut other = m.clone();
            other[0] = Value::Tagged { tag: 1, fields: vec![(2, x.clone())] };
            assert!(Items::from_slice(&other) != packed);
        }
        // Fixed-size elements: O(1) get on packed bytes.
        let f: Vec<f64> = (0..r.below(40)).map(|_| r.float()).collect();
        let holder: VarVec<Vec<f64>> = [&f].into_iter().collect();
        let packed = holder.get(0).unwrap();
        assert_eq!(packed.to_vec(), f);
        assert_eq!(packed.last(), f.last().copied());
        assert_eq!(packed.get(f.len() / 2), f.get(f.len() / 2).copied());
        assert!(packed == Items::from_slice(&f));
    }
}

#[test]
fn every_element_type_passes_check() {
    let mut r = Rng::new(5);
    for _ in 0..500 {
        assert!(check(&seg(&mut r)));
        assert!(check(&pt(&mut r)));
        assert!(check(&value(&mut r)));
        assert!(check(&op(&mut r)));
        assert!(check(&object(&mut r, 3)));
        assert!(check(&dict(&mut r, 2)) || dict(&mut r, 0) == Dict::default());
    }
    assert_eq!(<Seg as Pack>::SIZE, None);
    assert_eq!(<Pt as Pack>::SIZE, Some(9));
    assert_eq!(<ObjRef as Pack>::SIZE, None);
}

#[test]
fn seg_sizes_match_the_spec() {
    let size = |s: Seg| VarVec::<Seg>::from_iter([s]).byte_len();
    assert_eq!(size(Seg::Close), 1);
    assert_eq!(size(Seg::Line(1.0, 2.0)), 17);
    assert_eq!(size(Seg::Curve(1.0, 2.0, 3.0, 4.0, 5.0, 6.0)), 49);
}
