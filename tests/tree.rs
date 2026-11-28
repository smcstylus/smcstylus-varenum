// smcstylus-varenum – tests of Tree, TreeBuilder and rewrite.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! `Tree`, `TreeBuilder` and `Tree::rewrite` against the owned type: round trips, traversal orders,
//! construction paths, rewrites checked byte for byte against an owned bottom-up `map`.

mod common;

use common::*;
use smcstylus_varenum::{BuildError, Children, NodeId, NodeRef, Rewriter, Tree, TreeBuilder};
use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

fn hash_of<T: Hash>(v: &T) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

/// The view of `n` shows exactly the owned node `e`, child handles included.
fn check_view(n: NodeRef<'_, Node>, e: &Node) {
    let kids = |c: Children<'_, Node>, own: &[&Node]| {
        assert_eq!(c.len(), own.len());
        assert_eq!(c.is_empty(), own.is_empty());
        for (i, k) in own.iter().enumerate() {
            assert_eq!(c.get(i).unwrap().unpack(), **k);
        }
        assert!(c.get(own.len()).is_none());
        assert_eq!(c.first().map(NodeRef::unpack).as_ref(), own.first().copied());
        assert_eq!(c.last().map(NodeRef::unpack).as_ref(), own.last().copied());
        assert_eq!(c.iter().len(), own.len());
        assert_eq!(c.iter().rev().map(NodeRef::unpack).collect::<Vec<_>>(), own.iter().rev().map(|k| (*k).clone()).collect::<Vec<_>>());
        assert_eq!(c.into_iter().count(), own.len());
    };
    match (n.get(), e) {
        (NodeView::Num(a), Node::Num(b)) => assert_eq!(a.to_bits(), b.to_bits()),
        (NodeView::Text(a), Node::Text(b)) => assert_eq!(a, b),
        (NodeView::Unit, Node::Unit) => {}
        (NodeView::Neg(a), Node::Neg(b)) => assert_eq!(a.unpack(), **b),
        (NodeView::Bin(op, a, b), Node::Bin(op2, a2, b2)) => {
            assert_eq!(op, *op2);
            assert_eq!(a.unpack(), **a2);
            assert_eq!(b.unpack(), **b2);
        }
        (NodeView::Call(name, args), Node::Call(name2, args2)) => {
            assert_eq!(name, name2);
            kids(args, &args2.iter().collect::<Vec<_>>());
        }
        (NodeView::Table(rows), Node::Table(rows2)) => {
            assert_eq!(rows.len(), rows2.len());
            assert_eq!(rows.is_empty(), rows2.is_empty());
            assert_eq!(rows.iter().len(), rows2.len());
            for (row, row2) in rows.iter().zip(rows2) {
                kids(row, &row2.iter().collect::<Vec<_>>());
            }
            assert_eq!(rows.into_iter().count(), rows2.len());
        }
        (NodeView::Maybe(a, x), Node::Maybe(a2, x2)) => {
            assert_eq!(x, *x2);
            assert_eq!(a.map(NodeRef::unpack), a2.as_deref().cloned());
        }
        (NodeView::Mixed { head, name, args, tail }, Node::Mixed { head: h2, name: n2, args: a2, tail: t2 }) => {
            assert_eq!(head.unpack(), **h2);
            assert_eq!(name, n2);
            kids(args, &a2.iter().collect::<Vec<_>>());
            assert_eq!(tail.map(NodeRef::unpack), t2.as_deref().cloned());
        }
        (NodeView::Two(a, b), Node::Two(a2, b2)) => {
            kids(a, &a2.iter().collect::<Vec<_>>());
            kids(b, &b2.iter().collect::<Vec<_>>());
        }
        (view, owned) => panic!("view {view:?} does not match {owned:?}"),
    }
    // Generic access to all children, whatever the variant.
    kids(n.children(), &e.kids());
}

