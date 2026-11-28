// smcstylus-varenum – TreeBuilder and Rewriter.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! [`TreeBuilder`]: bottom-up construction of a [`Tree`], and [`Rewriter`], the scratch of `Tree::rewrite`.

use crate::pack::Writer;
use crate::tree::{BAD, NodeRef, Tree, TreeNode, head, node_end, put_head, put_trailer, subtree_start};
use core::fmt;
use core::marker::PhantomData;
use core::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// Source of builder stamps. Process-wide, so an id from one builder is never honoured by another.
static STAMP: AtomicUsize = AtomicUsize::new(1);

fn fresh_stamp() -> usize {
    STAMP.fetch_add(1, Ordering::Relaxed)
}

/// Handle to a node inside one [`TreeBuilder`], valid until that builder's next `clear` or `finish`
/// (or until a `truncate` drops the node).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId {
    pos: usize,
    stamp: usize,
}

/// Why a [`TreeBuilder`] could not produce a tree.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum BuildError {
    /// A `NodeId` came from another builder, or from before the last `clear` / `finish`.
    InvalidId,
    /// `keep` was given a number of children different from the node's.
    ChildCount,
}

impl fmt::Display for BuildError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            BuildError::InvalidId => "a node id does not belong to this tree builder (stale or foreign)",
            BuildError::ChildCount => "a kept node was given a different number of children",
        })
    }
}

impl core::error::Error for BuildError {}

/// A finished subtree that no parent has used yet.
#[derive(Clone, Copy)]
struct Open {
    /// First byte of the subtree.
    start: usize,
    /// Position of its root node.
    root: usize,
    /// One past its last byte.
    end: usize,
}

/// Bottom-up builder: push the children, then the parent that names them.
///
#[cfg_attr(feature = "derive", doc = "```")]
#[cfg_attr(not(feature = "derive"), doc = "```ignore")]
/// use smcstylus_varenum::{TreeBuilder, TreeNode};
///
/// #[derive(Debug, PartialEq, TreeNode)]
/// enum Expr { Num(f64), Add(Box<Expr>, Box<Expr>), Call(String, Vec<Expr>) }
///
/// let mut b = TreeBuilder::<Expr>::new();
/// let one = b.push(ExprNew::Num(1.0));
/// let two = b.push(ExprNew::Num(2.0));
/// let sum = b.push(ExprNew::Add(one, two));
/// let root = b.push(ExprNew::Call("ABS", &[sum]));
/// let tree = b.finish(root).unwrap();
/// assert_eq!(
///     tree.unpack(),
///     Expr::Call("ABS".into(), vec![Expr::Add(Box::new(Expr::Num(1.0)), Box::new(Expr::Num(2.0)))])
/// );
/// ```
///
/// Rules:
///
/// - A child id may name any node of the current builder. When the children are the most recently
///   finished subtrees, in order (every bottom-up parser), the parent is simply appended. Otherwise the
///   builder first appends copies of the named subtrees, then the parent; the originals stay behind as
///   bytes that `finish` leaves out. So a different order costs scratch bytes, never correctness, and a
///   node named twice is copied (a tree, not a DAG).
/// - A dead node left between siblings makes the parent copy its earlier siblings, at every level above
///   it. A parser that merges or discards finished nodes calls [`truncate`](Self::truncate) first.
/// - No method panics. An invalid id or a wrong child count makes the builder remember the error; later
///   pushes still return ids, and `finish` reports it.
pub struct TreeBuilder<T: TreeNode> {
    bytes: Vec<u8>,
    /// Finished subtrees not yet used as a child, oldest first.
    open: Vec<Open>,
    /// Stamp of the ids issued now.
    stamp: usize,
    /// Stamps retired by a `truncate` since the last `clear`, oldest first, each with the offset below
    /// which its ids still name a node.
    retired: Vec<(usize, usize)>,
    /// Number of `clear` / `finish` calls: lets `rewrite` notice that its closure reset the builder.
    epoch: usize,
    err: Option<BuildError>,
    /// Scratch: the child positions of the node being appended.
    kids: Vec<usize>,
    _t: PhantomData<fn() -> T>,
}

