// smcstylus-varenum – tests of the derive output.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! What the derives generate, shape by shape and attribute by attribute.

use smcstylus_varenum::{Items, NodeId, NodeRef, Pack, Span, Tree, TreeBuilder, TreeNode, VarVec, check};

fn bytes<T: Pack>(v: &T) -> usize {
    VarVec::<T>::from_iter([v]).byte_len()
}

fn round<T: Pack + PartialEq + std::fmt::Debug>(v: T) {
    assert!(check(&v), "{v:?}");
    let vec: VarVec<T> = [&v].into_iter().collect();
    assert_eq!(T::unpack(vec.get(0).unwrap()), v);
}

/// Doc comments are carried over to the generated view.
#[derive(Clone, Debug, PartialEq, Pack)]
pub struct Named {
    /// A documented field.
    pub name: String,
    pub(crate) weight: f32,
    tags: Vec<String>,
    span: std::ops::Range<u32>,
}

#[derive(Clone, Debug, PartialEq, Pack)]
struct Tuple(u8, String, Option<i64>);

#[derive(Clone, Debug, PartialEq, Pack)]
struct Unit;

#[derive(Clone, Debug, PartialEq, Pack)]
enum Plain {
    A,
    B = 7,
    // The tag is the declaration index (2), not the discriminant.
    C = 40,
}

#[derive(Clone, Debug, PartialEq, Pack)]
enum Mixed {
    Unit,
    Tuple(u32, String),
    Named { x: f64, items: Vec<Mixed> },
    Last,
}

#[derive(Clone, Copy, Debug, PartialEq, Pack)]
#[varenum(copy)]
struct Point {
    #[varenum(compact)]
    x: f64,
    #[varenum(compact)]
    y: f32,
    id: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Pack)]
#[varenum(copy)]
enum Fixed {
    A(f32),
    B([u8; 4]),
}

#[derive(Clone, Copy, Debug, PartialEq, Pack)]
#[varenum(copy)]
struct Outer {
    p: Point,
    f: Fixed,
    pair: (bool, u8),
    maybe: Option<Fixed>,
}

#[derive(Clone, Debug, PartialEq, Pack)]
#[varenum(view = Peek)]
struct Renamed {
    text: String,
    #[varenum(compact)]
    scale: f64,
}

mod alias {
    pub use smcstylus_varenum::*;
}

#[derive(Clone, Debug, PartialEq, Pack)]
#[varenum(crate = crate::alias)]
struct ViaAlias(String, std::sync::Arc<[u16]>, Box<str>);

#[test]
fn pack_shapes() {
    round(Named { name: "n".into(), weight: 1.5, tags: vec!["a".into(), String::new()], span: 3..900 });
    round(Tuple(7, "x".into(), Some(-5)));
    round(Tuple(0, String::new(), None));
    round(Plain::A);
    round(Plain::C);
    round(Mixed::Unit);
    round(Mixed::Tuple(70_000, "t".into()));
    round(Mixed::Named { x: -0.0, items: vec![Mixed::Unit, Mixed::Named { x: 1.0, items: vec![] }, Mixed::Last] });
    round(Mixed::Last);
    round(Renamed { text: "r".into(), scale: 2.0 });
    round(ViaAlias("a".into(), vec![1, 2, 300].into(), "b".into()));
    round(Point { x: 2.0, y: 0.5, id: 9 });
    round(Fixed::B([1, 2, 3, 4]));
    round(Outer { p: Point { x: 0.1, y: -1.0, id: 0 }, f: Fixed::A(1.0), pair: (true, 2), maybe: Some(Fixed::B([0; 4])) });

    // A unit struct encodes to nothing: fine as a field, refused as a list element (see the crate docs),
    // and `check` reports it.
    assert_eq!(<Unit as Pack>::SIZE, Some(0));
    assert_eq!(bytes(&Unit), 0);
    assert!(!check(&Unit));
    assert_eq!(bytes(&(Unit, 5u8)), 1);

    // Views keep the shape, the field names and the visibility of the type.
    let n = Named { name: "n".into(), weight: 1.5, tags: vec!["a".into()], span: 3..900 };
    let v: NamedRef<'_> = n.as_view();
    assert_eq!((v.name, v.weight, v.tags.len(), v.span.start, v.span.end), ("n", 1.5, 1, 3, 900));
    let range: std::ops::Range<u32> = v.span.into();
    assert_eq!(range, 3..900);
    assert_eq!(v.span, Span { start: 3, end: 900 });
    let tuple = Tuple(7, "x".into(), None);
    let t: TupleRef<'_> = tuple.as_view();
    assert_eq!((t.0, t.1, t.2), (7, "x", None));
    // A type without fields has a view without a lifetime.
    let p: PlainRef = Plain::B.as_view();
    assert_eq!(p, PlainRef::B);
    assert_eq!(Unit.as_view(), UnitRef);
    match (Mixed::Named { x: 1.0, items: vec![Mixed::Unit] }).as_view() {
        MixedRef::Named { x, items } => {
            assert_eq!(x, 1.0);
            assert_eq!(items.first(), Some(MixedRef::Unit));
            let _: Items<'_, Mixed> = items;
        }
        _ => panic!(),
    }
    let renamed = Renamed { text: "r".into(), scale: 2.0 };
    let peek: Peek<'_> = renamed.as_view();
    assert_eq!((peek.text, peek.scale), ("r", 2.0));
    // A copy type is its own view.
    let pt = Point { x: 2.0, y: 0.5, id: 9 };
    let same: Point = pt.as_view();
    assert_eq!(same, pt);
    assert_eq!(VarVec::<Point>::from_iter([pt]).get(0), Some(pt));
}

