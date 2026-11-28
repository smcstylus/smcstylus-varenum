// smcstylus-varenum – replica of the GridCraft formula tree.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Replica of GridCraft's formula tree (`gridcraft/crates/formula/src/ast.rs`, `adjust.rs`;
//! MIT OR Apache-2.0): the same field layout, and the same iterative `Clone`, `PartialEq`, `walk` and `map`.
//! The only additions are the varenum derives and `#[varenum(compact)]` on `Number`.

use smcstylus_varenum::{Pack, TreeNode};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(copy)]
pub struct Anchor {
    pub row: u32,
    pub col: u32,
    pub row_abs: bool,
    pub col_abs: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(copy)]
pub enum RefKind {
    Cell(Anchor),
    Range(Anchor, Anchor),
    Rows(u32, bool, u32, bool),
    Cols(u32, bool, u32, bool),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Pack)]
pub enum SheetSel {
    Current,
    Named(String),
    Span(String, String),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Pack)]
pub struct Reference {
    pub sheet: SheetSel,
    pub kind: RefKind,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(view = StructView)]
pub struct StructRef {
    pub table: String,
    pub specifiers: Vec<StructItem>,
    pub col_start: Option<String>,
    pub col_end: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(copy)]
pub enum StructItem {
    All,
    Data,
    Headers,
    Totals,
    ThisRow,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(copy)]
pub enum UnOp {
    Neg,
    Plus,
    Percent,
    At,
    Spill,
    Trim(TrimMode),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(copy)]
pub enum TrimMode {
    Leading,
    Trailing,
    All,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(copy)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Eq,
    Ne,
    Lt,
    Gt,
    Le,
    Ge,
    Range,
    Union,
    Intersect,
}

impl BinOp {
    pub fn symbol(self) -> &'static str {
        match self {
            BinOp::Add => "+",
            BinOp::Sub => "-",
            BinOp::Mul => "*",
            BinOp::Div => "/",
            BinOp::Pow => "^",
            BinOp::Concat => "&",
            BinOp::Eq => "=",
            BinOp::Ne => "<>",
            BinOp::Lt => "<",
            BinOp::Gt => ">",
            BinOp::Le => "<=",
            BinOp::Ge => ">=",
            BinOp::Range => ":",
            BinOp::Union => ",",
            BinOp::Intersect => " ",
        }
    }
    pub fn precedence(self) -> u8 {
        match self {
            BinOp::Range => 90,
            BinOp::Intersect => 85,
            BinOp::Union => 80,
            BinOp::Pow => 50,
            BinOp::Mul | BinOp::Div => 40,
            BinOp::Add | BinOp::Sub => 30,
            BinOp::Concat => 20,
            BinOp::Eq | BinOp::Ne | BinOp::Lt | BinOp::Gt | BinOp::Le | BinOp::Ge => 10,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Pack)]
#[varenum(copy)]
pub enum CellError {
    Null,
    Div0,
    Value,
    Ref,
    Name,
    Num,
    NA,
    GettingData,
    Spill,
    Calc,
    Circ,
    Python,
}

#[derive(Debug, TreeNode)]
pub enum Expr {
    Number(#[varenum(compact)] f64),
    Text(Arc<str>),
    Bool(bool),
    Error(CellError),
    Array(Vec<Vec<Expr>>),
    Ref(Reference),
    Name(String),
    Struct(StructRef),
    Unary(UnOp, Box<Expr>),
    Binary(BinOp, Box<Expr>, Box<Expr>),
    Call(String, Vec<Expr>),
    Invoke(Box<Expr>, Vec<Expr>),
    Missing,
    Paren(Box<Expr>),
}

impl Expr {
    /// Replica of `Expr::walk`: every node depth-first, parents before children, left to right.
    pub fn walk<'a>(&'a self, f: &mut dyn FnMut(&'a Expr)) {
        let mut pending = Vec::with_capacity(8);
        pending.push(self);
        while let Some(e) = pending.pop() {
            f(e);
            match e {
                Expr::Array(rows) => pending.extend(rows.iter().flatten().rev()),
                Expr::Unary(_, e) | Expr::Paren(e) => pending.push(e),
                Expr::Binary(_, a, b) => {
                    pending.push(b);
                    pending.push(a);
                }
                Expr::Call(_, args) => pending.extend(args.iter().rev()),
                Expr::Invoke(c, args) => {
                    pending.extend(args.iter().rev());
                    pending.push(c);
                }
                _ => {}
            }
        }
    }

    /// Replica of `Expr::map`: rewrites every node bottom-up, children left to right before their parent.
    pub fn map(self, f: &mut dyn FnMut(Expr) -> Expr) -> Expr {
        if let Expr::Binary(op, mut a, mut b) = self {
            if !matches!(*a, Expr::Binary(..)) {
                *a = std::mem::replace(&mut *a, Expr::Missing).map(f);
                *b = std::mem::replace(&mut *b, Expr::Missing).map(f);
                return f(Expr::Binary(op, a, b));
            }
            return Expr::Binary(op, a, b).map_chain(f);
        }
        self.map_chain(f)
    }

