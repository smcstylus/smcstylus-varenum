// smcstylus-varenum – Tree, an immutable packed recursive tree.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! [`Tree`]: an immutable recursive tree packed into one `Arc<[u8]>`, and the handles that read it.
//!
//! Layout (private): the nodes in post-order, root last, then a trailer holding the root node's byte length.
//! A node is `[header][link 0]..[link n-1][tag][data]`; a link is the distance back to a child's first byte.

use crate::builder::{BuildError, NodeId, Rewriter, TreeBuilder};
use crate::glue::{Built, Cursor};
use crate::pack::Reader;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::iter::FusedIterator;
use core::marker::PhantomData;
use core::ops::{Bound, RangeBounds};
use std::sync::Arc;

/// A recursive type whose values can be stored as a packed tree. Implemented only by `#[derive(TreeNode)]`.
///
#[cfg_attr(feature = "derive", doc = "```")]
#[cfg_attr(not(feature = "derive"), doc = "```ignore")]
/// use smcstylus_varenum::{Tree, TreeNode};
///
/// #[derive(Debug, PartialEq, TreeNode)]
/// enum Expr {
///     Num(f64),
///     Add(Box<Expr>, Box<Expr>),
///     Call(String, Vec<Expr>),
/// }
///
/// let e = Expr::Add(Box::new(Expr::Num(1.0)), Box::new(Expr::Call("SUM".into(), vec![Expr::Num(2.0)])));
/// let tree = Tree::pack(&e);
/// match tree.root().get() {
///     ExprRef::Add(a, b) => {
///         assert_eq!(a.get(), ExprRef::Num(1.0));
///         let ExprRef::Call(name, args) = b.get() else { panic!() };
///         assert_eq!((name, args.len()), ("SUM", 1));
///     }
///     _ => panic!(),
/// }
/// assert_eq!(tree.unpack(), e);
/// ```
#[diagnostic::on_unimplemented(message = "`{Self}` is not a packed tree node", note = "add #[derive(TreeNode)]")]
pub trait TreeNode: Sized + 'static {
    /// Shallow view of one node: data by value / `&str` / `Items`, children as `NodeRef` / `Children` / `Rows`.
    type View<'a>: Copy + fmt::Debug + PartialEq;
    /// Builder input for one node: the same data views, children as `NodeId` / `&[NodeId]`.
    type New<'a>: Copy;

    /// Decodes one node. Not part of the API.
    #[doc(hidden)]
    fn __view<'a>(c: Cursor<'a, Self>) -> Self::View<'a>;
    /// The view of the fallback leaf (what an undecodable node reads as). Not part of the API.
    #[doc(hidden)]
    fn __leaf_view<'a>() -> Self::View<'a>;
    /// The owned fallback leaf. Not part of the API.
    #[doc(hidden)]
    fn __leaf() -> Self;
    /// Advances past a node's tag and data. Not part of the API.
    #[doc(hidden)]
    fn __skip(r: &mut Reader<'_>);
    /// Owned node from its packed form and its already built children. Not part of the API.
    #[doc(hidden)]
    fn __build(c: &mut Cursor<'_, Self>, kids: &mut Built<'_, Self>) -> Self;
    /// Names the children of a builder input, in order. Not part of the API.
    #[doc(hidden)]
    fn __new_kids(node: Self::New<'_>, kids: &mut crate::glue::KidIds<'_>);
    /// Writes the tag and data of a builder input. Not part of the API.
    #[doc(hidden)]
    fn __new_data(node: Self::New<'_>, w: &mut crate::Writer<'_>);
    /// Lists the children of an owned node, in order. Not part of the API.
    #[doc(hidden)]
    fn __own_kids<'v>(&'v self, kids: &mut Vec<&'v Self>);
    /// Writes the tag and data of an owned node. Not part of the API.
    #[doc(hidden)]
    fn __own_data(&self, w: &mut crate::Writer<'_>);
}

/// Position of a node that does not exist (reached only through corrupted bytes). It reads as the fallback leaf.
pub(crate) const BAD: usize = usize::MAX;

// ---------------------------------------------------------------------------------------------------------
// Node format helpers (not generic over the node type)
// ---------------------------------------------------------------------------------------------------------

/// A decoded node header: the link table and a reader placed on the tag.
pub(crate) struct Head<'a> {
    /// Offset of the first link byte in the buffer.
    pub(crate) at: usize,
    /// Number of whole links in the table.
    pub(crate) n: usize,
    /// Link width code: links are `1 << wcode` bytes.
    pub(crate) wcode: usize,
    /// Reader at the tag (enums) or the data (structs).
    pub(crate) r: Reader<'a>,
}

#[inline]
pub(crate) fn width(wcode: usize) -> usize {
    1usize.wrapping_shl((wcode & 3) as u32)
}

/// Decodes the header of the node at `pos`. Total: past the end it gives a leaf with no data.
#[inline]
pub(crate) fn head(buf: &[u8], pos: usize) -> Head<'_> {
    let node = buf.get(pos..).unwrap_or(&[]);
    // One header byte covers up to 31 children: decode it without the general varint.
    if let Some((&h, rest)) = node.split_first() {
        if h < 0x80 {
            let wcode = usize::from(h & 3);
            let n = usize::from(h >> 2);
            if let Some((_, data)) = rest.split_at_checked(n.wrapping_shl(wcode as u32)) {
                return Head { at: pos.wrapping_add(1), n, wcode, r: Reader::new(data) };
            }
        }
    }
    head_slow(node, pos)
}

