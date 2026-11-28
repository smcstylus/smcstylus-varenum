// smcstylus-varenum – types and generator shared by the integration tests.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Shared by the integration suites: a small deterministic generator and the element / node types under
//! test (shaped like the real cases: PostScript `Seg`, an Affinity-like `Value`, the PDF `Op`, a tree with
//! every child-field shape).
#![allow(dead_code)]

use smcstylus_varenum::{Items, Pack, Reader, TreeNode, Writer};

/// xorshift64*: deterministic, no dependency.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    /// A number in `0..n` (`n > 0`).
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    pub fn chance(&mut self, percent: usize) -> bool {
        self.below(100) < percent
    }
    /// A finite float with a varied bit pattern (small integers, fractions, large magnitudes).
    pub fn float(&mut self) -> f64 {
        match self.below(4) {
            0 => self.below(200) as f64 - 100.0,
            1 => (self.below(2000) as f64 - 1000.0) / 8.0,
            2 => (self.next() as i64 as f64) / 3.0,
            _ => 0.0,
        }
    }
    pub fn string(&mut self, max: usize) -> String {
        const ALPHABET: [&str; 8] = ["a", "B", "z", " ", "é", "ș", "漢", "🙂"];
        let n = self.below(max + 1);
        (0..n).map(|_| ALPHABET[self.below(ALPHABET.len())]).collect()
    }
    pub fn bytes(&mut self, max: usize) -> Vec<u8> {
        let n = self.below(max + 1);
        (0..n).map(|_| self.next() as u8).collect()
    }
}

// ---------------------------------------------------------------------------------------------------------
// Element types
// ---------------------------------------------------------------------------------------------------------

/// The PostScript path segment (`ps/src/read/gstate.rs`): its own view.
#[derive(Clone, Copy, Debug, PartialEq, Pack)]
#[varenum(copy)]
pub enum Seg {
    Move(f64, f64),
    Line(f64, f64),
    Curve(f64, f64, f64, f64, f64, f64),
    Close,
}

pub fn seg(r: &mut Rng) -> Seg {
    match r.below(4) {
        0 => Seg::Move(r.float(), r.float()),
        1 => Seg::Line(r.float(), r.float()),
        2 => Seg::Curve(r.float(), r.float(), r.float(), r.float(), r.float(), r.float()),
        _ => Seg::Close,
    }
}

/// A fixed-size element: `SIZE` is known, so a `VarVec` of it keeps no checkpoints.
#[derive(Clone, Copy, Debug, PartialEq, Pack)]
#[varenum(copy)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
    pub on: bool,
}

pub fn pt(r: &mut Rng) -> Pt {
    Pt { x: r.float() as f32, y: r.float() as f32, on: r.chance(50) }
}

/// An Affinity-like object-stream value: strings, number arrays and nested lists inline.
#[derive(Clone, Debug, PartialEq, Pack)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    UInt(u64),
    Float(f64),
    Str(String),
    Bytes(Vec<u8>),
    Floats(Vec<f64>),
    Ints(Vec<i32>),
    Array(Vec<Value>),
    Tagged { tag: u32, fields: Vec<(u32, Value)> },
    Pair(Box<(u16, char)>, Option<String>),
}

pub fn value(r: &mut Rng) -> Value {
    value_at(r, 3)
}

fn value_at(r: &mut Rng, depth: usize) -> Value {
    let top = if depth == 0 { 9 } else { 12 };
    match r.below(top) {
        0 => Value::Null,
        1 => Value::Bool(r.chance(50)),
        2 => Value::Int(r.next() as i64 >> r.below(64)),
        3 => Value::UInt(r.next() >> r.below(64)),
        4 => Value::Float(r.float()),
        5 => Value::Str(r.string(40)),
        6 => {
            let max = if r.chance(10) { 300 } else { 12 };
            Value::Bytes(r.bytes(max))
        }
        7 => Value::Floats((0..r.below(6)).map(|_| r.float()).collect()),
        8 => {
            let max = if r.chance(10) { 200 } else { 6 };
            Value::Ints((0..r.below(max)).map(|_| r.next() as i32 >> r.below(32)).collect())
        }
        9 => Value::Array((0..r.below(5)).map(|_| value_at(r, depth - 1)).collect()),
        10 => Value::Tagged {
            tag: r.next() as u32,
            fields: (0..r.below(4)).map(|_| (r.below(1000) as u32, value_at(r, depth - 1))).collect(),
        },
        _ => Value::Pair(
            Box::new((r.next() as u16, char::from_u32(r.below(0x2000) as u32).unwrap_or('x'))),
            r.chance(50).then(|| r.string(5)),
        ),
    }
}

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