#[test]
fn sizes_and_encodings() {
    assert_eq!(<Plain as Pack>::SIZE, Some(1));
    assert_eq!(<Fixed as Pack>::SIZE, Some(5));
    assert_eq!(<Point as Pack>::SIZE, None, "compact fields vary in size");
    assert_eq!(<Mixed as Pack>::SIZE, None);
    assert_eq!(<Tuple as Pack>::SIZE, None);
    // Enum: one tag byte, the variant index in declaration order, then the fields.
    assert_eq!(bytes(&Plain::C), 1);
    assert_eq!(bytes(&Mixed::Last), 1);
    assert_eq!(bytes(&Mixed::Tuple(5, "ab".into())), 1 + 1 + 3);
    // Compact floats under `copy`: 2.0 takes 2 bytes, 0.5 as f32 takes 2, the id 1.
    assert_eq!(bytes(&Point { x: 2.0, y: 0.5, id: 9 }), 2 + 2 + 1);
    assert_eq!(bytes(&Point { x: 0.0, y: 0.0, id: 9 }), 1 + 1 + 1);
    assert_eq!(bytes(&Point { x: 0.1, y: 0.1, id: 9 }), 9 + 5 + 1);
    assert_eq!(bytes(&Renamed { text: String::new(), scale: 1.0 }), 1 + 3);
    // A struct is just its fields.
    assert_eq!(bytes(&Tuple(1, "abc".into(), None)), 1 + 4 + 1);
}

// ---------------------------------------------------------------------------------------------------------
// TreeNode
// ---------------------------------------------------------------------------------------------------------

/// A struct can be a tree node: the struct itself is the leaf shape.
#[derive(Clone, Debug, PartialEq, TreeNode)]
pub struct Dir {
    pub name: String,
    pub size: u64,
    pub entries: Vec<Dir>,
    pub link: Option<Box<Dir>>,
}