#[inline(never)]
fn head_slow(node: &[u8], pos: usize) -> Head<'_> {
    let mut r = Reader::new(node);
    let before = r.remaining();
    let h = r.varint_usize();
    let wcode = h & 3;
    let w = width(wcode);
    let hdr = before.wrapping_sub(r.remaining());
    let table = r.bytes((h >> 2).saturating_mul(w));
    Head { at: pos.saturating_add(hdr), n: table.len() >> wcode, wcode, r }
}

/// Reads link `i` of a table at `at`: the child's position, or [`BAD`] for a link that is not a valid
/// backward distance (I2).
#[inline]
pub(crate) fn child_at(buf: &[u8], pos: usize, at: usize, wcode: usize, i: usize) -> usize {
    let from = at.saturating_add(i.saturating_mul(width(wcode)));
    let Some(bytes) = buf.get(from..) else { return BAD };
    let link = match (wcode, bytes) {
        (0, [a, ..]) => usize::from(*a),
        (1, [a, b, ..]) => usize::from(u16::from_le_bytes([*a, *b])),
        (2, [a, b, c, d, ..]) => u32::from_le_bytes([*a, *b, *c, *d]) as usize,
        (3, [a, b, c, d, e, f, g, h, ..]) => {
            usize::try_from(u64::from_le_bytes([*a, *b, *c, *d, *e, *f, *g, *h])).unwrap_or(BAD)
        }
        _ => return BAD,
    };
    if link >= 1 && link <= pos { pos.wrapping_sub(link) } else { BAD }
}

/// First byte of the subtree of the node at `pos`: follow first links (the leftmost path).
/// Terminates because every valid link goes strictly backwards.
pub(crate) fn subtree_start(buf: &[u8], pos: usize) -> usize {
    let mut p = pos;
    loop {
        let h = head(buf, p);
        if h.n == 0 {
            return p;
        }
        let c = child_at(buf, p, h.at, h.wcode, 0);
        if c == BAD {
            return p;
        }
        p = c;
    }
}

/// One past the last byte of the node at `pos`.
#[inline]
pub(crate) fn node_end<T: TreeNode>(buf: &[u8], pos: usize) -> usize {
    let mut h = head(buf, pos);
    T::__skip(&mut h.r);
    buf.len().saturating_sub(h.r.remaining())
}

/// The byte range of the subtree of the node at `pos` (empty for a node that does not exist).
pub(crate) fn subtree_range<T: TreeNode>(buf: &[u8], pos: usize) -> (usize, usize) {
    if pos >= buf.len() {
        return (buf.len(), buf.len());
    }
    (subtree_start(buf, pos), node_end::<T>(buf, pos))
}

/// Smallest link width code that holds `max_link`.
#[inline]
pub(crate) fn wcode_for(max_link: usize) -> usize {
    if max_link <= 0xFF {
        0
    } else if max_link <= 0xFFFF {
        1
    } else if max_link as u64 <= 0xFFFF_FFFF {
        2
    } else {
        3
    }
}

/// Appends a node header and its link table. `kids` are the children's positions, `pos` the node's own.
pub(crate) fn put_head(buf: &mut Vec<u8>, pos: usize, kids: &[usize]) {
    let n = kids.len();
    // The first child is the farthest: children are stored in order before their parent.
    let far = kids.iter().map(|&k| pos.saturating_sub(k)).max().unwrap_or(0);
    let wcode = wcode_for(far);
    let mut w = crate::Writer::new(buf);
    w.varint(((n as u64) << 2) | wcode as u64);
    let width = width(wcode);
    for &k in kids {
        let link = (pos.saturating_sub(k) as u64).to_le_bytes();
        w.bytes(link.get(..width).unwrap_or(&link));
    }
}

/// `len` as a varint whose bytes are stored in reverse, so it can be read backwards from the end.
pub(crate) fn trailer(len: usize) -> ([u8; 10], usize) {
    let mut out = [0u8; 10];
    let n = crate::pack::varint_len(len as u64);
    let mut v = len as u64;
    // Low group last: fill from index n-1 down to 0.
    for (k, slot) in out.iter_mut().take(n).rev().enumerate() {
        let last = k.saturating_add(1) == n;
        *slot = if last { v as u8 } else { (v as u8) | 0x80 };
        v >>= 7;
    }
    (out, n)
}

/// Appends the trailer of a root node that is `len` bytes long.
pub(crate) fn put_trailer(buf: &mut Vec<u8>, len: usize) {
    let (t, n) = trailer(len);
    buf.extend_from_slice(t.get(..n).unwrap_or(&[]));
}

/// Splits a tree buffer into its node bytes and the root's position.
#[inline]
fn split(buf: &[u8]) -> (&[u8], usize) {
    let mut end = buf.len();
    let mut len = 0u64;
    let mut shift = 0u32;
    while let Some(i) = end.checked_sub(1) {
        let b = buf.get(i).copied().unwrap_or(0);
        end = i;
        len |= u64::from(b & 0x7F).checked_shl(shift).unwrap_or(0);
        if b < 0x80 || shift >= 63 {
            break;
        }
        shift = shift.saturating_add(7);
    }
    let body = buf.get(..end).unwrap_or(&[]);
    let len = usize::try_from(len).unwrap_or(BAD);
    let root = if len >= 1 && len <= body.len() { body.len().wrapping_sub(len) } else { BAD };
    (body, root)
}