/// A dictionary with private fields: packed by hand as its ordered entries, as a host would do it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Dict {
    entries: Vec<(Name, Object)>,
}

impl FromIterator<(Name, Object)> for Dict {
    fn from_iter<I: IntoIterator<Item = (Name, Object)>>(iter: I) -> Self {
        Dict { entries: iter.into_iter().collect() }
    }
}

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

/// The PDF content-stream operator (`cos/content.rs`), derived as it stands.
#[derive(Clone, Debug, PartialEq, Pack)]
pub struct Op {
    pub op: Vec<u8>,
    pub operands: Vec<Object>,
    pub inline: Option<(Dict, Vec<u8>)>,
    pub span: std::ops::Range<usize>,
}

pub fn dict(r: &mut Rng, depth: usize) -> Dict {
    (0..r.below(3)).map(|_| (r.bytes(6), object(r, depth))).collect()
}

pub fn object(r: &mut Rng, depth: usize) -> Object {
    let top = if depth == 0 { 7 } else { 10 };
    match r.below(top) {
        0 => Object::Null,
        1 => Object::Bool(r.chance(50)),
        2 => Object::Int(r.below(2000) as i64 - 1000),
        3 => Object::Real(r.float()),
        4 => Object::String(PdfString { bytes: r.bytes(20), hex: r.chance(30) }),
        5 => Object::Name(r.bytes(8)),
        6 => Object::Ref(ObjRef { num: r.below(5000) as u32, generation: r.below(3) as u16 }),
        7 => Object::Array((0..r.below(5)).map(|_| object(r, depth - 1)).collect()),
        8 => Object::Dict(dict(r, depth - 1)),
        _ => Object::Stream(Stream { dict: dict(r, depth - 1), raw: r.bytes(30) }),
    }
}

pub fn op(r: &mut Rng) -> Op {
    let start = r.below(1 << 20);
    Op {
        op: r.bytes(3),
        operands: (0..r.below(7)).map(|_| object(r, 2)).collect(),
        inline: r.chance(5).then(|| (dict(r, 1), r.bytes(200))),
        span: start..start + r.below(60),
    }
}

// ---------------------------------------------------------------------------------------------------------
// Tree node type: every child-field shape
// ---------------------------------------------------------------------------------------------------------

// The default view name, `NodeRef`, would read like the library's handle type: rename it.
#[derive(Clone, Debug, PartialEq, TreeNode)]
#[varenum(view = NodeView)]
pub enum Node {
    Num(#[varenum(compact)] f64),
    Text(String),
    Unit,
    Neg(Box<Node>),
    Bin(u8, Box<Node>, Box<Node>),
    Call(String, Vec<Node>),
    Table(Vec<Vec<Node>>),
    Maybe(Option<Box<Node>>, u32),
    Mixed { head: Box<Node>, name: String, args: Vec<Node>, tail: Option<Box<Self>> },
    Two(Vec<Node>, Vec<Self>),
}

impl Node {
    pub fn num(v: f64) -> Node {
        Node::Num(v)
    }
    pub fn bin(op: u8, a: Node, b: Node) -> Node {
        Node::Bin(op, Box::new(a), Box::new(b))
    }

    /// Direct children, in order.
    pub fn kids(&self) -> Vec<&Node> {
        match self {
            Node::Num(_) | Node::Text(_) | Node::Unit => Vec::new(),
            Node::Neg(a) => vec![a],
            Node::Bin(_, a, b) => vec![a, b],
            Node::Call(_, args) => args.iter().collect(),
            Node::Table(rows) => rows.iter().flatten().collect(),
            Node::Maybe(a, _) => a.iter().map(|b| &**b).collect(),
            Node::Mixed { head, args, tail, .. } => {
                std::iter::once(&**head).chain(args).chain(tail.iter().map(|b| &**b)).collect()
            }
            Node::Two(a, b) => a.iter().chain(b).collect(),
        }
    }

