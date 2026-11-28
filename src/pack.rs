// smcstylus-varenum – the encoding layer.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! The encoding layer: [`Pack`], [`Writer`], [`Reader`], [`Span`], [`check`] and the provided impls.
//!
//! Everything here is plain safe byte pushing. Decoding is *total*: any byte string decodes to some value,
//! without a panic, a read past the end, an unbounded allocation or a hang.

use crate::items::Items;
use core::ops::Range;
use std::sync::Arc;

/// A type that can be stored as packed bytes and read back through a borrowed view.
///
/// Derive it with `#[derive(Pack)]`, or write it by hand for a type with private fields and test the impl
/// with [`check`]. `Pack` is a safe trait: a wrong hand-written impl gives wrong values; it cannot cause
/// undefined behaviour, a panic, an unbounded allocation or a hang.
///
/// ```
/// use smcstylus_varenum::{Pack, Reader, VarVec, Writer};
///
/// #[derive(Debug, PartialEq)]
/// struct Celsius(f64);
///
/// impl Pack for Celsius {
///     type View<'a> = f64;
///     const SIZE: Option<usize> = Some(8);
///     fn as_view(&self) -> f64 { self.0 }
///     fn pack(v: f64, w: &mut Writer<'_>) { <f64 as Pack>::pack(v, w) }
///     fn view<'a>(r: &mut Reader<'a>) -> f64 { <f64 as Pack>::view(r) }
///     fn unpack(v: f64) -> Self { Celsius(v) }
///     fn shorten<'s, 'l: 's>(v: f64) -> f64 { v }
/// }
///
/// assert!(smcstylus_varenum::check(&Celsius(21.5)));
/// let mut v = VarVec::<Celsius>::new();
/// v.push(Celsius(21.5));
/// assert_eq!(v.get(0), Some(21.5));
/// ```
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot be stored in packed form",
    note = "derive `Pack` for it, or turn owned heap data into String / Vec<T> / plain fields"
)]
pub trait Pack: Sized + 'static {
    /// What a read returns: plain data by value, `&'a str`, `Items<'a, T>`, or a generated `FooRef<'a>`.
    type View<'a>: Copy + core::fmt::Debug + PartialEq;

    /// `Some(n)` when every value encodes to exactly `n` bytes; `None` otherwise.
    const SIZE: Option<usize> = None;

    /// The view of an owned value. No allocation, no encoding.
    fn as_view(&self) -> Self::View<'_>;

    /// Appends the encoding of `v`. Must be deterministic: equal views write equal bytes.
    /// Must write at least one byte for any value that can be a list element (`Vec<T>`).
    fn pack(v: Self::View<'_>, w: &mut Writer<'_>);

    /// Decodes one value and advances `r` by exactly what `pack` wrote.
    /// Must be total: any bytes give some value; it never panics and never reads past the end.
    fn view<'a>(r: &mut Reader<'a>) -> Self::View<'a>;

    /// Owned value from a view (allocates for strings and lists). `unpack(x.as_view()) == x`.
    fn unpack(v: Self::View<'_>) -> Self;

    /// Advances past one value. Provided: `SIZE` bytes when known, else `view` and discard.
    /// The derive overrides it so that a skip never decodes nested lists.
    fn skip(r: &mut Reader<'_>) {
        match Self::SIZE {
            Some(n) => {
                r.bytes(n);
            }
            None => {
                let _ = Self::view(r);
            }
        }
    }

    /// Shortens a view's lifetime. A view is covariant in practice, but the compiler cannot see that
    /// through the associated type. Hand-written impls with a concrete view type write `{ v }`.
    fn shorten<'s, 'l: 's>(v: Self::View<'l>) -> Self::View<'s>;
}

/// Byte sink handed to [`Pack::pack`]. Created only by this crate.
pub struct Writer<'b> {
    buf: &'b mut Vec<u8>,
    /// Measuring mode (`try_push`): bytes are counted here and `buf` is left untouched.
    count: usize,
    measure: bool,
}

impl<'b> Writer<'b> {
    #[inline]
    pub(crate) fn new(buf: &'b mut Vec<u8>) -> Self {
        Writer { buf, count: 0, measure: false }
    }

    /// A writer that only counts. `buf` is never written; pass an empty `Vec`.
    pub(crate) fn measuring(buf: &'b mut Vec<u8>) -> Self {
        Writer { buf, count: 0, measure: true }
    }