/// Builds a tree buffer from a subtree's bytes: one allocation.
fn tree_bytes(body: &[u8], root_len: usize) -> Arc<[u8]> {
    let (t, n) = trailer(root_len);
    let t = t.get(..n).unwrap_or(&[]);
    let total = body.len().saturating_add(t.len());
    // The iterator has a trusted length, so the Arc is allocated at its final size.
    let mut arc: Arc<[u8]> = core::iter::repeat_n(0u8, total).collect();
    if let Some(dst) = Arc::get_mut(&mut arc) {
        if let Some((a, b)) = dst.split_at_mut_checked(body.len()) {
            a.copy_from_slice(body);
            if b.len() == t.len() {
                b.copy_from_slice(t);
            }
        }
    }
    arc
}

// ---------------------------------------------------------------------------------------------------------
// Tree
// ---------------------------------------------------------------------------------------------------------

/// Immutable packed tree in one allocation. 16 bytes; `Option<Tree<T>>` is also 16.
/// Clone = refcount bump. `Send + Sync` for every `T`.
pub struct Tree<T: TreeNode> {
    buf: Arc<[u8]>,
    _t: PhantomData<fn() -> T>,
}

impl<T: TreeNode> Tree<T> {
    pub(crate) fn from_arc(buf: Arc<[u8]>) -> Self {
        Tree { buf, _t: PhantomData }
    }

    /// Owned to packed. Iterative (no recursion per tree level); the result is one allocation.
    pub fn pack(value: &T) -> Tree<T> {
        let mut b = TreeBuilder::new();
        let root = b.push_owned(value);
        match b.finish(root) {
            Ok(tree) => tree,
            // Not reachable: every id above comes from `b`. An empty buffer reads as the fallback leaf.
            Err(_) => Tree::from_arc(Arc::from(&[][..])),
        }
    }

    /// Packed to owned. One linear scan with a value stack; total.
    pub fn unpack(&self) -> T {
        let (body, _) = split(&self.buf);
        unpack_range(body, 0, body.len())
    }

    /// The root node.
    #[inline]
    pub fn root(&self) -> NodeRef<'_, T> {
        let (buf, pos) = split(&self.buf);
        NodeRef { buf, pos, _t: PhantomData }
    }

    /// Every node, parents before children, left to right. Same as `root().walk()`.
    pub fn walk(&self) -> Preorder<'_, T> {
        self.root().walk()
    }

    /// Every node, children before parents, left to right: a linear scan with no allocation.
    /// Same as `root().nodes()`.
    pub fn nodes(&self) -> Postorder<'_, T> {
        let (buf, _) = split(&self.buf);
        Postorder { buf, pos: 0, _t: PhantomData }
    }

    /// Rebuilds the tree through `f`, children first, left to right (the order of a bottom-up `map`).
    ///
    /// `f(builder, old_node, kids)` is called once per node of `self`; `kids` are the ids, in `scratch`'s
    /// builder, of the node's already rewritten children. `None` keeps the node (its data with the rewritten
    /// children); `Some(id)` uses builder node `id` instead: a new leaf, a new parent over `kids`, one of
    /// the `kids`.
    ///
    /// Returns `Ok(None)`, with no allocation, when the result is byte-identical to `self`.
    /// `scratch` is cleared on entry and left cleared; reuse one across many trees.
    ///
    /// Data taken from a rewritten kid (`builder.node(kids[i])`) must be copied out by value before pushing,
    /// because that read borrows the builder. Data of `old_node` borrows the tree and can be pushed directly.
    ///
    #[cfg_attr(feature = "derive", doc = "```")]
    #[cfg_attr(not(feature = "derive"), doc = "```ignore")]
    /// use smcstylus_varenum::{Rewriter, Tree, TreeNode};
    ///
    /// #[derive(Debug, PartialEq, TreeNode)]
    /// enum Expr { Num(f64), Neg(Box<Expr>), Add(Box<Expr>, Box<Expr>) }
    ///
    /// let tree = Tree::pack(&Expr::Add(Box::new(Expr::Num(1.0)), Box::new(Expr::Neg(Box::new(Expr::Num(2.0))))));
    /// let mut scratch = Rewriter::new();
    /// // Double every number.
    /// let doubled = tree.rewrite(&mut scratch, |b, node, _kids| match node.get() {
    ///     ExprRef::Num(n) => Some(b.push(ExprNew::Num(n * 2.0))),
    ///     _ => None,
    /// });
    /// let doubled = doubled.unwrap().unwrap();
    /// assert_eq!(
    ///     doubled.unpack(),
    ///     Expr::Add(Box::new(Expr::Num(2.0)), Box::new(Expr::Neg(Box::new(Expr::Num(4.0)))))
    /// );
    /// // Nothing changed: no new tree.
    /// assert!(tree.rewrite(&mut scratch, |_, _, _| None).unwrap().is_none());
    /// ```
    pub fn rewrite(
        &self,
        scratch: &mut Rewriter<T>,
        mut f: impl FnMut(&mut TreeBuilder<T>, NodeRef<'_, T>, &[NodeId]) -> Option<NodeId>,
    ) -> Result<Option<Tree<T>>, BuildError> {
        let (b, ids) = scratch.parts();
        b.clear();
        ids.clear();
        let epoch = b.epoch();
        let (body, root) = split(&self.buf);
        let mut pos = 0usize;
        let mut reset = false;
        while pos < body.len() {
            let node = NodeRef { buf: body, pos, _t: PhantomData };
            let n = head(body, pos).n;
            let end = node_end::<T>(body, pos);
            let from = ids.len().saturating_sub(n);
            let base = b.base_of_top(n);
            let kids = ids.get(from..).unwrap_or(&[]);
            let out = f(b, node, kids);
            if b.epoch() != epoch {
                // The closure cleared or finished the builder it was lent: every id is gone.
                reset = true;
                break;
            }
            let id = match out {
                Some(id) => id,
                None => b.keep(node, kids),
            };
            let id = b.settle(base, id);
            ids.truncate(from);
            ids.push(id);
            // A node is at least one byte, so this always advances.
            pos = end.max(pos.saturating_add(1));
        }
        let result = if reset {
            Err(BuildError::InvalidId)
        } else {
            match ids.last().copied() {
                // An empty buffer has no node to rewrite.
                None => b.error().map_or(Ok(None), Err),
                Some(id) => {
                    let old_root_len = body.len().saturating_sub(root);
                    if b.same_as(id, body, old_root_len) { Ok(None) } else { b.finish(id).map(Some) }
                }
            }
        };
        b.clear();
        ids.clear();
        result
    }

    /// Encoded bytes. Heap use is `byte_len() + 16`.
    #[inline]
    pub fn byte_len(&self) -> usize {
        self.buf.len()
    }

    /// True when both handles share one allocation.
    #[inline]
    pub fn ptr_eq(a: &Self, b: &Self) -> bool {
        Arc::ptr_eq(&a.buf, &b.buf)
    }

    /// The whole buffer, trailer included (tests only).
    #[cfg(all(test, feature = "derive"))]
    pub(crate) fn buf_for_tests(&self) -> Vec<u8> {
        self.buf.to_vec()
    }

    /// Test and fuzz hook: wraps arbitrary bytes as a tree, to exercise decode totality.
    #[cfg(any(test, varenum_fuzz))]
    #[doc(hidden)]
    pub fn __from_raw(bytes: &[u8]) -> Self {
        Tree::from_arc(Arc::from(bytes))
    }
}

