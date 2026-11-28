// smcstylus-varenum – Items, the view of a list field.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! [`Items`]: the view of a list field, over packed bytes or over a borrowed slice.

use crate::pack::{Pack, Reader, Writer};
use core::fmt;
use core::iter::FusedIterator;

/// View of a list (`Vec<T>` field). Wraps either packed bytes or a borrowed `&[T]`; both read the same.
/// `Copy`, three words, covariant in `'a`.
///
/// ```
/// use smcstylus_varenum::{Items, VarVec};
///
/// let mut v = VarVec::<Vec<u32>>::new();
/// v.push(vec![1, 2, 300]);
/// let packed: Items<'_, u32> = v.get(0).unwrap();
/// let owned = [1u32, 2, 300];
/// assert_eq!(packed, Items::from_slice(&owned));
/// assert_eq!(packed.get(2), Some(300));
/// assert_eq!(packed.iter().sum::<u32>(), 303);
/// ```
pub struct Items<'a, T: Pack> {
    repr: Repr<'a, T>,
}

enum Repr<'a, T> {
    /// Owned elements, borrowed.
    Slice(&'a [T]),
    /// The encoded elements, back to back, and their count.
    Packed(&'a [u8], usize),
}

impl<T> Clone for Repr<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Copy for Repr<'_, T> {}

impl<T: Pack> Clone for Items<'_, T> {
    #[inline]
    fn clone(&self) -> Self {
        *self
    }
}
impl<T: Pack> Copy for Items<'_, T> {}

impl<T: Pack> Default for Items<'_, T> {
    /// The empty list.
    #[inline]
    fn default() -> Self {
        Items { repr: Repr::Slice(&[]) }
    }
}

impl<'a, T: Pack> Items<'a, T> {
    /// A view over owned elements: what `as_view` returns for a `Vec<T>` and what builders accept.
    #[inline]
    pub fn from_slice(s: &'a [T]) -> Self {
        Items { repr: Repr::Slice(s) }
    }

    /// Number of elements. O(1).
    #[inline]
    pub fn len(&self) -> usize {
        match self.repr {
            Repr::Slice(s) => s.len(),
            Repr::Packed(_, n) => n,
        }
    }

    /// True when the list has no elements.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Iterates over the element views, front to back.
    #[inline]
    pub fn iter(&self) -> ItemsIter<'a, T> {
        ItemsIter {
            repr: match self.repr {
                Repr::Slice(s) => IterRepr::Slice(s.iter()),
                Repr::Packed(b, n) => IterRepr::Packed(Reader::new(b), n),
            },
        }
    }

    /// Element `i`. O(1) for a borrowed slice or when `T::SIZE` is known; otherwise O(i) skips.
    #[inline]
    pub fn get(&self, i: usize) -> Option<T::View<'a>> {
        match self.repr {
            Repr::Slice(s) => s.get(i).map(T::as_view),
            Repr::Packed(b, n) => {
                if i >= n {
                    return None;
                }
                match T::SIZE {
                    Some(size) => {
                        let at = i.checked_mul(size)?;
                        Some(T::view(&mut Reader::new(b.get(at..)?)))
                    }
                    None => self.iter().nth(i),
                }
            }
        }
    }

    /// The first element.
    #[inline]
    pub fn first(&self) -> Option<T::View<'a>> {
        self.get(0)
    }

    /// The last element. O(1) for a borrowed slice or when `T::SIZE` is known; otherwise O(len) skips.
    #[inline]
    pub fn last(&self) -> Option<T::View<'a>> {
        self.get(self.len().checked_sub(1)?)
    }

    /// Owned copies of the elements.
    pub fn to_vec(&self) -> Vec<T> {
        // The length never exceeds the encoded byte count, so this reservation is bounded by the input.
        self.iter().map(T::unpack).collect()
    }

    /// Writes this list as a `Vec<T>` field: count, then (variable-size elements only) the byte length of
    /// the elements, then the elements.
    pub(crate) fn pack_list(self, w: &mut Writer<'_>) {
        // An element must take at least one byte, so that a decoded count is bounded by the bytes left.
        const { assert!(!matches!(T::SIZE, Some(0)), "a list element type must encode to at least one byte") };
        let n = self.len();
        w.varint(n as u64);
        if n == 0 {
            return;
        }
        match (T::SIZE, self.repr) {
            // Already encoded and fixed-size: the bytes are the elements.
            (Some(_), Repr::Packed(b, _)) => w.bytes(b),
            // ponytail: owned byte strings go through `T::pack` one element at a time; a `&[T]` cannot be
            // viewed as `&[u8]` without unsafe. Add a bulk path if large inline byte strings ever show up
            // in a profile.
            (Some(_), Repr::Slice(_)) => {
                for x in self.iter() {
                    T::pack(x, w);
                }
            }
            (None, _) => {
                let body = w.frame_begin();
                for x in self.iter() {
                    T::pack(x, w);
                }
                w.frame_end(body);
            }
        }
    }

    /// Reads a `Vec<T>` field. Total: the count is clamped to what the remaining bytes can hold.
    #[inline]
    pub(crate) fn view_list(r: &mut Reader<'a>) -> Self {
        const { assert!(!matches!(T::SIZE, Some(0)), "a list element type must encode to at least one byte") };
        let n = r.varint_usize();
        if n == 0 {
            return Items::default();
        }
        match T::SIZE {
            Some(size) => {
                let bytes = r.bytes(n.saturating_mul(size));
                let whole = bytes.len().checked_div(size).unwrap_or(0);
                Items { repr: Repr::Packed(bytes, whole) }
            }
            None => {
                let len = r.varint_usize();
                let bytes = r.bytes(len);
                Items { repr: Repr::Packed(bytes, n.min(bytes.len())) }
            }
        }
    }

    /// Advances past a `Vec<T>` field without decoding any element.
    #[inline]
    pub(crate) fn skip_list(r: &mut Reader<'_>) {
        let n = r.varint_usize();
        if n == 0 {
            return;
        }
        let len = match T::SIZE {
            Some(size) => n.saturating_mul(size),
            None => r.varint_usize(),
        };
        r.bytes(len);
    }
}

