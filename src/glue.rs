// smcstylus-varenum – hidden support items called by derive output.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! What derive output calls. **Not API**: covered by the exact version pin between the runtime crate and
//! the derive crate, and free to change in any release.

use crate::pack::{Reader, Writer};
use crate::tree::{BAD, Children, NodeRef, Rows, TreeNode, child_at, head, width};
use core::marker::PhantomData;

pub use crate::builder::KidIds;

/// `size * n`, for arrays and ranges.
pub const fn size_mul(size: Option<usize>, n: usize) -> Option<usize> {
    match size {
        Some(s) => s.checked_mul(n),
        None => None,
    }
}

/// The sum of the parts, when every part has a known size.
pub const fn size_sum(mut parts: &[Option<usize>]) -> Option<usize> {
    let mut total = 0usize;
    while let Some((part, rest)) = parts.split_first() {
        let Some(size) = *part else { return None };
        let Some(sum) = total.checked_add(size) else { return None };
        total = sum;
        parts = rest;
    }
    Some(total)
}

/// The size of an enum: one tag byte plus the variant size, when all variants have the same known size.
pub const fn size_enum(variants: &[Option<usize>]) -> Option<usize> {
    let Some((first, mut rest)) = variants.split_first() else { return None };
    let Some(size) = *first else { return None };
    while let Some((next, tail)) = rest.split_first() {
        match *next {
            Some(s) if s == size => {}
            _ => return None,
        }
        rest = tail;
    }
    size.checked_add(1)
}

/// A reader with nothing to read: every `view` on it gives the type's zero value.
#[inline]
pub fn empty<'a>() -> Reader<'a> {
    Reader::new(&[])
}

/// Compact float: one length byte, then the bit pattern's bytes from the most significant, with trailing
/// zero bytes dropped. Bit-exact.
#[inline]
fn compact_pack(be: &[u8], w: &mut Writer<'_>) {
    let n = be.iter().rposition(|&b| b != 0).map_or(0, |i| i.saturating_add(1));
    w.u8(n as u8);
    w.bytes(be.get(..n).unwrap_or(be));
}

#[inline]
fn compact_view<const N: usize>(r: &mut Reader<'_>) -> [u8; N] {
    let n = usize::from(r.u8()).min(N);
    let s = r.bytes(n);
    let mut be = [0u8; N];
    // Common integral constants have only one or two significant bytes.
    if let Some(dst) = be.get_mut(..s.len()) {
        match (dst, s) {
            ([x], [a]) => *x = *a,
            ([x, y], [a, b]) => {
                *x = *a;
                *y = *b;
            }
            (dst, src) => dst.copy_from_slice(src),
        }
    }
    be
}

/// Writes a `#[varenum(compact)]` `f64`.
#[inline]
pub fn compact_f64_pack(v: f64, w: &mut Writer<'_>) {
    compact_pack(&v.to_bits().to_be_bytes(), w);
}

/// Reads a `#[varenum(compact)]` `f64`.
#[inline]
pub fn compact_f64_view(r: &mut Reader<'_>) -> f64 {
    f64::from_bits(u64::from_be_bytes(compact_view::<8>(r)))
}

/// Writes a `#[varenum(compact)]` `f32`.
#[inline]
pub fn compact_f32_pack(v: f32, w: &mut Writer<'_>) {
    compact_pack(&v.to_bits().to_be_bytes(), w);
}

/// Reads a `#[varenum(compact)]` `f32`.
#[inline]
pub fn compact_f32_view(r: &mut Reader<'_>) -> f32 {
    f32::from_bits(u32::from_be_bytes(compact_view::<4>(r)))
}

/// Skips a compact float of at most `max` bytes.
#[inline]
pub fn compact_skip(r: &mut Reader<'_>, max: usize) {
    let n = usize::from(r.u8()).min(max);
    r.bytes(n);
}

/// Writes the presence byte of an `Option<Box<Self>>` field.
#[inline]
pub fn put_present(w: &mut Writer<'_>, present: bool) {
    w.u8(u8::from(present));
}

/// Writes the child count of a `Vec<Self>` field.
#[inline]
pub fn put_count(w: &mut Writer<'_>, n: usize) {
    w.varint(n as u64);
}

/// Writes the row count and the row lengths of a `Vec<Vec<Self>>` field.
pub fn put_rows<X>(w: &mut Writer<'_>, rows: &[Vec<X>]) {
    w.varint(rows.len() as u64);
    for row in rows {
        w.varint(row.len() as u64);
    }
}