impl<T: TreeNode> Clone for Tree<T> {
    #[inline]
    fn clone(&self) -> Self {
        Tree { buf: Arc::clone(&self.buf), _t: PhantomData }
    }
}

impl<T: TreeNode> PartialEq for Tree<T> {
    /// By bytes, with a pointer fast path. The encoding is canonical, so this is structural equality,
    /// except that floats compare by bit pattern.
    #[inline]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.buf, &other.buf) || self.buf == other.buf
    }
}
impl<T: TreeNode> Eq for Tree<T> {}

impl<T: TreeNode> Hash for Tree<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.buf.hash(state);
    }
}

/// Indentation stops growing at this depth; deeper nodes print their depth as a number.
const DEBUG_MAX_INDENT: usize = 64;

impl<T: TreeNode> fmt::Debug for Tree<T> {
    /// An indented pre-order outline, one node per line. Iterative.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut walk = self.walk();
        let mut first = true;
        while let Some((node, depth)) = walk.next_with_depth() {
            if !first {
                f.write_str("\n")?;
            }
            first = false;
            for _ in 0..depth.min(DEBUG_MAX_INDENT) {
                f.write_str("  ")?;
            }
            if depth > DEBUG_MAX_INDENT {
                write!(f, "[depth {depth}] ")?;
            }
            write!(f, "{:?}", node.get())?;
        }
        Ok(())
    }
}

/// Rebuilds the owned value of the nodes in `buf[start..end]` (a whole subtree, in post-order).
fn unpack_range<T: TreeNode>(buf: &[u8], start: usize, end: usize) -> T {
    let mut values: Vec<T> = Vec::new();
    let mut pos = start;
    let end = end.min(buf.len());
    while pos < end {
        let mut c = Cursor::<T>::at(buf, pos);
        let n = c.links_left();
        let value = match values.len().checked_sub(n) {
            Some(from) => {
                let mut kids = Built::new(values.drain(from..));
                T::__build(&mut c, &mut kids)
            }
            // Fewer finished children than links: corrupted bytes.
            None => {
                T::__skip(c.reader());
                T::__leaf()
            }
        };
        values.push(value);
        pos = buf.len().saturating_sub(c.reader().remaining()).max(pos.saturating_add(1));
    }
    values.pop().unwrap_or_else(T::__leaf)
}

// ---------------------------------------------------------------------------------------------------------
// NodeRef
// ---------------------------------------------------------------------------------------------------------

/// Borrowed handle to one node. `Copy`, covariant in `'a`, cheap to push on a stack, usable as an
/// evaluation root.
pub struct NodeRef<'a, T: TreeNode> {
    pub(crate) buf: &'a [u8],
    pub(crate) pos: usize,
    pub(crate) _t: PhantomData<fn() -> T>,
}

impl<T: TreeNode> Clone for NodeRef<'_, T> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: TreeNode> Copy for NodeRef<'_, T> {}

impl<'a, T: TreeNode> NodeRef<'a, T> {
    #[inline]
    pub(crate) fn new(buf: &'a [u8], pos: usize) -> Self {
        NodeRef { buf, pos, _t: PhantomData }
    }

