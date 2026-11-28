// smcstylus-varenum – evaluation-shaped walk of the benchmark.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! An evaluation-shaped walk: a mini evaluator over an `f64` grid, written three times with the same
//! structure (owned `&Expr`, packed `NodeRef`, anchorvec arena), the way GridCraft's evaluator would be
//! ported (`calc/src/eval.rs`): recursive on operands, a loop on the left spine of operator chains, lazy
//! `IF`, call dispatch through a `match` on the function name, sheet names compared as strings.

use crate::replica::expr::*;
use crate::replica::parser::{ANode, Arena};
use smcstylus_varenum::{Children, NodeRef};
use std::sync::Arc;

pub const COLS: u32 = 8;

/// The sheet: `rows x COLS` numbers.
pub struct Grid {
    pub cells: Vec<f64>,
}

impl Grid {
    pub fn new(rows: u32) -> Self {
        let cells = (0..rows as usize * COLS as usize).map(|i| ((i * 7919) % 1000) as f64 / 8.0).collect();
        Grid { cells }
    }
    #[inline]
    pub(crate) fn get(&self, row: u32, col: u32) -> f64 {
        if col >= COLS {
            return 0.0;
        }
        self.cells.get(row as usize * COLS as usize + col as usize).copied().unwrap_or(0.0)
    }
    /// Folds the cells of a reference.
    #[inline]
    pub(crate) fn fold(&self, kind: RefKind, acc: &mut Agg) {
        match kind {
            RefKind::Cell(a) => acc.add(self.get(a.row, a.col)),
            RefKind::Range(a, b) => {
                // At most 4 x 4 cells: the benchmark measures the walk over the tree, not the grid.
                let (r0, c0) = (a.row.min(b.row), a.col.min(b.col));
                for row in r0..=a.row.max(b.row).min(r0 + 3) {
                    for col in c0..=a.col.max(b.col).min(c0 + 3).min(COLS - 1) {
                        acc.add(self.get(row, col));
                    }
                }
            }
            RefKind::Rows(..) | RefKind::Cols(..) => {}
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Num(f64),
    Text(Arc<str>),
    Bool(bool),
    Err(CellError),
}

impl Value {
    #[inline]
    pub(crate) fn num(&self) -> Result<f64, CellError> {
        match self {
            Value::Num(n) => Ok(*n),
            Value::Bool(b) => Ok(f64::from(u8::from(*b))),
            Value::Text(t) => t.parse().map_err(|_| CellError::Value),
            Value::Err(e) => Err(*e),
        }
    }
    #[inline]
    pub(crate) fn truthy(&self) -> Result<bool, CellError> {
        match self {
            Value::Bool(b) => Ok(*b),
            other => other.num().map(|n| n != 0.0),
        }
    }
    /// Folds a result into a checksum, so the three evaluators can be compared.
    pub fn digest(&self) -> f64 {
        match self {
            Value::Num(n) if n.is_finite() => *n,
            Value::Num(_) => 3.0,
            Value::Text(t) => t.len() as f64,
            Value::Bool(b) => f64::from(u8::from(*b)),
            Value::Err(e) => -(*e as u8 as f64) - 1.0,
        }
    }
}

pub struct Agg {
    sum: f64,
    n: f64,
    min: f64,
    max: f64,
}

impl Agg {
    pub(crate) fn new() -> Self {
        Agg { sum: 0.0, n: 0.0, min: f64::INFINITY, max: f64::NEG_INFINITY }
    }
    #[inline]
    pub(crate) fn add(&mut self, v: f64) {
        self.sum += v;
        self.n += 1.0;
        self.min = self.min.min(v);
        self.max = self.max.max(v);
    }
}

// Both interpreters use these operations; the prepared one resolves a name once.
macro_rules! function_names {
    ($kind:ident { $($op:ident = $name:literal),+ $(,)? }) => {
        #[derive(Clone, Copy)]
        pub(crate) enum $kind { $($op),+ }
        impl $kind {
            pub(crate) fn resolve(name: &str) -> Option<Self> {
                match name { $($name => Some(Self::$op),)+ _ => None }
            }
        }
    };
}

function_names!(Scalar {
    Abs = "ABS", Int = "INT", Sqrt = "SQRT", Exp = "EXP", Ln = "LN", Log10 = "LOG10",
    Sin = "SIN", Cos = "COS", Tan = "TAN", Sign = "SIGN", Round = "ROUND", RoundUp = "ROUNDUP",
    RoundDown = "ROUNDDOWN", Mod = "MOD", Power = "POWER", Quotient = "QUOTIENT", Pi = "PI",
    Trunc = "TRUNC", Even = "EVEN", Odd = "ODD", Degrees = "DEGREES", Radians = "RADIANS",
    Fact = "FACT", Atan2 = "ATAN2",
});

impl Scalar {
    #[inline]
    pub(crate) fn apply(self, x: f64, y: f64) -> Value {
        Value::Num(match self {
            Self::Abs => x.abs(),
            Self::Int => x.floor(),
            Self::Sqrt => x.sqrt(),
            Self::Exp => x.exp(),
            Self::Ln => x.ln(),
            Self::Log10 => x.log10(),
            Self::Sin => x.sin(),
            Self::Cos => x.cos(),
            Self::Tan => x.tan(),
            Self::Sign => x.signum(),
            Self::Round => {
                let p = 10f64.powi(y as i32);
                (x * p).round() / p
            }
            Self::RoundUp => {
                let p = 10f64.powi(y as i32);
                (x * p).ceil() / p
            }
            Self::RoundDown => {
                let p = 10f64.powi(y as i32);
                (x * p).floor() / p
            }
            Self::Mod => x.rem_euclid(y),
            Self::Power => x.powf(y),
            Self::Quotient => (x / y).trunc(),
            Self::Pi => std::f64::consts::PI,
            Self::Trunc => x.trunc(),
            Self::Even => (x / 2.0).ceil() * 2.0,
            Self::Odd => (x / 2.0).floor() * 2.0 + 1.0,
            Self::Degrees => x.to_degrees(),
            Self::Radians => x.to_radians(),
            Self::Fact => (1..=x as u32).map(f64::from).product(),
            Self::Atan2 => x.atan2(y),
        })
    }
}

#[inline]
fn scalar_fn(name: &str, a: &[f64]) -> Option<Value> {
    Some(Scalar::resolve(name)?.apply(a.first().copied().unwrap_or(0.0), a.get(1).copied().unwrap_or(0.0)))
}

function_names!(Aggregate { Sum = "SUM", Average = "AVERAGE", Min = "MIN", Max = "MAX", Count = "COUNT" });

impl Aggregate {
    #[inline]
    pub(crate) fn apply(self, a: &Agg) -> Value {
        Value::Num(match self {
            Self::Sum => a.sum,
            Self::Average => a.sum / a.n,
            Self::Min => a.min,
            Self::Max => a.max,
            Self::Count => a.n,
        })
    }
}

#[inline]
fn aggregate(name: &str, a: &Agg) -> Option<Value> {
    Some(Aggregate::resolve(name)?.apply(a))
}

#[inline]
pub(crate) fn binary(op: BinOp, a: Value, b: Value) -> Value {
    if op == BinOp::Concat {
        return match (&a, &b) {
            (Value::Err(e), _) | (_, Value::Err(e)) => Value::Err(*e),
            _ => Value::Text(Arc::from(format!("{}{}", text_of(&a), text_of(&b)))),
        };
    }
    let (x, y) = match (a.num(), b.num()) {
        (Ok(x), Ok(y)) => (x, y),
        (Err(e), _) | (_, Err(e)) => return Value::Err(e),
    };
    match op {
        BinOp::Add => Value::Num(x + y),
        BinOp::Sub => Value::Num(x - y),
        BinOp::Mul => Value::Num(x * y),
        BinOp::Div if y == 0.0 => Value::Err(CellError::Div0),
        BinOp::Div => Value::Num(x / y),
        BinOp::Pow => Value::Num(x.powf(y)),
        BinOp::Eq => Value::Bool(x == y),
        BinOp::Ne => Value::Bool(x != y),
        BinOp::Lt => Value::Bool(x < y),
        BinOp::Gt => Value::Bool(x > y),
        BinOp::Le => Value::Bool(x <= y),
        BinOp::Ge => Value::Bool(x >= y),
        _ => Value::Err(CellError::Value),
    }
}

fn text_of(v: &Value) -> String {
    match v {
        Value::Num(n) => n.to_string(),
        Value::Text(t) => t.to_string(),
        Value::Bool(b) => if *b { "TRUE" } else { "FALSE" }.to_string(),
        Value::Err(_) => String::new(),
    }
}

#[inline]
pub(crate) fn unary(op: UnOp, v: Value) -> Value {
    match v.num() {
        Err(e) => Value::Err(e),
        Ok(n) => Value::Num(match op {
            UnOp::Neg => -n,
            UnOp::Percent => n / 100.0,
            _ => n,
        }),
    }
}

/// The sheet a qualified reference names. The benchmark has one sheet, "Data"; the name is still compared.
#[inline]
pub(crate) fn scalar_cell(sheet: Option<&str>, kind: RefKind) -> Option<Anchor> {
    match kind {
        RefKind::Cell(a) | RefKind::Range(a, _) if sheet.is_none_or(|name| name == "Data") => Some(a),
        _ => None,
    }
}

pub struct Env<'g> {
    pub grid: &'g Grid,
    /// Bound names (LAMBDA parameters).
    pub names: Vec<(&'static str, f64)>,
}

impl Env<'_> {
    #[inline]
    pub(crate) fn name(&self, n: &str) -> Value {
        match self.names.iter().rev().find(|(k, _)| *k == n) {
            Some((_, v)) => Value::Num(*v),
            None => Value::Err(CellError::Name),
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// nativ: &Expr
// ---------------------------------------------------------------------------------------------------------

pub fn eval_owned(env: &Env<'_>, e: &Expr) -> Value {
    match e {
        Expr::Number(n) => Value::Num(*n),
        Expr::Text(t) => Value::Text(t.clone()),
        Expr::Bool(b) => Value::Bool(*b),
        Expr::Error(e) => Value::Err(*e),
        Expr::Ref(r) => {
            let sheet = match &r.sheet {
                SheetSel::Named(s) => Some(s.as_str()),
                _ => None,
            };
            match scalar_cell(sheet, r.kind) {
                Some(a) => Value::Num(env.grid.get(a.row, a.col)),
                None => Value::Err(CellError::Ref),
            }
        }
        Expr::Name(n) => env.name(n),
        Expr::Unary(op, x) => unary(*op, eval_owned(env, x)),
        Expr::Paren(x) => eval_owned(env, x),
        Expr::Binary(op, lhs, rhs) => {
            // Keep the outermost operator on the stack. A single binary needs no allocation.
            let mut rest = Vec::new();
            let mut left = lhs.as_ref();
            while let Expr::Binary(inner, l, r) = left {
                rest.push((*inner, r.as_ref()));
                left = l;
            }
            let mut acc = eval_owned(env, left);
            while let Some((inner, r)) = rest.pop() {
                acc = binary(inner, acc, eval_owned(env, r));
            }
            binary(*op, acc, eval_owned(env, rhs))
        }
        Expr::Call(name, args) => call_owned(env, name, args),
        Expr::Array(rows) => rows.first().and_then(|r| r.first()).map_or(Value::Err(CellError::Value), |x| eval_owned(env, x)),
        Expr::Missing => Value::Num(0.0),
        Expr::Struct(_) | Expr::Invoke(..) => Value::Err(CellError::Value),
    }
}

fn call_owned(env: &Env<'_>, name: &str, args: &[Expr]) -> Value {
    match name {
        "IF" => match args.first().map(|c| eval_owned(env, c).truthy()) {
            Some(Ok(true)) => match args.get(1) {
                Some(x) => eval_owned(env, x),
                None => Value::Bool(true),
            },
            Some(Ok(false)) => match args.get(2) {
                Some(x) => eval_owned(env, x),
                None => Value::Bool(false),
            },
            Some(Err(e)) => Value::Err(e),
            None => Value::Err(CellError::Value),
        },
        "IFERROR" => match args.first().map(|x| eval_owned(env, x)) {
            Some(Value::Err(_)) => args.get(1).map_or(Value::Num(0.0), |x| eval_owned(env, x)),
            Some(v) => v,
            None => Value::Err(CellError::Value),
        },
        "AND" | "OR" => {
            let all = name == "AND";
            for a in args {
                match eval_owned(env, a).truthy() {
                    Ok(b) if b != all => return Value::Bool(b),
                    Ok(_) => {}
                    Err(e) => return Value::Err(e),
                }
            }
            Value::Bool(all)
        }
        "NOT" => match args.first().map(|x| eval_owned(env, x).truthy()) {
            Some(Ok(b)) => Value::Bool(!b),
            Some(Err(e)) => Value::Err(e),
            None => Value::Err(CellError::Value),
        },
        "LEN" => match args.first().map(|x| eval_owned(env, x)) {
            Some(Value::Err(e)) => Value::Err(e),
            Some(v) => Value::Num(text_of(&v).len() as f64),
            None => Value::Err(CellError::Value),
        },
        "TRUE" => Value::Bool(true),
        "FALSE" => Value::Bool(false),
        "NA" => Value::Err(CellError::NA),
        "SUM" | "AVERAGE" | "MIN" | "MAX" | "COUNT" => {
            let mut agg = Agg::new();
            for a in args {
                match a {
                    Expr::Ref(r) if matches!(r.sheet, SheetSel::Current) => env.grid.fold(r.kind, &mut agg),
                    other => match eval_owned(env, other).num() {
                        Ok(n) => agg.add(n),
                        Err(e) => return Value::Err(e),
                    },
                }
            }
            aggregate(name, &agg).unwrap_or(Value::Err(CellError::Name))
        }
        _ => {
            let mut nums = [0.0f64; 4];
            for (slot, a) in nums.iter_mut().zip(args) {
                match eval_owned(env, a).num() {
                    Ok(n) => *slot = n,
                    Err(e) => return Value::Err(e),
                }
            }
            scalar_fn(name, &nums[..args.len().min(4)]).unwrap_or(Value::Err(CellError::Name))
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// varenum: NodeRef
// ---------------------------------------------------------------------------------------------------------

pub fn eval_packed(env: &Env<'_>, e: NodeRef<'_, Expr>) -> Value {
    eval_view(env, e.get())
}

fn eval_view(env: &Env<'_>, view: ExprRef<'_>) -> Value {
    match view {
        ExprRef::Number(n) => Value::Num(n),
        ExprRef::Text(t) => Value::Text(Arc::from(t)),
        ExprRef::Bool(b) => Value::Bool(b),
        ExprRef::Error(e) => Value::Err(e),
        ExprRef::Ref(r) => {
            let sheet = match r.sheet {
                SheetSelRef::Named(s) => Some(s),
                _ => None,
            };
            match scalar_cell(sheet, r.kind) {
                Some(a) => Value::Num(env.grid.get(a.row, a.col)),
                None => Value::Err(CellError::Ref),
            }
        }
        ExprRef::Name(n) => env.name(n),
        ExprRef::Unary(op, x) => unary(op, eval_packed(env, x)),
        ExprRef::Paren(x) => eval_packed(env, x),
        ExprRef::Binary(op, lhs, rhs) => {
            let mut rest = Vec::new();
            let mut left = lhs.get();
            while let ExprRef::Binary(inner, l, r) = left {
                rest.push((inner, r));
                left = l.get();
            }
            let mut acc = eval_view(env, left);
            while let Some((inner, r)) = rest.pop() {
                acc = binary(inner, acc, eval_packed(env, r));
            }
            binary(op, acc, eval_packed(env, rhs))
        }
        ExprRef::Call(name, args) => call_packed(env, name, args),
        ExprRef::Array(rows) => {
            rows.iter().next().and_then(|r| r.first()).map_or(Value::Err(CellError::Value), |x| eval_packed(env, x))
        }
        ExprRef::Missing => Value::Num(0.0),
        ExprRef::Struct(_) | ExprRef::Invoke(..) => Value::Err(CellError::Value),
    }
}

fn call_packed(env: &Env<'_>, name: &str, args: Children<'_, Expr>) -> Value {
    match name {
        "IF" => match args.first().map(|c| eval_packed(env, c).truthy()) {
            Some(Ok(true)) => match args.get(1) {
                Some(x) => eval_packed(env, x),
                None => Value::Bool(true),
            },
            Some(Ok(false)) => match args.get(2) {
                Some(x) => eval_packed(env, x),
                None => Value::Bool(false),
            },
            Some(Err(e)) => Value::Err(e),
            None => Value::Err(CellError::Value),
        },
        "IFERROR" => match args.first().map(|x| eval_packed(env, x)) {
            Some(Value::Err(_)) => args.get(1).map_or(Value::Num(0.0), |x| eval_packed(env, x)),
            Some(v) => v,
            None => Value::Err(CellError::Value),
        },
        "AND" | "OR" => {
            let all = name == "AND";
            for a in args {
                match eval_packed(env, a).truthy() {
                    Ok(b) if b != all => return Value::Bool(b),
                    Ok(_) => {}
                    Err(e) => return Value::Err(e),
                }
            }
            Value::Bool(all)
        }
        "NOT" => match args.first().map(|x| eval_packed(env, x).truthy()) {
            Some(Ok(b)) => Value::Bool(!b),
            Some(Err(e)) => Value::Err(e),
            None => Value::Err(CellError::Value),
        },
        "LEN" => match args.first().map(|x| eval_packed(env, x)) {
            Some(Value::Err(e)) => Value::Err(e),
            Some(v) => Value::Num(text_of(&v).len() as f64),
            None => Value::Err(CellError::Value),
        },
        "TRUE" => Value::Bool(true),
        "FALSE" => Value::Bool(false),
        "NA" => Value::Err(CellError::NA),
        "SUM" | "AVERAGE" | "MIN" | "MAX" | "COUNT" => {
            let mut agg = Agg::new();
            for a in args {
                match a.get() {
                    ExprRef::Ref(r) if matches!(r.sheet, SheetSelRef::Current) => env.grid.fold(r.kind, &mut agg),
                    other => match eval_view(env, other).num() {
                        Ok(n) => agg.add(n),
                        Err(e) => return Value::Err(e),
                    },
                }
            }
            aggregate(name, &agg).unwrap_or(Value::Err(CellError::Name))
        }
        _ => {
            let mut nums = [0.0f64; 4];
            for (slot, a) in nums.iter_mut().zip(args) {
                match eval_packed(env, a).num() {
                    Ok(n) => *slot = n,
                    Err(e) => return Value::Err(e),
                }
            }
            scalar_fn(name, &nums[..args.len().min(4)]).unwrap_or(Value::Err(CellError::Name))
        }
    }
}

// ---------------------------------------------------------------------------------------------------------
// anchorvec: arena + index
// ---------------------------------------------------------------------------------------------------------

pub fn eval_arena(env: &Env<'_>, arena: &Arena, i: u32) -> Value {
    let Some(e) = arena.get(i as usize) else { return Value::Err(CellError::Value) };
    eval_arena_node(env, arena, e)
}

fn eval_arena_node(env: &Env<'_>, arena: &Arena, e: &ANode) -> Value {
    match e {
        ANode::Number(n) => Value::Num(*n),
        ANode::Text(t) => Value::Text(t.clone()),
        ANode::Bool(b) => Value::Bool(*b),
        ANode::Error(e) => Value::Err(*e),
        ANode::Ref(r) => {
            let sheet = match &r.sheet {
                SheetSel::Named(s) => Some(s.as_str()),
                _ => None,
            };
            match scalar_cell(sheet, r.kind) {
                Some(a) => Value::Num(env.grid.get(a.row, a.col)),
                None => Value::Err(CellError::Ref),
            }
        }
        ANode::Name(n) => env.name(n),
        ANode::Unary(op, x) => unary(*op, eval_arena(env, arena, *x)),
        ANode::Paren(x) => eval_arena(env, arena, *x),
        ANode::Binary(op, lhs, rhs) => {
            let mut rest = Vec::new();
            let mut left = arena.get(*lhs as usize);
            while let Some(ANode::Binary(inner, l, r)) = left {
                rest.push((*inner, *r));
                left = arena.get(*l as usize);
            }
            let mut acc = left.map_or(Value::Err(CellError::Value), |n| eval_arena_node(env, arena, n));
            while let Some((inner, r)) = rest.pop() {
                acc = binary(inner, acc, eval_arena(env, arena, r));
            }
            binary(*op, acc, eval_arena(env, arena, *rhs))
        }
        ANode::Call(name, args) => call_arena(env, arena, name, args),
        ANode::Array(rows) => rows
            .first()
            .and_then(|r| r.first())
            .map_or(Value::Err(CellError::Value), |x| eval_arena(env, arena, *x)),
        ANode::Missing => Value::Num(0.0),
    }
}

fn call_arena(env: &Env<'_>, arena: &Arena, name: &str, args: &[u32]) -> Value {
    let ev = |i: &u32| eval_arena(env, arena, *i);
    match name {
        "IF" => match args.first().map(|c| ev(c).truthy()) {
            Some(Ok(true)) => match args.get(1) {
                Some(x) => ev(x),
                None => Value::Bool(true),
            },
            Some(Ok(false)) => match args.get(2) {
                Some(x) => ev(x),
                None => Value::Bool(false),
            },
            Some(Err(e)) => Value::Err(e),
            None => Value::Err(CellError::Value),
        },
        "IFERROR" => match args.first().map(ev) {
            Some(Value::Err(_)) => args.get(1).map_or(Value::Num(0.0), ev),
            Some(v) => v,
            None => Value::Err(CellError::Value),
        },
        "AND" | "OR" => {
            let all = name == "AND";
            for a in args {
                match ev(a).truthy() {
                    Ok(b) if b != all => return Value::Bool(b),
                    Ok(_) => {}
                    Err(e) => return Value::Err(e),
                }
            }
            Value::Bool(all)
        }
        "NOT" => match args.first().map(|x| ev(x).truthy()) {
            Some(Ok(b)) => Value::Bool(!b),
            Some(Err(e)) => Value::Err(e),
            None => Value::Err(CellError::Value),
        },
        "LEN" => match args.first().map(ev) {
            Some(Value::Err(e)) => Value::Err(e),
            Some(v) => Value::Num(text_of(&v).len() as f64),
            None => Value::Err(CellError::Value),
        },
        "TRUE" => Value::Bool(true),
        "FALSE" => Value::Bool(false),
        "NA" => Value::Err(CellError::NA),
        "SUM" | "AVERAGE" | "MIN" | "MAX" | "COUNT" => {
            let mut agg = Agg::new();
            for a in args {
                match arena.get(*a as usize) {
                    Some(ANode::Ref(r)) if matches!(r.sheet, SheetSel::Current) => env.grid.fold(r.kind, &mut agg),
                    _ => match ev(a).num() {
                        Ok(n) => agg.add(n),
                        Err(e) => return Value::Err(e),
                    },
                }
            }
            aggregate(name, &agg).unwrap_or(Value::Err(CellError::Name))
        }
        _ => {
            let mut nums = [0.0f64; 4];
            for (slot, a) in nums.iter_mut().zip(args) {
                match ev(a).num() {
                    Ok(n) => *slot = n,
                    Err(e) => return Value::Err(e),
                }
            }
            scalar_fn(name, &nums[..args.len().min(4)]).unwrap_or(Value::Err(CellError::Name))
        }
    }
}
