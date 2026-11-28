// smcstylus-varenum – VarVec, a packed vector.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! [`VarVec`]: a packed vector where element `i` takes the bytes of its own encoding.

use crate::pack::{Pack, Reader, Writer};
use crate::tree::clamp;
use core::borrow::Borrow;
use core::fmt;
use core::hash::{Hash, Hasher};
use core::iter::FusedIterator;
use core::marker::PhantomData;
use core::ops::RangeBounds;
use std::collections::TryReserveError;

/// Elements per checkpoint. Private: the API only promises "a bounded scan".
///
/// Chosen by the benchmark (2026-11-29): on PDF operators a random `get` takes about 170-208 ns at 16,
/// 105-128 ns at 8, 70-90 ns at 4 and 42-56 ns with a checkpoint per element, for 0.5, 1, 2 and 8 bytes of
/// index per element. Four keeps the index at about 5% of the data.
const STRIDE: usize = 4;

/// Packed vector: element `i` takes the bytes of its own encoding. Elements are written back to back;
/// a private checkpoint every few elements (4 today) gives positional access.
///
/// ```
/// use smcstylus_varenum::VarVec;
///
/// let mut v = VarVec::<Option<String>>::new();
/// let a = v.push(Some(String::from("first")));
/// let b = v.push(None);
/// assert_eq!((a, b, v.len()), (0, 1, 2));
/// assert_eq!(v.byte_len(), 7 + 1);
/// assert_eq!(v.get(0), Some(Some("first")));
/// assert_eq!(v.last(), Some(None));
/// assert_eq!(v.iter().rev().count(), 2);
/// ```
///
/// - An index is a stable identifier while the vector is not truncated, popped, retained or `set`.
/// - A view borrows the vector, so the borrow checker forbids `push` while a view is alive; `push`
///   between reads is fine (worklists).
/// - `len()` is the position marker: `let mark = v.len(); ...; v.range(mark..); v.truncate(mark)`.
/// - There is no `insert` or `remove`.
pub struct VarVec<T: Pack> {
    bytes: Vec<u8>,
    /// `marks[j]` is the byte offset of element `STRIDE * (j + 1)`. Element 0 is always at offset 0, so
    /// its checkpoint is not stored. Empty when `T::SIZE` is known.
    marks: Vec<usize>,
    len: usize,
    /// Byte offset of the last element (0 when empty).
    last: usize,
    _t: PhantomData<fn() -> T>,
}

impl<T: Pack> VarVec<T> {
    /// An empty vector. Allocates nothing.
    pub const fn new() -> Self {
        VarVec { bytes: Vec::new(), marks: Vec::new(), len: 0, last: 0, _t: PhantomData }
    }

    /// An empty vector with room for `bytes` encoded bytes. The unit is bytes, not elements.
    pub fn with_capacity_bytes(bytes: usize) -> Self {
        VarVec { bytes: Vec::with_capacity(bytes), ..Self::new() }
    }

    /// Reserves room for `bytes` more encoded bytes. The unit is bytes, not elements.
    pub fn reserve_bytes(&mut self, bytes: usize) {
        self.bytes.reserve(bytes);
    }

    /// Like [`reserve_bytes`](Self::reserve_bytes), but reports an allocation failure instead of aborting.
    pub fn try_reserve_bytes(&mut self, bytes: usize) -> Result<(), TryReserveError> {
        self.bytes.try_reserve(bytes)
    }

    /// Gives unused capacity back to the allocator.
    pub fn shrink_to_fit(&mut self) {
        self.bytes.shrink_to_fit();
        self.marks.shrink_to_fit();
    }

    /// Appends an owned value (`v.push(seg)` or `v.push(&op)`). Returns the element's index.
    /// Amortized O(size).
    #[inline]
    pub fn push(&mut self, value: impl Borrow<T>) -> usize {
        self.push_view(value.borrow().as_view())
    }