/// Collects the children of a node being pushed, turning ids into positions. Used by derive output.
pub struct KidIds<'x> {
    out: &'x mut Vec<usize>,
    ok: &'x mut bool,
    stamp: usize,
    len: usize,
    retired: &'x [(usize, usize)],
}

/// The position named by `id`, when this builder state still honours it (I7).
fn resolve(id: NodeId, stamp: usize, len: usize, retired: &[(usize, usize)]) -> Option<usize> {
    let limit = if id.stamp == stamp {
        len
    } else {
        let i = retired.binary_search_by_key(&id.stamp, |e| e.0).ok()?;
        retired.get(i)?.1.min(len)
    };
    if id.pos < limit { Some(id.pos) } else { None }
}

impl KidIds<'_> {
    /// A `Box<Self>` field.
    #[inline]
    pub fn one(&mut self, id: NodeId) {
        match resolve(id, self.stamp, self.len, self.retired) {
            Some(pos) => self.out.push(pos),
            None => *self.ok = false,
        }
    }

    /// An `Option<Box<Self>>` field.
    #[inline]
    pub fn opt(&mut self, id: Option<NodeId>) {
        if let Some(id) = id {
            self.one(id);
        }
    }

    /// A `Vec<Self>` field.
    #[inline]
    pub fn many(&mut self, ids: &[NodeId]) {
        for &id in ids {
            self.one(id);
        }
    }

    /// A `Vec<Vec<Self>>` field.
    pub fn rows(&mut self, rows: &[Vec<NodeId>]) {
        for row in rows {
            self.many(row);
        }
    }
}

impl fmt::Debug for KidIds<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KidIds").field("n", &self.out.len()).finish()
    }
}

impl<T: TreeNode> TreeBuilder<T> {
    /// An empty builder. Allocates nothing.
    pub fn new() -> Self {
        Self::with_capacity_bytes(0)
    }

    /// An empty builder with room for `bytes` encoded bytes (not a number of nodes).
    pub fn with_capacity_bytes(bytes: usize) -> Self {
        TreeBuilder {
            bytes: Vec::with_capacity(bytes),
            open: Vec::new(),
            stamp: fresh_stamp(),
            retired: Vec::new(),
            epoch: 0,
            err: None,
            kids: Vec::new(),
            _t: PhantomData,
        }
    }

    #[inline]
    fn id(&self, pos: usize) -> NodeId {
        NodeId { pos, stamp: self.stamp }
    }

    /// An id no builder honours.
    #[inline]
    fn bad_id(&self) -> NodeId {
        self.id(BAD)
    }

    #[inline]
    fn resolve(&self, id: NodeId) -> Option<usize> {
        resolve(id, self.stamp, self.bytes.len(), &self.retired)
    }

    fn fail(&mut self, e: BuildError) -> NodeId {
        self.err.get_or_insert(e);
        self.bad_id()
    }

