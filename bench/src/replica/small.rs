// smcstylus-varenum – replicas of the small shapes.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Replicas of the small shapes: the PostScript path segment (`ps/src/read/gstate.rs:48`) and the Affinity
//! object-stream value (`affinity/src/stream.rs:30-52`); both MIT OR Apache-2.0.

use smcstylus_varenum::Pack;

/// The path segment as it is today, with the derive added: 1 / 17 / 49 bytes packed, 56 in a `Vec`.
#[derive(Clone, Copy, Debug, PartialEq, Pack)]
#[varenum(copy)]
pub enum Seg {
    Move(f64, f64),
    Line(f64, f64),
    Curve(f64, f64, f64, f64, f64, f64),
    Close,
}

/// The same segment with compact coordinates: glyph outlines are mostly small integers.
#[derive(Clone, Copy, Debug, PartialEq, Pack)]
#[varenum(copy)]
pub enum SegCompact {
    Move(#[varenum(compact)] f64, #[varenum(compact)] f64),
    Line(#[varenum(compact)] f64, #[varenum(compact)] f64),
    Curve(
        #[varenum(compact)] f64,
        #[varenum(compact)] f64,
        #[varenum(compact)] f64,
        #[varenum(compact)] f64,
        #[varenum(compact)] f64,
        #[varenum(compact)] f64,
    ),
    Close,
}

impl From<Seg> for SegCompact {
    fn from(s: Seg) -> Self {
        match s {
            Seg::Move(x, y) => SegCompact::Move(x, y),
            Seg::Line(x, y) => SegCompact::Line(x, y),
            Seg::Curve(a, b, c, d, e, f) => SegCompact::Curve(a, b, c, d, e, f),
            Seg::Close => SegCompact::Close,
        }
    }
}

pub type Tag = u32;

/// The object-stream value. `ObjId` is a `usize` in the original.
#[derive(Clone, Debug, PartialEq, Pack)]
pub enum Value {
    Int(i64),
    UInt(u64),
    Float(f64),
    Bool(bool),
    Enum { id: u16, version: u16 },
    Str(String),
    Ints(Vec<i64>),
    Floats(Vec<f64>),
    Bytes(Vec<u8>),
    Blob(Vec<u8>),
    Entry(String),
    Flags(u64),
    Obj(Option<usize>),
    Array(Vec<Value>),
}