fn check_tree(e: &Node) -> Tree<Node> {
    let t = Tree::pack(e);
    assert_eq!(t.unpack(), *e);
    assert_eq!(t.root().unpack(), *e);
    let (mut pre, mut post) = (Vec::new(), Vec::new());
    e.preorder(&mut pre);
    e.postorder(&mut post);
    let walked: Vec<_> = t.walk().collect();
    assert_eq!(walked.len(), pre.len(), "walk length");
    for (n, own) in walked.iter().zip(&pre) {
        check_view(*n, own);
    }
    let scanned: Vec<_> = t.nodes().collect();
    assert_eq!(scanned.len(), post.len(), "nodes length");
    for (n, own) in scanned.iter().zip(&post) {
        assert_eq!(n.unpack(), **own);
        // A subtree is position independent: the same bytes as when packed alone.
        let alone = Tree::pack(*own);
        assert!(*n == alone.root(), "subtree bytes");
        assert_eq!(hash_of(n), hash_of(&alone.root()));
        assert!(n.to_tree() == alone);
        // Alone, the subtree gains only the trailer: one byte while its root node is under 128 bytes.
        let trailer = alone.byte_len() - n.byte_len();
        assert!((1..=3).contains(&trailer));
        assert_eq!(trailer == 1, root_len(&alone) < 128);
        assert_eq!(n.walk().count(), own.count());
        assert_eq!(n.nodes().count(), own.count());
    }
    assert_eq!(t.root().walk().count(), pre.len());
    assert!(t.clone() == t && Tree::ptr_eq(&t, &t.clone()));
    assert!(!Tree::ptr_eq(&t, &Tree::pack(e)));
    assert!(t == Tree::pack(e));
    assert_eq!(hash_of(&t), hash_of(&Tree::pack(e)));
    t
}

/// The byte length of the root node of a tree (what the trailer stores).
fn root_len(t: &Tree<Node>) -> usize {
    t.root().byte_len() - t.root().children().iter().map(|c| c.byte_len()).sum::<usize>()
}

#[test]
fn round_trip_random_trees() {
    for seed in 0..400 {
        let mut r = Rng::new(seed);
        let e = node(&mut r, 1 + (seed as usize % 6));
        check_tree(&e);
    }
}

#[test]
fn fixed_shapes() {
    // A 4096-operand left chain still uses 1-byte links.
    let chain = left_chain(4095);
    let t = Tree::pack(&chain);
    assert_eq!(t.nodes().count(), 2 * 4095 + 1);
    assert_eq!(t.walk().count(), 2 * 4095 + 1);
    assert!(Tree::pack(&t.unpack()) == t);
    assert!(t.byte_len() < 4096 * 12, "{} bytes", t.byte_len());
    // 255 arguments.
    let call = Node::Call("SUM".into(), (0..255).map(|i| Node::Num(i as f64)).collect());
    let t = check_tree(&call);
    let NodeView::Call(_, args) = t.root().get() else { panic!() };
    assert_eq!(args.len(), 255);
    assert_eq!(args.get(254).unwrap().get(), NodeView::Num(254.0));
    // A 4096-element array with ragged rows.
    let table = Node::Table((0..64).map(|r| (0..(r * 2 + 1)).map(|c| Node::Num((r * c) as f64)).collect()).collect());
    assert_eq!(table.count(), 4097);
    let t = Tree::pack(&table);
    assert_eq!(t.unpack(), table);
    let NodeView::Table(rows) = t.root().get() else { panic!() };
    assert_eq!(rows.iter().map(|r| r.len()).collect::<Vec<_>>(), (0..64).map(|r| r * 2 + 1).collect::<Vec<_>>());
    assert_eq!(rows.iter().nth(63).unwrap().last().unwrap().get(), NodeView::Num((63 * 126) as f64));
    // Empty lists, empty rows, absent children.
    for e in [
        Node::Call(String::new(), vec![]),
        Node::Table(vec![]),
        Node::Table(vec![vec![], vec![Node::Unit], vec![]]),
        Node::Maybe(None, 7),
        Node::Two(vec![], vec![Node::Unit]),
        Node::Two(vec![Node::Unit], vec![]),
    ] {
        check_tree(&e);
    }
}

#[test]
fn worked_example_sizes() {
    // Leaf: header 0x00, tag, compact float.
    assert_eq!(Tree::pack(&Node::Num(2.0)).byte_len(), 1 + 1 + 2 + 1);
    assert_eq!(Tree::pack(&Node::Unit).byte_len(), 3);
    // Two 1-byte links, tag, operator byte: 5 bytes, as in the spec's `A1*2+1` example.
    let t = Tree::pack(&Node::bin(2, Node::Num(2.0), Node::Num(1.0)));
    assert_eq!(root_len(&t), 5);
    assert_eq!(t.byte_len(), 4 + 5 + 5 + 1);
}

