// smcstylus-varenum – probe crate that uses every public item under strict lints.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Probe crate: the way a host application would use `smcstylus-varenum`, compiled under the hosts' own
//! lint tables (see `Cargo.toml`) plus the module-level denies of craft-libs' `pdf/src/cos/content.rs`.
//!
//! It derives every supported shape, implements `Pack` by hand once, and calls every public item. Nothing
//! here uses `unsafe`, `#[allow]`, `unwrap`, `expect`, `panic!` or slice indexing: if derive output or the
//! API ever needed one of them, this crate would stop compiling under `clippy -D warnings`.

#![forbid(unsafe_code)]
#![deny(warnings)]
#![deny(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unimplemented,
    clippy::todo,
    clippy::unreachable,
    clippy::indexing_slicing
)]

use smcstylus_varenum::{
    BuildError, ChildIter, Children, Chunks, Items, ItemsIter, Iter, NodeId, NodeRef, Pack, Postorder, Preorder, Reader,
    Rewriter, RowIter, Rows, Span, Tree, TreeBuilder, TreeNode, VarVec, Writer, check,
};
use std::sync::Arc;

// ---------------------------------------------------------------------------------------------------------
// The GridCraft shapes
// ---------------------------------------------------------------------------------------------------------

/// A cell position.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(copy)]
pub struct Anchor {
    /// Zero-based row.
    pub row: u32,
    /// Zero-based column.
    pub col: u32,
    /// `$` on the row.
    pub row_abs: bool,
    /// `$` on the column.
    pub col_abs: bool,
}

/// What a reference points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(copy)]
pub enum RefKind {
    /// One cell.
    Cell(Anchor),
    /// A rectangle.
    Range(Anchor, Anchor),
    /// Whole rows.
    Rows(u32, bool, u32, bool),
    /// Whole columns.
    Cols(u32, bool, u32, bool),
}

/// The sheet part of a reference.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Pack)]
pub enum SheetSel {
    /// The formula's own sheet.
    Current,
    /// Another sheet.
    Named(String),
    /// A span of sheets.
    Span(String, String),
}

/// A cell reference.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Pack)]
pub struct Reference {
    /// The sheet.
    pub sheet: SheetSel,
    /// The cells.
    pub kind: RefKind,
}

/// A structured table reference.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(view = StructView)]
pub struct StructRef {
    /// Table name.
    pub table: String,
    /// Item specifiers.
    pub specifiers: Vec<StructItem>,
    /// First column.
    pub col_start: Option<String>,
    /// Last column.
    pub col_end: Option<String>,
}

/// A structured-reference item.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(copy)]
pub enum StructItem {
    /// `#All`
    All,
    /// `#Data`
    Data,
    /// `#Headers`
    Headers,
}

/// A binary operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(copy)]
pub enum BinOp {
    /// `+`
    Add,
    /// `*`
    Mul,
    /// `:`
    Range,
}

/// A unary operator.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(copy)]
pub enum UnOp {
    /// `-`
    Neg,
    /// `%`
    Percent,
    /// A trim mode.
    Trim(u8),
}