    /// Shallow decode: tag, data, child handles.
    #[inline(always)]
    pub fn get(self) -> T::View<'a> {
        T::__view(Cursor::new(self))
    }

    /// Every direct child, in order, whatever the variant.
    #[inline]
    pub fn children(self) -> Children<'a, T> {
        let h = head(self.buf, self.pos);
        Children::new(self.buf, self.pos, h.at, h.n, h.wcode)
    }

    /// This node and its descendants, parents before children, left to right.
    pub fn walk(self) -> Preorder<'a, T> {
        Preorder { root: Some(self), stack: Vec::new(), left: self.buf.len().max(1) }
    }

    /// This node and its descendants, children before parents, left to right: a linear scan.
    pub fn nodes(self) -> Postorder<'a, T> {
        let (start, end) = self.range();
        Postorder { buf: self.buf.get(..end).unwrap_or(self.buf), pos: start, _t: PhantomData }
    }

    /// This subtree in its own buffer: one memcpy, one allocation.
    pub fn to_tree(self) -> Tree<T> {
        let (start, end) = self.range();
        let body = self.buf.get(start..end).unwrap_or(&[]);
        Tree::from_arc(tree_bytes(body, end.saturating_sub(self.pos)))
    }

    /// The owned value of this subtree.
    pub fn unpack(self) -> T {
        let (start, end) = self.range();
        unpack_range(self.buf, start, end)
    }

    /// Bytes of this subtree. O(depth of the leftmost path), like `==`, `hash` and `to_tree`, which are
    /// O(size) anyway.
    pub fn byte_len(self) -> usize {
        let (start, end) = self.range();
        end.saturating_sub(start)
    }

    /// The byte range of this subtree in its buffer.
    pub(crate) fn range(self) -> (usize, usize) {
        subtree_range::<T>(self.buf, self.pos)
    }

    /// The bytes of this subtree (position independent: links are relative).
    pub(crate) fn bytes(self) -> &'a [u8] {
        let (start, end) = self.range();
        self.buf.get(start..end).unwrap_or(&[])
    }
}

impl<T: TreeNode> PartialEq for NodeRef<'_, T> {
    /// By the bytes of the two subtrees.
    fn eq(&self, other: &Self) -> bool {
        self.bytes() == other.bytes()
    }
}
impl<T: TreeNode> Eq for NodeRef<'_, T> {}

impl<T: TreeNode> Hash for NodeRef<'_, T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.bytes().hash(state);
    }
}

impl<T: TreeNode> fmt::Debug for NodeRef<'_, T> {
    /// Shallow: `@offset`, never recursive.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.pos == BAD { f.write_str("@?") } else { write!(f, "@{}", self.pos) }
    }
}

// ---------------------------------------------------------------------------------------------------------
// Children
// ---------------------------------------------------------------------------------------------------------

/// Slice-like view of a `Vec<Self>` field, or of all children. `Copy`. O(1) `get`.
pub struct Children<'a, T: TreeNode> {
    /// The buffer, cut right after the last link of this range.
    head: &'a [u8],
    /// The parent node's position: links are distances back from it.
    pos: usize,
    /// `(number of links << 2) | width code`.
    len_w: usize,
    _t: PhantomData<fn() -> T>,
}

impl<T: TreeNode> Clone for Children<'_, T> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: TreeNode> Copy for Children<'_, T> {}

impl<T: TreeNode> Default for Children<'_, T> {
    /// No children.
    #[inline]
    fn default() -> Self {
        Children { head: &[], pos: 0, len_w: 0, _t: PhantomData }
    }
}

impl<'a, T: TreeNode> Children<'a, T> {
    /// `n` links of `1 << wcode` bytes starting at offset `at`, belonging to the node at `pos`.
    #[inline]
    pub(crate) fn new(buf: &'a [u8], pos: usize, at: usize, n: usize, wcode: usize) -> Self {
        let end = at.saturating_add(n.wrapping_shl(wcode as u32));
        match buf.get(..end) {
            Some(head) if n > 0 => Children { head, pos, len_w: n.wrapping_shl(2) | (wcode & 3), _t: PhantomData },
            _ => Children::default(),
        }
    }

    /// Number of children.
    #[inline]
    pub fn len(&self) -> usize {
        self.len_w >> 2
    }