impl<'a> Items<'a, u8> {
    /// The bytes themselves, no copy.
    #[inline]
    pub fn as_bytes(&self) -> &'a [u8] {
        match self.repr {
            Repr::Slice(s) => s,
            Repr::Packed(b, _) => b,
        }
    }
}

impl core::ops::Deref for Items<'_, u8> {
    type Target = [u8];
    #[inline]
    fn deref(&self) -> &[u8] {
        self.as_bytes()
    }
}

impl<'a, T: Pack> IntoIterator for Items<'a, T> {
    type Item = T::View<'a>;
    type IntoIter = ItemsIter<'a, T>;
    #[inline]
    fn into_iter(self) -> ItemsIter<'a, T> {
        self.iter()
    }
}

impl<'a, T: Pack> IntoIterator for &Items<'a, T> {
    type Item = T::View<'a>;
    type IntoIter = ItemsIter<'a, T>;
    #[inline]
    fn into_iter(self) -> ItemsIter<'a, T> {
        self.iter()
    }
}

impl<T: Pack> fmt::Debug for Items<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl<T: Pack> PartialEq for Items<'_, T> {
    /// Same length and pairwise equal views, whatever the representation of each side.
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().zip(other.iter()).all(|(a, b)| a == b)
    }
}

/// Iterator over the views of an [`Items`] list. Forward only.
pub struct ItemsIter<'a, T: Pack> {
    repr: IterRepr<'a, T>,
}

enum IterRepr<'a, T> {
    Slice(core::slice::Iter<'a, T>),
    /// Reader at the next element, and the number of elements left.
    Packed(Reader<'a>, usize),
}

impl<T: Pack> Clone for ItemsIter<'_, T> {
    fn clone(&self) -> Self {
        ItemsIter {
            repr: match &self.repr {
                IterRepr::Slice(it) => IterRepr::Slice(it.clone()),
                IterRepr::Packed(r, n) => IterRepr::Packed(*r, *n),
            },
        }
    }
}

impl<'a, T: Pack> Iterator for ItemsIter<'a, T> {
    type Item = T::View<'a>;

