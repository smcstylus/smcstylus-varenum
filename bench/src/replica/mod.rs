// smcstylus-varenum – replicas of the storytold types.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Replicas of the storytold types the benchmark measures.
//!
//! The type definitions and the algorithms marked "replica of" are copied or closely adapted from the
//! storytold Craft sources (GridCraft `formula`, craft-libs `pdf` and `ps`, Affinity reader), which are
//! licensed MIT OR Apache-2.0. They are reproduced here only to benchmark today's memory layout against the
//! packed one; nothing of the original projects is built or linked.

pub mod expr;
pub mod parser;
pub mod pdf;
pub mod small;
