// smcstylus-varenum – tests of depth, threads and Debug output.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Depth, threads, static guarantees and `Debug` output.

mod common;

use common::*;
use smcstylus_varenum::{Children, Items, NodeRef, Pack, Reader, Rewriter, Rows, Tree, TreeNode, VarVec, Writer};
use std::collections::hash_map::DefaultHasher;
use std::fmt::Write;
use std::hash::{Hash, Hasher};
use std::rc::Rc;

/// Runs `f` on a thread with a small stack: anything that recurses per tree level overflows it.
fn on_small_stack(kib: usize, f: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new().stack_size(kib * 1024).spawn(f).unwrap().join().unwrap();
}

/// Counts what is written instead of keeping it.
struct Count(usize);

impl Write for Count {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        self.0 += s.len();
        Ok(())
    }
}

/// Pack, unpack, walk, nodes, rewrite, eq, hash, `Debug` and drop of a 200,000-node left chain, all on a
/// 256 KiB stack: nothing in the tree code recurses per level.
#[test]
fn deep_chain_on_a_small_stack() {
    on_small_stack(256, || {
        const OPERATORS: usize = 100_000;
        let chain = left_chain(OPERATORS);
        let tree = Tree::pack(&chain);
        dismantle(chain);
        let nodes = 2 * OPERATORS + 1;
        assert_eq!(tree.nodes().count(), nodes);
        assert_eq!(tree.walk().count(), nodes);
        assert_eq!(tree.root().children().len(), 2);

        // Unpack builds the owned value bottom-up; packing it again gives the same bytes.
        let owned = tree.unpack();
        let again = Tree::pack(&owned);
        dismantle(owned);
        assert!(again == tree);
        let hash = |t: &Tree<Node>| {
            let mut h = DefaultHasher::new();
            t.hash(&mut h);
            t.root().hash(&mut h);
            h.finish()
        };
        assert_eq!(hash(&again), hash(&tree));
        assert!(again.root() == tree.root());
        assert_eq!(tree.root().byte_len() + 1, tree.byte_len());
        assert!(tree.root().to_tree() == tree);

        // Rewrite every leaf; the tree shape (and depth) stays.
        let mut scratch = Rewriter::new();
        let bumped = tree
            .rewrite(&mut scratch, |b, n, _| match n.get() {
                NodeView::Num(x) => Some(b.push(NodeNew::Num(x + 1.0))),
                _ => None,
            })
            .unwrap()
            .unwrap();
        assert_eq!(bumped.nodes().count(), nodes);
        assert!(bumped != tree);
        assert!(tree.rewrite(&mut scratch, |_, _, _| None).unwrap().is_none());

        // The outline is iterative and its indentation is capped.
        let mut out = Count(0);
        write!(out, "{tree:?}").unwrap();
        assert!(out.0 > nodes * 4 && out.0 < nodes * 400, "{} bytes of outline", out.0);
        let mut out = Count(0);
        write!(out, "{:?} {:?}", tree.root(), tree.root().get()).unwrap();
        assert!(out.0 < 200, "the node handle prints shallowly");

        drop((tree, again, bumped));
    });
}

/// `derive(Pack)` nests through `Vec<Self>` by recursion in `pack`, `unpack`, `==` and `Debug` (never in
/// `view` or `skip`). Measured on this type: 1,000 levels need between 1 and 1.5 MiB of stack in an
/// unoptimized build and between 512 and 768 KiB in release, so about 1.5 KiB per level at worst. The test
/// runs on 2 MiB, the default stack of a spawned thread. The real hosts bound nesting at 128 and 384 levels.
#[test]
fn inline_nesting_a_thousand_levels() {
    on_small_stack(2048, || {
        let mut v = Value::Int(7);
        for _ in 0..1000 {
            v = Value::Array(vec![v]);
        }
        let mut vec = VarVec::<Value>::new();
        vec.push(&v);
        vec.push(Value::Null);
        // `skip` (reaching element 1) is O(1): the nested list is framed.
        assert_eq!(vec.get(1), Some(ValueRef::Null));
        let view = vec.get(0).unwrap();
        let mut depth = 0;
        let mut cur = view;
        while let ValueRef::Array(items) = cur {
            depth += 1;
            cur = items.first().unwrap();
        }
        assert_eq!((depth, cur), (1000, ValueRef::Int(7)));
        assert!(Value::shorten(view) == Value::shorten(v.as_view()));
        let back = Value::unpack(view);
        assert!(back == v);
        let mut out = Count(0);
        write!(out, "{view:?}").unwrap();
        assert!(out.0 > 6000);
    });
}

#[test]
fn shared_between_threads() {
    let mut r = Rng::new(3);
    let owned = node(&mut r, 6);
    let tree = Tree::pack(&owned);
    let ops: Vec<Op> = (0..500).map(|_| op(&mut r)).collect();
    let vec: VarVec<Op> = ops.iter().collect();
    let (tree, vec, owned, ops) = (&tree, &vec, &owned, &ops);
    std::thread::scope(|s| {
        for t in 0..8 {
            s.spawn(move || {
                for round in 0..20 {
                    assert!(tree.unpack() == *owned);
                    assert_eq!(tree.walk().count(), owned.count());
                    let copy = tree.clone();
                    assert!(Tree::ptr_eq(&copy, tree));
                    let i = (t * 61 + round * 17) % ops.len();
                    assert_eq!(vec.get(i).map(Op::unpack).as_ref(), ops.get(i));
                    assert_eq!(vec.iter().rev().count(), ops.len());
                }
            });
        }
    });
}