    /// Parents before children, left to right (recursive: test trees are shallow).
    pub fn preorder<'a>(&'a self, out: &mut Vec<&'a Node>) {
        out.push(self);
        for k in self.kids() {
            k.preorder(out);
        }
    }

    /// Children before parents, left to right.
    pub fn postorder<'a>(&'a self, out: &mut Vec<&'a Node>) {
        for k in self.kids() {
            k.postorder(out);
        }
        out.push(self);
    }

    /// Bottom-up rewrite, children left to right before their parent: the oracle of `Tree::rewrite`.
    pub fn map(self, f: &mut dyn FnMut(Node) -> Node) -> Node {
        let mut go = |n: Node| n.map(f);
        let mapped = match self {
            Node::Neg(a) => Node::Neg(Box::new(go(*a))),
            Node::Bin(op, a, b) => {
                let a = go(*a);
                let b = go(*b);
                Node::Bin(op, Box::new(a), Box::new(b))
            }
            Node::Call(name, args) => Node::Call(name, args.into_iter().map(&mut go).collect()),
            Node::Table(rows) => Node::Table(rows.into_iter().map(|r| r.into_iter().map(&mut go).collect()).collect()),
            Node::Maybe(a, x) => Node::Maybe(a.map(|b| Box::new(go(*b))), x),
            Node::Mixed { head, name, args, tail } => {
                let head = Box::new(go(*head));
                let args = args.into_iter().map(&mut go).collect();
                let tail = tail.map(|b| Box::new(go(*b)));
                Node::Mixed { head, name, args, tail }
            }
            Node::Two(a, b) => {
                let a = a.into_iter().map(&mut go).collect();
                let b = b.into_iter().map(&mut go).collect();
                Node::Two(a, b)
            }
            leaf => leaf,
        };
        f(mapped)
    }

    pub fn count(&self) -> usize {
        1 + self.kids().iter().map(|k| k.count()).sum::<usize>()
    }
}

/// A random tree of at most `depth` levels below this node.
pub fn node(r: &mut Rng, depth: usize) -> Node {
    if depth == 0 {
        return match r.below(3) {
            0 => Node::Num(r.float()),
            1 => {
                let max = if r.chance(5) { 300 } else { 6 };
                Node::Text(r.string(max))
            }
            _ => Node::Unit,
        };
    }
    let d = depth - 1;
    let list = |r: &mut Rng, max: usize| -> Vec<Node> { (0..r.below(max + 1))
            .map(|_| {
                let depth = r.below(d + 1);
                node(r, depth)
            })
            .collect()
    };
    match r.below(10) {
        0 => Node::Num(r.float()),
        1 => Node::Text(r.string(8)),
        2 => Node::Neg(Box::new(node(r, d))),
        3 | 4 => Node::Bin(r.below(250) as u8, Box::new(node(r, d)), Box::new(node(r, d))),
        5 => Node::Call(r.string(5), list(r, 4)),
        6 => Node::Table((0..r.below(4)).map(|_| list(r, 3)).collect()),
        7 => Node::Maybe(r.chance(60).then(|| Box::new(node(r, d))), r.next() as u32),
        8 => Node::Mixed {
            head: Box::new(node(r, d)),
            name: r.string(4),
            args: list(r, 3),
            tail: r.chance(50).then(|| Box::new(node(r, d))),
        },
        _ => Node::Two(list(r, 3), list(r, 3)),
    }
}

/// A left-deep chain of `n` operators, built and (see [`dismantle`]) dropped without recursion.
pub fn left_chain(n: usize) -> Node {
    let mut acc = Node::Num(0.0);
    for i in 0..n {
        acc = Node::bin((i % 7) as u8, acc, Node::Num(i as f64));
    }
    acc
}

/// Drops a left-deep chain iteratively (the derived drop glue recurses once per level).
pub fn dismantle(mut n: Node) {
    while let Node::Bin(_, left, _right) = n {
        n = *left;
    }
}