    /// Bytes counted so far in measuring mode.
    pub(crate) fn counted(&self) -> usize {
        self.count
    }

    #[inline]
    fn pos(&self) -> usize {
        if self.measure { self.count } else { self.buf.len() }
    }

    /// Appends one byte.
    #[inline]
    pub fn u8(&mut self, v: u8) {
        if self.measure {
            self.count = self.count.saturating_add(1);
        } else {
            self.buf.push(v);
        }
    }

    /// Appends raw bytes, with no length prefix.
    #[inline]
    pub fn bytes(&mut self, b: &[u8]) {
        if self.measure {
            self.count = self.count.saturating_add(b.len());
        } else {
            self.buf.extend_from_slice(b);
        }
    }

    /// Appends `v` as LEB128: 7 bits per byte, low group first, 1 byte below 128.
    #[inline]
    pub fn varint(&mut self, mut v: u64) {
        while v >= 0x80 {
            self.u8((v as u8) | 0x80);
            v >>= 7;
        }
        self.u8(v as u8);
    }

    /// Opens a length-framed region: reserves one byte for the length and returns the body's start.
    pub(crate) fn frame_begin(&mut self) -> usize {
        self.u8(0);
        self.pos()
    }

    /// Closes a framed region: stores the body length in front of it, widening the one reserved byte
    /// (a memmove of the body) only when the body reached 128 bytes.
    pub(crate) fn frame_end(&mut self, body: usize) {
        let len = self.pos().saturating_sub(body);
        let extra = varint_len(len as u64).saturating_sub(1);
        if self.measure {
            self.count = self.count.saturating_add(extra);
            return;
        }
        let at = body.saturating_sub(1);
        if extra > 0 {
            let old = self.buf.len();
            self.buf.resize(old.saturating_add(extra), 0);
            self.buf.copy_within(body..old, body.saturating_add(extra));
        }
        let mut v = len as u64;
        let mut i = at;
        loop {
            let last = v < 0x80;
            if let Some(slot) = self.buf.get_mut(i) {
                *slot = if last { v as u8 } else { (v as u8) | 0x80 };
            }
            if last {
                break;
            }
            v >>= 7;
            i = i.saturating_add(1);
        }
    }
}

/// Number of bytes of the LEB128 encoding of `v` (1 to 10).
pub(crate) fn varint_len(mut v: u64) -> usize {
    let mut n = 1usize;
    while v >= 0x80 {
        v >>= 7;
        n = n.saturating_add(1);
    }
    n
}

/// Byte source handed to [`Pack::view`]. Created only by this crate. Every read is total: past the end it
/// returns zeros or shorter slices.
#[derive(Clone, Copy)]
pub struct Reader<'a> {
    buf: &'a [u8],
}

impl<'a> Reader<'a> {
    #[inline]
    pub(crate) fn new(buf: &'a [u8]) -> Self {
        Reader { buf }
    }