/// A hand-written `Pack` type that is neither `Send` nor `Sync`.
#[derive(Clone, Debug, PartialEq)]
struct Local(Rc<str>);

impl Pack for Local {
    type View<'a> = &'a str;
    fn as_view(&self) -> &str {
        &self.0
    }
    fn pack(v: &str, w: &mut Writer<'_>) {
        <String as Pack>::pack(v, w)
    }
    fn view<'a>(r: &mut Reader<'a>) -> &'a str {
        <String as Pack>::view(r)
    }
    fn unpack(v: &str) -> Self {
        Local(Rc::from(v))
    }
    fn shorten<'s, 'l: 's>(v: &'l str) -> &'s str {
        v
    }
}

#[derive(Debug, PartialEq, TreeNode)]
enum LocalTree {
    Leaf(Local),
    Pair(Box<LocalTree>, Box<LocalTree>),
    List(Vec<LocalTree>),
    Grid(Vec<Vec<LocalTree>>),
}

fn send_sync<T: Send + Sync>() {}
fn copy<T: Copy>() {}

#[test]
fn static_guarantees() {
    // Containers and handles hold only bytes: `Send + Sync` whatever the element type is.
    send_sync::<VarVec<Op>>();
    send_sync::<VarVec<Local>>();
    send_sync::<smcstylus_varenum::Iter<'_, Local>>();
    send_sync::<Tree<Node>>();
    send_sync::<Tree<LocalTree>>();
    send_sync::<NodeRef<'_, LocalTree>>();
    send_sync::<Children<'_, LocalTree>>();
    send_sync::<Rows<'_, LocalTree>>();
    send_sync::<smcstylus_varenum::TreeBuilder<LocalTree>>();
    send_sync::<Rewriter<LocalTree>>();
    // `Items` can borrow a real `&[T]`, so it is `Send + Sync` exactly when `&[T]` is.
    send_sync::<Items<'_, Op>>();
    send_sync::<Items<'_, f64>>();

    copy::<NodeRef<'_, Node>>();
    copy::<Children<'_, Node>>();
    copy::<Rows<'_, Node>>();
    copy::<Items<'_, Op>>();
    copy::<NodeView<'_>>();
    copy::<NodeNew<'_>>();
    copy::<OpRef<'_>>();
    copy::<smcstylus_varenum::NodeId>();

    assert_eq!(size_of::<Tree<Node>>(), 16);
    assert_eq!(size_of::<Option<Tree<Node>>>(), 16);
    assert_eq!(size_of::<smcstylus_varenum::NodeId>(), 16);
    assert_eq!(size_of::<Items<'_, Op>>(), 24);

    // The non-`Send` element type still works end to end.
    let mut v = VarVec::<Local>::new();
    v.push(Local(Rc::from("here")));
    assert_eq!(v.get(0), Some("here"));
    let t = Tree::pack(&LocalTree::Pair(
        Box::new(LocalTree::Leaf(Local(Rc::from("a")))),
        Box::new(LocalTree::Grid(vec![vec![LocalTree::List(vec![])]])),
    ));
    std::thread::scope(|s| {
        s.spawn(|| assert_eq!(t.nodes().count(), 4));
    });
}

#[test]
fn debug_output() {
    let e = Node::bin(1, Node::Num(2.0), Node::Call("f".into(), vec![Node::Unit, Node::Text("t".into())]));
    let tree = Tree::pack(&e);
    let outline = format!("{tree:?}");
    let lines: Vec<&str> = outline.lines().collect();
    assert_eq!(lines.len(), 5, "{outline}");
    assert!(lines[0].starts_with("Bin(1, @"), "{outline}");
    assert_eq!(lines[1], "  Num(2.0)");
    assert!(lines[2].starts_with("  Call(\"f\", [@"), "{outline}");
    assert_eq!(lines[3], "    Unit");
    assert_eq!(lines[4], "    Text(\"t\")");
    assert!(format!("{:?}", tree.root()).starts_with('@'));

    // Past 64 levels the indentation stops growing and the depth is printed as a number.
    let mut deep = Node::Unit;
    for _ in 0..70 {
        deep = Node::Neg(Box::new(deep));
    }
    let outline = format!("{:?}", Tree::pack(&deep));
    let last = outline.lines().last().unwrap();
    assert_eq!(last, format!("{}[depth 70] Unit", " ".repeat(128)));
    let line_64 = outline.lines().nth(64).unwrap();
    assert!(line_64.starts_with(&" ".repeat(128)) && line_64.trim_start().starts_with("Neg("));

    // Views print like the owned type.
    let mut r = Rng::new(11);
    for _ in 0..50 {
        let s = seg(&mut r);
        let v: VarVec<Seg> = [s].into_iter().collect();
        assert_eq!(format!("{v:?}"), format!("{:?}", [s]));
        let o = op(&mut r);
        let v: VarVec<Op> = [&o].into_iter().collect();
        // The view type is `OpRef`, and a `Range` prints as a `Span`; everything else reads the same.
        let (packed, owned) = (format!("{:?}", v.get(0).unwrap()), format!("{o:?}"));
        assert!(packed.starts_with("OpRef {"), "{packed}");
        assert_eq!(packed.matches("Real(").count(), owned.matches("Real(").count());
    }
}