/// Skips the data of a `Vec<Vec<Self>>` field: the row count and that many row lengths.
pub fn skip_rows(r: &mut Reader<'_>) {
    let rows = r.varint_usize().min(r.remaining());
    for _ in 0..rows {
        r.varint();
    }
}

/// Skips a varint (the child count of a `Vec<Self>` field).
#[inline]
pub fn skip_count(r: &mut Reader<'_>) {
    r.varint();
}

/// Skips one byte (a tag or a presence byte).
#[inline]
pub fn skip_byte(r: &mut Reader<'_>) {
    r.u8();
}

/// Decoding position inside one node: the link table on one side, the tag and data on the other.
pub struct Cursor<'a, T: TreeNode> {
    buf: &'a [u8],
    pos: usize,
    /// Offset of the next unread link.
    at: usize,
    /// Links not handed out yet.
    left: usize,
    wcode: usize,
    r: Reader<'a>,
    _t: PhantomData<fn() -> T>,
}

impl<'a, T: TreeNode> Cursor<'a, T> {
    #[inline]
    pub(crate) fn new(node: NodeRef<'a, T>) -> Self {
        Self::at(node.buf, node.pos)
    }

    #[inline]
    pub(crate) fn at(buf: &'a [u8], pos: usize) -> Self {
        let h = head(buf, pos);
        Cursor { buf, pos, at: h.at, left: h.n, wcode: h.wcode, r: h.r, _t: PhantomData }
    }

    #[inline]
    pub(crate) fn links_left(&self) -> usize {
        self.left
    }

    /// The reader over the node's tag and data.
    #[inline]
    pub fn reader(&mut self) -> &mut Reader<'a> {
        &mut self.r
    }

    /// Reads the variant tag.
    #[inline]
    pub fn tag(&mut self) -> u8 {
        self.r.u8()
    }

    /// Takes the next `n` links (clamped to what the table still holds).
    #[inline]
    fn take(&mut self, n: usize) -> Children<'a, T> {
        let n = n.min(self.left);
        let kids = Children::new(self.buf, self.pos, self.at, n, self.wcode);
        self.at = self.at.saturating_add(n.saturating_mul(width(self.wcode)));
        self.left = self.left.saturating_sub(n);
        kids
    }

    /// A `Box<Self>` field: the next link. `None` when the table is exhausted (corrupted bytes).
    #[inline]
    pub fn child(&mut self) -> Option<NodeRef<'a, T>> {
        if self.left == 0 {
            return None;
        }
        let c = child_at(self.buf, self.pos, self.at, self.wcode, 0);
        self.at = self.at.saturating_add(width(self.wcode));
        self.left = self.left.saturating_sub(1);
        Some(NodeRef::new(self.buf, c))
    }

    /// An `Option<Box<Self>>` field: a presence byte in the data, then a link when present.
    /// Outer `None` when the table is exhausted.
    #[inline]
    pub fn opt_child(&mut self) -> Option<Option<NodeRef<'a, T>>> {
        if self.r.u8() == 0 { Some(None) } else { self.child().map(Some) }
    }

    /// A `Vec<Self>` field: a count in the data, then that many links.
    #[inline]
    pub fn children(&mut self) -> Children<'a, T> {
        let n = self.r.varint_usize();
        self.take(n)
    }

    /// A `Vec<Vec<Self>>` field: the row count and row lengths in the data; all rows share the link table.
    pub fn rows(&mut self) -> Rows<'a, T> {
        // Every row length takes at least one byte, so the row count is bounded by the bytes left.
        let rows = self.r.varint_usize().min(self.r.remaining());
        let counts = self.r.rest();
        let mut total = 0usize;
        for _ in 0..rows {
            total = total.saturating_add(self.r.varint_usize());
        }
        Rows::new(self.take(total), counts, rows)
    }
}

impl<T: TreeNode> core::fmt::Debug for Cursor<'_, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Cursor").field("pos", &self.pos).finish()
    }
}

/// The already built children of the node being unpacked, in order.
pub struct Built<'x, T> {
    kids: std::vec::Drain<'x, T>,
}

impl<'x, T: TreeNode> Built<'x, T> {
    pub(crate) fn new(kids: std::vec::Drain<'x, T>) -> Self {
        Built { kids }
    }