    /// The bytes not read yet.
    #[inline]
    pub(crate) fn rest(&self) -> &'a [u8] {
        self.buf
    }

    /// Reads one byte; 0 past the end.
    #[inline]
    pub fn u8(&mut self) -> u8 {
        match self.buf.split_first() {
            Some((&b, rest)) => {
                self.buf = rest;
                b
            }
            None => 0,
        }
    }

    /// Reads `n` bytes; a shorter (possibly empty) slice past the end.
    #[inline]
    pub fn bytes(&mut self, n: usize) -> &'a [u8] {
        match self.buf.split_at_checked(n) {
            Some((head, rest)) => {
                self.buf = rest;
                head
            }
            None => core::mem::take(&mut self.buf),
        }
    }

    /// Reads a LEB128 number; stops at the end of the input or after 10 bytes.
    #[inline]
    pub fn varint(&mut self) -> u64 {
        // One, two and three bytes inline: row and column numbers, lengths, counts.
        match *self.buf {
            [b0, ref rest @ ..] if b0 < 0x80 => {
                self.buf = rest;
                u64::from(b0)
            }
            [b0, b1, ref rest @ ..] if b1 < 0x80 => {
                self.buf = rest;
                u64::from(b0 & 0x7F) | (u64::from(b1) << 7)
            }
            [b0, b1, b2, ref rest @ ..] if b2 < 0x80 => {
                self.buf = rest;
                u64::from(b0 & 0x7F) | (u64::from(b1 & 0x7F) << 7) | (u64::from(b2) << 14)
            }
            _ => self.varint_slow(),
        }
    }

    #[inline(never)]
    fn varint_slow(&mut self) -> u64 {
        let mut v = 0u64;
        let mut shift = 0u32;
        // Ten bytes at most.
        while shift < 70 {
            let Some((&b, rest)) = self.buf.split_first() else { break };
            self.buf = rest;
            v |= u64::from(b & 0x7F).checked_shl(shift).unwrap_or(0);
            if b < 0x80 {
                break;
            }
            shift = shift.saturating_add(7);
        }
        v
    }

    /// A varint as a count or length; saturates on a 32-bit target.
    #[inline]
    pub(crate) fn varint_usize(&mut self) -> usize {
        usize::try_from(self.varint()).unwrap_or(usize::MAX)
    }

    /// Bytes left to read.
    #[inline]
    pub fn remaining(&self) -> usize {
        self.buf.len()
    }

    /// Reads exactly `N` bytes, zero-filled past the end.
    #[inline]
    fn array<const N: usize>(&mut self) -> [u8; N] {
        let s = self.bytes(N);
        match <[u8; N]>::try_from(s) {
            Ok(a) => a,
            Err(_) => {
                let mut a = [0u8; N];
                if let Some(dst) = a.get_mut(..s.len()) {
                    dst.copy_from_slice(s);
                }
                a
            }
        }
    }
}

impl core::fmt::Debug for Writer<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Writer").field("written", &self.pos()).finish()
    }
}

impl core::fmt::Debug for Reader<'_> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Reader").field("remaining", &self.remaining()).finish()
    }
}

/// `Copy` view of a `Range<T>`; `op.span.start` and `op.span.end` keep working.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Span<T> {
    /// The lower bound (inclusive).
    pub start: T,
    /// The upper bound (exclusive).
    pub end: T,
}

impl<T> From<Span<T>> for Range<T> {
    fn from(s: Span<T>) -> Self {
        s.start..s.end
    }
}

/// Encodes `value` into a fresh buffer.
fn encode<T: Pack>(value: &T) -> Vec<u8> {
    let mut buf = Vec::new();
    T::pack(value.as_view(), &mut Writer::new(&mut buf));
    buf
}

/// Self-test for a `Pack` impl, for use in the host's tests. True when, for `value`: `skip` consumes exactly
/// the bytes `pack` wrote; `view` then `unpack` then `pack` gives the same bytes; `SIZE`, when `Some`,
/// matches the encoded length; and the value encodes to at least one byte (required of a list element).
///
/// ```
/// assert!(smcstylus_varenum::check(&String::from("abc")));
/// assert!(smcstylus_varenum::check(&vec![(1u32, Some(2.5f64)), (7, None)]));
/// ```
pub fn check<T: Pack>(value: &T) -> bool {
    let bytes = encode(value);
    if bytes.is_empty() {
        return false;
    }
    if let Some(n) = T::SIZE {
        if n != bytes.len() {
            return false;
        }
    }
    // The measuring writer must agree with the real one.
    let mut none = Vec::new();
    let mut m = Writer::measuring(&mut none);
    T::pack(value.as_view(), &mut m);
    if m.counted() != bytes.len() {
        return false;
    }
    // Followed by other data, `skip` and `view` must stop exactly at the value's end.
    const TAIL: [u8; 3] = [0xA5, 0xFF, 0x01];
    let mut padded = bytes.clone();
    padded.extend_from_slice(&TAIL);
    let mut r = Reader::new(&padded);
    T::skip(&mut r);
    if r.remaining() != TAIL.len() {
        return false;
    }
    let mut r = Reader::new(&padded);
    let view = T::view(&mut r);
    if r.remaining() != TAIL.len() {
        return false;
    }
    let again = encode(&T::unpack(view));
    again == bytes
}

// ---------------------------------------------------------------------------------------------------------
// Provided impls
// ---------------------------------------------------------------------------------------------------------