/// The formula tree, with the fourteen variants of the original.
#[derive(Clone, Debug, PartialEq, TreeNode)]
pub enum Expr {
    /// A number.
    Number(#[varenum(compact)] f64),
    /// A text literal.
    Text(Arc<str>),
    /// A boolean.
    Bool(bool),
    /// An error literal.
    Error(u8),
    /// An array constant; rows may be ragged.
    Array(Vec<Vec<Expr>>),
    /// A reference.
    Ref(Reference),
    /// A defined name.
    Name(String),
    /// A structured reference.
    Struct(StructRef),
    /// A unary operation.
    Unary(UnOp, Box<Expr>),
    /// A binary operation.
    Binary(BinOp, Box<Expr>, Box<Expr>),
    /// A function call.
    Call(String, Vec<Expr>),
    /// A call of a computed function.
    Invoke(Box<Expr>, Vec<Expr>),
    /// A missing argument.
    Missing,
    /// Parentheses.
    Paren(Box<Expr>),
}

/// A node type with the remaining child shapes, a renamed view and a renamed builder input.
#[derive(Clone, Debug, PartialEq, TreeNode)]
#[varenum(view = OutlineView, new = OutlineNew)]
pub struct Outline {
    /// The title.
    pub title: String,
    /// A weight, stored compactly.
    #[varenum(compact)]
    pub weight: f32,
    /// Sub-items.
    pub items: Vec<Self>,
    /// An optional note.
    pub note: Option<Box<Self>>,
}

mod renamed {
    //! The runtime crate reached through another path, as with a renamed dependency.
    pub use smcstylus_varenum::*;
}

/// A type that names the runtime crate explicitly.
#[derive(Clone, Debug, PartialEq, Pack)]
#[varenum(crate = crate::renamed)]
pub struct Tagged(pub u16, pub Box<[u8]>, pub [f32; 2], pub (i8, char), pub Option<Box<i64>>);

// ---------------------------------------------------------------------------------------------------------
// The PDF shapes
// ---------------------------------------------------------------------------------------------------------

/// A PDF name.
pub type Name = Vec<u8>;

/// An indirect reference.
#[derive(Clone, Copy, Debug, PartialEq, Pack)]
#[varenum(copy)]
pub struct ObjRef {
    /// Object number.
    pub num: u32,
    /// Generation.
    pub generation: u16,
}

/// A PDF string.
#[derive(Clone, Debug, PartialEq, Pack)]
pub struct PdfString {
    /// The bytes.
    pub bytes: Vec<u8>,
    /// Written as hex.
    pub hex: bool,
}

/// A dictionary with private fields: packed by hand as its ordered entries.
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
        <Vec<(Name, Object)> as Pack>::pack(v, w);
    }
    fn view<'a>(r: &mut Reader<'a>) -> Self::View<'a> {
        <Vec<(Name, Object)> as Pack>::view(r)
    }
    fn unpack(v: Self::View<'_>) -> Dict {
        v.to_vec().into_iter().collect()
    }
    fn skip(r: &mut Reader<'_>) {
        <Vec<(Name, Object)> as Pack>::skip(r);
    }
    fn shorten<'s, 'l: 's>(v: Self::View<'l>) -> Self::View<'s> {
        v
    }
}

/// A stream object: packed losslessly, its dictionary and its raw bytes.
#[derive(Clone, Debug, PartialEq, Pack)]
pub struct Stream {
    /// The stream dictionary.
    pub dict: Dict,
    /// The undecoded bytes.
    pub raw: Vec<u8>,
}

/// A PDF object.
#[derive(Clone, Debug, PartialEq, Pack)]
pub enum Object {
    /// `null`
    Null,
    /// A boolean.
    Bool(bool),
    /// An integer.
    Int(i64),
    /// A real.
    Real(f64),
    /// A string.
    String(PdfString),
    /// A name.
    Name(Name),
    /// An array.
    Array(Vec<Object>),
    /// A dictionary.
    Dict(Dict),
    /// A stream.
    Stream(Stream),
    /// An indirect reference.
    Ref(ObjRef),
}

/// A content-stream operator.
#[derive(Clone, Debug, PartialEq, Pack)]
pub struct Op {
    /// The keyword.
    pub op: Vec<u8>,
    /// The operands.
    pub operands: Vec<Object>,
    /// An inline image.
    pub inline: Option<(Dict, Vec<u8>)>,
    /// Where the operator sits in the stream.
    pub span: std::ops::Range<usize>,
}

impl<'a> OpRef<'a> {
    /// True for the keyword `op`.
    pub fn is(&self, op: &str) -> bool {
        self.op.as_bytes() == op.as_bytes()
    }

    /// The last `N` operands as numbers.
    pub fn nums<const N: usize>(&self) -> Option<[f64; N]> {
        let k = self.operands.len().checked_sub(N)?;
        let mut out = [0.0; N];
        for (o, v) in out.iter_mut().zip(self.operands.iter().skip(k)) {
            *o = v.as_f64()?;
        }
        Some(out)
    }

    /// The operand `k` places from the end.
    pub fn back(&self, k: usize) -> Option<ObjectRef<'a>> {
        self.operands.get(self.operands.len().checked_sub(k)?.checked_sub(1)?)
    }

    /// The last operand as a name.
    pub fn last_name(&self) -> Option<&'a [u8]> {
        self.operands.last().and_then(ObjectRef::as_name)
    }
}