#[derive(Clone, Debug, PartialEq, TreeNode)]
#[varenum(view = Seen, new = Make)]
enum Shape {
    Dot,
    Group(Vec<Shape>),
    Scaled(#[varenum(compact)] f32, Box<Self>),
}

/// No data field at all: the builder input has no lifetime.
#[derive(Clone, Debug, PartialEq, TreeNode)]
enum Bare {
    Leaf,
    Pair(Box<Bare>, Box<Bare>),
    Maybe(Option<Box<Bare>>),
}

#[derive(Clone, Debug, PartialEq, TreeNode)]
#[varenum(crate = crate::alias)]
struct Chain(u8, Option<Box<Chain>>);

#[derive(Clone, Debug, PartialEq, TreeNode)]
struct Lone {
    value: i32,
}

#[test]
fn tree_shapes() {
    let dir = Dir {
        name: "root".into(),
        size: 1,
        entries: vec![
            Dir { name: "a".into(), size: 2, entries: vec![], link: None },
            Dir {
                name: "b".into(),
                size: 3,
                entries: vec![],
                link: Some(Box::new(Dir { name: "target".into(), size: 0, entries: vec![], link: None })),
            },
        ],
        link: None,
    };
    let tree = Tree::pack(&dir);
    assert_eq!(tree.unpack(), dir);
    let root: DirRef<'_> = tree.root().get();
    assert_eq!((root.name, root.size, root.entries.len(), root.link), ("root", 1, 2, None));
    let b: DirRef<'_> = root.entries.get(1).unwrap().get();
    let target: NodeRef<'_, Dir> = b.link.unwrap();
    assert_eq!(target.get().name, "target");
    // A struct node has no tag byte: header, name, size, entry count, presence byte.
    assert_eq!(Tree::pack(&Dir { name: String::new(), size: 0, entries: vec![], link: None }).byte_len(), 1 + 1 + 1 + 1 + 1 + 1);
    // The builder input mirrors it.
    // The node type cannot be inferred from the builder input (an associated type), so it is named.
    let mut b = TreeBuilder::<Dir>::new();
    let leaf = b.push(DirNew { name: "leaf", size: 9, entries: &[], link: None });
    let root = b.push(DirNew { name: "top", size: 1, entries: &[leaf], link: None });
    let built = b.finish(root).unwrap();
    assert_eq!(
        built.unpack(),
        Dir { name: "top".into(), size: 1, entries: vec![Dir { name: "leaf".into(), size: 9, entries: vec![], link: None }], link: None }
    );

    // Renamed view and builder input; `Self` spelling; compact field.
    let shape = Shape::Group(vec![Shape::Dot, Shape::Scaled(2.0, Box::new(Shape::Dot))]);
    let tree = Tree::pack(&shape);
    assert_eq!(tree.unpack(), shape);
    let Seen::Group(kids) = tree.root().get() else { panic!() };
    let Seen::Scaled(factor, inner) = kids.get(1).unwrap().get() else { panic!() };
    assert_eq!((factor, inner.get()), (2.0, Seen::Dot));
    let mut b = TreeBuilder::<Shape>::new();
    let dot = b.push(Make::Dot);
    let scaled = b.push(Make::Scaled(2.0, dot));
    let dot2 = b.push(Make::Dot);
    let _: NodeId = scaled;
    // Children named out of stack order are copied into place.
    let root = b.push(Make::Group(&[dot2, scaled]));
    assert!(b.finish(root).unwrap() == tree);

    // No data fields: `BareNew` has no lifetime parameter.
    let bare = Bare::Pair(Box::new(Bare::Maybe(None)), Box::new(Bare::Maybe(Some(Box::new(Bare::Leaf)))));
    let tree = Tree::pack(&bare);
    assert_eq!(tree.unpack(), bare);
    let mut b = TreeBuilder::<Bare>::new();
    let leaf = b.push(BareNew::Leaf);
    let input: BareNew = BareNew::Maybe(Some(leaf));
    let some = b.push(input);
    let none = b.push(BareNew::Maybe(None));
    let root = b.push(BareNew::Pair(none, some));
    assert!(b.finish(root).unwrap() == tree);
    assert_eq!(tree.byte_len(), 3 + 2 + 4 + 4 + 1);

    // A linked list through `Option<Box<Self>>`, with the runtime crate reached through another path.
    let chain = Chain(1, Some(Box::new(Chain(2, Some(Box::new(Chain(3, None)))))));
    let tree = Tree::pack(&chain);
    assert_eq!(tree.unpack(), chain);
    let ChainRef(1, Some(next)) = tree.root().get() else { panic!() };
    assert_eq!(next.get().0, 2);
    assert_eq!(tree.walk().map(|n| n.get().0).collect::<Vec<_>>(), [1, 2, 3]);
    assert_eq!(tree.nodes().map(|n| n.get().0).collect::<Vec<_>>(), [3, 2, 1]);

    // A struct with no child at all is a one-node tree.
    let tree = Tree::pack(&Lone { value: -3 });
    assert_eq!(tree.root().get(), LoneRef { value: -3 });
    assert_eq!(tree.nodes().count(), 1);
    let mut b = TreeBuilder::<Lone>::new();
    let id = b.push(LoneNew { value: 4 });
    assert_eq!(b.finish(id).unwrap().unpack(), Lone { value: 4 });
}