#[test]
fn children_slicing() {
    let call = Node::Call("f".into(), (0..7).map(|i| Node::Num(i as f64)).collect());
    let t = Tree::pack(&call);
    let NodeView::Call(_, args) = t.root().get() else { panic!() };
    let nums = |c: Children<'_, Node>| -> Vec<f64> {
        c.iter()
            .map(|n| match n.get() {
                NodeView::Num(x) => x,
                _ => f64::NAN,
            })
            .collect()
    };
    assert_eq!(nums(args.slice(2..5)), [2.0, 3.0, 4.0]);
    assert_eq!(nums(args.slice(5..)), [5.0, 6.0]);
    assert_eq!(nums(args.slice(..=1)), [0.0, 1.0]);
    assert!(args.slice(9..).is_empty() && args.slice(3..3).is_empty() && args.slice(5..100).len() == 2);
    #[allow(clippy::reversed_empty_ranges)]
    let backwards = args.slice(5..2);
    assert!(backwards.is_empty());
    let (first, rest) = args.split_first().unwrap();
    assert_eq!((first.get(), rest.len()), (NodeView::Num(0.0), 6));
    let (last, rest) = args.split_last().unwrap();
    assert_eq!((last.get(), rest.len()), (NodeView::Num(6.0), 6));
    assert_eq!(args.chunks(3).map(nums).collect::<Vec<_>>(), [vec![0.0, 1.0, 2.0], vec![3.0, 4.0, 5.0], vec![6.0]]);
    assert_eq!(args.chunks(3).len(), 3);
    assert_eq!(args.chunks(7).len(), 1);
    assert_eq!(args.chunks(0).count(), 0);
    assert!(args.as_array::<6>().is_none());
    let Some([a, .., g]) = args.as_array::<7>() else { panic!() };
    assert_eq!((a.get(), g.get()), (NodeView::Num(0.0), NodeView::Num(6.0)));
    // The IFS / LET pair pattern of the migration notes.
    for pair in args.slice(..args.len().saturating_sub(1)).chunks(2) {
        let Some([x, y]) = pair.as_array() else { panic!() };
        assert!(x != y);
    }
    let empty = Children::<Node>::default();
    assert!(empty.is_empty() && empty.first().is_none() && empty.split_first().is_none() && empty.split_last().is_none());
    assert!(empty == Children::default() && args != empty && args == args.slice(..));
    assert_eq!(format!("{:?}", args.slice(..2)).matches('@').count(), 2);
}

// ---------------------------------------------------------------------------------------------------------
// Builder
// ---------------------------------------------------------------------------------------------------------

/// How the children of a node reach the builder.
#[derive(Clone, Copy, PartialEq)]
enum How {
    /// Children first, left to right: the parent is simply appended.
    InOrder,
    /// Children right to left: the parent names them out of stack order, so they are copied.
    Reversed,
    /// With an unused node pushed before every parent.
    WithJunk,
}

/// Builds `e` node by node through `NodeNew`.
fn build(b: &mut TreeBuilder<Node>, e: &Node, how: How) -> NodeId {
    let own = e.kids();
    let mut ids: Vec<NodeId> = match how {
        How::Reversed => {
            let mut ids: Vec<NodeId> = own.iter().rev().map(|k| build(b, k, how)).collect();
            ids.reverse();
            ids
        }
        _ => own.iter().map(|k| build(b, k, how)).collect(),
    };
    if how == How::WithJunk {
        b.push(NodeNew::Text("junk"));
    }
    let id = push(b, e, &ids);
    ids.clear();
    id
}

/// Pushes the node `e` over already built children.
fn push(b: &mut TreeBuilder<Node>, e: &Node, ids: &[NodeId]) -> NodeId {
    match e {
        Node::Num(x) => b.push(NodeNew::Num(*x)),
        Node::Text(s) => b.push(NodeNew::Text(s)),
        Node::Unit => b.push(NodeNew::Unit),
        Node::Neg(_) => b.push(NodeNew::Neg(ids[0])),
        Node::Bin(op, ..) => b.push(NodeNew::Bin(*op, ids[0], ids[1])),
        Node::Call(name, _) => b.push(NodeNew::Call(name, ids)),
        Node::Table(rows) => {
            let mut at = 0;
            let rows: Vec<Vec<NodeId>> = rows
                .iter()
                .map(|r| {
                    at += r.len();
                    ids[at - r.len()..at].to_vec()
                })
                .collect();
            b.push(NodeNew::Table(&rows))
        }
        Node::Maybe(a, x) => b.push(NodeNew::Maybe(a.as_ref().map(|_| ids[0]), *x)),
        Node::Mixed { name, args, tail, .. } => b.push(NodeNew::Mixed {
            head: ids[0],
            name,
            args: &ids[1..1 + args.len()],
            tail: tail.as_ref().map(|_| ids[1 + args.len()]),
        }),
        Node::Two(a, _) => b.push(NodeNew::Two(&ids[..a.len()], &ids[a.len()..])),
    }
}