macro_rules! byte_impl {
    ($($t:ty => |$b:ident| $from:expr, |$v:ident| $to:expr;)+) => {$(
        impl Pack for $t {
            type View<'a> = $t;
            const SIZE: Option<usize> = Some(1);
            #[inline]
            fn as_view(&self) -> $t { *self }
            #[inline]
            fn pack($v: $t, w: &mut Writer<'_>) { w.u8($to) }
            #[inline]
            fn view<'a>(r: &mut Reader<'a>) -> $t { let $b = r.u8(); $from }
            #[inline]
            fn unpack(v: $t) -> $t { v }
            #[inline]
            fn shorten<'s, 'l: 's>(v: $t) -> $t { v }
        }
    )+};
}
byte_impl! {
    bool => |b| b != 0, |v| u8::from(v);
    u8 => |b| b, |v| v;
    i8 => |b| b as i8, |v| v as u8;
}

macro_rules! varint_impl {
    ($($t:ty),+) => {$(
        impl Pack for $t {
            type View<'a> = $t;
            #[inline]
            fn as_view(&self) -> $t { *self }
            #[inline]
            fn pack(v: $t, w: &mut Writer<'_>) { w.varint(v as u64) }
            #[inline]
            fn view<'a>(r: &mut Reader<'a>) -> $t { r.varint() as $t }
            #[inline]
            fn unpack(v: $t) -> $t { v }
            #[inline]
            fn skip(r: &mut Reader<'_>) { r.varint(); }
            #[inline]
            fn shorten<'s, 'l: 's>(v: $t) -> $t { v }
        }
    )+};
}
varint_impl!(u16, u32, u64, usize);

/// Zigzag: small magnitudes of either sign become small unsigned numbers.
#[inline]
fn zigzag(v: i64) -> u64 {
    ((v as u64) << 1) ^ ((v >> 63) as u64)
}

#[inline]
fn unzigzag(u: u64) -> i64 {
    ((u >> 1) as i64) ^ 0i64.wrapping_sub((u & 1) as i64)
}

macro_rules! zigzag_impl {
    ($($t:ty),+) => {$(
        impl Pack for $t {
            type View<'a> = $t;
            #[inline]
            fn as_view(&self) -> $t { *self }
            #[inline]
            fn pack(v: $t, w: &mut Writer<'_>) { w.varint(zigzag(v as i64)) }
            #[inline]
            fn view<'a>(r: &mut Reader<'a>) -> $t { unzigzag(r.varint()) as $t }
            #[inline]
            fn unpack(v: $t) -> $t { v }
            #[inline]
            fn skip(r: &mut Reader<'_>) { r.varint(); }
            #[inline]
            fn shorten<'s, 'l: 's>(v: $t) -> $t { v }
        }
    )+};
}
zigzag_impl!(i16, i32, i64, isize);

macro_rules! float_impl {
    ($($t:ty, $n:literal;)+) => {$(
        impl Pack for $t {
            type View<'a> = $t;
            const SIZE: Option<usize> = Some($n);
            #[inline]
            fn as_view(&self) -> $t { *self }
            #[inline]
            fn pack(v: $t, w: &mut Writer<'_>) { w.bytes(&v.to_le_bytes()) }
            #[inline]
            fn view<'a>(r: &mut Reader<'a>) -> $t { <$t>::from_le_bytes(r.array::<$n>()) }
            #[inline]
            fn unpack(v: $t) -> $t { v }
            #[inline]
            fn shorten<'s, 'l: 's>(v: $t) -> $t { v }
        }
    )+};
}
float_impl! { f32, 4; f64, 8; }

impl Pack for char {
    type View<'a> = char;
    #[inline]
    fn as_view(&self) -> char {
        *self
    }
    #[inline]
    fn pack(v: char, w: &mut Writer<'_>) {
        w.varint(u64::from(u32::from(v)));
    }
    #[inline]
    fn view<'a>(r: &mut Reader<'a>) -> char {
        u32::try_from(r.varint()).ok().and_then(char::from_u32).unwrap_or('\u{FFFD}')
    }
    #[inline]
    fn unpack(v: char) -> char {
        v
    }
    #[inline]
    fn skip(r: &mut Reader<'_>) {
        r.varint();
    }
    #[inline]
    fn shorten<'s, 'l: 's>(v: char) -> char {
        v
    }
}