    /// True when there are no children.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    fn wcode(&self) -> usize {
        self.len_w & 3
    }

    /// Offset of the first link.
    #[inline]
    fn at(&self) -> usize {
        self.head.len().saturating_sub(self.len().wrapping_shl(self.wcode() as u32))
    }

    #[inline]
    fn node(&self, i: usize) -> NodeRef<'a, T> {
        NodeRef::new(self.head, child_at(self.head, self.pos, self.at(), self.wcode(), i))
    }

    /// Child `i`. O(1).
    #[inline]
    pub fn get(&self, i: usize) -> Option<NodeRef<'a, T>> {
        if i < self.len() { Some(self.node(i)) } else { None }
    }

    /// The first child.
    #[inline]
    pub fn first(&self) -> Option<NodeRef<'a, T>> {
        self.get(0)
    }

    /// The last child.
    #[inline]
    pub fn last(&self) -> Option<NodeRef<'a, T>> {
        self.get(self.len().checked_sub(1)?)
    }

    /// Iterates over the children, in order.
    #[inline]
    pub fn iter(&self) -> ChildIter<'a, T> {
        ChildIter { c: *self }
    }

    /// A sub-range of the children. Clamped to the length; never panics.
    pub fn slice(&self, r: impl RangeBounds<usize>) -> Children<'a, T> {
        let (a, b) = clamp(r, self.len());
        Children::new(
            self.head,
            self.pos,
            self.at().saturating_add(a.wrapping_shl(self.wcode() as u32)),
            b.saturating_sub(a),
            self.wcode(),
        )
    }

    /// The first child and the rest.
    #[inline]
    pub fn split_first(&self) -> Option<(NodeRef<'a, T>, Children<'a, T>)> {
        Some((self.first()?, self.slice(1..)))
    }

    /// The last child and the ones before it.
    #[inline]
    pub fn split_last(&self) -> Option<(NodeRef<'a, T>, Children<'a, T>)> {
        let last = self.len().checked_sub(1)?;
        Some((self.node(last), self.slice(..last)))
    }

    /// Consecutive groups of `n` children (the last one may be shorter). `n = 0` yields nothing.
    pub fn chunks(&self, n: usize) -> Chunks<'a, T> {
        Chunks { c: if n == 0 { Children::default() } else { *self }, n }
    }

    /// `Some` only when `len() == N`. Replaces slice patterns:
    /// `let Some([c, v]) = pair.as_array() else { .. }`.
    pub fn as_array<const N: usize>(&self) -> Option<[NodeRef<'a, T>; N]> {
        if self.len() == N { Some(core::array::from_fn(|i| self.node(i))) } else { None }
    }
}

/// Resolves any range against a length, clamped: `start <= end <= len`.
pub(crate) fn clamp(r: impl RangeBounds<usize>, len: usize) -> (usize, usize) {
    let start = match r.start_bound() {
        Bound::Included(&s) => s,
        Bound::Excluded(&s) => s.saturating_add(1),
        Bound::Unbounded => 0,
    };
    let end = match r.end_bound() {
        Bound::Included(&e) => e.saturating_add(1),
        Bound::Excluded(&e) => e,
        Bound::Unbounded => len,
    };
    let end = end.min(len);
    (start.min(end), end)
}

impl<T: TreeNode> PartialEq for Children<'_, T> {
    /// Same length and pairwise equal nodes.
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().zip(other.iter()).all(|(a, b)| a == b)
    }
}
impl<T: TreeNode> Eq for Children<'_, T> {}

impl<T: TreeNode> fmt::Debug for Children<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl<'a, T: TreeNode> IntoIterator for Children<'a, T> {
    type Item = NodeRef<'a, T>;
    type IntoIter = ChildIter<'a, T>;
    #[inline]
    fn into_iter(self) -> ChildIter<'a, T> {
        self.iter()
    }
}

impl<'a, T: TreeNode> IntoIterator for &Children<'a, T> {
    type Item = NodeRef<'a, T>;
    type IntoIter = ChildIter<'a, T>;
    #[inline]
    fn into_iter(self) -> ChildIter<'a, T> {
        self.iter()
    }
}

/// Iterator over [`Children`].
pub struct ChildIter<'a, T: TreeNode> {
    c: Children<'a, T>,
}

impl<T: TreeNode> Clone for ChildIter<'_, T> {
    fn clone(&self) -> Self {
        ChildIter { c: self.c }
    }
}

impl<'a, T: TreeNode> Iterator for ChildIter<'a, T> {
    type Item = NodeRef<'a, T>;
    #[inline]
    fn next(&mut self) -> Option<NodeRef<'a, T>> {
        let (first, rest) = self.c.split_first()?;
        self.c = rest;
        Some(first)
    }
    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.c.len(), Some(self.c.len()))
    }
}

impl<T: TreeNode> DoubleEndedIterator for ChildIter<'_, T> {
    #[inline]
    fn next_back(&mut self) -> Option<Self::Item> {
        let (last, rest) = self.c.split_last()?;
        self.c = rest;
        Some(last)
    }
}
impl<T: TreeNode> ExactSizeIterator for ChildIter<'_, T> {}
impl<T: TreeNode> FusedIterator for ChildIter<'_, T> {}

impl<T: TreeNode> fmt::Debug for ChildIter<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ChildIter").field(&self.c).finish()
    }
}

/// Iterator over groups of children, from [`Children::chunks`].
pub struct Chunks<'a, T: TreeNode> {
    c: Children<'a, T>,
    n: usize,
}

impl<T: TreeNode> Clone for Chunks<'_, T> {
    fn clone(&self) -> Self {
        Chunks { c: self.c, n: self.n }
    }
}

impl<'a, T: TreeNode> Iterator for Chunks<'a, T> {
    type Item = Children<'a, T>;
    fn next(&mut self) -> Option<Children<'a, T>> {
        if self.c.is_empty() {
            return None;
        }
        let chunk = self.c.slice(..self.n);
        self.c = self.c.slice(self.n..);
        Some(chunk)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.c.len().checked_div(self.n).unwrap_or(0);
        let n = if self.c.len().checked_rem(self.n).unwrap_or(0) == 0 { n } else { n.saturating_add(1) };
        (n, Some(n))
    }
}
impl<T: TreeNode> ExactSizeIterator for Chunks<'_, T> {}
impl<T: TreeNode> FusedIterator for Chunks<'_, T> {}

impl<T: TreeNode> fmt::Debug for Chunks<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Chunks").field("rest", &self.c).field("n", &self.n).finish()
    }
}

// ---------------------------------------------------------------------------------------------------------
// Rows
// ---------------------------------------------------------------------------------------------------------