#[test]
fn every_construction_path_gives_the_same_bytes() {
    let mut b = TreeBuilder::new();
    let mut scratch = Rewriter::new();
    for seed in 0..300 {
        let mut r = Rng::new(1000 + seed);
        let e = node(&mut r, 1 + (seed as usize % 5));
        let packed = Tree::pack(&e);
        for how in [How::InOrder, How::Reversed, How::WithJunk] {
            let root = build(&mut b, &e, how);
            assert!(b.finish(root).unwrap() == packed, "seed {seed}");
            assert_eq!(b.byte_len(), 0, "finish leaves the builder cleared");
        }
        // Owned subtree packed in place, after unrelated nodes.
        b.push(NodeNew::Unit);
        let root = b.push_owned(&e);
        assert!(b.node(root).unwrap().unpack() == e);
        assert!(b.finish(root).unwrap() == packed);
        // A graft at a different offset.
        b.push(NodeNew::Text("something before"));
        let root = b.push_tree(packed.root());
        assert!(b.finish(root).unwrap() == packed);
        // Children grafted one by one, the parent pushed over them.
        let ids: Vec<NodeId> = packed.root().children().iter().map(|k| b.push_tree(k)).collect();
        let root = push(&mut b, &e, &ids);
        assert!(b.finish(root).unwrap() == packed);
        // `keep` for every node, bottom-up.
        let mut ids: Vec<NodeId> = Vec::new();
        for n in packed.nodes() {
            let k = n.children().len();
            let id = b.keep(n, &ids[ids.len() - k..]);
            ids.truncate(ids.len() - k);
            ids.push(id);
        }
        assert!(b.finish(ids[0]).unwrap() == packed);
        // A keep-all rewrite is byte-identical, so it reports "unchanged".
        assert!(packed.rewrite(&mut scratch, |b, n, kids| Some(b.keep(n, kids))).unwrap().is_none());
        assert!(packed.rewrite(&mut scratch, |_, _, _| None).unwrap().is_none());
    }
}

#[test]
fn link_width_boundaries_are_canonical() {
    let mut b = TreeBuilder::new();
    // The first link of the root spans the text node and the number: lengths around 255 / 256 and
    // 65535 / 65536 move it across the 1 / 2 and 2 / 4 byte widths.
    let lengths = (240..=262).chain(65_520..=65_545).chain([127, 128, 129, 16_383, 16_384]);
    for len in lengths {
        let e = Node::bin(1, Node::Text("x".repeat(len)), Node::Num(1.0));
        let packed = Tree::pack(&e);
        assert_eq!(packed.unpack(), e);
        let root = build(&mut b, &e, How::InOrder);
        assert!(b.finish(root).unwrap() == packed, "len {len}");
        let root = build(&mut b, &e, How::Reversed);
        assert!(b.finish(root).unwrap() == packed, "len {len}");
        b.push(NodeNew::Unit);
        let root = b.push_tree(packed.root());
        assert!(b.finish(root).unwrap() == packed, "len {len}");
        let NodeView::Bin(_, a, c) = packed.root().get() else { panic!() };
        assert_eq!(a.get(), NodeView::Text(&"x".repeat(len)));
        assert_eq!(c.get(), NodeView::Num(1.0));
        // A root node that itself grows past 127 bytes moves the trailer to two bytes.
        let wide = Node::Text("y".repeat(len));
        assert_eq!(Tree::pack(&wide).unpack(), wide);
    }
}