    fn map_chain(self, f: &mut dyn FnMut(Expr) -> Expr) -> Expr {
        let mut spine = Vec::new();
        let mut node = self;
        while let Expr::Binary(op, a, b) = node {
            spine.push((op, b));
            node = *a;
        }
        let e = match node {
            Expr::Array(rows) => {
                Expr::Array(rows.into_iter().map(|r| r.into_iter().map(|e| e.map(f)).collect()).collect())
            }
            Expr::Unary(op, e) => Expr::Unary(op, Box::new(e.map(f))),
            Expr::Paren(e) => Expr::Paren(Box::new(e.map(f))),
            Expr::Call(n, args) => Expr::Call(n, args.into_iter().map(|e| e.map(f)).collect()),
            Expr::Invoke(c, args) => {
                Expr::Invoke(Box::new(c.map(f)), args.into_iter().map(|e| e.map(f)).collect())
            }
            other => other,
        };
        let mut acc = f(e);
        while let Some((op, b)) = spine.pop() {
            let b = b.map(f);
            acc = f(Expr::Binary(op, Box::new(acc), Box::new(b)));
        }
        acc
    }

    /// Number of nodes.
    pub fn count(&self) -> usize {
        let mut n = 0;
        self.walk(&mut |_| n += 1);
        n
    }
}

/// Replica of the iterative `Clone` (the left spine of an operator chain is copied in a loop).
impl Clone for Expr {
    fn clone(&self) -> Self {
        if let Expr::Binary(op, a, b) = self {
            if !matches!(**a, Expr::Binary(..)) {
                return Expr::Binary(*op, a.clone(), b.clone());
            }
        }
        let mut spine = Vec::new();
        let mut node = self;
        while let Expr::Binary(op, a, b) = node {
            spine.push((*op, b));
            node = a;
        }
        let mut acc = match node {
            Expr::Number(n) => Expr::Number(*n),
            Expr::Text(t) => Expr::Text(t.clone()),
            Expr::Bool(b) => Expr::Bool(*b),
            Expr::Error(e) => Expr::Error(*e),
            Expr::Array(rows) => Expr::Array(rows.clone()),
            Expr::Ref(r) => Expr::Ref(r.clone()),
            Expr::Name(n) => Expr::Name(n.clone()),
            Expr::Struct(s) => Expr::Struct(s.clone()),
            Expr::Unary(op, e) => Expr::Unary(*op, e.clone()),
            Expr::Binary(op, a, b) => Expr::Binary(*op, a.clone(), b.clone()),
            Expr::Call(n, args) => Expr::Call(n.clone(), args.clone()),
            Expr::Invoke(c, args) => Expr::Invoke(c.clone(), args.clone()),
            Expr::Missing => Expr::Missing,
            Expr::Paren(e) => Expr::Paren(e.clone()),
        };
        while let Some((op, b)) = spine.pop() {
            acc = Expr::Binary(op, Box::new(acc), b.clone());
        }
        acc
    }
}

/// Replica of the iterative `PartialEq` (left spines compared in a loop).
impl PartialEq for Expr {
    fn eq(&self, other: &Self) -> bool {
        let (mut x, mut y) = (self, other);
        let mut right_operands = Vec::new();
        let equal = loop {
            match (x, y) {
                (Expr::Binary(o1, a1, b1), Expr::Binary(o2, a2, b2)) => {
                    if o1 != o2 {
                        return false;
                    }
                    right_operands.push((b1, b2));
                    x = a1;
                    y = a2;
                }
                (Expr::Number(a), Expr::Number(b)) => break a == b,
                (Expr::Text(a), Expr::Text(b)) => break a == b,
                (Expr::Bool(a), Expr::Bool(b)) => break a == b,
                (Expr::Error(a), Expr::Error(b)) => break a == b,
                (Expr::Array(a), Expr::Array(b)) => break a == b,
                (Expr::Ref(a), Expr::Ref(b)) => break a == b,
                (Expr::Name(a), Expr::Name(b)) => break a == b,
                (Expr::Struct(a), Expr::Struct(b)) => break a == b,
                (Expr::Unary(o1, a), Expr::Unary(o2, b)) => break o1 == o2 && a == b,
                (Expr::Call(n1, a), Expr::Call(n2, b)) => break n1 == n2 && a == b,
                (Expr::Invoke(c1, a), Expr::Invoke(c2, b)) => break c1 == c2 && a == b,
                (Expr::Missing, Expr::Missing) => break true,
                (Expr::Paren(a), Expr::Paren(b)) => break a == b,
                _ => break false,
            }
        };
        equal && right_operands.into_iter().rev().all(|(b1, b2)| b1 == b2)
    }
}

pub const MAX_ROWS: u32 = 1_048_576;
pub const MAX_COLS: u32 = 16_384;

/// Copy/fill: a relative anchor moves by `(dr, dc)`; `None` when it leaves the sheet.
fn shift_anchor(a: Anchor, dr: i64, dc: i64) -> Option<Anchor> {
    let row = if a.row_abs { a.row as i64 } else { a.row as i64 + dr };
    let col = if a.col_abs { a.col as i64 } else { a.col as i64 + dc };
    if (0..MAX_ROWS as i64).contains(&row) && (0..MAX_COLS as i64).contains(&col) {
        Some(Anchor { row: row as u32, col: col as u32, ..a })
    } else {
        None
    }
}

/// The position part of `shift_ref` (adapted from `adjust.rs`): works on the `Copy` `RefKind`, so the same
/// function serves the owned path and the view path.
pub fn shift_kind(kind: RefKind, dr: i64, dc: i64) -> Option<RefKind> {
    let line = |v: u32, abs: bool, d: i64, max: u32| {
        let n = if abs { v as i64 } else { v as i64 + d };
        (0..max as i64).contains(&n).then_some(n as u32)
    };
    Some(match kind {
        RefKind::Cell(a) => RefKind::Cell(shift_anchor(a, dr, dc)?),
        RefKind::Range(a, b) => RefKind::Range(shift_anchor(a, dr, dc)?, shift_anchor(b, dr, dc)?),
        RefKind::Rows(r0, a0, r1, a1) => RefKind::Rows(line(r0, a0, dr, MAX_ROWS)?, a0, line(r1, a1, dr, MAX_ROWS)?, a1),
        RefKind::Cols(c0, a0, c1, a1) => RefKind::Cols(line(c0, a0, dc, MAX_COLS)?, a0, line(c1, a1, dc, MAX_COLS)?, a1),
    })
}

/// Replica of `shift_relative`.
pub fn shift_relative(e: Expr, dr: i64, dc: i64) -> Expr {
    e.map(&mut |x| match x {
        Expr::Ref(r) => match shift_kind(r.kind, dr, dc) {
            Some(kind) => Expr::Ref(Reference { sheet: r.sheet, kind }),
            None => Expr::Error(CellError::Ref),
        },
        other => other,
    })
}

/// A structural edit: `count` rows inserted before row `at` (0-based).
#[derive(Clone, Copy)]
pub struct InsertRows {
    pub at: u32,
    pub count: u32,
}

/// Replica of `map_index` for an insert.
fn map_row(v: u32, e: InsertRows) -> Option<u32> {
    if v >= e.at {
        let n = v as u64 + e.count as u64;
        if n >= MAX_ROWS as u64 { None } else { Some(n as u32) }
    } else {
        Some(v)
    }
}

/// The position part of `adjust_ref` for a row insert; `None` = the reference fell off the sheet.
pub fn adjust_kind(kind: RefKind, e: InsertRows) -> Option<RefKind> {
    let a = |a: Anchor| Some(Anchor { row: map_row(a.row, e)?, ..a });
    Some(match kind {
        RefKind::Cell(x) => RefKind::Cell(a(x)?),
        RefKind::Range(x, y) => RefKind::Range(a(x)?, a(y)?),
        RefKind::Rows(r0, a0, r1, a1) => RefKind::Rows(map_row(r0, e)?, a0, map_row(r1, e)?, a1),
        cols @ RefKind::Cols(..) => cols,
    })
}

/// Replica of `on_target`: the formula lives on the edited sheet and the reference is unqualified.
/// (The benchmark has one sheet; the test still reads the sheet selector, as the host does.)
pub fn on_target(sheet: &SheetSel) -> bool {
    matches!(sheet, SheetSel::Current)
}

/// Replica of `adjust`: clone-free owned rewrite through `map`.
pub fn adjust(e: Expr, edit: InsertRows) -> Expr {
    e.map(&mut |x| match x {
        Expr::Ref(r) if on_target(&r.sheet) => match adjust_kind(r.kind, edit) {
            Some(kind) => Expr::Ref(Reference { sheet: r.sheet, kind }),
            None => Expr::Error(CellError::Ref),
        },
        other => other,
    })
}

/// Replica of `changes`: a read-only walk that tells whether `adjust` would change anything.
pub fn changes(e: &Expr, edit: InsertRows) -> bool {
    let mut changed = false;
    e.walk(&mut |x| {
        if !changed {
            if let Expr::Ref(r) = x {
                changed = on_target(&r.sheet) && adjust_kind(r.kind, edit) != Some(r.kind);
            }
        }
    });
    changed
}

/// Replica of `adjust_if_changed`.
pub fn adjust_if_changed(e: &Expr, edit: InsertRows) -> Option<Expr> {
    changes(e, edit).then(|| adjust(e.clone(), edit))
}
