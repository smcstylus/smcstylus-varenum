// smcstylus-varenum – totality tests through the public API.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Totality through the public API: a deliberately inconsistent hand-written `Pack` impl gives wrong values,
//! never a panic, a hang or an oversized result.

use smcstylus_varenum::{Pack, Reader, Rewriter, Tree, TreeBuilder, TreeNode, VarVec, Writer, check};
use std::cell::Cell;

thread_local! {
    /// Makes the liar's behaviour vary from call to call.
    static TICK: Cell<u64> = const { Cell::new(0x9E37_79B9) };
}

fn tick() -> u64 {
    TICK.with(|t| {
        let v = t.get().wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        t.set(v);
        v >> 33
    })
}

/// Writes a different number of bytes on every call, reads another number back, and skips yet another.
#[derive(Clone, Debug, PartialEq)]
struct Liar(u8);

impl Pack for Liar {
    type View<'a> = u8;
    fn as_view(&self) -> u8 {
        self.0
    }
    fn pack(v: u8, w: &mut Writer<'_>) {
        for _ in 0..tick() % 4 {
            w.u8(v ^ tick() as u8);
        }
        if tick() % 3 == 0 {
            w.varint(tick() << 20);
            w.bytes(&[0xFF, 0x80, 0x07]);
        }
    }
    fn view<'a>(r: &mut Reader<'a>) -> u8 {
        let n = (tick() % 5) as usize;
        r.bytes(n);
        if tick() % 2 == 0 {
            r.varint();
        }
        r.u8().wrapping_add(r.remaining() as u8)
    }
    fn unpack(v: u8) -> Self {
        Liar(v)
    }
    fn skip(r: &mut Reader<'_>) {
        let n = (tick() % 7) as usize;
        r.bytes(n);
    }
    fn shorten<'s, 'l: 's>(v: u8) -> u8 {
        v
    }
}

#[derive(Debug, PartialEq, TreeNode)]
enum Node {
    Leaf(Liar),
    // The liar sits before the counts, so a wrong read desynchronises them.
    Call(Liar, Vec<Node>, String),
    Table(Vec<Liar>, Vec<Vec<Node>>),
    Pair(Box<Node>, Liar, Box<Node>),
    Maybe(Liar, Option<Box<Node>>),
}

fn node(depth: usize) -> Node {
    let liar = || Liar(tick() as u8);
    if depth == 0 {
        return Node::Leaf(liar());
    }
    let list = |n: u64| -> Vec<Node> { (0..n).map(|_| node(depth - 1)).collect() };
    match tick() % 5 {
        0 => Node::Call(liar(), list(tick() % 4), "name".into()),
        1 => Node::Table((0..tick() % 4).map(|_| liar()).collect(), (0..tick() % 3).map(|_| list(tick() % 3)).collect()),
        2 => Node::Pair(Box::new(node(depth - 1)), liar(), Box::new(node(depth - 1))),
        3 => Node::Maybe(liar(), (tick() % 2 == 0).then(|| Box::new(node(depth - 1)))),
        _ => Node::Leaf(liar()),
    }
}

#[test]
fn check_exposes_the_liar() {
    assert!((0..50).any(|i| !check(&Liar(i))));
}

#[test]
fn a_lying_element_type_in_a_vector() {
    for round in 0..300 {
        let n = (tick() % 80) as usize;
        let mut v = VarVec::<Liar>::new();
        for i in 0..n {
            assert_eq!(v.push(Liar(i as u8)), i);
        }
        // The count is the vector's own; only the values are wrong.
        assert_eq!(v.len(), n);
        assert_eq!(v.iter().count(), n);
        assert_eq!(v.iter().rev().count(), n);
        assert_eq!(v.to_vec().len(), n);
        for i in 0..n + 2 {
            assert_eq!(v.get(i).is_some(), i < n);
        }
        let _ = (v.first(), v.last(), format!("{v:?}"));
        let mut it = v.iter();
        while it.len() > 0 {
            let _ = (it.nth(2), it.nth_back(20));
        }
        let mut w = v.clone();
        w.extend_from(v.range(n / 3..));
        assert_eq!(w.len(), n + (n - n / 3));
        if n > 0 {
            assert!(w.set(n / 2, Liar(1)));
        }
        w.retain(|x| x % 2 == 0);
        assert!(w.len() <= 2 * n);
        w.truncate(round % 20);
        while w.pop() {}
        assert!(w.is_empty());

        // Lists of liars: a decoded count never exceeds the bytes that hold it.
        let mut lists = VarVec::<(Vec<Liar>, String, Vec<Vec<Liar>>)>::new();
        for _ in 0..10 {
            lists.push((vec![Liar(1); (tick() % 9) as usize], "tail".to_string(), vec![vec![Liar(2); 3]; (tick() % 4) as usize]));
        }
        for (a, s, b) in &lists {
            assert!(a.len() <= lists.byte_len() && b.len() <= lists.byte_len() && s.len() <= lists.byte_len());
            assert!(a.to_vec().len() <= lists.byte_len());
            assert!(b.iter().map(|inner| inner.iter().count()).sum::<usize>() <= lists.byte_len());
            let _ = (a.get(2), a.last(), b.last());
        }
    }
}

#[test]
fn a_lying_data_type_in_a_tree() {
    let mut scratch = Rewriter::new();
    let mut builder = TreeBuilder::new();
    for round in 0..400 {
        let owned = node(1 + round % 4);
        let tree = Tree::pack(&owned);
        let bound = tree.byte_len();
        assert!(tree.nodes().count() <= bound);
        assert!(tree.walk().count() <= bound);
        let _ = (tree.unpack(), format!("{tree:?}"));
        for n in tree.walk().chain(tree.nodes()) {
            let _ = (n.get(), n.unpack(), n.to_tree(), n.byte_len(), n == tree.root());
            assert!(n.children().len() <= bound);
            match n.get() {
                NodeRef::Call(_, args, name) => assert!(args.len() <= bound && name.len() <= bound),
                NodeRef::Table(liars, rows) => {
                    assert!(liars.len() <= bound && rows.len() <= bound);
                    assert!(rows.iter().map(|r| r.iter().count()).sum::<usize>() <= bound);
                }
                _ => {}
            }
            builder.clear();
            let id = builder.push_tree(n);
            let _ = builder.finish(id);
        }
        // Rewrites end with some result; the closure is called at most once per byte.
        let mut calls = 0;
        let _ = tree.rewrite(&mut scratch, |b, n, kids| {
            calls += 1;
            match calls % 3 {
                0 => Some(b.push(NodeNew::Leaf(1))),
                1 => Some(b.keep(n, kids)),
                _ => None,
            }
        });
        assert!(calls <= bound);
        // Building straight from views of liars.
        let a = builder.push(NodeNew::Leaf(3));
        let c = builder.push(NodeNew::Call(4, &[a], "x"));
        let root = builder.push(NodeNew::Pair(c, 5, a));
        if let Ok(t) = builder.finish(root) {
            assert!(t.walk().count() <= t.byte_len());
        }
    }
}