    /// Appends from a view (of an owned value or of another packed element). Returns the index.
    #[inline]
    pub fn push_view(&mut self, view: T::View<'_>) -> usize {
        let index = self.len;
        if T::SIZE.is_none() && index > 0 && index % STRIDE == 0 {
            self.marks.push(self.bytes.len());
        }
        self.last = self.bytes.len();
        T::pack(view, &mut Writer::new(&mut self.bytes));
        self.len = index.wrapping_add(1);
        index
    }

    /// Like `push`, but measures the encoding first and reserves fallibly. On `Err` the vector is
    /// unchanged.
    pub fn try_push(&mut self, value: impl Borrow<T>) -> Result<usize, TryReserveError> {
        let view = value.borrow().as_view();
        let mut none = Vec::new();
        let mut measure = Writer::measuring(&mut none);
        T::pack(view, &mut measure);
        let size = measure.counted();
        self.bytes.try_reserve(size)?;
        self.marks.try_reserve(1)?;
        Ok(self.push_view(view))
    }

    /// Appends every view of an iterator.
    pub fn extend_views<'v>(&mut self, views: impl IntoIterator<Item = T::View<'v>>) {
        for view in views {
            self.push_view(view);
        }
    }

    /// Appends the elements `src` still has to yield as raw bytes: one memcpy plus index upkeep, no
    /// decoding. `src` comes from another vector: `out.extend_from(ops.range(i..j))`.
    pub fn extend_from(&mut self, src: Iter<'_, T>) {
        let count = src.back.saturating_sub(src.front);
        if count == 0 {
            return;
        }
        let from = src.v.offset_of(src.front);
        let to = src.v.offset_of(src.back);
        let base = self.bytes.len();
        self.bytes.extend_from_slice(src.v.bytes.get(from..to).unwrap_or(&[]));
        if T::SIZE.is_none() {
            // Checkpoints fall on the new elements whose index here is a multiple of the stride.
            let first = self.len.next_multiple_of(STRIDE).max(STRIDE);
            let end = self.len.saturating_add(count);
            let mut index = first;
            while index < end {
                let k = index.saturating_sub(self.len);
                let at = src.v.offset_of(src.front.saturating_add(k));
                self.marks.push(base.saturating_add(at.saturating_sub(from)));
                index = index.saturating_add(STRIDE);
            }
        }
        let last = src.v.offset_of(src.back.saturating_sub(1));
        self.last = base.saturating_add(last.saturating_sub(from));
        self.len = self.len.saturating_add(count);
    }

    /// Number of elements. O(1).
    #[inline]
    pub fn len(&self) -> usize {
        self.len
    }

    /// True when the vector has no elements.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Encoded bytes of all elements.
    #[inline]
    pub fn byte_len(&self) -> usize {
        self.bytes.len()
    }

    /// Allocated bytes: the capacity of the element bytes plus the checkpoints.
    pub fn heap_bytes(&self) -> usize {
        self.bytes.capacity().saturating_add(self.marks.capacity().saturating_mul(size_of::<usize>()))
    }

    /// Byte offset of element `i`; the end of the bytes for `i >= len`.
    fn offset_of(&self, i: usize) -> usize {
        if i >= self.len {
            return self.bytes.len();
        }
        if let Some(size) = T::SIZE {
            return i.saturating_mul(size);
        }
        let block = i / STRIDE;
        let base = match block.checked_sub(1) {
            None => 0,
            Some(j) => self.marks.get(j).copied().unwrap_or(0),
        };
        let mut r = self.reader(base);
        for _ in 0..i % STRIDE {
            T::skip(&mut r);
        }
        self.bytes.len().saturating_sub(r.remaining())
    }

    #[inline]
    fn reader(&self, at: usize) -> Reader<'_> {
        Reader::new(self.bytes.get(at..).unwrap_or(&[]))
    }

    /// Number of checkpoints a vector of `len` elements holds.
    #[inline]
    fn marks_for(len: usize) -> usize {
        if T::SIZE.is_some() { 0 } else { len.saturating_sub(1) / STRIDE }
    }

    /// Element `i`: one checkpoint load and a bounded scan, at most 3 skips today (O(1) when `T::SIZE` is
    /// known).
    #[inline]
    pub fn get(&self, i: usize) -> Option<T::View<'_>> {
        if i >= self.len {
            return None;
        }
        Some(T::view(&mut self.reader(self.offset_of(i))))
    }

    /// The first element.
    #[inline]
    pub fn first(&self) -> Option<T::View<'_>> {
        if self.len == 0 { None } else { Some(T::view(&mut self.reader(0))) }
    }

    /// The last element. O(1): the start of the last element is kept.
    #[inline]
    pub fn last(&self) -> Option<T::View<'_>> {
        if self.len == 0 { None } else { Some(T::view(&mut self.reader(self.last))) }
    }

    /// Iterates over the element views, front to back (and back to front with `.rev()`).
    #[inline]
    pub fn iter(&self) -> Iter<'_, T> {
        Iter { v: self, front: 0, back: self.len, r: self.reader(0), block: [0; STRIDE], block_id: usize::MAX }
    }

    /// Iterates over a range of positions. Clamped to the length; never panics.
    pub fn range(&self, r: impl RangeBounds<usize>) -> Iter<'_, T> {
        let (front, back) = clamp(r, self.len);
        Iter {
            v: self,
            front,
            back,
            r: self.reader(if front < back { self.offset_of(front) } else { self.bytes.len() }),
            block: [0; STRIDE],
            block_id: usize::MAX,
        }
    }

    /// Owned copies of the elements.
    pub fn to_vec(&self) -> Vec<T> {
        self.iter().map(T::unpack).collect()
    }

    /// Replaces element `i`. O(1) when the new encoding has the same size, otherwise one move of the bytes
    /// after it and a pass over the later checkpoints. Returns false when `i` is out of range.
    pub fn set(&mut self, i: usize, value: impl Borrow<T>) -> bool {
        if i >= self.len {
            return false;
        }
        let a = self.offset_of(i);
        let mut r = self.reader(a);
        T::skip(&mut r);
        let b = self.bytes.len().saturating_sub(r.remaining());
        let old = b.saturating_sub(a);
        // Encode at the end, then bring the new bytes into place.
        let end = self.bytes.len();
        T::pack(value.borrow().as_view(), &mut Writer::new(&mut self.bytes));
        let new = self.bytes.len().saturating_sub(end);
        if new == old {
            self.bytes.copy_within(end.., a);
            self.bytes.truncate(end);
            return true;
        }
        if let Some(tail) = self.bytes.get_mut(a..) {
            tail.rotate_right(new);
        }
        // Now: [.. a][new][old][rest]. Drop the old encoding.
        self.bytes.drain(a.saturating_add(new)..a.saturating_add(new).saturating_add(old));
        // Later elements moved by the size difference.
        let shift = |offset: &mut usize| *offset = offset.wrapping_add(new).wrapping_sub(old);
        if let Some(later) = self.marks.get_mut(i / STRIDE..) {
            later.iter_mut().for_each(shift);
        }
        if i.saturating_add(1) < self.len {
            shift(&mut self.last);
        }
        true
    }

    /// Shortens the vector to `len` elements. Nothing to drop: plain bytes.
    pub fn truncate(&mut self, len: usize) {
        if len >= self.len {
            return;
        }
        let end = self.offset_of(len);
        self.bytes.truncate(end);
        self.len = len;
        self.marks.truncate(Self::marks_for(len));
        self.last = match len.checked_sub(1) {
            Some(i) => self.offset_of(i),
            None => 0,
        };
    }

    /// Removes the last element. Returns false when the vector is empty. No allocation; read `last()`
    /// first when the value is needed. A bounded scan (at most 3 skips today) finds the new last element.
    pub fn pop(&mut self) -> bool {
        let Some(len) = self.len.checked_sub(1) else { return false };
        self.bytes.truncate(self.last);
        self.len = len;
        self.marks.truncate(Self::marks_for(len));
        self.last = match len.checked_sub(1) {
            Some(i) => self.offset_of(i),
            None => 0,
        };
        true
    }

    /// Removes every element. Keeps the allocations.
    pub fn clear(&mut self) {
        self.bytes.clear();
        self.marks.clear();
        self.len = 0;
        self.last = 0;
    }

    /// Keeps the elements for which `f` returns true, in order, in place. One pass.
    ///
    /// If `f` panics the vector is left empty (its elements are plain bytes, so nothing leaks).
    pub fn retain(&mut self, mut f: impl FnMut(T::View<'_>) -> bool) {
        // Work on the parts taken out of `self`, so that a panic in `f` cannot leave the index
        // describing bytes that have been moved.
        let mut bytes = core::mem::take(&mut self.bytes);
        let mut marks = core::mem::take(&mut self.marks);
        let old_len = core::mem::take(&mut self.len);
        self.last = 0;
        marks.clear();
        let (mut read, mut write, mut kept, mut last) = (0usize, 0usize, 0usize, 0usize);
        for _ in 0..old_len {
            let mut r = Reader::new(bytes.get(read..).unwrap_or(&[]));
            let keep = f(T::view(&mut r));
            let next = bytes.len().saturating_sub(r.remaining());
            if keep {
                if T::SIZE.is_none() && kept > 0 && kept % STRIDE == 0 {
                    marks.push(write);
                }
                bytes.copy_within(read..next, write);
                last = write;
                write = write.saturating_add(next.saturating_sub(read));
                kept = kept.saturating_add(1);
            }
            read = next;
        }
        bytes.truncate(write);
        self.bytes = bytes;
        self.marks = marks;
        self.len = kept;
        self.last = last;
    }
}

