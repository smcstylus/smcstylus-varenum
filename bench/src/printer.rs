// smcstylus-varenum – print-shaped traversal of the benchmark.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! A print-shaped traversal into a `String`, on the owned tree and on views: recursive on operands, a loop
//! on the left spine of operator chains (the shape of GridCraft's `formula/src/printer.rs`).

use crate::replica::expr::*;
use smcstylus_varenum::NodeRef;
use std::fmt::Write;

fn col_name(mut col: u32, out: &mut String) {
    let mut buf = [0u8; 4];
    let mut n = 0;
    col += 1;
    while col > 0 {
        buf[n] = b'A' + ((col - 1) % 26) as u8;
        col = (col - 1) / 26;
        n += 1;
    }
    for b in buf[..n].iter().rev() {
        out.push(*b as char);
    }
}

fn anchor(a: Anchor, out: &mut String) {
    if a.col_abs {
        out.push('$');
    }
    col_name(a.col, out);
    if a.row_abs {
        out.push('$');
    }
    let _ = write!(out, "{}", a.row + 1);
}

fn reference(sheet: Option<&str>, kind: RefKind, out: &mut String) {
    if let Some(s) = sheet {
        out.push_str(s);
        out.push('!');
    }
    match kind {
        RefKind::Cell(a) => anchor(a, out),
        RefKind::Range(a, b) => {
            anchor(a, out);
            out.push(':');
            anchor(b, out);
        }
        RefKind::Rows(r0, _, r1, _) => {
            let _ = write!(out, "{}:{}", r0 + 1, r1 + 1);
        }
        RefKind::Cols(c0, _, c1, _) => {
            col_name(c0, out);
            out.push(':');
            col_name(c1, out);
        }
    }
}

fn text(t: &str, out: &mut String) {
    out.push('"');
    for c in t.chars() {
        if c == '"' {
            out.push('"');
        }
        out.push(c);
    }
    out.push('"');
}

fn error(e: CellError, out: &mut String) {
    out.push_str(match e {
        CellError::Null => "#NULL!",
        CellError::Div0 => "#DIV/0!",
        CellError::Value => "#VALUE!",
        CellError::Ref => "#REF!",
        CellError::Name => "#NAME?",
        CellError::Num => "#NUM!",
        CellError::NA => "#N/A",
        CellError::Spill => "#SPILL!",
        _ => "#CALC!",
    });
}

pub fn print_owned(e: &Expr, out: &mut String) {
    match e {
        Expr::Number(n) => {
            let _ = write!(out, "{n}");
        }
        Expr::Text(t) => text(t, out),
        Expr::Bool(b) => out.push_str(if *b { "TRUE" } else { "FALSE" }),
        Expr::Error(e) => error(*e, out),
        Expr::Array(rows) => {
            out.push('{');
            for (i, row) in rows.iter().enumerate() {
                if i > 0 {
                    out.push(';');
                }
                for (j, x) in row.iter().enumerate() {
                    if j > 0 {
                        out.push(',');
                    }
                    print_owned(x, out);
                }
            }
            out.push('}');
        }
        Expr::Ref(r) => {
            let sheet = match &r.sheet {
                SheetSel::Named(s) => Some(s.as_str()),
                _ => None,
            };
            reference(sheet, r.kind, out);
        }
        Expr::Name(n) => out.push_str(n),
        Expr::Struct(s) => out.push_str(&s.table),
        Expr::Unary(op, x) => match op {
            UnOp::Neg => {
                out.push('-');
                print_owned(x, out);
            }
            UnOp::Plus => {
                out.push('+');
                print_owned(x, out);
            }
            UnOp::Percent => {
                print_owned(x, out);
                out.push('%');
            }
            _ => print_owned(x, out),
        },
        Expr::Binary(..) => {
            let mut rest: Vec<(BinOp, &Expr)> = Vec::new();
            let mut left = e;
            while let Expr::Binary(o, l, r) = left {
                rest.push((*o, r));
                left = l;
            }
            print_owned(left, out);
            while let Some((o, r)) = rest.pop() {
                out.push_str(o.symbol());
                print_owned(r, out);
            }
        }
        Expr::Call(name, args) => {
            out.push_str(name);
            out.push('(');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                print_owned(a, out);
            }
            out.push(')');
        }
        Expr::Invoke(c, args) => {
            print_owned(c, out);
            out.push('(');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                print_owned(a, out);
            }
            out.push(')');
        }
        Expr::Missing => {}
        Expr::Paren(x) => {
            out.push('(');
            print_owned(x, out);
            out.push(')');
        }
    }
}

pub fn print_view(e: NodeRef<'_, Expr>, out: &mut String) {
    match e.get() {
        ExprRef::Number(n) => {
            let _ = write!(out, "{n}");
        }
        ExprRef::Text(t) => text(t, out),
        ExprRef::Bool(b) => out.push_str(if b { "TRUE" } else { "FALSE" }),
        ExprRef::Error(e) => error(e, out),
        ExprRef::Array(rows) => {
            out.push('{');
            for (i, row) in rows.iter().enumerate() {
                if i > 0 {
                    out.push(';');
                }
                for (j, x) in row.iter().enumerate() {
                    if j > 0 {
                        out.push(',');
                    }
                    print_view(x, out);
                }
            }
            out.push('}');
        }
        ExprRef::Ref(r) => {
            let sheet = match r.sheet {
                SheetSelRef::Named(s) => Some(s),
                _ => None,
            };
            reference(sheet, r.kind, out);
        }
        ExprRef::Name(n) => out.push_str(n),
        ExprRef::Struct(s) => out.push_str(s.table),
        ExprRef::Unary(op, x) => match op {
            UnOp::Neg => {
                out.push('-');
                print_view(x, out);
            }
            UnOp::Plus => {
                out.push('+');
                print_view(x, out);
            }
            UnOp::Percent => {
                print_view(x, out);
                out.push('%');
            }
            _ => print_view(x, out),
        },
        ExprRef::Binary(o, l, r) => {
            let mut rest: Vec<(BinOp, NodeRef<'_, Expr>)> = vec![(o, r)];
            let mut left = l;
            while let ExprRef::Binary(o, l, r) = left.get() {
                rest.push((o, r));
                left = l;
            }
            print_view(left, out);
            while let Some((o, r)) = rest.pop() {
                out.push_str(o.symbol());
                print_view(r, out);
            }
        }
        ExprRef::Call(name, args) => {
            out.push_str(name);
            out.push('(');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                print_view(a, out);
            }
            out.push(')');
        }
        ExprRef::Invoke(c, args) => {
            print_view(c, out);
            out.push('(');
            for (i, a) in args.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                print_view(a, out);
            }
            out.push(')');
        }
        ExprRef::Missing => {}
        ExprRef::Paren(x) => {
            out.push('(');
            print_view(x, out);
            out.push(')');
        }
    }
}