impl<'a> ObjectRef<'a> {
    /// The number, when the object is one.
    pub fn as_f64(self) -> Option<f64> {
        match self {
            Self::Int(i) => Some(i as f64),
            Self::Real(r) => Some(r),
            _ => None,
        }
    }

    /// The name bytes, when the object is a name.
    pub fn as_name(self) -> Option<&'a [u8]> {
        match self {
            Self::Name(n) => Some(n.as_bytes()),
            _ => None,
        }
    }
}

/// A PostScript path segment.
#[derive(Clone, Copy, Debug, PartialEq, Pack)]
#[varenum(copy)]
pub enum Seg {
    /// `moveto`
    Move(#[varenum(compact)] f64, #[varenum(compact)] f64),
    /// `lineto`
    Line(#[varenum(compact)] f64, #[varenum(compact)] f64),
    /// `closepath`
    Close,
}

// ---------------------------------------------------------------------------------------------------------
// Every public item, called the way a host would
// ---------------------------------------------------------------------------------------------------------

fn sample_ops() -> Vec<Op> {
    let name = |s: &str| Object::Name(s.as_bytes().to_vec());
    vec![
        Op { op: b"q".to_vec(), operands: vec![], inline: None, span: 0..1 },
        Op {
            op: b"cm".to_vec(),
            operands: [1.0, 0.0, 0.0, 1.0, 72.5, 700.0].iter().map(|v| Object::Real(*v)).collect(),
            inline: None,
            span: 2..30,
        },
        Op { op: b"Tf".to_vec(), operands: vec![name("F1"), Object::Int(12)], inline: None, span: 31..40 },
        Op {
            op: b"TJ".to_vec(),
            operands: vec![Object::Array(vec![
                Object::String(PdfString { bytes: b"Hel".to_vec(), hex: false }),
                Object::Int(-20),
                Object::String(PdfString { bytes: b"lo".to_vec(), hex: true }),
            ])],
            inline: None,
            span: 41..60,
        },
        Op {
            op: b"BI".to_vec(),
            operands: vec![],
            inline: Some(([(b"W".to_vec(), Object::Int(2)), (b"R".to_vec(), Object::Ref(ObjRef { num: 7, generation: 0 }))].into_iter().collect(), vec![0, 255])),
            span: 61..90,
        },
        Op {
            op: b"Do".to_vec(),
            operands: vec![Object::Stream(Stream { dict: Dict::default(), raw: vec![1, 2, 3] }), Object::Null, Object::Bool(true)],
            inline: None,
            span: 91..99,
        },
    ]
}

/// The sequence API: `VarVec`, `Iter`, `Items`, `ItemsIter`, `Span`, `check`.
pub fn sequences() -> Option<()> {
    let owned = sample_ops();
    let mut ops: VarVec<Op> = VarVec::with_capacity_bytes(256);
    ops.reserve_bytes(64);
    ops.try_reserve_bytes(64).ok()?;
    for op in &owned {
        ops.push(op);
    }
    let first = owned.first()?;
    let index = ops.try_push(first).ok()?;
    ops.push_view(first.as_view());
    ops.extend_views(owned.iter().map(Pack::as_view));
    ops.extend(owned.iter());
    let copy = ops.clone();
    ops.extend_from(copy.range(1..3));
    ops.shrink_to_fit();
    let total = ops.len();
    if ops.is_empty() || index != owned.len() || ops.byte_len() == 0 || ops.heap_bytes() < ops.byte_len() {
        return None;
    }

    // A forward scan with keyword match and operand reads.
    let mut translate = (0.0, 0.0);
    let mut fonts = 0usize;
    for op in &ops {
        match op.op.as_bytes() {
            b"cm" => {
                let [.., x, y] = op.nums::<6>()?;
                translate = (x, y);
            }
            b"Tf" => {
                fonts += usize::from(op.back(1).and_then(ObjectRef::as_name) == Some(b"F1".as_slice()));
                let _size = op.back(0).and_then(ObjectRef::as_f64)?;
            }
            _ => {}
        }
        let span: Span<usize> = op.span;
        let range: std::ops::Range<usize> = span.into();
        if range.start > range.end || op.is("nope") {
            return None;
        }
        let _ = op.last_name();
    }
    if translate != (72.5, 700.0) || fonts == 0 {
        return None;
    }

    // Positional access, sub-ranges, both directions, look-ahead through a clone.
    let tj = ops.get(3)?;
    let ObjectRef::Array(parts) = tj.operands.first()? else { return None };
    let mut text = Vec::new();
    let mut parts_iter: ItemsIter<'_, Object> = parts.iter();
    let ahead = parts_iter.clone().nth(1)?;
    for part in parts_iter.by_ref() {
        if let ObjectRef::String(s) = part {
            text.extend_from_slice(&s.bytes);
        }
    }
    if text != b"Hello" || ahead != ObjectRef::Int(-20) || parts.len() != 3 || parts.is_empty() {
        return None;
    }
    let _ = (parts.get(2)?, parts.last()?, parts.to_vec(), Items::<Object>::default().first());
    let mut it: Iter<'_, Op> = ops.range(1..total);
    let (second, last) = (it.next()?, it.next_back()?);
    let _ = (it.nth(1), it.nth_back(1), it.len());
    if !second.is("cm") || ops.first()?.op.len() != 1 || ops.last()? != last {
        return None;
    }
    let inline = ops.get(4)?.inline?;
    let (dict, data): (Items<'_, (Name, Object)>, Items<'_, u8>) = inline;
    if dict.len() != 2 || data.as_bytes() != [0, 255] || data.first() != Some(0) {
        return None;
    }
    if ops.iter().rev().count() != total || ops.to_vec().len() != total {
        return None;
    }

    // The rare edits.
    let mut edited = Op::unpack(ops.get(2)?);
    edited.operands.push(Object::Null);
    let before = ops.byte_len();
    if !ops.set(2, &edited) || ops.set(usize::MAX, &edited) || ops.byte_len() != before + 1 {
        return None;
    }
    ops.retain(|op| !op.is("q"));
    let mark = ops.len();
    ops.push(first);
    ops.truncate(mark);
    if !ops.pop() || ops.len() + 1 != mark {
        return None;
    }
    let same: VarVec<Op> = ops.iter().map(Op::unpack).collect();
    if same != ops || !check(first) || !check(&Dict::default()) || !check(&edited) {
        return None;
    }
    ops.clear();

    // Copy types and small shapes.
    let mut path = VarVec::<Seg>::new();
    path.extend([Seg::Move(0.0, 0.0), Seg::Line(10.0, 0.5), Seg::Close]);
    let closed = matches!(path.last()?, Seg::Close);
    let tagged = Tagged(7, Box::from([1u8, 2]), [0.5, 1.0], (-1, 'x'), Some(Box::new(9)));
    let view: TaggedRef<'_> = tagged.as_view();
    // Compact coordinates: 0.0 takes one byte; 10.0 and 0.5 take three (a length byte and two significant ones).
    (closed && path.byte_len() == 3 + 7 + 1 && view.3 == (-1, 'x') && check(&tagged)).then_some(())
}

fn sample_expr() -> Expr {
    let cell = |row: u32| {
        Expr::Ref(Reference {
            sheet: SheetSel::Named("Data".to_string()),
            kind: RefKind::Cell(Anchor { row, col: 0, row_abs: false, col_abs: true }),
        })
    };
    Expr::Binary(
        BinOp::Add,
        Box::new(Expr::Call(
            "IF".to_string(),
            vec![
                Expr::Paren(Box::new(Expr::Unary(UnOp::Neg, Box::new(cell(3))))),
                Expr::Text(Arc::from("yes")),
                Expr::Missing,
                Expr::Array(vec![vec![Expr::Number(1.0), Expr::Bool(true)], vec![Expr::Error(2)]]),
            ],
        )),
        Box::new(Expr::Invoke(
            Box::new(Expr::Name("f".to_string())),
            vec![Expr::Struct(StructRef {
                table: "T".to_string(),
                specifiers: vec![StructItem::All, StructItem::Headers],
                col_start: Some("a".to_string()),
                col_end: None,
            })],
        )),
    )
}

/// An evaluation-shaped recursive read: the count of nodes, through views only.
fn count(e: NodeRef<'_, Expr>) -> usize {
    1 + match e.get() {
        ExprRef::Unary(_, x) | ExprRef::Paren(x) => count(x),
        ExprRef::Binary(_, a, b) => count(a) + count(b),
        ExprRef::Call(_, args) => args.iter().map(count).sum(),
        ExprRef::Invoke(callee, args) => count(callee) + args.iter().map(count).sum::<usize>(),
        ExprRef::Array(rows) => rows.iter().flatten().map(count).sum(),
        _ => 0,
    }
}

/// The tree API: `Tree`, `NodeRef`, `Children`, `Rows`, the walks, `TreeBuilder`, `Rewriter`.
pub fn trees() -> Result<Option<()>, BuildError> {
    let owned = sample_expr();
    let tree = Tree::pack(&owned);
    let root = tree.root();
    let pre: Preorder<'_, Expr> = tree.walk();
    let post: Postorder<'_, Expr> = tree.nodes();
    let nodes = count(root);
    if tree.unpack() != owned || pre.count() != nodes || post.count() != nodes || tree.byte_len() < root.byte_len() {
        return Ok(None);
    }
    let ExprRef::Binary(BinOp::Add, call, invoke) = root.get() else { return Ok(None) };
    let ExprRef::Call("IF", args) = call.get() else { return Ok(None) };
    let args: Children<'_, Expr> = args;
    let Some([cond, yes, missing, array]) = args.as_array() else { return Ok(None) };
    let (Some((head, tail)), Some((last, front))) = (args.split_first(), args.split_last()) else { return Ok(None) };
    let chunks: Chunks<'_, Expr> = args.chunks(3);
    let mut kids: ChildIter<'_, Expr> = args.iter();
    let ok = head == cond
        && last == array
        && tail.len() == 3
        && front.len() == 3
        && chunks.len() == 2
        && args.slice(1..3).first() == Some(yes)
        && args.get(2) == Some(missing)
        && args.last() == Some(array)
        && !args.is_empty()
        && kids.next_back() == Some(array)
        && kids.len() == 3
        && missing.get() == ExprRef::Missing
        && root.children().len() == 2;
    let ExprRef::Array(rows) = array.get() else { return Ok(None) };
    let rows: Rows<'_, Expr> = rows;
    let mut row_iter: RowIter<'_, Expr> = rows.iter();
    let widths = (row_iter.next().map(|r| r.len()), row_iter.next().map(|r| r.len()), row_iter.next().is_none());
    if !ok || rows.len() != 2 || rows.is_empty() || widths != (Some(2), Some(1), true) {
        return Ok(None);
    }
    // A sheet-qualified reference read without copying its name.
    let ExprRef::Paren(inner) = cond.get() else { return Ok(None) };
    let ExprRef::Unary(UnOp::Neg, cell) = inner.get() else { return Ok(None) };
    let ExprRef::Ref(ReferenceRef { sheet: SheetSelRef::Named("Data"), kind: RefKind::Cell(anchor) }) = cell.get() else {
        return Ok(None);
    };
    let ExprRef::Invoke(_, struct_args) = invoke.get() else { return Ok(None) };
    let Some(ExprRef::Struct(StructView { table: "T", specifiers, col_start: Some("a"), col_end: None })) =
        struct_args.first().map(NodeRef::get)
    else {
        return Ok(None);
    };
    if anchor.row != 3 || specifiers.last() != Some(StructItem::Headers) {
        return Ok(None);
    }

    // A subtree as its own tree (the LAMBDA body), equality by bytes, pointer equality for clones.
    let body = call.to_tree();
    let shared = tree.clone();
    if body.root() != call || body.unpack() != call.unpack() || !Tree::ptr_eq(&tree, &shared) || body == tree {
        return Ok(None);
    }
    if call.walk().count() != call.nodes().count() {
        return Ok(None);
    }

    // The rewrite of a structural edit: scan first, then rebuild; a changed leaf is written from the view.
    let mut scratch = Rewriter::<Expr>::new();
    let moved = |kind: RefKind| match kind {
        RefKind::Cell(a) => RefKind::Cell(Anchor { row: a.row + 1, ..a }),
        other => other,
    };
    let affected = tree.nodes().any(|n| matches!(n.get(), ExprRef::Ref(r) if moved(r.kind) != r.kind));
    let rebuilt = tree.rewrite(&mut scratch, |b, n, _kids| match n.get() {
        ExprRef::Ref(r) => Some(b.push(ExprNew::Ref(ReferenceRef { sheet: r.sheet, kind: moved(r.kind) }))),
        _ => None,
    })?;
    let unchanged = tree.rewrite(&mut scratch, |_, _, _| None)?;
    let wrapped = tree.rewrite(&mut Rewriter::default(), |b, n, kids| match n.get() {
        ExprRef::Missing => {
            let kept = b.keep(n, kids);
            Some(b.push(ExprNew::Paren(kept)))
        }
        _ => None,
    })?;
    let (Some(rebuilt), None, Some(wrapped)) = (rebuilt, unchanged, wrapped) else { return Ok(None) };
    if !affected || rebuilt == tree || wrapped.nodes().count() != nodes + 1 {
        return Ok(None);
    }

    // A parser-shaped bottom-up build, reading back and merging finished nodes.
    let mut b = TreeBuilder::<Expr>::with_capacity_bytes(64);
    let lhs = b.push(ExprNew::Number(2.0));
    let a = b.push(ExprNew::Number(1.0));
    let c = b.push(ExprNew::Number(5.0));
    let (Some(ExprRef::Number(lo)), Some(ExprRef::Number(hi))) = (b.node(a).map(NodeRef::get), b.node(c).map(NodeRef::get)) else {
        return Ok(None);
    };
    b.truncate(a);
    let merged: NodeId = b.push(ExprNew::Number(lo + hi));
    let sum = b.push(ExprNew::Binary(BinOp::Mul, lhs, merged));
    let read_back = b.node(sum).and_then(|n| b.id_of(n));
    let graft = b.push_tree(call);
    let own = b.push_owned(&Expr::Bool(false));
    let rows = [vec![graft, own]];
    let table = b.push(ExprNew::Array(&rows));
    let call_id = b.push(ExprNew::Call("MAX", &[sum, table]));
    let invoke_id = b.push(ExprNew::Invoke(call_id, &[]));
    let used = b.byte_len();
    let built = b.finish(invoke_id)?;
    if read_back != Some(sum) || used == 0 || b.byte_len() != 0 || built.nodes().count() != call.nodes().count() + 7 {
        return Ok(None);
    }
    // Errors are values: a stale id is reported by `finish`, and `clear` resets it.
    let stale = b.push(ExprNew::Paren(sum));
    let failed = b.finish(stale);
    b.push(ExprNew::Missing);
    b.clear();
    if failed.err() != Some(BuildError::InvalidId) {
        return Ok(None);
    }

    // A struct node type with a renamed view and builder input.
    let outline = Outline {
        title: "top".to_string(),
        weight: 1.5,
        items: vec![Outline { title: "sub".to_string(), weight: 0.0, items: vec![], note: None }],
        note: Some(Box::new(Outline { title: "note".to_string(), weight: 2.0, items: vec![], note: None })),
    };
    let packed = Tree::pack(&outline);
    let view: OutlineView<'_> = packed.root().get();
    let mut ob = TreeBuilder::<Outline>::default();
    let sub = ob.push(OutlineNew { title: "sub", weight: 0.0, items: &[], note: None });
    let note = ob.push(OutlineNew { title: "note", weight: 2.0, items: &[], note: None });
    let top = ob.push(OutlineNew { title: view.title, weight: view.weight, items: &[sub], note: Some(note) });
    let same = ob.finish(top)? == packed;
    Ok((same && view.items.len() == 1 && view.note.map(|n| n.get().title) == Some("note") && packed.unpack() == outline)
        .then_some(()))
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_host_code_works() {
        assert_eq!(super::sequences(), Some(()));
        assert_eq!(super::trees(), Ok(Some(())));
    }
}