#[test]
fn reading_back_and_ids() {
    let mut b = TreeBuilder::<Node>::with_capacity_bytes(256);
    let a = b.push(NodeNew::Num(1.0));
    let c = b.push(NodeNew::Text("c"));
    let sum = b.push(NodeNew::Bin(3, a, c));
    assert_eq!(b.node(a).unwrap().get(), NodeView::Num(1.0));
    let NodeView::Bin(3, left, right) = b.node(sum).unwrap().get() else { panic!() };
    assert_eq!(b.id_of(left), Some(a));
    assert_eq!(b.id_of(right), Some(c));
    // A node of another buffer has no id here.
    let other = Tree::pack(&Node::Unit);
    assert_eq!(b.id_of(other.root()), None);
    // An id obtained by reading can be used as a child: the subtree is copied (a tree, not a DAG).
    let left_id = b.id_of(left).unwrap();
    let twice = b.push(NodeNew::Bin(9, sum, left_id));
    let t = b.finish(twice).unwrap();
    assert_eq!(t.unpack(), Node::bin(9, Node::bin(3, Node::Num(1.0), Node::Text("c".into())), Node::Num(1.0)));
    // A node named twice is copied too.
    let x = b.push(NodeNew::Num(5.0));
    let root = b.push(NodeNew::Bin(0, x, x));
    assert_eq!(b.finish(root).unwrap().unpack(), Node::bin(0, Node::Num(5.0), Node::Num(5.0)));
    assert!(b.node(x).is_none(), "ids die with `finish`");
}

#[test]
fn truncate_equals_never_having_pushed() {
    let mut b = TreeBuilder::<Node>::new();
    let x = b.push(NodeNew::Text("X"));
    // A parser that reads two finished leaves and merges them into one.
    let a = b.push(NodeNew::Num(1.0));
    let c = b.push(NodeNew::Num(2.0));
    let (NodeView::Num(lo), NodeView::Num(hi)) = (b.node(a).unwrap().get(), b.node(c).unwrap().get()) else { panic!() };
    b.truncate(a);
    assert!(b.node(a).is_none() && b.node(c).is_none(), "truncated ids are invalid");
    assert!(b.node(x).is_some(), "earlier ids stay valid");
    let merged = b.push(NodeNew::Text(&format!("{lo}:{hi}")));
    let root = b.push(NodeNew::Bin(1, x, merged));
    let direct = Tree::pack(&Node::bin(1, Node::Text("X".into()), Node::Text("1:2".into())));
    assert!(b.finish(root).unwrap() == direct);

    // Truncating a whole subtree by its root drops its descendants too.
    let keep = b.push(NodeNew::Unit);
    let k1 = b.push(NodeNew::Num(1.0));
    let k2 = b.push(NodeNew::Num(2.0));
    let sub = b.push(NodeNew::Bin(0, k1, k2));
    let before = b.byte_len();
    b.truncate(sub);
    assert!(b.byte_len() < before && b.node(k1).is_none() && b.node(keep).is_some());
    let root = b.push(NodeNew::Neg(keep));
    assert_eq!(b.finish(root).unwrap().unpack(), Node::Neg(Box::new(Node::Unit)));

    // A truncated id that is used anyway is an error, even after the buffer has grown back over it.
    let a = b.push(NodeNew::Num(1.0));
    b.truncate(a);
    let again = b.push(NodeNew::Num(1.0));
    let root = b.push(NodeNew::Neg(a));
    assert_eq!(b.finish(root).err(), Some(BuildError::InvalidId));
    let _ = again;
    // An id issued before several truncations stays valid when it lies below all of them.
    let low = b.push(NodeNew::Text("low"));
    for i in 0..50 {
        let t = b.push(NodeNew::Num(i as f64));
        let u = b.push(NodeNew::Text("sibling"));
        b.truncate(if i % 2 == 0 { t } else { u });
        if i % 2 == 1 {
            // Only the later sibling went away.
            assert!(b.node(t).is_some() && b.node(u).is_none());
            b.truncate(t);
        }
        assert!(b.node(t).is_none() && b.node(low).is_some());
    }
    let root = b.push(NodeNew::Neg(low));
    assert_eq!(b.finish(root).unwrap().unpack(), Node::Neg(Box::new(Node::Text("low".into()))));
}