/// View of a `Vec<Vec<Self>>` field. Rows may have different lengths. `Copy`.
pub struct Rows<'a, T: TreeNode> {
    /// The children of all rows, back to back.
    all: Children<'a, T>,
    /// The encoded row lengths, one varint per row.
    counts: &'a [u8],
    rows: usize,
}

impl<T: TreeNode> Clone for Rows<'_, T> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: TreeNode> Copy for Rows<'_, T> {}

impl<T: TreeNode> Default for Rows<'_, T> {
    /// No rows.
    fn default() -> Self {
        Rows { all: Children::default(), counts: &[], rows: 0 }
    }
}

impl<'a, T: TreeNode> Rows<'a, T> {
    pub(crate) fn new(all: Children<'a, T>, counts: &'a [u8], rows: usize) -> Self {
        Rows { all, counts, rows }
    }

    /// Number of rows.
    #[inline]
    pub fn len(&self) -> usize {
        self.rows
    }

    /// True when there are no rows.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.rows == 0
    }

    /// Iterates over the rows; each is a [`Children`].
    #[inline]
    pub fn iter(&self) -> RowIter<'a, T> {
        RowIter { rest: self.all, counts: Reader::new(self.counts), rows: self.rows }
    }
}

impl<T: TreeNode> PartialEq for Rows<'_, T> {
    /// Same number of rows and pairwise equal rows.
    fn eq(&self, other: &Self) -> bool {
        self.rows == other.rows && self.iter().zip(other.iter()).all(|(a, b)| a == b)
    }
}
impl<T: TreeNode> Eq for Rows<'_, T> {}

impl<T: TreeNode> fmt::Debug for Rows<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl<'a, T: TreeNode> IntoIterator for Rows<'a, T> {
    type Item = Children<'a, T>;
    type IntoIter = RowIter<'a, T>;
    #[inline]
    fn into_iter(self) -> RowIter<'a, T> {
        self.iter()
    }
}

impl<'a, T: TreeNode> IntoIterator for &Rows<'a, T> {
    type Item = Children<'a, T>;
    type IntoIter = RowIter<'a, T>;
    #[inline]
    fn into_iter(self) -> RowIter<'a, T> {
        self.iter()
    }
}

/// Iterator over the rows of a [`Rows`].
pub struct RowIter<'a, T: TreeNode> {
    rest: Children<'a, T>,
    counts: Reader<'a>,
    rows: usize,
}

impl<T: TreeNode> Clone for RowIter<'_, T> {
    fn clone(&self) -> Self {
        RowIter { rest: self.rest, counts: self.counts, rows: self.rows }
    }
}

impl<'a, T: TreeNode> Iterator for RowIter<'a, T> {
    type Item = Children<'a, T>;
    fn next(&mut self) -> Option<Children<'a, T>> {
        self.rows = self.rows.checked_sub(1)?;
        let n = self.counts.varint_usize();
        let row = self.rest.slice(..n);
        self.rest = self.rest.slice(n..);
        Some(row)
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.rows, Some(self.rows))
    }
}
impl<T: TreeNode> ExactSizeIterator for RowIter<'_, T> {}
impl<T: TreeNode> FusedIterator for RowIter<'_, T> {}

impl<T: TreeNode> fmt::Debug for RowIter<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RowIter").field("rows", &self.rows).finish()
    }
}

// ---------------------------------------------------------------------------------------------------------
// Walks
// ---------------------------------------------------------------------------------------------------------

/// Parents before children, left to right. Explicit stack on the heap, allocated only when a node has
/// children; never recursive.
pub struct Preorder<'a, T: TreeNode> {
    root: Option<NodeRef<'a, T>>,
    stack: Vec<ChildIter<'a, T>>,
    /// Nodes still allowed. A tree never has more nodes than bytes; the bound makes the walk total on
    /// corrupted bytes, where links could describe a graph instead of a tree.
    left: usize,
}

impl<'a, T: TreeNode> Preorder<'a, T> {
    /// The next node and its depth below the walk's root.
    pub(crate) fn next_with_depth(&mut self) -> Option<(NodeRef<'a, T>, usize)> {
        let node = match self.root.take() {
            Some(root) => root,
            None => loop {
                match self.stack.last_mut()?.next() {
                    Some(child) => break child,
                    None => {
                        self.stack.pop();
                    }
                }
            },
        };
        let depth = self.stack.len();
        match self.left.checked_sub(1) {
            Some(left) => self.left = left,
            None => {
                self.stack.clear();
                return None;
            }
        }
        let kids = node.children();
        if !kids.is_empty() {
            self.stack.push(kids.iter());
        }
        Some((node, depth))
    }
}

impl<'a, T: TreeNode> Iterator for Preorder<'a, T> {
    type Item = NodeRef<'a, T>;
    fn next(&mut self) -> Option<NodeRef<'a, T>> {
        self.next_with_depth().map(|(node, _)| node)
    }
}
impl<T: TreeNode> FusedIterator for Preorder<'_, T> {}

impl<T: TreeNode> fmt::Debug for Preorder<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Preorder").field("depth", &self.stack.len()).finish()
    }
}

/// Children before parents, left to right. A linear scan of the buffer: no allocation, no recursion.
pub struct Postorder<'a, T: TreeNode> {
    /// The buffer, cut at the end of the scanned subtree.
    buf: &'a [u8],
    pos: usize,
    _t: PhantomData<fn() -> T>,
}