macro_rules! str_impl {
    ($($t:ty),+) => {$(
        impl Pack for $t {
            type View<'a> = &'a str;
            #[inline]
            fn as_view(&self) -> &str { self }
            #[inline]
            fn pack(v: &str, w: &mut Writer<'_>) {
                w.varint(v.len() as u64);
                w.bytes(v.as_bytes());
            }
            #[inline]
            fn view<'a>(r: &mut Reader<'a>) -> &'a str {
                let n = r.varint_usize();
                // Validated on every read: `Pack` is a safe trait, so nothing may trust the bytes.
                core::str::from_utf8(r.bytes(n)).unwrap_or("")
            }
            #[inline]
            fn unpack(v: &str) -> $t { <$t>::from(v) }
            #[inline]
            fn skip(r: &mut Reader<'_>) {
                let n = r.varint_usize();
                r.bytes(n);
            }
            #[inline]
            fn shorten<'s, 'l: 's>(v: &'l str) -> &'s str { v }
        }
    )+};
}
str_impl!(String, Box<str>, Arc<str>);

macro_rules! list_impl {
    ($($t:ty => |$v:ident| $from:expr;)+) => {$(
        impl<T: Pack> Pack for $t {
            type View<'a> = Items<'a, T>;
            #[inline]
            fn as_view(&self) -> Items<'_, T> { Items::from_slice(self) }
            #[inline]
            fn pack(v: Items<'_, T>, w: &mut Writer<'_>) { v.pack_list(w) }
            #[inline]
            fn view<'a>(r: &mut Reader<'a>) -> Items<'a, T> { Items::view_list(r) }
            #[inline]
            fn unpack($v: Items<'_, T>) -> $t { $from }
            #[inline]
            fn skip(r: &mut Reader<'_>) { Items::<T>::skip_list(r) }
            #[inline]
            fn shorten<'s, 'l: 's>(v: Items<'l, T>) -> Items<'s, T> { v }
        }
    )+};
}
list_impl! {
    Vec<T> => |v| v.to_vec();
    Box<[T]> => |v| v.to_vec().into_boxed_slice();
    Arc<[T]> => |v| Arc::from(v.to_vec());
}

impl<T: Pack, const N: usize> Pack for [T; N] {
    type View<'a> = [T::View<'a>; N];
    const SIZE: Option<usize> = crate::glue::size_mul(T::SIZE, N);
    #[inline]
    fn as_view(&self) -> Self::View<'_> {
        self.each_ref().map(T::as_view)
    }
    #[inline]
    fn pack(v: Self::View<'_>, w: &mut Writer<'_>) {
        for x in v {
            T::pack(x, w);
        }
    }
    #[inline]
    fn view<'a>(r: &mut Reader<'a>) -> Self::View<'a> {
        core::array::from_fn(|_| T::view(r))
    }
    #[inline]
    fn unpack(v: Self::View<'_>) -> Self {
        v.map(T::unpack)
    }
    #[inline]
    fn skip(r: &mut Reader<'_>) {
        match Self::SIZE {
            Some(n) => {
                r.bytes(n);
            }
            None => {
                for _ in 0..N {
                    T::skip(r);
                }
            }
        }
    }
    #[inline]
    fn shorten<'s, 'l: 's>(v: Self::View<'l>) -> Self::View<'s> {
        v.map(|x| T::shorten(x))
    }
}

impl<T: Pack> Pack for Option<T> {
    type View<'a> = Option<T::View<'a>>;
    #[inline]
    fn as_view(&self) -> Self::View<'_> {
        self.as_ref().map(T::as_view)
    }
    #[inline]
    fn pack(v: Self::View<'_>, w: &mut Writer<'_>) {
        match v {
            None => w.u8(0),
            Some(x) => {
                w.u8(1);
                T::pack(x, w);
            }
        }
    }
    #[inline]
    fn view<'a>(r: &mut Reader<'a>) -> Self::View<'a> {
        if r.u8() != 0 { Some(T::view(r)) } else { None }
    }
    #[inline]
    fn unpack(v: Self::View<'_>) -> Self {
        v.map(T::unpack)
    }
    #[inline]
    fn skip(r: &mut Reader<'_>) {
        if r.u8() != 0 {
            T::skip(r);
        }
    }
    #[inline]
    fn shorten<'s, 'l: 's>(v: Self::View<'l>) -> Self::View<'s> {
        v.map(|x| T::shorten(x))
    }
}