#[test]
fn builder_errors_are_sticky_and_never_panic() {
    let mut b = TreeBuilder::<Node>::new();
    let mut other = TreeBuilder::<Node>::new();
    // A foreign id.
    let foreign = other.push(NodeNew::Unit);
    let bad = b.push(NodeNew::Neg(foreign));
    let fine = b.push(NodeNew::Unit);
    assert!(b.node(bad).is_none());
    assert_eq!(b.finish(fine).err(), Some(BuildError::InvalidId), "the error is remembered");
    // `finish` cleared the error with the builder.
    let ok = b.push(NodeNew::Unit);
    assert!(b.finish(ok).is_ok());
    // A stale id, from before `clear` and from before `finish`.
    let stale = b.push(NodeNew::Unit);
    b.clear();
    assert!(b.node(stale).is_none() && b.id_of(Tree::pack(&Node::Unit).root()).is_none());
    assert_eq!(b.finish(stale).err(), Some(BuildError::InvalidId));
    let stale = b.push(NodeNew::Unit);
    b.finish(stale).unwrap();
    b.push(NodeNew::Unit);
    let root = b.push(NodeNew::Call("f", &[stale]));
    assert_eq!(b.finish(root).err(), Some(BuildError::InvalidId));
    // The root itself invalid.
    b.push(NodeNew::Unit);
    assert_eq!(b.finish(foreign).err(), Some(BuildError::InvalidId));
    // A wrong child count in `keep`.
    let src = Tree::pack(&Node::bin(1, Node::Unit, Node::Unit));
    let one = b.push(NodeNew::Unit);
    let kept = b.keep(src.root(), &[one]);
    assert!(b.node(kept).is_none());
    let root = b.push(NodeNew::Unit);
    assert_eq!(b.finish(root).err(), Some(BuildError::ChildCount));
    // `clear` resets a pending error.
    let one = b.push(NodeNew::Unit);
    b.keep(src.root(), &[one, one, one]);
    b.clear();
    let root = b.push(NodeNew::Unit);
    assert!(b.finish(root).is_ok());
    // An invalid id in `truncate` and in `keep`.
    b.truncate(foreign);
    let root = b.push(NodeNew::Unit);
    assert_eq!(b.finish(root).err(), Some(BuildError::InvalidId));
    let root = b.keep(src.root(), &[foreign, foreign]);
    assert_eq!(b.finish(root).err(), Some(BuildError::InvalidId));
    // The error type.
    assert!(BuildError::InvalidId.to_string().contains("id"));
    let as_std: &dyn std::error::Error = &BuildError::ChildCount;
    assert!(!as_std.to_string().is_empty());
    assert_eq!(TreeBuilder::<Node>::default().byte_len(), 0);
}

// ---------------------------------------------------------------------------------------------------------
// Rewrite
// ---------------------------------------------------------------------------------------------------------

/// The owned rewrite rule: looks only at the node's own tag and data.
fn rule_owned(n: Node) -> Node {
    match n {
        Node::Num(x) => Node::Num(x + 1.0),
        Node::Text(s) => Node::Text(format!("{s}{s}")),
        Node::Unit => Node::Call("u".into(), vec![]),
        Node::Neg(x) => *x,
        Node::Bin(op, a, _) if op % 5 == 0 => *a,
        Node::Bin(op, _, b) if op % 5 == 1 => *b,
        Node::Call(name, args) => Node::Call(format!("{name}!"), args),
        Node::Maybe(a, x) => Node::Neg(Box::new(Node::Maybe(a, x))),
        Node::Table(_) => Node::Unit,
        Node::Mixed { head, args, tail, .. } => {
            let mut second = vec![*head];
            second.extend(tail.map(|b| *b));
            Node::Two(args, second)
        }
        other => other,
    }
}

/// The same rule on a packed node with its rewritten children.
fn rule_packed(b: &mut TreeBuilder<Node>, n: NodeRef<'_, Node>, kids: &[NodeId]) -> Option<NodeId> {
    match n.get() {
        NodeView::Num(x) => Some(b.push(NodeNew::Num(x + 1.0))),
        NodeView::Text(s) => Some(b.push(NodeNew::Text(&format!("{s}{s}")))),
        NodeView::Unit => Some(b.push(NodeNew::Call("u", &[]))),
        NodeView::Neg(_) => Some(kids[0]),
        NodeView::Bin(op, ..) if op % 5 == 0 => Some(kids[0]),
        NodeView::Bin(op, ..) if op % 5 == 1 => Some(kids[1]),
        NodeView::Call(name, _) => Some(b.push(NodeNew::Call(&format!("{name}!"), kids))),
        NodeView::Maybe(..) => {
            let kept = b.keep(n, kids);
            Some(b.push(NodeNew::Neg(kept)))
        }
        NodeView::Table(_) => Some(b.push(NodeNew::Unit)),
        NodeView::Mixed { args, .. } => {
            // A new parent over the kids in another order: head and tail move behind the arguments.
            let (head, rest) = kids.split_first().unwrap();
            let (args, tail) = rest.split_at(args.len());
            let second: Vec<NodeId> = std::iter::once(*head).chain(tail.iter().copied()).collect();
            Some(b.push(NodeNew::Two(args, &second)))
        }
        _ => None,
    }
}

