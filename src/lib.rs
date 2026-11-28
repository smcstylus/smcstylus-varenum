// smcstylus-varenum – packed storage for Rust enums and structs.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Packed storage for ordinary Rust enums and structs: every value takes the bytes of its own variant,
//! not the size of the largest one, and is read back through borrowed views that match like the enum.
//!
//! Two containers share one encoding layer:
//!
//! - [`VarVec<T>`]: a growable packed sequence (PDF operators, path segments, object streams).
//! - [`Tree<T>`]: an immutable recursive tree in one `Arc<[u8]>` (spreadsheet formulas): one allocation
//!   per tree, a refcount bump to clone, children reached in O(1), built bottom-up with [`TreeBuilder`],
//!   rewritten with [`Tree::rewrite`] without touching unchanged trees.
//!
//! The type is declared once and stays as it is; `#[derive(Pack)]` or `#[derive(TreeNode)]` generates
//! the view. Everything is safe code (`#![forbid(unsafe_code)]`), and so is the derive output.
//!
#![cfg_attr(feature = "derive", doc = "```")]
#![cfg_attr(not(feature = "derive"), doc = "```ignore")]
//! use smcstylus_varenum::{Pack, VarVec};
//!
//! #[derive(Clone, Copy, Debug, PartialEq, Pack)]
//! #[varenum(copy)]
//! enum Seg {
//!     Close,                 // 1 byte
//!     Line(f64, f64),        // 17 bytes
//!     Curve([f64; 6]),       // 49 bytes
//! }
//!
//! let mut path = VarVec::new();
//! path.push(Seg::Line(1.0, 2.0));
//! path.push(Seg::Close);
//! assert_eq!(path.byte_len(), 18);
//! assert_eq!(path.get(1), Some(Seg::Close));
//! for seg in &path {
//!     if let Seg::Line(x, _) = seg {
//!         assert_eq!(x, 1.0);
//!     }
//! }
//! ```
//!
//! It is not a drop-in `Vec<T>`: there is no `&T`, `&mut T`, `&[T]` or `Index` into packed storage and no
//! in-place edit of a field. Values that own a resource (an `Arc<Image>`, a `HashMap`, a trait object) have
//! no [`Pack`] impl. The byte layout is private and is not a serialization format.
//!
//! # Compile-time refusals
//!
//! A field type without `Pack`:
//!
//! ```compile_fail
//! use smcstylus_varenum::Pack;
//! struct Image; // stands in for a resource such as `Arc<Image>`
//! #[derive(Pack)]
//! struct Op { image: Image }
//! ```
//!
//! A generic type:
//!
//! ```compile_fail
//! use smcstylus_varenum::Pack;
//! #[derive(Pack)]
//! struct Wrapper<T> { value: T }
//! ```
//!
//! `Box<Self>` under `derive(Pack)` (it needs `derive(TreeNode)`):
//!
//! ```compile_fail
//! use smcstylus_varenum::Pack;
//! #[derive(Pack)]
//! enum Expr { Num(f64), Neg(Box<Expr>) }
//! ```
//!
//! A child field in an unsupported shape:
//!
//! ```compile_fail
//! use smcstylus_varenum::TreeNode;
//! #[derive(TreeNode)]
//! enum Expr { Num(f64), Pair(Box<(Expr, Expr)>) }
//! ```
//!
//! A tree type with no leaf:
//!
//! ```compile_fail
//! use smcstylus_varenum::TreeNode;
//! #[derive(TreeNode)]
//! enum Loop { Again(Box<Loop>) }
//! ```
//!
//! `#[varenum(copy)]` on a type that is not `Copy`:
//!
//! ```compile_fail
//! use smcstylus_varenum::Pack;
//! #[derive(Debug, PartialEq, Pack)]
//! #[varenum(copy)]
//! struct Name { text: String }
//! ```
//!
//! A view held across `push`:
//!
//! ```compile_fail
//! use smcstylus_varenum::VarVec;
//! let mut v = VarVec::<String>::new();
//! v.push(String::from("a"));
//! let first = v.get(0);
//! v.push(String::from("b"));
//! assert_eq!(first, Some("a"));
//! ```
//!
//! `Children` used as a slice:
//!
//! ```compile_fail
//! use smcstylus_varenum::{Children, NodeRef, TreeNode};
//! #[derive(TreeNode)]
//! enum Expr { Num(f64), List(Vec<Expr>) }
//! fn first<'a>(kids: Children<'a, Expr>) -> NodeRef<'a, Expr> { kids[0] }
//! ```
//!
//! A list of elements that take no bytes:
//!
//! ```compile_fail
//! use smcstylus_varenum::{Pack, VarVec};
//! #[derive(Clone, Copy, Debug, PartialEq, Pack)]
//! #[varenum(copy)]
//! struct Nothing;
//! let mut v = VarVec::<Vec<Nothing>>::new();
//! v.push(vec![Nothing]);
//! ```

#![forbid(unsafe_code)]
#![warn(missing_docs, missing_debug_implementations)]
#![cfg_attr(
    not(test),
    deny(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable
    )
)]

mod builder;
#[doc(hidden)]
pub mod glue;
mod items;
mod pack;
#[cfg(all(test, feature = "derive"))]
mod totality;
mod tree;
mod varvec;

pub use builder::{BuildError, NodeId, Rewriter, TreeBuilder};
pub use items::{Items, ItemsIter};
pub use pack::{Pack, Reader, Span, Writer, check};
pub use tree::{ChildIter, Children, Chunks, NodeRef, Postorder, Preorder, RowIter, Rows, Tree, TreeNode};
pub use varvec::{Iter, VarVec};

#[cfg(feature = "derive")]
pub use smcstylus_varenum_derive::{Pack, TreeNode};

/// The code examples of the README, compiled and run as doctests.
#[cfg(all(doctest, feature = "derive"))]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;