impl<T: Pack> VarVec<T> {
    /// Test and fuzz hook: wraps arbitrary bytes, length and checkpoints as a vector, to exercise decode
    /// totality.
    #[cfg(any(test, varenum_fuzz))]
    #[doc(hidden)]
    pub fn __from_raw(bytes: &[u8], len: usize, marks: Vec<usize>, last: usize) -> Self {
        VarVec { bytes: bytes.to_vec(), marks, len, last, _t: PhantomData }
    }
}

impl<T: Pack> Default for VarVec<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T: Pack> Clone for VarVec<T> {
    /// Two memcpys.
    fn clone(&self) -> Self {
        VarVec {
            bytes: self.bytes.clone(),
            marks: self.marks.clone(),
            len: self.len,
            last: self.last,
            _t: PhantomData,
        }
    }
}

impl<T: Pack> fmt::Debug for VarVec<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl<T: Pack> PartialEq for VarVec<T> {
    /// By length and bytes. The encoding is canonical, so this is structural equality, except that floats
    /// compare by bit pattern.
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.bytes == other.bytes
    }
}
impl<T: Pack> Eq for VarVec<T> {}

impl<T: Pack> Hash for VarVec<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.len.hash(state);
        self.bytes.hash(state);
    }
}

impl<T: Pack> Extend<T> for VarVec<T> {
    fn extend<I: IntoIterator<Item = T>>(&mut self, iter: I) {
        for value in iter {
            self.push(value);
        }
    }
}

