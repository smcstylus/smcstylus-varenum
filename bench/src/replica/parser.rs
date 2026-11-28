// smcstylus-varenum – small formula parser of the benchmark.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! A small Pratt parser written for the benchmark (not a replica): it builds children before parents, like
//! GridCraft's parser (`formula/src/parser.rs`), into one of three back ends: the owned `Box` tree, a
//! `TreeBuilder`, or an anchorvec arena. Formulas it cannot parse are skipped and counted by the caller.

use super::expr::*;
use smcstylus_anchorvec::AnchorVec;
use smcstylus_varenum::{NodeId, TreeBuilder};
use std::sync::Arc;

/// Where the parser puts nodes. `N` is the handle of a finished node.
pub trait Sink {
    type N;
    fn number(&mut self, v: f64) -> Self::N;
    fn text(&mut self, s: &str) -> Self::N;
    fn boolean(&mut self, b: bool) -> Self::N;
    fn error(&mut self, e: CellError) -> Self::N;
    fn reference(&mut self, sheet: Option<&str>, kind: RefKind) -> Self::N;
    fn name(&mut self, s: &str) -> Self::N;
    fn unary(&mut self, op: UnOp, x: Self::N) -> Self::N;
    fn binary(&mut self, op: BinOp, a: Self::N, b: Self::N) -> Self::N;
    fn call(&mut self, name: &str, args: Vec<Self::N>) -> Self::N;
    fn array(&mut self, rows: Vec<Vec<Self::N>>) -> Self::N;
    fn missing(&mut self) -> Self::N;
    fn paren(&mut self, x: Self::N) -> Self::N;
}

/// Back end 1: today's owned tree.
pub struct Owned;

impl Sink for Owned {
    type N = Expr;
    fn number(&mut self, v: f64) -> Expr {
        Expr::Number(v)
    }
    fn text(&mut self, s: &str) -> Expr {
        Expr::Text(Arc::from(s))
    }
    fn boolean(&mut self, b: bool) -> Expr {
        Expr::Bool(b)
    }
    fn error(&mut self, e: CellError) -> Expr {
        Expr::Error(e)
    }
    fn reference(&mut self, sheet: Option<&str>, kind: RefKind) -> Expr {
        let sheet = sheet.map_or(SheetSel::Current, |s| SheetSel::Named(s.to_string()));
        Expr::Ref(Reference { sheet, kind })
    }
    fn name(&mut self, s: &str) -> Expr {
        Expr::Name(s.to_string())
    }
    fn unary(&mut self, op: UnOp, x: Expr) -> Expr {
        Expr::Unary(op, Box::new(x))
    }
    fn binary(&mut self, op: BinOp, a: Expr, b: Expr) -> Expr {
        Expr::Binary(op, Box::new(a), Box::new(b))
    }
    fn call(&mut self, name: &str, args: Vec<Expr>) -> Expr {
        Expr::Call(name.to_string(), args)
    }
    fn array(&mut self, rows: Vec<Vec<Expr>>) -> Expr {
        Expr::Array(rows)
    }
    fn missing(&mut self) -> Expr {
        Expr::Missing
    }
    fn paren(&mut self, x: Expr) -> Expr {
        Expr::Paren(Box::new(x))
    }
}

/// Back end 2: straight into a `TreeBuilder`.
pub struct Packed<'b>(pub &'b mut TreeBuilder<Expr>);

impl Sink for Packed<'_> {
    type N = NodeId;
    fn number(&mut self, v: f64) -> NodeId {
        self.0.push(ExprNew::Number(v))
    }
    fn text(&mut self, s: &str) -> NodeId {
        self.0.push(ExprNew::Text(s))
    }
    fn boolean(&mut self, b: bool) -> NodeId {
        self.0.push(ExprNew::Bool(b))
    }
    fn error(&mut self, e: CellError) -> NodeId {
        self.0.push(ExprNew::Error(e))
    }
    fn reference(&mut self, sheet: Option<&str>, kind: RefKind) -> NodeId {
        let sheet = sheet.map_or(SheetSelRef::Current, SheetSelRef::Named);
        self.0.push(ExprNew::Ref(ReferenceRef { sheet, kind }))
    }
    fn name(&mut self, s: &str) -> NodeId {
        self.0.push(ExprNew::Name(s))
    }
    fn unary(&mut self, op: UnOp, x: NodeId) -> NodeId {
        self.0.push(ExprNew::Unary(op, x))
    }
    fn binary(&mut self, op: BinOp, a: NodeId, b: NodeId) -> NodeId {
        self.0.push(ExprNew::Binary(op, a, b))
    }
    fn call(&mut self, name: &str, args: Vec<NodeId>) -> NodeId {
        self.0.push(ExprNew::Call(name, &args))
    }
    fn array(&mut self, rows: Vec<Vec<NodeId>>) -> NodeId {
        self.0.push(ExprNew::Array(&rows))
    }
    fn missing(&mut self) -> NodeId {
        self.0.push(ExprNew::Missing)
    }
    fn paren(&mut self, x: NodeId) -> NodeId {
        self.0.push(ExprNew::Paren(x))
    }
}