#[test]
fn rewrite_equals_owned_map_byte_for_byte() {
    let mut scratch = Rewriter::new();
    for seed in 0..600 {
        let mut r = Rng::new(5000 + seed);
        let e = node(&mut r, 1 + (seed as usize % 6));
        let tree = Tree::pack(&e);
        let expect = Tree::pack(&e.clone().map(&mut rule_owned));
        // `f` sees every node exactly once, children before parents, left to right.
        let mut seen: Vec<Node> = Vec::new();
        let mut scratch_bytes = 0;
        let got = tree
            .rewrite(&mut scratch, |b, n, kids| {
                seen.push(n.unpack());
                assert_eq!(kids.len(), n.children().len());
                let out = rule_packed(b, n, kids);
                scratch_bytes = scratch_bytes.max(b.byte_len());
                out
            })
            .unwrap();
        let mut post = Vec::new();
        e.postorder(&mut post);
        assert_eq!(seen.len(), post.len(), "seed {seed}: one call per node");
        assert!(seen.iter().zip(&post).all(|(a, b)| a == *b), "seed {seed}: call order");
        match got {
            Some(new) => assert!(new == expect, "seed {seed}:\n{new:?}\nexpected\n{expect:?}"),
            None => assert!(tree == expect, "seed {seed}: reported unchanged"),
        }
    }
}

#[test]
fn rewrite_cases() {
    let mut scratch = Rewriter::<Node>::default();
    let e = Node::bin(2, Node::Text("a".into()), Node::Call("f".into(), vec![Node::Num(1.0), Node::Unit]));
    let tree = Tree::pack(&e);
    // Whole-root replacement.
    let got = tree.rewrite(&mut scratch, |b, n, _| (n == tree.root()).then(|| b.push(NodeNew::Unit))).unwrap().unwrap();
    assert_eq!(got.unpack(), Node::Unit);
    // The closure reads a rewritten child, copies data out by value, and pushes a node built from it.
    let got = tree
        .rewrite(&mut scratch, |b, n, kids| match n.get() {
            NodeView::Call(..) => {
                let NodeView::Num(first) = b.node(kids[0]).unwrap().get() else { return None };
                Some(b.push(NodeNew::Num(first * 10.0)))
            }
            _ => None,
        })
        .unwrap()
        .unwrap();
    assert_eq!(got.unpack(), Node::bin(2, Node::Text("a".into()), Node::Num(10.0)));
    // Replacement by an inner node of a child, reached by reading the builder.
    let got = tree
        .rewrite(&mut scratch, |b, n, kids| match n.get() {
            NodeView::Bin(..) => {
                let inner = b.node(kids[1]).unwrap().children().get(0).unwrap();
                b.id_of(inner)
            }
            _ => None,
        })
        .unwrap()
        .unwrap();
    assert_eq!(got.unpack(), Node::Num(1.0));
    // Helper nodes that end up unused never reach the result.
    let got = tree
        .rewrite(&mut scratch, |b, n, _| {
            b.push(NodeNew::Text("helper"));
            matches!(n.get(), NodeView::Unit).then(|| b.push(NodeNew::Num(7.0)))
        })
        .unwrap()
        .unwrap();
    assert_eq!(got.unpack(), Node::bin(2, Node::Text("a".into()), Node::Call("f".into(), vec![Node::Num(1.0), Node::Num(7.0)])));
    // A closure that truncates what it was given and returns a new node.
    let got = tree
        .rewrite(&mut scratch, |b, n, kids| match n.get() {
            NodeView::Call(..) => {
                b.truncate(kids[0]);
                Some(b.push(NodeNew::Unit))
            }
            _ => None,
        })
        .unwrap()
        .unwrap();
    assert_eq!(got.unpack(), Node::bin(2, Node::Text("a".into()), Node::Unit));
    // Edits that move a framed length across 127 / 128 at several depths.
    for len in [126usize, 127, 128, 129] {
        for depth in [0usize, 1, 5] {
            let mut e = Node::Text("s".repeat(len));
            for _ in 0..depth {
                e = Node::Call("w".into(), vec![Node::Unit, e]);
            }
            let tree = Tree::pack(&e);
            let longer = tree
                .rewrite(&mut scratch, |b, n, _| match n.get() {
                    NodeView::Text(s) => Some(b.push(NodeNew::Text(&format!("{s}+")))),
                    _ => None,
                })
                .unwrap()
                .unwrap();
            let expect = e.clone().map(&mut |n| match n {
                Node::Text(s) => Node::Text(format!("{s}+")),
                other => other,
            });
            assert!(longer == Tree::pack(&expect), "len {len} depth {depth}");
        }
    }
}