impl<T: Pack> Pack for Box<T> {
    type View<'a> = T::View<'a>;
    const SIZE: Option<usize> = T::SIZE;
    #[inline]
    fn as_view(&self) -> Self::View<'_> {
        T::as_view(self)
    }
    #[inline]
    fn pack(v: Self::View<'_>, w: &mut Writer<'_>) {
        T::pack(v, w);
    }
    #[inline]
    fn view<'a>(r: &mut Reader<'a>) -> Self::View<'a> {
        T::view(r)
    }
    #[inline]
    fn unpack(v: Self::View<'_>) -> Self {
        Box::new(T::unpack(v))
    }
    #[inline]
    fn skip(r: &mut Reader<'_>) {
        T::skip(r);
    }
    #[inline]
    fn shorten<'s, 'l: 's>(v: Self::View<'l>) -> Self::View<'s> {
        T::shorten(v)
    }
}

impl<T: Pack> Pack for Range<T> {
    type View<'a> = Span<T::View<'a>>;
    const SIZE: Option<usize> = crate::glue::size_mul(T::SIZE, 2);
    #[inline]
    fn as_view(&self) -> Self::View<'_> {
        Span { start: self.start.as_view(), end: self.end.as_view() }
    }
    #[inline]
    fn pack(v: Self::View<'_>, w: &mut Writer<'_>) {
        T::pack(v.start, w);
        T::pack(v.end, w);
    }
    #[inline]
    fn view<'a>(r: &mut Reader<'a>) -> Self::View<'a> {
        let start = T::view(r);
        let end = T::view(r);
        Span { start, end }
    }
    #[inline]
    fn unpack(v: Self::View<'_>) -> Self {
        T::unpack(v.start)..T::unpack(v.end)
    }
    #[inline]
    fn skip(r: &mut Reader<'_>) {
        T::skip(r);
        T::skip(r);
    }
    #[inline]
    fn shorten<'s, 'l: 's>(v: Self::View<'l>) -> Self::View<'s> {
        Span { start: T::shorten(v.start), end: T::shorten(v.end) }
    }
}