impl<'x, T: Pack> Extend<&'x T> for VarVec<T> {
    fn extend<I: IntoIterator<Item = &'x T>>(&mut self, iter: I) {
        for value in iter {
            self.push(value);
        }
    }
}

impl<T: Pack> FromIterator<T> for VarVec<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        let mut v = VarVec::new();
        v.extend(iter);
        v
    }
}

impl<'x, T: Pack> FromIterator<&'x T> for VarVec<T> {
    fn from_iter<I: IntoIterator<Item = &'x T>>(iter: I) -> Self {
        let mut v = VarVec::new();
        v.extend(iter);
        v
    }
}

impl<'a, T: Pack> IntoIterator for &'a VarVec<T> {
    type Item = T::View<'a>;
    type IntoIter = Iter<'a, T>;
    #[inline]
    fn into_iter(self) -> Iter<'a, T> {
        self.iter()
    }
}

/// Iterator over the views of a [`VarVec`], from either end.
///
/// `nth` and `nth_back` jump through the checkpoints. `next_back` decodes one checkpoint block at a time
/// into a buffer inside the iterator (amortized O(1), no allocation). Clone the iterator to look ahead.
pub struct Iter<'a, T: Pack> {
    v: &'a VarVec<T>,
    /// Index of the next element from the front.
    front: usize,
    /// One past the index of the next element from the back.
    back: usize,
    /// Reader placed on element `front`.
    r: Reader<'a>,
    /// Byte offsets of the elements of block `block_id`, for reverse iteration.
    block: [usize; STRIDE],
    block_id: usize,
}