/// A node of the anchorvec arena: children are indices into the same arena.
#[derive(Debug)]
pub enum ANode {
    Number(f64),
    Text(Arc<str>),
    Bool(bool),
    Error(CellError),
    Array(Vec<Vec<u32>>),
    Ref(Reference),
    Name(String),
    Unary(UnOp, u32),
    Binary(BinOp, u32, u32),
    Call(String, Vec<u32>),
    Missing,
    Paren(u32),
}

/// One formula in its own anchorvec arena; the root is the last node.
pub type Arena = AnchorVec<ANode>;

/// Back end 3: an anchorvec arena per formula.
pub struct InArena<'b>(pub &'b Arena);

impl InArena<'_> {
    fn put(&self, n: ANode) -> u32 {
        self.0.push(n);
        (self.0.len() - 1) as u32
    }
}

impl Sink for InArena<'_> {
    type N = u32;
    fn number(&mut self, v: f64) -> u32 {
        self.put(ANode::Number(v))
    }
    fn text(&mut self, s: &str) -> u32 {
        self.put(ANode::Text(Arc::from(s)))
    }
    fn boolean(&mut self, b: bool) -> u32 {
        self.put(ANode::Bool(b))
    }
    fn error(&mut self, e: CellError) -> u32 {
        self.put(ANode::Error(e))
    }
    fn reference(&mut self, sheet: Option<&str>, kind: RefKind) -> u32 {
        let sheet = sheet.map_or(SheetSel::Current, |s| SheetSel::Named(s.to_string()));
        self.put(ANode::Ref(Reference { sheet, kind }))
    }
    fn name(&mut self, s: &str) -> u32 {
        self.put(ANode::Name(s.to_string()))
    }
    fn unary(&mut self, op: UnOp, x: u32) -> u32 {
        self.put(ANode::Unary(op, x))
    }
    fn binary(&mut self, op: BinOp, a: u32, b: u32) -> u32 {
        self.put(ANode::Binary(op, a, b))
    }
    fn call(&mut self, name: &str, args: Vec<u32>) -> u32 {
        self.put(ANode::Call(name.to_string(), args))
    }
    fn array(&mut self, rows: Vec<Vec<u32>>) -> u32 {
        self.put(ANode::Array(rows))
    }
    fn missing(&mut self) -> u32 {
        self.put(ANode::Missing)
    }
    fn paren(&mut self, x: u32) -> u32 {
        self.put(ANode::Paren(x))
    }
}

/// Parses `text` (with or without the leading `=`). `None` for anything outside the supported subset.
pub fn parse<S: Sink>(text: &str, sink: &mut S) -> Option<S::N> {
    let s = text.as_bytes();
    let mut p = Parser { s, i: usize::from(s.first() == Some(&b'=')), depth: 0, sink };
    let e = p.expr(0)?;
    p.ws();
    (p.i == s.len()).then_some(e)
}

struct Parser<'t, 's, S: Sink> {
    s: &'t [u8],
    i: usize,
    depth: u32,
    sink: &'s mut S,
}

const MAX_DEPTH: u32 = 128;