impl<T: TreeNode> Clone for Postorder<'_, T> {
    fn clone(&self) -> Self {
        Postorder { buf: self.buf, pos: self.pos, _t: PhantomData }
    }
}

impl<'a, T: TreeNode> Iterator for Postorder<'a, T> {
    type Item = NodeRef<'a, T>;
    #[inline]
    fn next(&mut self) -> Option<NodeRef<'a, T>> {
        if self.pos >= self.buf.len() {
            return None;
        }
        let node = NodeRef::new(self.buf, self.pos);
        self.pos = node_end::<T>(self.buf, self.pos).max(self.pos.saturating_add(1));
        Some(node)
    }
}
impl<T: TreeNode> FusedIterator for Postorder<'_, T> {}

impl<T: TreeNode> fmt::Debug for Postorder<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Postorder").field("pos", &self.pos).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_width_boundaries() {
        assert_eq!(wcode_for(0), 0);
        assert_eq!(wcode_for(255), 0);
        assert_eq!(wcode_for(256), 1);
        assert_eq!(wcode_for(65535), 1);
        assert_eq!(wcode_for(65536), 2);
        assert_eq!(wcode_for(u32::MAX as usize), 2);
        assert_eq!(wcode_for(u32::MAX as usize + 1), 3);
        assert_eq!(wcode_for(usize::MAX - 1), 3);
    }

    /// Writes a header for a node at `pos` and reads every link back.
    fn head_round_trip(pos: usize, kids: &[usize]) -> usize {
        let mut buf = Vec::new();
        put_head(&mut buf, pos, kids);
        // Decode as if the node sat at offset 0 of `buf`, with positions shifted by `pos`.
        let h = head(&buf, 0);
        assert_eq!(h.n, kids.len());
        for (i, &k) in kids.iter().enumerate() {
            let w = width(h.wcode);
            let raw = &buf[h.at + i * w..h.at + i * w + w];
            let mut le = [0u8; 8];
            le[..w].copy_from_slice(raw);
            assert_eq!(u64::from_le_bytes(le), (pos - k) as u64);
            assert_eq!(child_at(&buf, pos, h.at, h.wcode, i), k);
        }
        assert_eq!(h.r.remaining(), 0);
        h.wcode
    }

    #[test]
    fn header_child_counts_and_widths() {
        let mut leaf = Vec::new();
        put_head(&mut leaf, 10, &[]);
        assert_eq!(leaf, [0x00]);
        for n in [1usize, 2, 31, 32, 63, 64, 70_000] {
            let kids: Vec<usize> = (0..n).collect();
            let pos = n; // links n, n-1, .., 1
            let wcode = head_round_trip(pos, &kids);
            assert_eq!(wcode, wcode_for(n));
        }
        // Width boundaries, including past u32::MAX (positions are only numbers here; no buffer that big).
        for (far, wcode) in [(255usize, 0usize), (256, 1), (65535, 1), (65536, 2)] {
            assert_eq!(head_round_trip(far, &[0, far - 1]), wcode);
        }
        let big = u32::MAX as usize + 10;
        assert_eq!(head_round_trip(big, &[0, big - 1]), 3);
        assert_eq!(head_round_trip(u32::MAX as usize, &[0]), 2);
    }

    #[test]
    fn child_links_are_validated() {
        // Node at 4 with links 4 (valid, to 0), 0 (invalid) and 9 (invalid, before the buffer).
        let buf = [0u8, 0, 0, 0, 12, 4, 0, 9];
        let h = head(&buf, 4);
        assert_eq!((h.n, h.wcode), (3, 0));
        assert_eq!(child_at(&buf, 4, h.at, 0, 0), 0);
        assert_eq!(child_at(&buf, 4, h.at, 0, 1), BAD);
        assert_eq!(child_at(&buf, 4, h.at, 0, 2), BAD);
        assert_eq!(child_at(&buf, 4, h.at, 0, 3), BAD);
    }

    #[test]
    fn trailer_boundaries() {
        for len in [1usize, 5, 127, 128, 129, 16383, 16384, 1 << 21] {
            let mut buf = vec![0u8; len];
            put_trailer(&mut buf, len);
            let extra = buf.len() - len;
            assert_eq!(extra, crate::pack::varint_len(len as u64));
            let (body, root) = split(&buf);
            assert_eq!(body.len(), len);
            assert_eq!(root, 0);
            let arc = tree_bytes(&vec![0u8; len], len);
            assert_eq!(&*arc, &buf[..]);
        }
        // Garbage trailers give a missing root, not a panic.
        assert_eq!(split(&[]).1, BAD);
        assert_eq!(split(&[0]).1, BAD);
        assert_eq!(split(&[0, 9]).1, BAD);
        assert_eq!(split(&[0x80; 40]).1, BAD);
    }

    #[test]
    fn clamp_never_panics() {
        assert_eq!(clamp(.., 5), (0, 5));
        assert_eq!(clamp(2..9, 5), (2, 5));
        assert_eq!(clamp(7..9, 5), (5, 5));
        assert_eq!(clamp(3..=3, 5), (3, 4));
        #[allow(clippy::reversed_empty_ranges)]
        let r = 4..2;
        assert_eq!(clamp(r, 5), (2, 2));
        assert_eq!(clamp(..=usize::MAX, 5), (0, 5));
        assert_eq!(clamp((Bound::Excluded(usize::MAX), Bound::Unbounded), 5), (5, 5));
    }
}
