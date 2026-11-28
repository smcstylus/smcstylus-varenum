<div align="center">

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="media/readme/logo-light.svg">
  <img src="media/readme/logo.svg" alt="SMCstylus" width="72">
</picture>

# smcstylus-varenum

**A Rust library: packed storage for enums and structs. Every value takes the bytes of its own variant, and is read back through views you match like the enum.**

[![Rust](https://img.shields.io/badge/Rust-1.85%2B-b7410e?logo=rust&logoColor=white)](#requirements)
[![no unsafe](https://img.shields.io/badge/unsafe-none-2ea44f)](#safety-and-verification)
[![runtime dependencies](https://img.shields.io/badge/runtime%20dependencies-none-2ea44f)](#requirements)
[![License: MIT OR Apache-2.0](https://img.shields.io/badge/License-MIT%20OR%20Apache--2.0-2ea44f)](#license)

[What it does](#what-it-does) · [When to use it](#when-to-use-it) · [Install](#install) · [Quick start](#quick-start) · [API](#api-by-task) · [Performance](#performance) · [Where it loses](#where-it-loses) · [Safety](#safety-and-verification)

</div>

---

<a href="media/readme/quick-start.png"><img src="media/readme/quick-start.png" alt="Rust code: a Shape enum packed into a VarVec, each value stored at the size of its own variant" width="900"></a>

<sub>Quick start: a dot takes 1 byte, a circle 9 and a rectangle 17, instead of 24 bytes each.</sub>

## What it does

A Rust `enum` is as large as its largest variant, and a recursive one puts every child behind its own `Box`. So a
`Vec<Shape>` of dots, circles and rectangles pays the rectangle's size for every dot, and a syntax tree of five
nodes is five allocations of about a hundred bytes each.

`smcstylus-varenum` stores such values as plain bytes, each at the size of its own variant, and reads them back
through borrowed **views** that have the same variants and fields as the type. You declare the type once, as you
would anyway, and add a derive. There are two containers on one encoding layer:

- **`VarVec<T>`**, a growable packed sequence: `push`, iterate in both directions, `get(i)`, sub-ranges, `retain`.
- **`Tree<T>`**, an immutable recursive tree in a single `Arc<[u8]>`: one allocation per tree, a reference-count
  bump to clone, children reached in O(1), built bottom-up, rewritten without touching unchanged trees.

```rust
use smcstylus_varenum::{Pack, VarVec};

#[derive(Clone, Copy, Debug, PartialEq, Pack)]
#[varenum(copy)]
enum Shape {
    Dot,                                  //  1 byte
    Circle { r: f64 },                    //  9 bytes
    Rect { w: f64, h: f64 },              // 17 bytes
}

let mut shapes = VarVec::new();
shapes.push(Shape::Dot);
shapes.push(Shape::Circle { r: 2.0 });
shapes.push(Shape::Rect { w: 3.0, h: 4.0 });
assert_eq!(shapes.byte_len(), 1 + 9 + 17);          // a Vec<Shape> takes 3 x 24

for shape in &shapes {
    if let Shape::Rect { w, h } = shape {
        assert_eq!(w * h, 12.0);
    }
}
```

| | |
|---|---|
| 📦 **The size of the variant, not of the enum** | One tag byte and the fields of that variant. Strings and lists are stored inline, so a value with a `String` or a `Vec` inside is still one run of bytes, with no allocation of its own. |
| 🌳 **A whole tree in one allocation** | `Tree<T>` is 16 bytes on the stack and one `Arc<[u8]>` on the heap. Cloning it is a reference-count bump; comparing two trees is a byte comparison. |
| 🧩 **Your type stays your type** | `#[derive(Pack)]` or `#[derive(TreeNode)]` on an ordinary enum or struct generates the view. Code that builds or transforms owned values keeps working; only the stored form changes. |
| 🔒 **No `unsafe`, no panics on bad bytes** | Both crates are `#![forbid(unsafe_code)]`, and so is the generated code. Decoding is total: any bytes decode to some value. Applications that forbid `unsafe`, `unwrap` and `panic!` can use it as it is. |
| ✍️ **Cheap partial rewrites** | `Tree::rewrite` rebuilds a tree through a closure, children first, and returns `None`, without allocating, when nothing changed. |

It is **not** a drop-in `Vec<T>`: there is no `&T`, `&mut T`, `&[T]` or `Index` into packed storage, and no in-place
edit of a field. Values that own a resource (an `Arc<Image>`, a `HashMap`, a trait object) cannot be stored. The byte
layout is private and is not a serialization format.

## When to use it

The trade is simple: **less memory and cheap copies, for a decode on every read.**

| Use varenum when | Do not use it when |
|---|---|
| You keep **many or large** values in memory: hundreds of thousands of small trees, pages of tens of thousands of records. Past the size of the CPU cache, the packed form is read as fast as the plain one or faster, in 7 to 12 times less memory. | The data is **small and read again and again**: one tree or one short list that stays in the CPU cache. Decoding then costs 2 to 4.5 times the plain read, and more when a pass reads a single field per record or runs backwards. |
| You **clone or snapshot** often (undo history, copies handed to another thread). A packed page clones 10 to 200 times faster than the `Vec`; a tree clones by a reference-count bump. | You need **random access by index** in a hot loop. `get(i)` is 11 to 15 times slower than `Vec` indexing; walk with `iter()` or `range()` instead when you can. |
| You **rewrite a few values out of many** (rename, renumber, adjust references). Unchanged trees are found by a linear scan and keep their allocation. | You need `&mut T`, `&[T]`, slice patterns, sorting or `insert` / `remove` in the middle. |
| You compare or hash whole values often: it is a `memcmp` over one buffer. | The values own resources (reference-counted images, maps, trait objects). |
| Your application forbids `unsafe` and panics. | You want a file format. The layout is private and may change in any release. |

The numbers behind this table are in [Performance](#performance) and [Where it loses](#where-it-loses).

## Requirements

- **Rust 1.85 or newer** (edition 2024). Nothing in the crate needs a newer compiler.
- **No runtime dependencies.** The default feature `derive` adds the proc-macro crate `smcstylus-varenum-derive`
  (build-time `syn` 2, `quote`, `proc-macro2`). With `default-features = false` the crate has no dependencies at
  all; `Pack` can then be implemented by hand, while `TreeNode` needs the derive.
- `std` is required (`Arc`, `Vec`).

## Install

The crate is not on crates.io. Add it from Git:

```toml
[dependencies]
smcstylus-varenum = { git = "https://github.com/smcstylus/smcstylus-varenum", tag = "v1.0.0" }
```

The crate is imported as `smcstylus_varenum`; the derive crate `smcstylus-varenum-derive` is pulled in by the
default feature `derive`. Use `default-features = false` to build without it.

**Prerequisites.** A Rust toolchain, 1.85 or later:

```sh
sudo apt install build-essential curl git
curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh   # installs rustup, cargo and the stable toolchain
rustup update stable
```

**Update.** Change the `tag` and run `cargo update -p smcstylus-varenum`.

**Uninstall.** Remove the dependency line from `Cargo.toml`; the crate keeps nothing outside your build directory.

## Quick start

### A packed sequence

A record with a keyword, a list of operands and a position in its source, shaped like an operator of a page
description language.

```rust
use smcstylus_varenum::{Pack, VarVec};

#[derive(Clone, Debug, PartialEq, Pack)]
enum Operand {
    Int(i64),
    Real(f64),
    Name(String),
    Array(Vec<Operand>),              // nesting through Vec<Self> is stored inline
}

#[derive(Clone, Debug, PartialEq, Pack)]
struct Op {
    keyword: String,
    operands: Vec<Operand>,
    span: std::ops::Range<usize>,
}

let mut ops: VarVec<Op> = VarVec::new();
ops.push(Op { keyword: "cm".into(), operands: vec![Operand::Real(72.5), Operand::Real(700.0)], span: 0..12 });
ops.push(Op { keyword: "Tf".into(), operands: vec![Operand::Name("F1".into()), Operand::Int(12)], span: 13..22 });

// The derive generated `OpRef<'_>` and `OperandRef<'_>`: same fields, borrowed data, nothing allocated.
for op in &ops {
    match op.keyword {
        "cm" => {
            let Some(OperandRef::Real(x)) = op.operands.first() else { panic!() };
            assert_eq!(x, 72.5);
        }
        "Tf" => assert_eq!(op.operands.len(), 2),
        _ => {}
    }
    assert!(op.span.start < op.span.end);
}

assert_eq!(ops.get(1).unwrap().keyword, "Tf");               // by position
assert_eq!(ops.range(1..).count(), 1);                       // a sub-range; `.rev()` works too
let copy = ops.clone();                                      // two memcpys, whatever the element count
assert!(copy == ops);                                        // a byte comparison
let back: Op = Op::unpack(ops.get(0).unwrap());              // an owned value again, when you need one
assert_eq!(back.keyword, "cm");
```

### A packed tree

Child fields are recognized by their spelling: `Box<Self>`, `Option<Box<Self>>`, `Vec<Self>`, `Vec<Vec<Self>>`.

```rust
use smcstylus_varenum::{NodeRef, Tree, TreeNode};

#[derive(Debug, PartialEq, TreeNode)]
enum Expr {
    Num(#[varenum(compact)] f64),         // 2.0 takes 2 bytes instead of 8, bit-exact
    Var(String),
    Add(Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
}

fn eval(e: NodeRef<'_, Expr>, x: f64) -> f64 {
    match e.get() {                                           // ExprRef<'_>: a shallow view of one node
        ExprRef::Num(n) => n,
        ExprRef::Var(_) => x,
        ExprRef::Add(a, b) => eval(a, x) + eval(b, x),
        ExprRef::Call("max", args) => args.iter().map(|a| eval(a, x)).fold(f64::MIN, f64::max),
        ExprRef::Call(..) => f64::NAN,
    }
}

// From an owned value...
let owned = Expr::Add(
    Box::new(Expr::Var("x".into())),
    Box::new(Expr::Call("max".into(), vec![Expr::Num(2.0), Expr::Num(5.0)])),
);
let tree = Tree::pack(&owned);
assert_eq!(eval(tree.root(), 1.0), 6.0);
assert_eq!(tree.unpack(), owned);

// ...or built bottom-up, with no owned tree in between: push the children, then the parent.
let mut b = smcstylus_varenum::TreeBuilder::new();
let x = b.push(ExprNew::Var("x"));
let two = b.push(ExprNew::Num(2.0));
let five = b.push(ExprNew::Num(5.0));
let max = b.push(ExprNew::Call("max", &[two, five]));
let root = b.push(ExprNew::Add(x, max));
let built: Tree<Expr> = b.finish(root).unwrap();
assert!(built == tree);                                       // the same bytes, whichever way it was built

let shared = tree.clone();                                    // a reference-count bump
assert!(Tree::ptr_eq(&shared, &tree));
assert_eq!(tree.walk().count(), 5);                           // parents first
assert_eq!(tree.nodes().count(), 5);                          // children first: a linear scan, no allocation
```

### Rewriting many trees, changing a few

```rust
use smcstylus_varenum::{Rewriter, Tree, TreeNode};

#[derive(Debug, PartialEq, TreeNode)]
enum Expr {
    Num(#[varenum(compact)] f64),
    Var(String),
    Add(Box<Expr>, Box<Expr>),
}

fn rename(tree: &Tree<Expr>, from: &str, to: &str, scratch: &mut Rewriter<Expr>) -> Option<Tree<Expr>> {
    // Read-only scan first: an untouched tree costs one pass over its bytes and no allocation.
    if !tree.nodes().any(|n| n.get() == ExprRef::Var(from)) {
        return None;
    }
    let rebuilt = tree.rewrite(scratch, |b, node, _kids| match node.get() {
        ExprRef::Var(name) if name == from => Some(b.push(ExprNew::Var(to))),   // replace this node
        _ => None,                                                              // keep it, with its new children
    });
    rebuilt.unwrap_or(None)
}

let trees: Vec<Tree<Expr>> = vec![
    Tree::pack(&Expr::Add(Box::new(Expr::Var("a".into())), Box::new(Expr::Num(1.0)))),
    Tree::pack(&Expr::Num(7.0)),
];
let mut scratch = Rewriter::new();                            // reused: no allocation per tree after warm-up
let renamed: Vec<Tree<Expr>> =
    trees.iter().map(|t| rename(t, "a", "total", &mut scratch).unwrap_or_else(|| t.clone())).collect();
assert_eq!(renamed[0].unpack(), Expr::Add(Box::new(Expr::Var("total".into())), Box::new(Expr::Num(1.0))));
assert!(Tree::ptr_eq(&renamed[1], &trees[1]));                // the unchanged tree is shared, not copied
```

## API by task

Everything below is the whole public API: 2 traits, 20 types, 1 function, 2 derives, 5 attributes.

### Declare a type

| Derive | On | Generates |
|---|---|---|
| `#[derive(Pack)]` | a non-generic struct or enum (unit, tuple and named forms; up to 256 variants) | `<Name>Ref<'a>`: the same shape, visibility and field names, each field typed as its view; and `impl Pack for Name` |
| `#[derive(TreeNode)]` | a non-generic, recursive struct or enum with at least one leaf shape | `<Name>Ref<'a>` (view: children as `NodeRef` / `Children` / `Rows`), `<Name>New<'a>` (builder input: children as `NodeId` / `&[NodeId]`) and `impl TreeNode for Name` |

| Field type | Stored as | Its view |
|---|---|---|
| `bool`, `u8`, `i8` | 1 byte | itself |
| `u16`, `u32`, `u64`, `usize` | 1 to 10 bytes (small values are short) | itself |
| `i16`, `i32`, `i64`, `isize` | the same, small magnitudes of either sign are short | itself |
| `f32`, `f64` | 4 / 8 bytes, bit-exact | itself |
| `char` | 1 to 3 bytes | itself |
| `String`, `Box<str>`, `Arc<str>` | length + UTF-8 | `&'a str` |
| `Vec<T>`, `Box<[T]>`, `Arc<[T]>` | count + elements, inline | `Items<'a, T>` |
| `[T; N]`, tuples of 2 to 6, `Option<T>`, `Box<T>` | their parts in order | `[View; N]`, a tuple of views, `Option<View>`, the view of `T` |
| `std::ops::Range<T>` | start, end | `Span<View>` with public `start` and `end` |
| another type with `Pack` | its own encoding | its view |
| `Box<Self>` (trees) | a link to the child | `NodeRef<'a, Name>` |
| `Option<Box<Self>>` (trees) | a presence byte + a link | `Option<NodeRef<'a, Name>>` |
| `Vec<Self>` (trees) | a count + links | `Children<'a, Name>` |
| `Vec<Vec<Self>>` (trees) | row lengths + links; rows may be ragged | `Rows<'a, Name>` |

| Attribute | On | Meaning |
|---|---|---|
| `#[varenum(copy)]` | a `Copy` type, `Pack` only | The type is its own view: reads return `Name` by value and no `NameRef` is generated. For small plain types (`enum BinOp`, `struct Point`). |
| `#[varenum(compact)]` | an `f64` or `f32` field | Variable length, bit-exact: a length byte, then the significant bytes. `0.0` takes 1 byte, `2.0` 2, `1.0` 3, `0.1` 9. Good for numbers that are often small integers. |
| `#[varenum(view = Ident)]` | the type | The name of the generated view (default `<Name>Ref`). |
| `#[varenum(new = Ident)]` | the type, `TreeNode` only | The name of the generated builder input (default `<Name>New`). |
| `#[varenum(crate = path)]` | the type | Where the runtime crate is, when it is renamed or re-exported. |

Compile errors with a clear message: a generic type, a union, a field type without `Pack`, `Box<Self>` under
`derive(Pack)`, a child field in another shape (`Box<(Self, Self)>`), a tree type with no leaf, `copy` on a type
that is not `Copy`, `compact` on another field type, a `Vec<T>` whose `T` encodes to zero bytes.

`derive(Pack)` may nest through `Vec<Self>` (an array of arrays). That nesting is read lazily, but `pack`, `unpack`,
`==` and `Debug` recurse once per level, as they do on the owned type: bound the nesting depth of untrusted input.
`Tree` never recurses.

### `VarVec<T>`: a packed sequence

| Task | Call |
|---|---|
| Create | `VarVec::new()` (allocates nothing), `with_capacity_bytes(n)`, `iter.collect()`, `extend(..)` |
| Reserve | `reserve_bytes(n)`, `try_reserve_bytes(n)`, `shrink_to_fit()`. The unit is **encoded bytes**, not elements |
| Append | `push(value)` or `push(&value)`: returns the index. `push_view(view)`, `extend_views(iter)` from views. `try_push(&value)` reserves fallibly and leaves the vector unchanged on error |
| Copy a range from another vector | `out.extend_from(src.range(i..j))`: raw bytes, no decoding |
| Read | `get(i)`, `first()`, `last()` (O(1)), `iter()`, `range(a..b)` (clamped, never panics), `for x in &v`, `to_vec()` |
| Walk backwards, look ahead | `iter().rev()`, `nth`, `nth_back`; clone the iterator to peek |
| Change | `set(i, &value)` (any size), `truncate(len)`, `pop()`, `clear()`, `retain(\|view\| ..)` |
| Measure | `len()`, `is_empty()`, `byte_len()` (encoded), `heap_bytes()` (allocated) |
| Compare, hash, copy | `==`, `Hash` (by bytes), `clone()` (two memcpys), `Debug` (as a list) |

An index is a stable identifier until the vector is truncated, popped, retained or `set`. A view borrows the
vector, so the borrow checker forbids `push` while a view is alive; pushing between reads is fine. There is no
`insert` or `remove`.

`get(i)` loads a checkpoint and skips at most three elements (the checkpoints take 2 bytes per element; none are
kept when every element has the same size). Iteration is the fast path; see [Where it loses](#where-it-loses).

### `Items<'a, T>`: the view of a list field

`len`, `is_empty`, `iter`, `get(i)`, `first`, `last`, `to_vec`, `Items::from_slice(&[T])`; `as_bytes()` and `Deref`
to `[u8]` for byte lists. It reads the same whether it wraps packed bytes or a borrowed slice of owned values, and
the two compare equal. For variable-size elements `get(i)` and `last()` skip from the start: lists in records are
usually short. `items.iter().filter(pred).last()` searches from the end in one pass.

### `Tree<T>`: a packed tree

| Task | Call |
|---|---|
| Pack an owned value | `Tree::pack(&value)` (iterative, any depth) |
| Back to owned | `tree.unpack()`, `node.unpack()` |
| Read | `tree.root()` gives a `NodeRef`; `node.get()` decodes one node into the generated view |
| Children, whatever the variant | `node.children()` |
| Walk | `tree.walk()` / `node.walk()` (parents first), `tree.nodes()` / `node.nodes()` (children first, a linear scan with no allocation) |
| A subtree as its own tree | `node.to_tree()`: one memcpy, one allocation |
| Clone, compare, hash | `clone()` (reference-count bump), `==` and `Hash` (by bytes, with a pointer fast path), `Tree::ptr_eq` |
| Measure | `tree.byte_len()` (heap use is that plus 16), `node.byte_len()` |

`NodeRef`, `Children` and `Rows` are `Copy` handles, cheap to put on a stack of your own.

| `Children` (a `Vec<Self>` field, or all children) | |
|---|---|
| Like a slice | `len`, `is_empty`, `get(i)` (O(1)), `first`, `last`, `iter()` (both directions), `slice(a..b)`, `split_first`, `split_last`, `chunks(n)` |
| Instead of slice patterns | `let Some([cond, then]) = args.as_array() else { .. }` |

`Rows` (a `Vec<Vec<Self>>` field) has `len`, `is_empty` and `iter()`, which yields one `Children` per row.

### `TreeBuilder<T>`: build bottom-up

| Task | Call |
|---|---|
| Create | `TreeBuilder::<T>::new()`, `with_capacity_bytes(n)`. Name `T` when it cannot be inferred from the result |
| Add a node | `push(NameNew::Variant(.., child_ids))` returns a `NodeId` |
| Graft what exists | `push_tree(node)` (a packed subtree, one memcpy), `push_owned(&value)` |
| The same node over new children | `keep(node, &kids)` |
| Read back what was built | `node(id)`, `id_of(node)` |
| Drop finished nodes (a parser merging two operands) | `truncate(id)`: removes that node, its subtree and everything pushed after it |
| Finish | `finish(root)` returns `Result<Tree<T>, BuildError>` and leaves the builder empty with its capacity; `clear()`; `byte_len()` |

Children are named by id. When they are the most recently finished nodes, in order, as in every bottom-up parser,
the parent is simply appended. In any other order the builder copies the named subtrees into place first: that
costs scratch bytes, never correctness. No method panics: a stale or foreign id, or a wrong child count in `keep`,
is remembered and reported by `finish`.

### `Tree::rewrite`: rebuild through a closure

`tree.rewrite(&mut scratch, |builder, old_node, kids| ..)` calls the closure once per node, children before
parents, left to right. `kids` are the ids of the node's already rewritten children. Return `None` to keep the node
(with its new children), or `Some(id)` to use another node instead: a new leaf, a new parent over `kids`, one of the
`kids`, a kept node wrapped in something. The result is `Ok(None)`, with no allocation, when the rebuilt tree is
byte-identical to the original. `Rewriter` is the reusable scratch space; keep one for a whole pass.

### A hand-written `Pack`

For a type with private fields, implement `Pack` by delegating to the encoding of its parts, then test it:

```rust
use smcstylus_varenum::{Items, Pack, Reader, Writer, check};

pub struct Dict { entries: Vec<(String, f64)> }               // plus, say, a private index

impl Pack for Dict {
    type View<'a> = Items<'a, (String, f64)>;
    fn as_view(&self) -> Self::View<'_> { Items::from_slice(&self.entries) }
    fn pack(v: Self::View<'_>, w: &mut Writer<'_>) { <Vec<(String, f64)> as Pack>::pack(v, w) }
    fn view<'a>(r: &mut Reader<'a>) -> Self::View<'a> { <Vec<(String, f64)> as Pack>::view(r) }
    fn unpack(v: Self::View<'_>) -> Self { Dict { entries: v.to_vec() } }
    fn skip(r: &mut Reader<'_>) { <Vec<(String, f64)> as Pack>::skip(r) }
    fn shorten<'s, 'l: 's>(v: Self::View<'l>) -> Self::View<'s> { v }
}

assert!(check(&Dict { entries: vec![("a".into(), 1.0)] }));   // in your tests: catches a pack / view mismatch
```

`Writer` has `u8`, `bytes` and `varint`; `Reader` has `u8`, `bytes`, `varint` and `remaining`. Neither can be
constructed outside the crate, so every buffer is written by the library. A wrong hand-written impl gives wrong
values; it cannot cause undefined behaviour, a panic or a hang.

### Equality, hashing, `Debug`

- **Views compare by value**, like the owned type: `f64` fields follow `f64` rules (`0.0 == -0.0`, `NaN != NaN`).
  A view equals the view of an owned value: `seq.first() == Some(Seg::Close.as_view())`.
- **Containers and tree handles compare and hash by bytes** (`VarVec`, `Tree`, `NodeRef`, `Children`, `Rows`). The
  encoding is canonical, so this is structural equality, except that floats compare by bit pattern (`0.0 != -0.0`).
  Floats are never normalized.
- `Debug` of a view prints like the owned type; a `NodeRef` prints as `@offset`; a `Tree` prints as an indented
  outline, one node per line.

### `Send`, `Sync`, panics

`VarVec<T>`, `Tree<T>`, `NodeRef`, `Children`, `Rows`, `TreeBuilder` and `Rewriter` are `Send + Sync` for every `T`:
they hold only bytes. `Items<'_, T>` can borrow a real `&[T]`, so it is `Send + Sync` when `T: Sync`.

No public function panics on any input. Allocation failure aborts, as in `std`; `try_reserve_bytes` and `try_push`
are the fallible paths.

## Performance

Measured on replicas of real types, with real data where the data exists. Each scenario ran in its own process,
7 samples; the tables show the **best minimum**, lower is better, 🟢 marks the better value. `nativ` is the plain
Rust layout the application uses today (`Box` tree, `Vec` of structs). Machine: a shared 6-vCPU VM (Xeon E5-2637
v4, 3.5 GHz), load 3.3 to 5.2 during the run, rustc 1.100.1, release profile, `codegen-units = 1`. The scenarios are
in `bench/` (see [Reproduce](#reproduce)).
These figures come from one run by the implementer; a three-round run has not been done yet.

### On the data of the storytold Craft applications

| Application | Source and exact version | Licence | What was taken |
|---|---|---|---|
| **GridCraft** (spreadsheet) | <https://github.com/storytold/gridcraft>, commit `ba59730` (2026-11-27) | MIT OR Apache-2.0 | The 1,250 formula literals its own sources test with (`fixtures/formulas-gridcraft.txt`; 1,058 are accepted by the benchmark's small parser), the shape of its 100,000-row benchmark sheet (three formulas per row: `=A1*2`, `=B1+A1`, `=SUM(A1:C1)`), and a replica of its formula tree type `Expr`, with its iterative `Clone`, `PartialEq`, `walk`, `map` and its reference-adjustment code. |
| **craft-libs** (the shared libraries PdfCraft is built on) | <https://github.com/storytold/craft-libs>, commit `6bfe8e7` (2026-11-28) | MIT OR Apache-2.0 | A replica of the PDF content-stream operator type `Op` with its `Object` operands and the serializer. Replicas of the PostScript path segment and the Affinity object-stream value (`ps` and `affinity` crates). |

The replicas live in the benchmark crate (`bench/src/replica/`), each with its origin and licence notice; nothing
of the applications is built or linked. PDF pages are measured on **three real documents kept outside the
repository** (13,624, 14,549 and 50,597 content operators; called A, B and C below) and on synthetic pages that
reproduce their operator mix.

#### GridCraft: formula trees

Each formula is stored as one `Tree<Expr>` instead of an `Arc<Expr>` with a `Box` per child.

| Memory | varenum | nativ |
|---|---|---|
| 300,000 formulas of the 100,000-row sheet: bytes per tree | 🟢 56.9 B | 421.3 B |
| the same: allocations per tree | 🟢 1 | 3 |
| the same: bytes per formula cell (text + wrapper + tree) | 🟢 192.9 B | 549.3 B |
| 1,058 formulas from GridCraft's tests: bytes per tree | 🟢 66.1 B | 702.7 B |
| the same: allocations per tree | 🟢 1 | 4.5 |
| `=A1*2+1` | 🟢 64 B, 1 allocation | 576 B, 5 allocations |
| `=A1+A2+...+A4096` | 🟢 57,248 B, 1 allocation | 917,408 B, 8,191 allocations |

Bytes are heap chunks as glibc rounds them. A tree handle is 16 bytes inline, against 8 for `Arc<Expr>`.

| 300,000 formulas (they do not fit the CPU cache) | varenum | nativ |
|---|---|---|
| Build: parser straight into the stored tree | 🟢 97.4 ms | 146.5 ms |
| Evaluation-shaped walk (arithmetic, `SUM`, lazy `IF`) | 🟢 79.4 ms | 104.6 ms |
| The same on 500,000 formulas with text, name dispatch and sheet-qualified references | 🟢 269.4 ms | 349.1 ms |
| Collect the references of every formula (linear scan of each tree) | 🟢 56.8 ms | 92.4 ms |
| Print every formula back to text | 🟢 95.8 ms | 135.8 ms |
| Compare every formula with an equal one stored elsewhere | 🟢 17.0 ms | 116.8 ms |
| Clone all trees (reference-count bump against deep clone) | 🟢 21.6 ms | 219.3 ms |
| Fill down: a shifted copy of every formula | 🟢 143.3 ms | 182.3 ms |

| Rewrite all formulas after a row insert | varenum | nativ, clone + `map` + compare | nativ, read-only check first |
|---|---|---|---|
| nothing affected | 🟢 54.6 ms | 170.8 ms | 91.4 ms |
| 1% of the formulas affected | 🟢 61.8 ms | 190.1 ms | 85.9 ms |
| 50% affected | 🟢 102.5 ms | 173.2 ms | 126.9 ms |
| all affected | 🟢 135.6 ms | 183.7 ms | 170.9 ms |

The third column is what the application can already do without any library (scan first, clone only what
changes); it is the fair baseline. At 100% the varenum figure is the rewrite without the scan.

The same operations on **small sets that stay in the CPU cache** go the other way:

| Small sets, repeated (in cache) | varenum | nativ |
|---|---|---|
| Evaluate the 1,058 test formulas, 200 times | 36.7 ms | 🟢 19.0 ms |
| Evaluate one 4,096-operand chain, 200 times | 42.4 ms | 🟢 22.4 ms |
| Evaluate one function body 1,000,000 times with a new argument | 404.1 ms | 🟢 167.4 ms |
| Print the 1,058 test formulas, 100 times | 36.4 ms | 🟢 23.5 ms |
| Build the 1,058 test formulas (parser to stored tree) | 530.7 µs | 🟢 525.6 µs |
| Build a 4,096-operand chain, a 255-argument call and a 4,096-element array | 632.7 µs | 🟢 515.8 µs |

#### PDF pages of content operators (craft-libs `Op`)

A page is kept as one `VarVec<Op>` instead of a `Vec<Op>` whose every operator owns two to four heap blocks.

| Memory of a retained page | varenum | nativ |
|---|---|---|
| Document A (14,549 operators): bytes per operator | 🟢 29.5 B | 301.5 B |
| Document B (50,597 operators): bytes per operator | 🟢 38.2 B | 365.7 B |
| Document C (13,624 operators): bytes per operator | 🟢 30.3 B | 310.3 B |
| Synthetic text page (20,000 operators): bytes per operator | 🟢 43.8 B | 520.7 B |
| Synthetic vector page (46,000 operators): bytes per operator | 🟢 37.5 B | 332.2 B |
| Allocations for a whole page | 🟢 2 | 30,094 to 99,402 |

| Whole-page operations | Document | varenum | nativ |
|---|---|---|---|
| Clone the page | A | 🟢 31.3 µs | 3.93 ms |
| | B | 🟢 495.5 µs | 18.58 ms |
| | C | 🟢 26.6 µs | 1.49 ms |
| Compare two equal pages | A | 🟢 20.5 µs | 506.0 µs |
| | B | 🟢 79.5 µs | 9.25 ms |
| | C | 🟢 17.0 µs | 696.8 µs |
| Copy 200 ranges of 500 operators into a new list | A | 🟢 4.08 ms | 31.02 ms |
| | B | 🟢 2.08 ms | 45.00 ms |
| | C | 🟢 1.29 ms | 24.90 ms |
| Serialize the page back to PDF syntax (byte-identical output) | A | 🟢 4.40 ms | 4.42 ms |
| | B | 🟢 25.38 ms | 36.68 ms |
| | C | 🟢 5.26 ms | 6.12 ms |

| Reading | Document | varenum | nativ |
|---|---|---|---|
| Forward scan: keyword match, numeric operands, names, strings | A | 549.2 µs | 🟢 118.4 µs |
| | B | 🟢 2.53 ms | 2.66 ms |
| | C | 476.9 µs | 🟢 115.7 µs |
| Build the retained page from the operator stream | A | 2.68 ms | 🟢 1.66 ms |
| | B | 🟢 11.94 ms | 12.08 ms |
| | C | 2.74 ms | 🟢 1.38 ms |
| Reverse scan | A | 584.0 µs | 🟢 40.7 µs |
| | B | 1.88 ms | 🟢 145.0 µs |
| | C | 560.7 µs | 🟢 35.5 µs |
| 1,000,000 random `get(i)` | A | 74.1 ms | 🟢 6.3 ms |
| | B | 111.9 ms | 🟢 8.8 ms |
| | C | 71.6 ms | 🟢 4.8 ms |

Documents A and C fit the CPU cache whole, so the plain `Vec` is read at full speed and the decode shows.
Document B does not, and the forward scan is level. The synthetic 1,000,000-operator page behaves like B.

### Where it loses

All of these are measured, and none is a bug: reading decodes, and a decode costs more than following a pointer
to a value that is already in the cache.

| Case | Measured | What to do |
|---|---|---|
| **Random `get(i)`** on a `VarVec` of variable-size elements | 11 to 15 times slower than `Vec` indexing (70 to 110 ns against 5 to 9 ns per lookup) | Walk with `iter()` / `range(a..b)`. Keep positions you look up often in a side list of your own. |
| **Scanning a small page that sits in the CPU cache** (about 14,000 operators) | forward scan about 4 to 4.6 times slower; a reverse scan or a look-ahead that reads one field per record 4 to 17 times slower | Fine for a pass per user action; not for an inner loop. Pages larger than the cache scan at 0.95 to 1.4 times the `Vec` time. |
| **Reading a small tree again and again from the cache** (one formula evaluated 10^6 times, a small set re-evaluated) | 1.9 to 2.8 times slower than the `Box` tree | Prepare once, run many times: see below. Or keep `tree.unpack()` for the few values that are that hot. |
| **Cloning hundreds of thousands of separate trees** | 7 to 10 times faster than a deep clone, not more: each reference-count bump touches that tree's allocation | Nothing; it is still the cheapest copy there is. |
| **Building pathological shapes** (a 4,096-operand chain, a 255-argument call, a 4,096-element array) | 1.23 to 1.25 times slower than the `Box` build; level on ordinary formulas, 1.5 times faster on 300,000 of them | Nothing. |
| **`last()` or `get(i)` on a long list field** of variable-size elements | O(length): 13 µs on a 5,000-element list | Lists inside records are meant to be short; iterate once instead of indexing. |
| **Inline nesting through `Vec<Self>` under `derive(Pack)`** | 1,000 levels need 1 to 1.5 MiB of stack in an unoptimized build, 0.5 to 0.75 MiB in release | Bound the nesting depth of untrusted input (the PDF and object-stream parsers this was measured for stop at 128 and 384 levels). `Tree` has no such limit. |
| **`#[varenum(compact)]` floats** | a scan of path segments is 1.5 to 1.9 times slower with compact coordinates than with plain 8-byte ones | Use it where memory matters more than scan speed (it halves glyph outlines: 17.2 against 36.3 bytes per segment). |
| **A string that was shared by reference count** (`Arc<str>` in the owned type) | reading it gives a `&str`; making an owned `Arc<str>` from it allocates | Keep a cache on your side if it shows in a profile. |
| **The handle** | `Tree<T>` is 16 bytes, `Arc<T>` is 8; `VarVec<T>` is 64 bytes, `Vec<T>` is 24 | Matters only for millions of tiny containers. |

**Prepare once, run many times.** For a tree that is read millions of times, decode it once into a flat list of
steps and run that. The benchmark crate has a worked example for formulas (`bench/src/program.rs`): a `Program`
built from `tree.root()` that reads the current cells and arguments on every run, keeps the order of operations
and errors, and still skips the branch an `IF` does not take.

| Repeated evaluation, preparation included in every sample | varenum, prepared program | varenum, direct | nativ |
|---|---|---|---|
| The 1,058 test formulas, 200 times | 🟢 16.2 ms | 36.7 ms | 19.0 ms |
| One 4,096-operand chain, 200 times | 🟢 9.3 ms | 42.4 ms | 22.4 ms |
| One function body, 1,000,000 times | 🟢 140.7 ms | 404.1 ms | 167.4 ms |

A note on fairness: the `nativ` column runs the ordinary recursive evaluator on the `Box` tree. A native evaluator
that also compiled its formulas into a program would be another comparison, and would likely be faster still; what
the table shows is that the packed tree does not stand in the way of that technique. The program costs memory of
its own: 131 KB for the 4,096-operand chain (the packed tree is 57 KB, the `Box` tree 917 KB), 528 bytes for the
function body.

### Smaller shapes

| 1,000,000 path segments (`Move` / `Line` / `Curve` / `Close`) | varenum | nativ |
|---|---|---|
| Line-heavy path: bytes per segment | 🟢 21.7 B | 56.0 B |
| Curve-heavy glyph outlines: bytes per segment (compact coordinates) | 🟢 17.2 B | 56.0 B |
| Line-heavy path: push all | 🟢 56.9 ms | 77.8 ms |
| Line-heavy path: forward scan | 🟢 7.7 ms | 12.0 ms |
| Line-heavy path: clone | 🟢 6.2 ms | 59.9 ms |
| Curve-heavy outlines: `last()` then `pop()`, down to empty | 23.4 ms | 🟢 11.7 ms |

| 1,000,000 tagged values of an object stream (integers, floats, strings, small arrays) | varenum | nativ |
|---|---|---|
| One vector for the whole stream: bytes per value | 🟢 15.2 B | 55.3 B |
| One vector per object (4.5 values each): bytes per object | 🟢 154.8 B | 285.1 B |
| Clone | 🟢 5.3 ms | 39.2 ms |
| Forward scan | 29.7 ms | 🟢 11.1 ms |
| Reverse search by tag | 62.6 ms | 🟢 7.2 ms |

### Reproduce

```sh
cargo run --release -p varenum-bench -- list          # the scenario names
cargo run --release -p varenum-bench -- mem           # one scenario per process
cargo run --release -p varenum-bench -- eval
cargo run --release -p varenum-bench -- pdf-scan
```

`VARENUM_REPS` sets the samples per measurement (default 7) and `VARENUM_ROWS` the rows of the formula sheet
(default 100000). To measure your own PDF pages, run `tools/pdf_ops.py file.pdf file.ops` and point
`VARENUM_PDF_OPS` at the directory with the `.ops` files; `tools/xlsx_formulas.py` dumps the formulas of a
workbook in the format of `fixtures/formulas-gridcraft.txt`.

## Safety and verification

- **No `unsafe`.** Both crates are `#![forbid(unsafe_code)]`; the derive output contains no `unsafe`, no
  `#[allow]`, no `unwrap` / `expect` / `panic!` and no slice indexing, uses fully qualified paths only, and marks
  its impls `#[automatically_derived]`. The only `unsafe` in the repository is the counting allocator of the
  benchmark crate, which is never published.
- **Decoding is total.** Every read bounds-checks: past the end it yields zeros or empty slices, an unknown variant
  tag reads as the first variant, invalid UTF-8 as `""`, a count is clamped to the bytes that hold it, a node with
  a broken link reads as a leaf. Strings are validated on every read. The library code is compiled with
  `clippy::indexing_slicing`, `arithmetic_side_effects`, `unwrap_used`, `expect_used`, `panic` and `unreachable`
  denied.
- **Tests.** Differential suites drive `VarVec` against `Vec<T>` and `Tree` against the owned type with random
  scripts, compared after every step: four element types, every construction path of a tree giving the same bytes,
  `rewrite` equal byte for byte to an owned bottom-up `map`. Totality tests wrap random bytes, and valid buffers
  with bit flips and truncations, as buffers and drive every read path over them; the same is done through the
  public API with a deliberately inconsistent hand-written `Pack`. A 200,000-node chain is packed, unpacked,
  walked, rewritten, compared, hashed and printed on a 256 KiB stack. Compile-fail examples cover every refusal.
- **A probe crate** uses every public item under the lint tables of four real Rust workspaces that forbid `unsafe`
  and deny `unwrap`, `expect`, `panic`, `todo`, `unimplemented`, `unreachable`, `wildcard_imports`,
  `too_many_arguments` and `cognitive_complexity`.
- **Fuzzing.** One libFuzzer run of the `decode` target under AddressSanitizer with debug assertions: 407,656
  executions in 151 seconds, no failure.
- **Toolchains.** All suites pass on Rust 1.85.0 and on stable 1.100.1, in debug and release, with and without the
  `derive` feature; `clippy --all-targets -- -D warnings` and `cargo doc` with `-D warnings` are clean.
- **Not done yet:** an independent adversarial review, and Miri / AddressSanitizer runs of the test suites (there
  is no `unsafe` for them to check; they are planned as a confirmation).

## Build and test

```sh
cargo test --workspace                              # Rust 1.85+
cargo test --workspace --release
cargo test --no-default-features                    # the runtime crate without the derive
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --no-deps -p smcstylus-varenum -p smcstylus-varenum-derive
RUSTFLAGS="--cfg varenum_fuzz" cargo +nightly fuzz run decode -- -max_total_time=600      # needs cargo-fuzz
```

The benchmark crate depends on [`smcstylus-anchorvec`](https://github.com/smcstylus/smcstylus-anchorvec) 0.5.1
(from Git, tag `v0.5.1`) for the arena column of the formula scenarios.

## Links

- Repository: <https://github.com/smcstylus/smcstylus-varenum>
- Changelog: [CHANGELOG.md](CHANGELOG.md)
- Issues: <https://github.com/smcstylus/smcstylus-varenum/issues>
- The idea of enums sized per variant comes from the Goose language: <https://github.com/aardappel/goose>
- The benchmark data and types come from storytold Craft: <https://github.com/storytold/gridcraft>,
  <https://github.com/storytold/craft-libs> (MIT OR Apache-2.0)

## License

MIT or Apache-2.0, at your option (the usual Rust dual licence). See [LICENSE-MIT](LICENSE-MIT) and [LICENSE-APACHE](LICENSE-APACHE), and [NOTICE](NOTICE) for the parts that come from others.

© Mihai Calin Simion · [simion.mihai.calin@gmail.com](mailto:simion.mihai.calin@gmail.com) · [smcstylus.com](https://smcstylus.com) · [github.com/smcstylus](https://github.com/smcstylus)