macro_rules! tuple_impl {
    ($(($($T:ident $i:tt),+);)+) => {$(
        impl<$($T: Pack),+> Pack for ($($T,)+) {
            type View<'a> = ($($T::View<'a>,)+);
            const SIZE: Option<usize> = crate::glue::size_sum(&[$($T::SIZE),+]);
            #[inline]
            fn as_view(&self) -> Self::View<'_> { ($(self.$i.as_view(),)+) }
            #[inline]
            fn pack(v: Self::View<'_>, w: &mut Writer<'_>) { $($T::pack(v.$i, w);)+ }
            #[inline]
            fn view<'a>(r: &mut Reader<'a>) -> Self::View<'a> { ($($T::view(r),)+) }
            #[inline]
            fn unpack(v: Self::View<'_>) -> Self { ($($T::unpack(v.$i),)+) }
            #[inline]
            fn skip(r: &mut Reader<'_>) { $($T::skip(r);)+ }
            #[inline]
            fn shorten<'s, 'l: 's>(v: Self::View<'l>) -> Self::View<'s> { ($($T::shorten(v.$i),)+) }
        }
    )+};
}
tuple_impl! {
    (A 0, B 1);
    (A 0, B 1, C 2);
    (A 0, B 1, C 2, D 3);
    (A 0, B 1, C 2, D 3, E 4);
    (A 0, B 1, C 2, D 3, E 4, F 5);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc<T: Pack>(v: &T) -> Vec<u8> {
        encode(v)
    }

    #[test]
    fn varint_boundaries() {
        for (v, len) in [
            (0u64, 1usize),
            (127, 1),
            (128, 2),
            (16383, 2),
            (16384, 3),
            (u64::from(u32::MAX), 5),
            (u64::MAX, 10),
        ] {
            let b = enc(&v);
            assert_eq!(b.len(), len, "{v}");
            assert_eq!(varint_len(v), len);
            let mut r = Reader::new(&b);
            assert_eq!(r.varint(), v);
            assert_eq!(r.remaining(), 0);
            assert!(check(&v));
        }
    }

    #[test]
    fn zigzag_boundaries() {
        for v in [0i64, -1, 1, 63, -64, 64, -65, i64::MAX, i64::MIN] {
            assert_eq!(unzigzag(zigzag(v)), v);
            assert!(check(&v));
        }
        assert_eq!(enc(&-1i64), [1]);
        assert_eq!(enc(&63i32), [126]);
        assert_eq!(enc(&-64i16), [127]);
        assert_eq!(enc(&i64::MIN).len(), 10);
        for v in [i16::MIN, i16::MAX] {
            assert!(check(&v));
        }
        for v in [isize::MIN, isize::MAX] {
            assert!(check(&v));
        }
    }

    #[test]
    fn overlong_varint_stops_after_ten_bytes() {
        let b = [0xFFu8; 32];
        let mut r = Reader::new(&b);
        let _ = r.varint();
        assert_eq!(r.remaining(), 22);
        // A truncated varint stops at the end.
        let mut r = Reader::new(&[0x80, 0x80]);
        assert_eq!(r.varint(), 0);
        assert_eq!(r.remaining(), 0);
    }

    #[test]
    fn reader_past_the_end() {
        let mut r = Reader::new(&[]);
        assert_eq!(r.u8(), 0);
        assert_eq!(r.bytes(5), &[] as &[u8]);
        assert_eq!(r.varint(), 0);
        assert_eq!(r.remaining(), 0);
        assert_eq!(<f64 as Pack>::view(&mut r), 0.0);
        assert_eq!(<String as Pack>::view(&mut r), "");
        assert_eq!(<char as Pack>::view(&mut r), '\0');
        assert_eq!(<Vec<String> as Pack>::view(&mut r).len(), 0);
        let mut r = Reader::new(&[1, 2, 3]);
        assert_eq!(r.bytes(usize::MAX), &[1, 2, 3]);
        assert_eq!(r.remaining(), 0);
        // A truncated f64 is zero-filled.
        let mut r = Reader::new(&[0, 0, 0, 0, 0, 0, 0xF0]);
        assert_eq!(<f64 as Pack>::view(&mut r), f64::from_le_bytes([0, 0, 0, 0, 0, 0, 0xF0, 0]));
    }

    #[test]
    fn invalid_data_decodes_to_fallbacks() {
        // Invalid scalar value.
        let mut r = Reader::new(&[0x80, 0xB0, 0x03]); // 0xD800, a surrogate
        assert_eq!(<char as Pack>::view(&mut r), '\u{FFFD}');
        // Invalid UTF-8.
        let mut r = Reader::new(&[2, 0xFF, 0xFE]);
        assert_eq!(<String as Pack>::view(&mut r), "");
        assert_eq!(r.remaining(), 0);
        // A declared string length far past the end.
        let mut r = Reader::new(&[0xFF, 0xFF, 0xFF, 0xFF, 0x0F, b'a']);
        assert_eq!(<String as Pack>::view(&mut r), "a");
    }

    #[test]
    fn provided_impls_pass_check() {
        assert!(check(&true) && check(&false));
        assert!(check(&0u8) && check(&255u8) && check(&-128i8));
        assert!(check(&u16::MAX) && check(&u32::MAX) && check(&usize::MAX));
        assert!(check(&f32::MIN_POSITIVE) && check(&f64::NAN) && check(&-0.0f64));
        assert!(check(&'a') && check(&'\u{10FFFF}'));
        assert!(check(&String::new()) && check(&String::from("héllo")));
        assert!(check(&Box::<str>::from("x")) && check(&Arc::<str>::from("y")));
        assert!(check(&vec![1u8, 2, 3]) && check(&Vec::<u8>::new()));
        assert!(check(&vec![String::from("a"), String::new(), "b".repeat(200)]));
        assert!(check(&vec![vec![1u32, 300], vec![], vec![7; 130]]));
        assert!(check(&Box::<[f64]>::from(vec![1.0, 2.0])) && check(&Arc::<[u16]>::from(vec![1, 2])));
        assert!(check(&[1u32, 2, 300]) && check(&[1.5f64; 4]));
        assert!(check(&Some(3u32)) && check(&None::<String>));
        assert!(check(&Box::new(7u64)));
        assert!(check(&(1u8, String::from("z"))) && check(&(1u8, 2u16, 3u32, 4u64, 5i8, 6.0f32)));
        assert!(check(&(3usize..900usize)));
    }

    #[test]
    fn sizes() {
        assert_eq!(<bool as Pack>::SIZE, Some(1));
        assert_eq!(<u32 as Pack>::SIZE, None);
        assert_eq!(<f64 as Pack>::SIZE, Some(8));
        assert_eq!(<[f64; 3] as Pack>::SIZE, Some(24));
        assert_eq!(<[u32; 3] as Pack>::SIZE, None);
        assert_eq!(<(u8, f32, bool) as Pack>::SIZE, Some(6));
        assert_eq!(<(u8, u32) as Pack>::SIZE, None);
        assert_eq!(<Box<f32> as Pack>::SIZE, Some(4));
        assert_eq!(<Range<f64> as Pack>::SIZE, Some(16));
        assert_eq!(<Option<u8> as Pack>::SIZE, None);
    }

    #[test]
    fn list_framing() {
        // Fixed-size elements: count, then the elements.
        assert_eq!(enc(&vec![7u8, 8]), [2, 7, 8]);
        assert_eq!(enc(&Vec::<u32>::new()), [0]);
        // Variable-size elements: count, byte length, elements.
        assert_eq!(enc(&vec![1u32, 300]), [2, 3, 1, 0xAC, 0x02]);
        // The length field widens at 128 body bytes.
        for n in [127usize, 128, 129, 16383, 16384, 16385] {
            let v: Vec<u32> = vec![1; n];
            let b = enc(&v);
            assert_eq!(b.len(), varint_len(n as u64) + varint_len(n as u64) + n, "{n}");
            assert!(check(&v));
            let mut r = Reader::new(&b);
            let items = <Vec<u32> as Pack>::view(&mut r);
            assert_eq!(items.len(), n);
            assert_eq!(items.to_vec(), v);
            // Nested, so that an inner frame is widened inside an outer one.
            assert!(check(&vec![v.clone(), vec![2], v]));
        }
    }

    #[test]
    fn list_counts_are_clamped() {
        // Count 1000 of u8 with 2 bytes present.
        let mut r = Reader::new(&[0xE8, 0x07, 1, 2]);
        let items = <Vec<u8> as Pack>::view(&mut r);
        assert_eq!(items.to_vec(), [1, 2]);
        // Count 1000 of u32 with a declared body of 100 bytes and 3 present.
        let mut r = Reader::new(&[0xE8, 0x07, 100, 1, 2, 3]);
        let items = <Vec<u32> as Pack>::view(&mut r);
        assert_eq!(items.len(), 3);
        assert_eq!(items.to_vec(), [1, 2, 3]);
        // f64 list with a ragged tail: whole elements only.
        let mut r = Reader::new(&[2, 0, 0, 0, 0, 0, 0, 0xF0, 0x3F, 9, 9]);
        assert_eq!(<Vec<f64> as Pack>::view(&mut r).to_vec(), [1.0]);
    }

    struct Wrong;
    impl Pack for Wrong {
        type View<'a> = u8;
        fn as_view(&self) -> u8 {
            1
        }
        fn pack(v: u8, w: &mut Writer<'_>) {
            w.u8(v);
            w.u8(v);
        }
        fn view<'a>(r: &mut Reader<'a>) -> u8 {
            r.u8() // reads one byte of the two written
        }
        fn unpack(_: u8) -> Self {
            Wrong
        }
        fn shorten<'s, 'l: 's>(v: u8) -> u8 {
            v
        }
    }

    struct Empty;
    impl Pack for Empty {
        type View<'a> = ();
        fn as_view(&self) {}
        fn pack(_: (), _: &mut Writer<'_>) {}
        fn view<'a>(_: &mut Reader<'a>) {}
        fn unpack(_: ()) -> Self {
            Empty
        }
        fn shorten<'s, 'l: 's>(_: ()) {}
    }

    struct WrongSize;
    impl Pack for WrongSize {
        type View<'a> = u8;
        const SIZE: Option<usize> = Some(2);
        fn as_view(&self) -> u8 {
            1
        }
        fn pack(v: u8, w: &mut Writer<'_>) {
            w.u8(v);
        }
        fn view<'a>(r: &mut Reader<'a>) -> u8 {
            r.u8()
        }
        fn unpack(_: u8) -> Self {
            WrongSize
        }
        fn shorten<'s, 'l: 's>(v: u8) -> u8 {
            v
        }
    }

    #[test]
    fn check_rejects_wrong_impls() {
        assert!(!check(&Wrong));
        assert!(!check(&Empty));
        assert!(!check(&WrongSize));
    }
}