impl<T: Pack> Clone for Iter<'_, T> {
    fn clone(&self) -> Self {
        Iter { v: self.v, front: self.front, back: self.back, r: self.r, block: self.block, block_id: self.block_id }
    }
}

impl<'a, T: Pack> Iterator for Iter<'a, T> {
    type Item = T::View<'a>;

    #[inline]
    fn next(&mut self) -> Option<T::View<'a>> {
        if self.front >= self.back {
            return None;
        }
        self.front = self.front.wrapping_add(1);
        Some(T::view(&mut self.r))
    }

    fn nth(&mut self, n: usize) -> Option<T::View<'a>> {
        if n >= self.back.saturating_sub(self.front) {
            self.front = self.back;
            return None;
        }
        if n < STRIDE {
            for _ in 0..n {
                T::skip(&mut self.r);
            }
            self.front = self.front.saturating_add(n);
        } else {
            self.front = self.front.saturating_add(n);
            self.r = self.v.reader(self.v.offset_of(self.front));
        }
        self.next()
    }

    #[inline]
    fn size_hint(&self) -> (usize, Option<usize>) {
        let n = self.back.saturating_sub(self.front);
        (n, Some(n))
    }
}

impl<T: Pack> DoubleEndedIterator for Iter<'_, T> {
    fn next_back(&mut self) -> Option<Self::Item> {
        if self.front >= self.back {
            return None;
        }
        self.back = self.back.wrapping_sub(1);
        let i = self.back;
        let at = match T::SIZE {
            Some(size) => i.saturating_mul(size),
            None => {
                let block = i / STRIDE;
                if self.block_id != block {
                    // Decode this block's element offsets once, forward, up to the element asked for.
                    let mut at = self.v.offset_of(block.saturating_mul(STRIDE));
                    let mut r = self.v.reader(at);
                    for slot in self.block.iter_mut().take((i % STRIDE).saturating_add(1)) {
                        *slot = at;
                        T::skip(&mut r);
                        at = self.v.bytes.len().saturating_sub(r.remaining());
                    }
                    self.block_id = block;
                }
                self.block.get(i % STRIDE).copied().unwrap_or(0)
            }
        };
        Some(T::view(&mut self.v.reader(at)))
    }

    fn nth_back(&mut self, n: usize) -> Option<Self::Item> {
        if n >= self.back.saturating_sub(self.front) {
            self.back = self.front;
            return None;
        }
        self.back = self.back.saturating_sub(n);
        self.next_back()
    }
}

impl<T: Pack> ExactSizeIterator for Iter<'_, T> {}
impl<T: Pack> FusedIterator for Iter<'_, T> {}

impl<T: Pack> fmt::Debug for Iter<'_, T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Iter").field("front", &self.front).field("back", &self.back).finish()
    }
}