    /// A `Box<Self>` field. `None` when no child is left (corrupted bytes).
    #[inline]
    pub fn one(&mut self) -> Option<Box<T>> {
        self.kids.next().map(Box::new)
    }

    /// An `Option<Box<Self>>` field. Outer `None` when a child is announced but none is left.
    #[inline]
    pub fn opt(&mut self, c: &mut Cursor<'_, T>) -> Option<Option<Box<T>>> {
        if c.reader().u8() == 0 { Some(None) } else { self.one().map(Some) }
    }

    /// A `Vec<Self>` field.
    #[inline]
    pub fn many(&mut self, c: &mut Cursor<'_, T>) -> Vec<T> {
        let n = c.reader().varint_usize();
        self.kids.by_ref().take(n).collect()
    }

    /// A `Vec<Vec<Self>>` field.
    pub fn rows(&mut self, c: &mut Cursor<'_, T>) -> Vec<Vec<T>> {
        let rows = c.reader().varint_usize().min(c.reader().remaining());
        let mut out = Vec::new();
        for _ in 0..rows {
            let n = c.reader().varint_usize();
            out.push(self.kids.by_ref().take(n).collect());
        }
        out
    }
}

impl<T> core::fmt::Debug for Built<'_, T> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Built").field("left", &self.kids.len()).finish()
    }
}

/// A child handle that points nowhere: what the fallback leaf of a type holds for a `Box`-free shape.
#[inline]
pub fn no_node<'a, T: TreeNode>() -> NodeRef<'a, T> {
    NodeRef::new(&[], BAD)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn compact64(v: f64) -> Vec<u8> {
        let mut buf = Vec::new();
        compact_f64_pack(v, &mut Writer::new(&mut buf));
        let mut r = Reader::new(&buf);
        assert_eq!(compact_f64_view(&mut r).to_bits(), v.to_bits(), "{v}");
        assert_eq!(r.remaining(), 0);
        let mut r = Reader::new(&buf);
        compact_skip(&mut r, 8);
        assert_eq!(r.remaining(), 0);
        buf
    }

    #[test]
    fn compact_floats() {
        assert_eq!(compact64(0.0), [0]);
        assert_eq!(compact64(2.0), [1, 0x40]);
        assert_eq!(compact64(1.0), [2, 0x3F, 0xF0]);
        assert_eq!(compact64(0.1).len(), 9);
        assert_eq!(compact64(-0.0), [1, 0x80]);
        assert_eq!(compact64(f64::MAX).len(), 9);
        compact64(f64::MIN_POSITIVE);
        compact64(5e-324); // smallest subnormal: only the last byte is set
        assert_eq!(compact64(5e-324).len(), 9);
        compact64(f64::INFINITY);
        compact64(f64::NEG_INFINITY);
        for bits in [0x7FF8_0000_0000_0001u64, 0xFFF0_0000_DEAD_BEEF, 0x7FF0_0000_0000_0001] {
            compact64(f64::from_bits(bits)); // NaN payloads survive bit for bit
        }
        for v in [1.5f32, 0.0, -0.0, f32::MAX, f32::NAN, 1e-45] {
            let mut buf = Vec::new();
            compact_f32_pack(v, &mut Writer::new(&mut buf));
            assert_eq!(compact_f32_view(&mut Reader::new(&buf)).to_bits(), v.to_bits());
            let mut r = Reader::new(&buf);
            compact_skip(&mut r, 4);
            assert_eq!(r.remaining(), 0);
        }
    }

    #[test]
    fn compact_is_total() {
        // A length byte larger than the type, and a truncated body.
        assert_eq!(compact_f64_view(&mut Reader::new(&[200, 0x40])), 2.0);
        assert_eq!(compact_f32_view(&mut Reader::new(&[9])), 0.0);
        assert_eq!(compact_f64_view(&mut Reader::new(&[])), 0.0);
    }

    #[test]
    fn sizes() {
        assert_eq!(size_sum(&[]), Some(0));
        assert_eq!(size_sum(&[Some(1), Some(8)]), Some(9));
        assert_eq!(size_sum(&[Some(1), None]), None);
        assert_eq!(size_enum(&[]), None);
        assert_eq!(size_enum(&[Some(0), Some(0)]), Some(1));
        assert_eq!(size_enum(&[Some(8), Some(4)]), None);
        assert_eq!(size_mul(Some(8), 3), Some(24));
        assert_eq!(size_mul(Some(usize::MAX), 2), None);
    }
}