    /// Fills `self.kids` through `f`. False when an id was not valid.
    #[inline]
    fn collect(&mut self, f: impl FnOnce(&mut KidIds<'_>)) -> bool {
        self.kids.clear();
        let mut ok = true;
        f(&mut KidIds {
            out: &mut self.kids,
            ok: &mut ok,
            stamp: self.stamp,
            len: self.bytes.len(),
            retired: &self.retired,
        });
        ok
    }

    /// The byte range of the subtree rooted at `pos`.
    fn range(&self, pos: usize) -> (usize, usize) {
        match self.open.last() {
            Some(top) if top.root == pos => (top.start, top.end),
            _ => (subtree_start(&self.bytes, pos), node_end::<T>(&self.bytes, pos)),
        }
    }

    /// True when the children in `self.kids` are exactly the newest finished subtrees, in order, with
    /// nothing between or after them: the parent can simply be appended.
    #[inline]
    fn kids_on_top(&self) -> bool {
        let n = self.kids.len();
        let Some(from) = self.open.len().checked_sub(n) else { return false };
        let Some(top) = self.open.get(from..) else { return false };
        let mut end = match top.first() {
            Some(first) => first.start,
            None => return true,
        };
        for (entry, &kid) in top.iter().zip(&self.kids) {
            if entry.root != kid || entry.start != end {
                return false;
            }
            end = entry.end;
        }
        end == self.bytes.len()
    }

    /// Appends one node whose children are the positions in `self.kids`; `data` writes its tag and data.
    #[inline]
    fn emit(&mut self, data: impl FnOnce(&mut Writer<'_>)) -> NodeId {
        let n = self.kids.len();
        let start = if n == 0 {
            self.bytes.len()
        } else if self.kids_on_top() {
            let from = self.open.len().saturating_sub(n);
            let start = self.open.get(from).map_or(self.bytes.len(), |e| e.start);
            self.open.truncate(from);
            start
        } else {
            self.copy_kids()
        };
        let pos = self.bytes.len();
        put_head(&mut self.bytes, pos, &self.kids);
        data(&mut Writer::new(&mut self.bytes));
        self.open.push(Open { start, root: pos, end: self.bytes.len() });
        self.id(pos)
    }

    /// The slow path of `emit`: appends a copy of every child subtree, in order, and points `self.kids`
    /// at the copies. Returns where the copies start. The originals stay behind as dead bytes.
    #[cold]
    fn copy_kids(&mut self) -> usize {
        let start = self.bytes.len();
        for i in 0..self.kids.len() {
            let Some(&kid) = self.kids.get(i) else { break };
            let (s, e) = self.range(kid);
            let at = self.bytes.len();
            self.bytes.extend_from_within(s.min(e)..e);
            if let Some(slot) = self.kids.get_mut(i) {
                *slot = at.saturating_add(kid.saturating_sub(s));
            }
        }
        start
    }

    /// Appends one node. Children are named by id.
    #[inline]
    pub fn push(&mut self, node: T::New<'_>) -> NodeId {
        if !self.collect(|k| T::__new_kids(node, k)) {
            return self.fail(BuildError::InvalidId);
        }
        self.emit(|w| T::__new_data(node, w))
    }

    /// Grafts an existing packed subtree (from a `Tree` or from another builder): one memcpy.
    pub fn push_tree(&mut self, subtree: NodeRef<'_, T>) -> NodeId {
        let (s, _) = subtree.range();
        let bytes = subtree.bytes();
        if bytes.is_empty() {
            // A node that does not exist (corrupted source): it reads as the fallback leaf, so graft that.
            return self.push_owned(&T::__leaf());
        }
        let start = self.bytes.len();
        self.bytes.extend_from_slice(bytes);
        let root = start.saturating_add(subtree.pos.saturating_sub(s));
        self.open.push(Open { start, root, end: self.bytes.len() });
        self.id(root)
    }

    /// Packs an owned subtree in place. Iterative.
    pub fn push_owned(&mut self, value: &T) -> NodeId {
        /// Marks a node whose children have not been listed yet.
        const PENDING: usize = usize::MAX;
        let mut work: Vec<(&T, usize)> = Vec::new();
        let mut list: Vec<&T> = Vec::new();
        let mut node = value;
        let mut state = PENDING;
        loop {
            if state == PENDING {
                list.clear();
                node.__own_kids(&mut list);
                if !list.is_empty() {
                    // Come back to this node once its children are packed; visit them left to right.
                    work.push((node, list.len()));
                    work.extend(list.drain(..).rev().map(|kid| (kid, PENDING)));
                    match work.pop() {
                        Some((next, s)) => {
                            node = next;
                            state = s;
                        }
                        None => return self.bad_id(),
                    }
                    continue;
                }
                state = 0;
            }
            // The node's children are the `state` newest finished subtrees.
            let from = self.open.len().saturating_sub(state);
            self.kids.clear();
            self.kids.extend(self.open.get(from..).unwrap_or(&[]).iter().map(|e| e.root));
            let id = self.emit(|w| node.__own_data(w));
            match work.pop() {
                Some((next, s)) => {
                    node = next;
                    state = s;
                }
                None => return id,
            }
        }
    }

    /// Appends a node with the tag and data of `node` and the given children.
    /// The "unchanged, with rewritten children" arm of a rewrite.
    pub fn keep(&mut self, node: NodeRef<'_, T>, kids: &[NodeId]) -> NodeId {
        if !self.collect(|k| k.many(kids)) {
            return self.fail(BuildError::InvalidId);
        }
        let h = head(node.buf, node.pos);
        if h.n != self.kids.len() {
            return self.fail(BuildError::ChildCount);
        }
        let from = node.buf.len().saturating_sub(h.r.remaining());
        let data = node.buf.get(from..node_end::<T>(node.buf, node.pos)).unwrap_or(&[]);
        self.emit(|w| w.bytes(data))
    }

    /// Reads back what was built (a parser inspecting its left operand). `None` for an invalid id.
    pub fn node(&self, id: NodeId) -> Option<NodeRef<'_, T>> {
        Some(NodeRef::new(&self.bytes, self.resolve(id)?))
    }

    /// The id of a node reached by reading this builder; `None` for a node of anything else.
    pub fn id_of(&self, node: NodeRef<'_, T>) -> Option<NodeId> {
        let mine = core::ptr::eq(node.buf.as_ptr(), self.bytes.as_ptr()) && node.buf.len() <= self.bytes.len();
        if mine && node.pos < self.bytes.len() { Some(self.id(node.pos)) } else { None }
    }

    /// One allocation and one memcpy of the root's subtree. Leaves the builder cleared, capacity kept.
    /// `Err` if `root` is invalid or any earlier call was given an invalid id or a wrong child count.
    pub fn finish(&mut self, root: NodeId) -> Result<Tree<T>, BuildError> {
        let result = match (self.err, self.resolve(root)) {
            (Some(e), _) => Err(e),
            (None, None) => Err(BuildError::InvalidId),
            (None, Some(pos)) => {
                let (start, end) = self.range(pos);
                self.bytes.truncate(end);
                put_trailer(&mut self.bytes, end.saturating_sub(pos));
                Ok(Tree::from_arc(Arc::from(self.bytes.get(start..).unwrap_or(&[]))))
            }
        };
        self.clear();
        result
    }

    /// Drops node `id` with its whole subtree and everything pushed after it; those ids become invalid.
    /// For a parser that merges or discards finished nodes. An invalid `id` sets `InvalidId`.
    pub fn truncate(&mut self, id: NodeId) {
        let Some(pos) = self.resolve(id) else {
            self.fail(BuildError::InvalidId);
            return;
        };
        let (cut, _) = self.range(pos);
        self.bytes.truncate(cut);
        self.retire(cut);
    }

    /// After the bytes from `cut` on were dropped or replaced: forgets the finished subtrees there and
    /// retires every id at or after `cut`.
    fn retire(&mut self, cut: usize) {
        while self.open.last().is_some_and(|e| e.end > cut) {
            self.open.pop();
        }
        // Older stamps keep only the ids below every cut made since they were current.
        for e in self.retired.iter_mut().rev() {
            if e.1 <= cut {
                break;
            }
            e.1 = cut;
        }
        self.retired.push((self.stamp, cut));
        self.stamp = fresh_stamp();
    }

    /// Empties the builder, keeping its capacity. Also clears a pending error.
    pub fn clear(&mut self) {
        self.bytes.clear();
        self.open.clear();
        self.retired.clear();
        self.kids.clear();
        self.stamp = fresh_stamp();
        self.epoch = self.epoch.wrapping_add(1);
        self.err = None;
    }

    /// Bytes written so far, dead ones included.
    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    // ----- used by `Tree::rewrite` -----

    pub(crate) fn epoch(&self) -> usize {
        self.epoch
    }

    pub(crate) fn error(&self) -> Option<BuildError> {
        self.err
    }

    /// Where the `n` newest finished subtrees start (the end of the buffer for `n == 0`).
    pub(crate) fn base_of_top(&self, n: usize) -> usize {
        if n == 0 {
            return self.bytes.len();
        }
        self.open.len().checked_sub(n).and_then(|i| self.open.get(i)).map_or(self.bytes.len(), |e| e.start)
    }

    /// Makes the subtree of `id` the only thing from `base` to the end of the buffer, as one finished
    /// subtree, and returns its (possibly new) id. Anything else that was pushed after `base` is dropped,
    /// so a rewrite that replaces a node by one of its children leaves no dead bytes behind.
    pub(crate) fn settle(&mut self, base: usize, id: NodeId) -> NodeId {
        let Some(pos) = self.resolve(id) else { return self.fail(BuildError::InvalidId) };
        let (s, e) = self.range(pos);
        let base = base.min(self.bytes.len());
        if s < base {
            // The result is an older node: append a copy, as an out-of-order child would be.
            let at = self.bytes.len();
            self.bytes.extend_from_within(s.min(e)..e);
            let root = at.saturating_add(pos.saturating_sub(s));
            self.open.push(Open { start: at, root, end: self.bytes.len() });
            return self.id(root);
        }
        if s == base && e == self.bytes.len() {
            // Already in place: only fold the finished subtrees above `base` into this one.
            while self.open.last().is_some_and(|o| o.end > base) {
                self.open.pop();
            }
            self.open.push(Open { start: s, root: pos, end: e });
            return id;
        }
        // Slide the subtree down to `base` (links are relative, so the bytes stay valid) and drop the rest.
        self.bytes.copy_within(s.min(e)..e, base);
        let end = base.saturating_add(e.saturating_sub(s));
        let root = pos.saturating_sub(s.saturating_sub(base));
        self.bytes.truncate(end);
        self.retire(base);
        self.open.push(Open { start: base, root, end });
        self.id(root)
    }

    /// True when the subtree of `id` is byte-identical to a tree body whose root node is `root_len` long.
    pub(crate) fn same_as(&self, id: NodeId, body: &[u8], root_len: usize) -> bool {
        let Some(pos) = self.resolve(id) else { return false };
        if self.err.is_some() {
            return false;
        }
        let (s, e) = self.range(pos);
        e.saturating_sub(pos) == root_len && self.bytes.get(s..e) == Some(body)
    }
}

impl<T: TreeNode> Default for TreeBuilder<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: TreeNode> fmt::Debug for TreeBuilder<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TreeBuilder").field("byte_len", &self.bytes.len()).field("error", &self.err).finish()
    }
}

/// Reusable scratch space of [`Tree::rewrite`]: a [`TreeBuilder`] and the stack of rewritten child ids.
/// Keep one for a whole pass over many trees; after the first trees it allocates nothing.
pub struct Rewriter<T: TreeNode> {
    builder: TreeBuilder<T>,
    kids: Vec<NodeId>,
}

impl<T: TreeNode> Rewriter<T> {
    /// An empty scratch space. Allocates nothing.
    pub fn new() -> Self {
        Rewriter { builder: TreeBuilder::new(), kids: Vec::new() }
    }

    pub(crate) fn parts(&mut self) -> (&mut TreeBuilder<T>, &mut Vec<NodeId>) {
        (&mut self.builder, &mut self.kids)
    }
}

impl<T: TreeNode> Default for Rewriter<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: TreeNode> fmt::Debug for Rewriter<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Rewriter").field("builder", &self.builder).finish()
    }
}