impl<'t, S: Sink> Parser<'t, '_, S> {
    fn peek(&self) -> u8 {
        self.s.get(self.i).copied().unwrap_or(0)
    }
    fn ws(&mut self) {
        while self.peek() == b' ' {
            self.i += 1;
        }
    }
    fn eat(&mut self, b: u8) -> bool {
        if self.peek() == b {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn str(&self, from: usize) -> &'t str {
        std::str::from_utf8(&self.s[from..self.i]).unwrap_or("")
    }

    fn binop(&self) -> Option<(BinOp, usize)> {
        let two = self.s.get(self.i..self.i + 2);
        Some(match (self.peek(), two) {
            (_, Some(b"<>")) => (BinOp::Ne, 2),
            (_, Some(b"<=")) => (BinOp::Le, 2),
            (_, Some(b">=")) => (BinOp::Ge, 2),
            (b'+', _) => (BinOp::Add, 1),
            (b'-', _) => (BinOp::Sub, 1),
            (b'*', _) => (BinOp::Mul, 1),
            (b'/', _) => (BinOp::Div, 1),
            (b'^', _) => (BinOp::Pow, 1),
            (b'&', _) => (BinOp::Concat, 1),
            (b'=', _) => (BinOp::Eq, 1),
            (b'<', _) => (BinOp::Lt, 1),
            (b'>', _) => (BinOp::Gt, 1),
            _ => return None,
        })
    }

    /// Operator-precedence loop: an operator chain is built in a loop, operand by operand.
    fn expr(&mut self, min: u8) -> Option<S::N> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return None;
        }
        let mut lhs = self.unary()?;
        loop {
            self.ws();
            let Some((op, len)) = self.binop() else { break };
            if op.precedence() < min {
                break;
            }
            self.i += len;
            let rhs = self.expr(op.precedence() + 1)?;
            lhs = self.sink.binary(op, lhs, rhs);
        }
        self.depth -= 1;
        Some(lhs)
    }

    fn unary(&mut self) -> Option<S::N> {
        self.ws();
        let mut e = if self.eat(b'-') {
            let x = self.unary()?;
            self.sink.unary(UnOp::Neg, x)
        } else if self.eat(b'+') {
            let x = self.unary()?;
            self.sink.unary(UnOp::Plus, x)
        } else {
            self.primary()?
        };
        while self.eat(b'%') {
            e = self.sink.unary(UnOp::Percent, e);
        }
        Some(e)
    }

    fn primary(&mut self) -> Option<S::N> {
        self.ws();
        let start = self.i;
        match self.peek() {
            b'0'..=b'9' | b'.' => {
                while self.peek().is_ascii_digit() {
                    self.i += 1;
                }
                // `1:10`: whole rows.
                if self.peek() == b':' && self.s.get(self.i + 1).is_some_and(u8::is_ascii_digit) {
                    let r0: u32 = self.str(start).parse().ok()?;
                    self.i += 1;
                    let from = self.i;
                    while self.peek().is_ascii_digit() {
                        self.i += 1;
                    }
                    let r1: u32 = self.str(from).parse().ok()?;
                    if r0 == 0 || r1 == 0 || r0 > MAX_ROWS || r1 > MAX_ROWS {
                        return None;
                    }
                    return Some(self.sink.reference(None, RefKind::Rows(r0 - 1, false, r1 - 1, false)));
                }
                if self.eat(b'.') {
                    while self.peek().is_ascii_digit() {
                        self.i += 1;
                    }
                }
                if matches!(self.peek(), b'e' | b'E') {
                    let save = self.i;
                    self.i += 1;
                    if matches!(self.peek(), b'+' | b'-') {
                        self.i += 1;
                    }
                    if self.peek().is_ascii_digit() {
                        while self.peek().is_ascii_digit() {
                            self.i += 1;
                        }
                    } else {
                        self.i = save;
                    }
                }
                let v: f64 = self.str(start).parse().ok()?;
                Some(self.sink.number(v))
            }
            b'"' => {
                self.i += 1;
                let mut text = String::new();
                loop {
                    let from = self.i;
                    while self.i < self.s.len() && self.peek() != b'"' {
                        self.i += 1;
                    }
                    text.push_str(self.str(from));
                    if !self.eat(b'"') {
                        return None;
                    }
                    if self.eat(b'"') {
                        text.push('"');
                    } else {
                        break;
                    }
                }
                Some(self.sink.text(&text))
            }
            b'(' => {
                self.i += 1;
                let e = self.expr(0)?;
                self.ws();
                self.eat(b')').then_some(())?;
                Some(self.sink.paren(e))
            }
            b'{' => {
                self.i += 1;
                let mut rows = vec![Vec::new()];
                loop {
                    let e = self.unary()?;
                    rows.last_mut()?.push(e);
                    self.ws();
                    if self.eat(b',') {
                    } else if self.eat(b';') {
                        rows.push(Vec::new());
                    } else if self.eat(b'}') {
                        break;
                    } else {
                        return None;
                    }
                }
                Some(self.sink.array(rows))
            }
            b'#' => {
                let rest = &self.s[self.i..];
                let table: [(&[u8], CellError); 9] = [
                    (b"#NULL!", CellError::Null),
                    (b"#DIV/0!", CellError::Div0),
                    (b"#VALUE!", CellError::Value),
                    (b"#REF!", CellError::Ref),
                    (b"#NAME?", CellError::Name),
                    (b"#NUM!", CellError::Num),
                    (b"#N/A", CellError::NA),
                    (b"#SPILL!", CellError::Spill),
                    (b"#CALC!", CellError::Calc),
                ];
                let (lit, e) = table.into_iter().find(|(lit, _)| rest.starts_with(lit))?;
                self.i += lit.len();
                Some(self.sink.error(e))
            }
            b'\'' => {
                self.i += 1;
                let from = self.i;
                while self.i < self.s.len() && self.peek() != b'\'' {
                    self.i += 1;
                }
                let sheet = self.str(from);
                (self.eat(b'\'') && self.eat(b'!')).then_some(())?;
                let kind = self.ref_kind()?;
                Some(self.sink.reference(Some(sheet), kind))
            }
            b'A'..=b'Z' | b'a'..=b'z' | b'_' | b'$' => {
                if let Some(kind) = self.ref_kind() {
                    return Some(self.sink.reference(None, kind));
                }
                while matches!(self.peek(), b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.') {
                    self.i += 1;
                }
                let word = self.str(start);
                if word.is_empty() {
                    return None;
                }
                if self.eat(b'!') {
                    let kind = self.ref_kind()?;
                    return Some(self.sink.reference(Some(word), kind));
                }
                if self.eat(b'(') {
                    let mut args = Vec::new();
                    self.ws();
                    if !self.eat(b')') {
                        loop {
                            self.ws();
                            if matches!(self.peek(), b',' | b')') {
                                args.push(self.sink.missing());
                            } else {
                                args.push(self.expr(0)?);
                            }
                            self.ws();
                            if self.eat(b')') {
                                break;
                            }
                            self.eat(b',').then_some(())?;
                        }
                    }
                    return Some(self.sink.call(word, args));
                }
                match word {
                    "TRUE" => Some(self.sink.boolean(true)),
                    "FALSE" => Some(self.sink.boolean(false)),
                    _ => Some(self.sink.name(word)),
                }
            }
            _ => None,
        }
    }

    /// `A1`, `$A$1`, `A1:B2`, `A:C` at the cursor; leaves the cursor untouched when there is none.
    fn ref_kind(&mut self) -> Option<RefKind> {
        let save = self.i;
        let kind = self.ref_kind_inner();
        // A cell-like prefix of a longer word (`LOG10(`, `A1B`) is not a reference.
        if kind.is_none() || matches!(self.peek(), b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'_' | b'.' | b'(' | b'!') {
            self.i = save;
            return None;
        }
        kind
    }

    fn ref_kind_inner(&mut self) -> Option<RefKind> {
        let (col, col_abs) = self.col()?;
        if let Some((row, row_abs)) = self.row() {
            let a = Anchor { row, col, row_abs, col_abs };
            let save = self.i;
            if self.eat(b':') {
                if let Some(b) = self.anchor() {
                    return Some(RefKind::Range(a, b));
                }
                self.i = save;
            }
            return Some(RefKind::Cell(a));
        }
        self.eat(b':').then_some(())?;
        let (col1, abs1) = self.col()?;
        Some(RefKind::Cols(col, col_abs, col1, abs1))
    }

    fn anchor(&mut self) -> Option<Anchor> {
        let (col, col_abs) = self.col()?;
        let (row, row_abs) = self.row()?;
        Some(Anchor { row, col, row_abs, col_abs })
    }

    fn col(&mut self) -> Option<(u32, bool)> {
        let save = self.i;
        let abs = self.eat(b'$');
        let from = self.i;
        let mut col = 0u32;
        while self.peek().is_ascii_uppercase() && self.i - from < 3 {
            col = col * 26 + u32::from(self.peek() - b'A') + 1;
            self.i += 1;
        }
        if self.i == from || col > MAX_COLS {
            self.i = save;
            return None;
        }
        Some((col - 1, abs))
    }

    fn row(&mut self) -> Option<(u32, bool)> {
        let save = self.i;
        let abs = self.eat(b'$');
        let from = self.i;
        let mut row = 0u32;
        while self.peek().is_ascii_digit() && self.i - from < 7 {
            row = row * 10 + u32::from(self.peek() - b'0');
            self.i += 1;
        }
        if self.i == from || row == 0 || row > MAX_ROWS {
            self.i = save;
            return None;
        }
        Some((row - 1, abs))
    }
}
