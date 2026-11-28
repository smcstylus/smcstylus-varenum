// smcstylus-varenum – optional evaluation plan of the benchmark.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Optional evaluation plan for a host that runs the same formula many times.
//! The instructions borrow the packed tree. Bindings and cell values are read on every run.

use crate::eval::{Agg, Aggregate, Env, Scalar, Value, binary, eval_packed, scalar_cell, unary};
use crate::replica::expr::{BinOp, CellError, Expr, ExprRef, RefKind, SheetSelRef, UnOp};
use smcstylus_varenum::NodeRef;
use std::sync::Arc;

#[derive(Clone, Copy)]
enum Operand<'a> {
    Num(f64),
    Text(&'a str),
    Bool(bool),
    Err(CellError),
    Cell(u32, u32),
    Name(&'a str),
}

impl<'a> Operand<'a> {
    fn from_view(view: ExprRef<'a>) -> Option<Self> {
        Some(match view {
            ExprRef::Number(n) => Self::Num(n),
            ExprRef::Text(s) => Self::Text(s),
            ExprRef::Bool(b) => Self::Bool(b),
            ExprRef::Error(e) => Self::Err(e),
            ExprRef::Name(s) => Self::Name(s),
            ExprRef::Missing => Self::Num(0.0),
            ExprRef::Ref(r) => {
                let sheet = match r.sheet {
                    SheetSelRef::Named(name) => Some(name),
                    _ => None,
                };
                match scalar_cell(sheet, r.kind) {
                    Some(a) => Self::Cell(a.row, a.col),
                    None => Self::Err(CellError::Ref),
                }
            }
            _ => return None,
        })
    }

    #[inline]
    fn read(self, env: &Env<'_>) -> Value {
        match self {
            Self::Num(n) => Value::Num(n),
            Self::Text(s) => Value::Text(Arc::from(s)),
            Self::Bool(b) => Value::Bool(b),
            Self::Err(e) => Value::Err(e),
            Self::Cell(row, col) => Value::Num(env.grid.get(row, col)),
            Self::Name(s) => env.name(s),
        }
    }
}

#[derive(Clone, Copy)]
enum Function {
    Scalar(Option<Scalar>),
    Aggregate(Aggregate),
}

impl Function {
    // A missing numeric argument defaults to zero for scalars and contributes nothing to aggregates.
    fn short(self, x: f64, y: Option<f64>) -> Value {
        match self {
            Self::Scalar(Some(f)) => f.apply(x, y.unwrap_or(0.0)),
            Self::Scalar(None) => Value::Err(CellError::Name),
            Self::Aggregate(f) => {
                let mut agg = Agg::new();
                agg.add(x);
                if let Some(y) = y {
                    agg.add(y);
                }
                f.apply(&agg)
            }
        }
    }
}

#[derive(Clone, Copy)]
enum Op<'a> {
    Read(Operand<'a>),
    Packed(NodeRef<'a, Expr>),
    Unary(UnOp),
    BinaryLeaf(BinOp, Operand<'a>),
    Save,
    Binary(BinOp),
    If { otherwise: usize, end: usize },
    Jump(usize),
    NumericArg { prior: usize, end: usize },
    ShortCall(Function, Option<Operand<'a>>),
    FoldRef(Aggregate, RefKind),
    Call(Function, usize),
}

enum Pending<'a> {
    Node(NodeRef<'a, Expr>),
    Emit(Op<'a>),
    Label(usize),
}

pub struct Program<'a> {
    code: Box<[Op<'a>]>,
}

impl<'a> Program<'a> {
    pub fn prepare(root: NodeRef<'a, Expr>) -> Self {
        use Pending::{Emit, Label, Node};
        let mut pending = vec![Node(root)];
        let mut code = Vec::new();
        let mut labels = Vec::new();
        while let Some(next) = pending.pop() {
            let node = match next {
                Emit(op) => {
                    code.push(op);
                    continue;
                }
                Label(id) => {
                    labels[id] = code.len();
                    continue;
                }
                Node(node) => node,
            };
            let view = node.get();
            if let Some(leaf) = Operand::from_view(view) {
                code.push(Op::Read(leaf));
                continue;
            }
            match view {
                ExprRef::Paren(x) => pending.push(Node(x)),
                ExprRef::Unary(op, x) => pending.extend([Emit(Op::Unary(op)), Node(x)]),
                ExprRef::Binary(op, lhs, rhs) => {
                    if let Some(leaf) = Operand::from_view(rhs.get()) {
                        pending.extend([Emit(Op::BinaryLeaf(op, leaf)), Node(lhs)]);
                    } else {
                        pending.extend([
                            Emit(Op::Binary(op)),
                            Node(rhs),
                            Emit(Op::Save),
                            Node(lhs),
                        ]);
                    }
                }
                ExprRef::Call("IF", args) => {
                    let Some(cond) = args.first() else {
                        code.push(Op::Read(Operand::Err(CellError::Value)));
                        continue;
                    };
                    let otherwise = labels.len();
                    let end = otherwise + 1;
                    labels.extend([0, 0]);
                    let arm = |idx, default| {
                        args.get(idx)
                            .map_or(Emit(Op::Read(Operand::Bool(default))), Node)
                    };
                    pending.extend([
                        Label(end),
                        arm(2, false),
                        Label(otherwise),
                        Emit(Op::Jump(end)),
                        arm(1, true),
                        Emit(Op::If { otherwise, end }),
                        Node(cond),
                    ]);
                }
                // These calls implement their own short circuit or text/range semantics in the host.
                ExprRef::Call(
                    "IFERROR" | "AND" | "OR" | "NOT" | "LEN" | "TRUE" | "FALSE" | "NA",
                    _,
                ) => {
                    code.push(Op::Packed(node));
                }
                ExprRef::Call(name, args) => {
                    let function = if let Some(f) = Aggregate::resolve(name) {
                        let current_ref = |n: NodeRef<'a, Expr>| match n.get() {
                            ExprRef::Ref(r) if matches!(r.sheet, SheetSelRef::Current) => {
                                Some(r.kind)
                            }
                            _ => None,
                        };
                        if args.len() == 1 {
                            if let Some(kind) = args.first().and_then(current_ref) {
                                code.push(Op::FoldRef(f, kind));
                                continue;
                            }
                        }
                        if args.iter().any(|n| current_ref(n).is_some()) {
                            code.push(Op::Packed(node));
                            continue;
                        }
                        Function::Aggregate(f)
                    } else {
                        Function::Scalar(Scalar::resolve(name))
                    };
                    let argc = match function {
                        Function::Scalar(_) => args.len().min(4),
                        Function::Aggregate(_) => args.len(),
                    };
                    if let Some(first) = args.first() {
                        let rhs = args.get(1).and_then(|n| Operand::from_view(n.get()));
                        if argc == 1 || (argc == 2 && rhs.is_some()) {
                            pending.extend([Emit(Op::ShortCall(function, rhs)), Node(first)]);
                            continue;
                        }
                    }
                    let end = labels.len();
                    labels.push(0);
                    pending.extend([Label(end), Emit(Op::Call(function, argc))]);
                    for (prior, arg) in args.iter().take(argc).enumerate().rev() {
                        pending.extend([Emit(Op::NumericArg { prior, end }), Node(arg)]);
                    }
                }
                _ => code.push(Op::Packed(node)),
            }
        }
        for op in &mut code {
            match op {
                Op::If { otherwise, end } => {
                    *otherwise = labels[*otherwise];
                    *end = labels[*end];
                }
                Op::NumericArg { end, .. } | Op::Jump(end) => *end = labels[*end],
                _ => {}
            }
        }
        Self {
            code: code.into_boxed_slice(),
        }
    }

    /// Extra retained heap for the plan, excluding the source tree and caller's value stack.
    pub fn heap_bytes(&self) -> usize {
        std::mem::size_of_val(&*self.code)
    }

    pub fn eval(&self, env: &Env<'_>, stack: &mut Vec<Value>) -> Value {
        stack.clear();
        let mut acc = Value::Num(0.0);
        let mut pc = 0;
        while let Some(&op) = self.code.get(pc) {
            pc += 1;
            match op {
                Op::Read(src) => acc = src.read(env),
                Op::Packed(node) => acc = eval_packed(env, node),
                Op::Unary(op) => acc = unary(op, acc),
                Op::BinaryLeaf(op, rhs) => acc = binary(op, acc, rhs.read(env)),
                Op::Save => stack.push(std::mem::replace(&mut acc, Value::Num(0.0))),
                Op::Binary(op) => acc = binary(op, stack.pop().expect("saved left operand"), acc),
                Op::Jump(end) => pc = end,
                Op::If { otherwise, end } => match acc.truthy() {
                    Ok(true) => {}
                    Ok(false) => pc = otherwise,
                    Err(e) => {
                        acc = Value::Err(e);
                        pc = end;
                    }
                },
                Op::NumericArg { prior, end } => match acc.num() {
                    Ok(n) => stack.push(Value::Num(n)),
                    Err(e) => {
                        stack.truncate(stack.len() - prior);
                        acc = Value::Err(e);
                        pc = end;
                    }
                },
                Op::FoldRef(f, kind) => {
                    let mut agg = Agg::new();
                    env.grid.fold(kind, &mut agg);
                    acc = f.apply(&agg);
                }
                Op::ShortCall(f, rhs) => {
                    acc = match acc.num().and_then(|x| {
                        let y = rhs.map(|src| src.read(env).num()).transpose()?;
                        Ok(f.short(x, y))
                    }) {
                        Ok(v) => v,
                        Err(e) => Value::Err(e),
                    };
                }
                Op::Call(f, argc) => {
                    let start = stack.len() - argc;
                    let args = &stack[start..];
                    acc = match f {
                        Function::Scalar(Some(f)) => {
                            let number = |arg: Option<&Value>| match arg {
                                Some(Value::Num(n)) => *n,
                                _ => 0.0,
                            };
                            f.apply(number(args.first()), number(args.get(1)))
                        }
                        Function::Scalar(None) => Value::Err(CellError::Name),
                        Function::Aggregate(f) => {
                            let mut agg = Agg::new();
                            for arg in args {
                                if let Value::Num(n) = arg {
                                    agg.add(*n);
                                }
                            }
                            f.apply(&agg)
                        }
                    };
                    stack.truncate(start);
                }
            }
        }
        acc
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::{chain, parse_owned, parse_packed};
    use crate::eval::{Grid, eval_owned};
    use smcstylus_varenum::TreeBuilder;

    #[test]
    fn prepared_matches_native_with_live_inputs_errors_and_lazy_branches() {
        let mut grid = Grid::new(4096);
        let mut builder = TreeBuilder::new();
        let mut stack = Vec::new();
        for formula in [
            chain(4096),
            "=x*2+ROUND(x/3,1)-IF(x>500000,1,MAX(x,3))".into(),
            "=IF(x,IF(A1,1,1/0),123)".into(),
            "=IF(1/0,2,3)".into(),
            "=IF(x)".into(),
            "=A1-(B1-A1)".into(),
            "=1+ROUND(2,unknown)".into(),
            "=1+ROUND(unknown,NA())".into(),
            "=SUM(A1:B2,3)".into(),
            "=COUNT(A1:B2)".into(),
            "=Data!A1+1".into(),
            "=Other!A1+1".into(),
            "=MIN(A1:B2)".into(),
            "=AVERAGE(A1:B2)".into(),
            "=SUM(10,NA(),1)".into(),
            "=ROUND(1,2,unknown,4)".into(),
            "=BOGUS(2,unknown)".into(),
            "=IFERROR(1/0,A1)".into(),
            "=AND(FALSE,1/0)".into(),
            "=MAX(\"8\",A1+1)".into(),
            "=A1+IF(x,ROUND(x,1),MAX(1,2,3))".into(),
        ] {
            let packed = parse_packed(&formula, &mut builder).unwrap();
            let owned = parse_owned(&formula).unwrap();
            let plan = Program::prepare(packed.root());
            for x in [0.0, 7.0, 499_999.0, 500_000.0, 500_001.0] {
                grid.cells[0] = x;
                let env = Env {
                    grid: &grid,
                    names: vec![("x", -1.0), ("x", x)],
                };
                assert_eq!(
                    plan.eval(&env, &mut stack),
                    eval_owned(&env, &owned),
                    "{formula} at {x}"
                );
                assert!(stack.is_empty());
            }
        }
    }
}