    #[inline]
    fn next(&mut self) -> Option<T::View<'a>> {
        match &mut self.repr {
            IterRepr::Slice(it) => it.next().map(T::as_view),
            IterRepr::Packed(r, left) => {
                *left = left.checked_sub(1)?;
                Some(T::view(r))
            }
        }
    }

    #[inline]
    fn nth(&mut self, n: usize) -> Option<T::View<'a>> {
        match &mut self.repr {
            IterRepr::Slice(it) => it.nth(n).map(T::as_view),
            IterRepr::Packed(r, left) => {
                let skipped = n.min(*left);
                for _ in 0..skipped {
                    T::skip(r);
                }
                *left = left.saturating_sub(skipped);
                *left = left.checked_sub(1)?;
                Some(T::view(r))
            }
        }
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = match &self.repr {
            IterRepr::Slice(it) => it.len(),
            IterRepr::Packed(_, left) => *left,
        };
        (n, Some(n))
    }
}

impl<T: Pack> ExactSizeIterator for ItemsIter<'_, T> {}
impl<T: Pack> FusedIterator for ItemsIter<'_, T> {}

impl<T: Pack> fmt::Debug for ItemsIter<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ItemsIter").field("left", &self.len()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn packed<T: Pack>(v: &[T], buf: &mut Vec<u8>) {
        Items::from_slice(v).pack_list(&mut Writer::new(buf));
    }

    #[test]
    fn three_words() {
        assert_eq!(size_of::<Items<'_, String>>(), 3 * size_of::<usize>());
        assert_eq!(size_of::<Items<'_, u8>>(), 3 * size_of::<usize>());
    }

    #[test]
    fn both_representations_read_the_same() {
        let own: Vec<String> = ["a", "", "ccc", "dddd"].iter().map(|s| s.to_string()).collect();
        let mut buf = Vec::new();
        packed(&own, &mut buf);
        let p = <Vec<String> as Pack>::view(&mut Reader::new(&buf));
        let s = Items::from_slice(&own);
        assert_eq!(p, s);
        assert_eq!(s, p);
        assert_eq!(p.len(), 4);
        assert_eq!(format!("{p:?}"), format!("{own:?}"));
        for i in 0..6 {
            assert_eq!(p.get(i), s.get(i));
            assert_eq!(p.get(i), own.get(i).map(|x| x.as_str()));
            assert_eq!(p.iter().nth(i), s.iter().nth(i));
        }
        assert_eq!(p.first(), Some("a"));
        assert_eq!(p.last(), Some("dddd"));
        assert_eq!(p.to_vec(), own);
        assert_eq!(p.iter().len(), 4);
        let mut it = p.iter();
        it.next();
        assert_eq!(it.len(), 3);
        assert_eq!(it.clone().collect::<Vec<_>>(), ["", "ccc", "dddd"]);
        // Re-packing a packed view gives the same bytes.
        let mut again = Vec::new();
        p.pack_list(&mut Writer::new(&mut again));
        assert_eq!(again, buf);
    }

    #[test]
    fn fixed_size_elements() {
        let own = [1.5f64, -2.0, 0.0];
        let mut buf = Vec::new();
        packed(&own, &mut buf);
        assert_eq!(buf.len(), 1 + 24);
        let p = <Vec<f64> as Pack>::view(&mut Reader::new(&buf));
        assert_eq!(p, Items::from_slice(&own));
        assert_eq!(p.get(2), Some(0.0));
        assert_eq!(p.get(3), None);
        assert_eq!(p.last(), Some(0.0));
        let mut again = Vec::new();
        p.pack_list(&mut Writer::new(&mut again));
        assert_eq!(again, buf);
    }

    #[test]
    fn bytes() {
        let own = b"hello".to_vec();
        let mut buf = Vec::new();
        packed(&own, &mut buf);
        let p = <Vec<u8> as Pack>::view(&mut Reader::new(&buf));
        assert_eq!(p.as_bytes(), b"hello");
        assert_eq!(&*p, b"hello");
        assert_eq!(Items::from_slice(&own).as_bytes(), b"hello");
        assert_eq!(p.len(), 5);
    }

    #[test]
    fn empty_and_default() {
        let d = Items::<String>::default();
        assert!(d.is_empty());
        assert_eq!(d.first(), None);
        assert_eq!(d.last(), None);
        assert_eq!(d.iter().next(), None);
        assert_eq!(d, Items::from_slice(&[]));
    }
}
