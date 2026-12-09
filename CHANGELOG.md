# Changelog

All notable changes to this project are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).

## [1.0.1] - 2026-12-09

### Changed

- Author identity and contact details (name Mihai-Călin SIMION, smcstylus@gmail.com, www.smcstylus.com); single author.

## [1.0.0] - 2026-11-29

First public release, under the MIT OR Apache-2.0 licence. Needs Rust 1.85 or later; no runtime dependencies.

### Added
- `Pack`, a safe trait for types stored as packed bytes and read through borrowed views, with `Writer`,
  `Reader`, `Span`, `check`, and impls for integers, floats, `bool`, `char`, strings, lists (`Vec`, `Box<[T]>`,
  `Arc<[T]>`), arrays, `Option`, `Box`, tuples of 2 to 6 and `Range`. `Items` / `ItemsIter` is the view of a
  list field.
- `VarVec`, a packed vector where every element takes the bytes of its own encoding: `push`, `push_view`,
  `try_push`, `extend_views`, `extend_from`, `get`, `first`, `last`, `iter` (both directions), `range`, `set`,
  `truncate`, `pop`, `clear`, `retain`, and capacity methods counted in bytes.
- `Tree`, an immutable recursive tree in one `Arc<[u8]>` (clone is a reference-count bump), with `NodeRef`,
  `Children`, `Rows`, pre-order and post-order walks, `Tree::rewrite` (children first; `Ok(None)` when nothing
  changes) and its reusable scratch `Rewriter`.
- `TreeBuilder`, bottom-up construction with sticky `BuildError` values instead of panics.
- `#[derive(Pack)]` and `#[derive(TreeNode)]` (crate `smcstylus-varenum-derive`, default feature `derive`), with
  the attributes `copy`, `view = ..`, `new = ..`, `crate = ..` and `compact` (bit-exact short floats).
- Decoding is total: any bytes decode to some value without a panic, a read past the end or a hang. No `unsafe`
  in either crate.
- Tests: differential suites against `Vec` and the owned tree, totality on random and corrupted buffers, a
  200,000-node chain on a 256 KiB stack, a probe crate under strict lint tables, compile-fail examples and a
  fuzz target. A benchmark crate measures replicas of real types (see the README).