#[test]
fn rewrite_survives_a_misbehaving_closure() {
    let mut scratch = Rewriter::<Node>::new();
    let tree = Tree::pack(&Node::bin(2, Node::Unit, Node::Neg(Box::new(Node::Num(1.0)))));
    // The closure clears the builder it was lent.
    let r = tree.rewrite(&mut scratch, |b, _, _| {
        b.clear();
        None
    });
    assert_eq!(r.err(), Some(BuildError::InvalidId));
    // ... or finishes it.
    let r = tree.rewrite(&mut scratch, |b, _, _| {
        let id = b.push(NodeNew::Unit);
        let _ = b.finish(id);
        None
    });
    assert_eq!(r.err(), Some(BuildError::InvalidId));
    // ... or returns an id from an earlier rewrite on the same scratch.
    let mut stolen = None;
    let _ = tree.rewrite(&mut scratch, |b, _, _| {
        stolen = Some(b.push(NodeNew::Unit));
        stolen
    });
    let r = tree.rewrite(&mut scratch, |_, _, _| stolen);
    assert_eq!(r.err(), Some(BuildError::InvalidId));
    // ... or an id of another builder.
    let mut other = TreeBuilder::<Node>::new();
    let foreign = other.push(NodeNew::Unit);
    assert_eq!(tree.rewrite(&mut scratch, |_, _, _| Some(foreign)).err(), Some(BuildError::InvalidId));
    // ... or gives `keep` the wrong children.
    assert_eq!(tree.rewrite(&mut scratch, |b, n, _| Some(b.keep(n, &[]))).err(), Some(BuildError::ChildCount));
    // The scratch space is usable afterwards.
    assert!(tree.rewrite(&mut scratch, |_, _, _| None).unwrap().is_none());
    let got = tree.rewrite(&mut scratch, |b, n, _| matches!(n.get(), NodeView::Unit).then(|| b.push(NodeNew::Num(3.0))));
    assert_eq!(got.unwrap().unwrap().unpack(), Node::bin(2, Node::Num(3.0), Node::Neg(Box::new(Node::Num(1.0)))));
}

/// Scratch bytes stay proportional to the result when nodes are merged or dropped (spec 13.2).
#[test]
fn merging_and_dropping_nodes_is_not_quadratic() {
    // The parser shape `X + A1 :B2 + A3 :B4 + ...`: two finished leaves become one, 4096 times.
    let mut b = TreeBuilder::<Node>::new();
    let mut lhs = b.push(NodeNew::Text("X"));
    let mut peak = 0;
    for i in 0..4096 {
        let a = b.push(NodeNew::Num(i as f64));
        let c = b.push(NodeNew::Num(i as f64 + 0.5));
        let (NodeView::Num(lo), NodeView::Num(hi)) = (b.node(a).unwrap().get(), b.node(c).unwrap().get()) else { panic!() };
        b.truncate(a);
        let merged = b.push(NodeNew::Text(&format!("{lo}:{hi}")));
        lhs = b.push(NodeNew::Bin(0, lhs, merged));
        peak = peak.max(b.byte_len());
    }
    let tree = b.finish(lhs).unwrap();
    assert!(peak <= tree.byte_len() + 64, "builder peak {peak} B for a {} B tree", tree.byte_len());

    // A rewrite that replaces every two-child node by one of its children, on deep chains both ways.
    let mut scratch = Rewriter::new();
    let left = Tree::pack(&left_chain(4096));
    let mut right = Node::Num(0.0);
    for i in 0..4096 {
        right = Node::bin(0, Node::Text(format!("t{i}")), right);
    }
    let right_tree = Tree::pack(&right);
    dismantle_right(right);
    for (tree, pick) in [(&left, 0usize), (&left, 1), (&right_tree, 0), (&right_tree, 1)] {
        let mut peak = 0;
        let got = tree
            .rewrite(&mut scratch, |b, _, kids| {
                peak = peak.max(b.byte_len());
                (kids.len() == 2).then(|| kids[pick])
            })
            .unwrap()
            .unwrap();
        assert_eq!(got.nodes().count(), 1);
        assert!(peak <= 2 * tree.byte_len(), "scratch peak {peak} B for a {} B input", tree.byte_len());
    }
}

fn dismantle_right(mut n: Node) {
    while let Node::Bin(_, _left, right) = n {
        n = *right;
    }
}
