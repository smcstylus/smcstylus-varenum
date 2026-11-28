// smcstylus-varenum – formula scenarios of the benchmark.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! GridCraft scenarios a to h (spec section 10.2): build, evaluation walk, precedents walk, rewrite-all,
//! shifted copy, print, equality, clone.

use crate::alloc;
use crate::data::{self, Set};
use crate::eval::{Env, Grid, Value, eval_arena, eval_owned, eval_packed};
use crate::printer::{print_owned, print_view};
use crate::program::Program;
use crate::replica::expr::*;
use crate::replica::parser::{ANode, Arena};
use crate::util::{Table, interleaved, time, time_with};
use smcstylus_varenum::{NodeRef, Rewriter, Tree, TreeBuilder};
use std::hint::black_box;
use std::sync::Arc;

fn rows() -> u32 {
    std::env::var("VARENUM_ROWS").ok().and_then(|v| v.parse().ok()).unwrap_or(100_000)
}

const COLS3: &[&str] = &["varenum", "nativ", "anchorvec"];
const COLS2: &[&str] = &["varenum", "nativ"];

fn shape() -> Set {
    Set::new(data::shape_rows(rows()))
}

fn mixed() -> Set {
    let set = Set::new(data::mixed());
    println!("mixed fixture set: {} formulas parsed, {} skipped by the mini parser", set.len(), set.skipped);
    set
}

// ---------------------------------------------------------------------------------------------------------
// sizes + mem
// ---------------------------------------------------------------------------------------------------------

/// Type sizes and the worked examples of spec 5.4, against the counting allocator.
pub fn sizes() {
    println!("size_of::<Expr>()              = {} B  (the 96 B vs ~104 B question)", size_of::<Expr>());
    println!("size_of::<ANode>() (arena)     = {} B", size_of::<ANode>());
    println!("size_of::<Tree<Expr>>()        = {} B", size_of::<Tree<Expr>>());
    println!("size_of::<Option<Tree<Expr>>>()= {} B", size_of::<Option<Tree<Expr>>>());
    println!("size_of::<Option<Arc<Expr>>>() = {} B", size_of::<Option<Arc<Expr>>>());
    println!("size_of::<ExprRef>()           = {} B", size_of::<ExprRef<'_>>());
    println!("size_of::<NodeRef<Expr>>()     = {} B", size_of::<NodeRef<'_, Expr>>());
    let mut t = Table::new("one formula: heap bytes (glibc chunks) / allocations", COLS3);
    let chain = data::chain(4096);
    let wide = data::wide_call(255);
    let array = data::big_array(4096);
    for f in ["=A1", "=A1*2", "=A1*2+1", "=SUM(A1:A100)", "=IF(A1>0,\"yes\",\"no\")", &chain, &wide, &array] {
        let (p, hp) = alloc::measure(|| Tree::pack(&data::parse_owned(f).unwrap()));
        let (o, ho) = alloc::measure(|| Arc::new(data::parse_owned(f).unwrap()));
        let (a, ha) = alloc::measure(|| data::parse_arena(f).unwrap());
        let label = if f.len() > 24 { format!("{}… ({} chars)", &f[..16], f.len()) } else { f.to_string() };
        t.values(
            format!("{label}: bytes ({} packed)", p.byte_len()),
            "B",
            &[Some(hp.chunks as f64), Some(ho.chunks as f64), Some(ha.chunks as f64)],
        );
        t.values(format!("{label}: allocations"), "", &[Some(hp.count as f64), Some(ho.count as f64), Some(ha.count as f64)]);
        drop((p, o, a));
    }
    t.print();
}

fn mem_of(set: &Set, title: &str) {
    let n = set.len() as f64;
    let mut b = TreeBuilder::new();
    let mut packed = Vec::with_capacity(set.len());
    let mut owned = Vec::with_capacity(set.len());
    let mut arena = Vec::with_capacity(set.len());
    let ((), hp) = alloc::measure(|| packed.extend(set.texts.iter().map(|t| data::parse_packed(t, &mut b).unwrap())));
    let ((), ho) = alloc::measure(|| owned.extend(set.texts.iter().map(|t| Arc::new(data::parse_owned(t).unwrap()))));
    let ((), ha) = alloc::measure(|| arena.extend(set.texts.iter().map(|t| data::parse_arena(t).unwrap())));
    let nodes = set.nodes() as f64;
    // A formula cell also keeps its text and its `Arc<Formula>` wrapper (96 B chunk today; the tree handle
    // grows from 8 to 16 B, so 104 B is assumed with varenum).
    let text: f64 = set.texts.iter().map(|t| alloc::chunk(t.len()) as f64).sum::<f64>() / n;
    let mut t = Table::new(format!("{title}: {} formulas, {:.1} nodes each", set.len(), nodes / n), COLS3);
    let c = |h: alloc::Heap| h.chunks as f64;
    t.values("bytes per tree, with chunk rounding", "B", &[Some(c(hp) / n), Some(c(ho) / n), Some(c(ha) / n)]);
    t.values("bytes per node", "B", &[Some(c(hp) / nodes), Some(c(ho) / nodes), Some(c(ha) / nodes)]);
    t.values("requested bytes per tree", "B", &[Some(hp.bytes as f64 / n), Some(ho.bytes as f64 / n), Some(ha.bytes as f64 / n)]);
    t.values("allocations per tree", "", &[Some(hp.count as f64 / n), Some(ho.count as f64 / n), Some(ha.count as f64 / n)]);
    t.values(
        "bytes per formula cell (text + wrapper + tree)",
        "B",
        &[Some(c(hp) / n + text + 104.0), Some(c(ho) / n + text + 96.0), Some(c(ha) / n + text + 96.0)],
    );
    let encoded: usize = packed.iter().map(Tree::byte_len).sum();
    println!("\ncross-check: sum of Tree::byte_len() = {:.1} B per tree (+16 B Arc header each)", encoded as f64 / n);
    t.print();
}

/// Memory of the retained trees (gate: at least 5x smaller than nativ, 1 allocation per tree).
pub fn mem() {
    mem_of(&shape(), "100k-row shape");
    mem_of(&mixed(), "mixed set");
}

// ---------------------------------------------------------------------------------------------------------
// a. build
// ---------------------------------------------------------------------------------------------------------

fn build_of(set: &Set, title: &str) {
    let mut t = Table::new(format!("{title}: build {} trees", set.len()), COLS3);
    let mut b = TreeBuilder::new();
    let packed = time(|| set.texts.iter().map(|t| data::parse_packed(t, &mut b).unwrap()).collect::<Vec<_>>());
    let owned = time(|| set.texts.iter().map(|t| Arc::new(data::parse_owned(t).unwrap())).collect::<Vec<_>>());
    let arena = time(|| set.texts.iter().map(|t| data::parse_arena(t).unwrap()).collect::<Vec<_>>());
    t.times("parser to stored tree", &[Some(packed), Some(owned), Some(arena)]);
    let via = time(|| set.texts.iter().map(|t| Tree::pack(&data::parse_owned(t).unwrap())).collect::<Vec<_>>());
    t.times("parser to Box tree, then Tree::pack", &[Some(via), Some(owned), None]);
    let only = time(|| set.owned.iter().map(|e| Tree::pack(&**e)).collect::<Vec<_>>());
    t.times("Tree::pack(&expr) alone (no parsing)", &[Some(only), None, None]);
    let back = time(|| set.packed.iter().map(Tree::unpack).collect::<Vec<_>>());
    t.times("Tree::unpack alone", &[Some(back), None, None]);
    t.print();
}

/// Scenario a (gate: the `TreeBuilder` build is no slower than the `Box` build).
pub fn build() {
    build_of(&shape(), "100k-row shape");
    build_of(&mixed(), "mixed set");
    let chain = Set::new(vec![data::chain(4096), data::wide_call(255), data::big_array(4096)]);
    build_of(&chain, "chain of 4096 + 255-argument call + 4096-element array");
}

// ---------------------------------------------------------------------------------------------------------
// b. evaluation-shaped walk
// ---------------------------------------------------------------------------------------------------------

fn eval_set(t: &mut Table, label: &str, set: &Set, env: &Env<'_>, times: usize) {
    let run_p = || {
        let mut acc = 0.0;
        for _ in 0..times {
            for tree in &set.packed {
                acc += eval_packed(env, tree.root()).digest();
            }
        }
        acc
    };
    let run_o = || {
        let mut acc = 0.0;
        for _ in 0..times {
            for e in &set.owned {
                acc += eval_owned(env, e).digest();
            }
        }
        acc
    };
    let run_a = || {
        let mut acc = 0.0;
        for _ in 0..times {
            for a in &set.arena {
                acc += eval_arena(env, a, (a.len() - 1) as u32).digest();
            }
        }
        acc
    };
    for (i, tree) in set.packed.iter().enumerate() {
        let native = eval_owned(env, &set.owned[i]);
        let same = |v: Value| v == native || matches!((&v, &native), (Value::Num(x), Value::Num(y)) if x.is_nan() && y.is_nan());
        assert!(same(eval_packed(env, tree.root())), "{label}: packed formula {i}");
        let arena = &set.arena[i];
        assert!(same(eval_arena(env, arena, (arena.len() - 1) as u32)), "{label}: arena formula {i}");
        if times > 1 {
            assert!(same(Program::prepare(tree.root()).eval(env, &mut Vec::new())), "{label}: prepared formula {i}");
        }
    }
    let run = |case| match case {
        0 => run_p(),
        1 => run_o(),
        2 => run_a(),
        _ => {
            let plans: Vec<_> = set.packed.iter().map(|tree| Program::prepare(tree.root())).collect();
            let mut scratch = Vec::new();
            let mut acc = 0.0;
            for _ in 0..times {
                for plan in &plans {
                    acc += plan.eval(env, &mut scratch).digest();
                }
            }
            acc
        }
    };
    let title = format!("{label} ({} formulas x{times})", set.len());
    if times == 1 {
        let [p, o, a] = interleaved(run);
        t.times(title, &[Some(p), Some(o), Some(a), None]);
    } else {
        t.times(title, &interleaved::<4, _>(run).map(Some));
    }
}

fn lambda_batch(env: &mut Env<'_>, mut eval: impl FnMut(&Env<'_>) -> Value) -> f64 {
    let mut sum = 0.0;
    for x in 0..1_000_000 {
        env.names[0].1 = x as f64;
        sum += eval(env).digest();
    }
    sum
}

fn plan_cost(label: &str, tree: &Tree<Expr>, env: &Env<'_>) {
    let (plan, retained) = alloc::measure(|| Program::prepare(tree.root()));
    let mut scratch = Vec::new();
    let _ = plan.eval(env, &mut scratch);
    let (min, med) = time(|| Program::prepare(tree.root()));
    println!("{label} preparation: {:.2} us (med {:.2} us), {} B instructions ({} B heap chunks), {} B reserved value stack",
             min / 1000.0, med / 1000.0, plan.heap_bytes(), retained.chunks, scratch.capacity() * size_of::<Value>());
}

/// Direct evaluation and, for repeated inputs, one preparation followed by the complete batch.
pub fn eval() {
    let rows = rows();
    let grid = Grid::new(rows + 8);
    let env = Env { grid: &grid, names: Vec::new() };
    let mut t = Table::new("evaluation-shaped walk", &["varenum direct", "nativ", "anchorvec", "varenum prepared (setup included)"]);
    eval_set(&mut t, "100k-row shape", &shape(), &env, 1);
    eval_set(&mut t, "evaluation mix (text, lazy IF, name dispatch, sheet-qualified refs)", &Set::new(data::eval_mix(rows)), &env, 1);
    eval_set(&mut t, "mixed set", &mixed(), &env, 200);
    let chain = Set::new(vec![data::chain(4096)]);
    eval_set(&mut t, "chain of 4096 operands", &chain, &env, 200);
    plan_cost("chain", &chain.packed[0], &env);

    let body = Set::new(vec!["=x*2+ROUND(x/3,1)-IF(x>500000,1,MAX(x,3))".to_string()]);
    let root = body.packed[0].root();
    let owned = &body.owned[0];
    let arena = &body.arena[0];
    let idx = (arena.len() - 1) as u32;
    let mut env = Env { grid: &grid, names: vec![("x", 0.0)] };
    let mut run = |case| match case {
        0 => lambda_batch(&mut env, |e| eval_packed(e, root)),
        1 => lambda_batch(&mut env, |e| eval_owned(e, owned)),
        2 => lambda_batch(&mut env, |e| eval_arena(e, arena, idx)),
        _ => {
            let plan = Program::prepare(root);
            let mut scratch = Vec::new();
            lambda_batch(&mut env, |e| plan.eval(e, &mut scratch))
        }
    };
    let expected = run(1);
    for case in [0, 2, 3] {
        assert_eq!(run(case), expected, "LAMBDA checksum, case {case}");
    }
    t.times("LAMBDA body re-evaluated 10^6 times", &interleaved::<4, _>(run).map(Some));
    plan_cost("LAMBDA", &body.packed[0], &env);
    t.print();
}

// ---------------------------------------------------------------------------------------------------------
// c. precedents walk
// ---------------------------------------------------------------------------------------------------------

#[inline]
fn ref_digest(kind: RefKind) -> u64 {
    match kind {
        RefKind::Cell(a) => u64::from(a.row) * 31 + u64::from(a.col),
        RefKind::Range(a, b) => u64::from(a.row) * 31 + u64::from(b.row) * 7 + u64::from(b.col),
        RefKind::Rows(a, _, b, _) | RefKind::Cols(a, _, b, _) => u64::from(a) + u64::from(b),
    }
}

fn walk_of(set: &Set, title: &str, times: usize) {
    let mut t = Table::new(format!("{title}: precedents walk, {} formulas x{times}", set.len()), COLS2);
    let owned = || {
        let mut acc = 0u64;
        for _ in 0..times {
            for e in &set.owned {
                e.walk(&mut |x| {
                    if let Expr::Ref(r) = x {
                        acc = acc.wrapping_add(ref_digest(r.kind));
                    }
                });
            }
        }
        acc
    };
    let pre = || {
        let mut acc = 0u64;
        for _ in 0..times {
            for tree in &set.packed {
                for n in tree.walk() {
                    if let ExprRef::Ref(r) = n.get() {
                        acc = acc.wrapping_add(ref_digest(r.kind));
                    }
                }
            }
        }
        acc
    };
    let host_stack = || {
        let mut acc = 0u64;
        let mut stack: Vec<NodeRef<'_, Expr>> = Vec::with_capacity(8);
        for _ in 0..times {
            for tree in &set.packed {
                stack.push(tree.root());
                while let Some(n) = stack.pop() {
                    if let ExprRef::Ref(r) = n.get() {
                        acc = acc.wrapping_add(ref_digest(r.kind));
                    }
                    stack.extend(n.children().iter().rev());
                }
            }
        }
        acc
    };
    let post = || {
        let mut acc = 0u64;
        for _ in 0..times {
            for tree in &set.packed {
                for n in tree.nodes() {
                    if let ExprRef::Ref(r) = n.get() {
                        acc = acc.wrapping_add(ref_digest(r.kind));
                    }
                }
            }
        }
        acc
    };
    assert!(owned() == pre() && pre() == host_stack() && pre() == post());
    let o = time(owned);
    t.times("pre-order, `tree.walk()`", &[Some(time(pre)), Some(o)]);
    t.times("pre-order, host stack over `children()`", &[Some(time(host_stack)), Some(o)]);
    t.times("any order, `tree.nodes()` (linear scan)", &[Some(time(post)), Some(o)]);
    t.print();
}

/// Scenario c.
pub fn walk() {
    walk_of(&shape(), "100k-row shape", 1);
    walk_of(&mixed(), "mixed set", 200);
    walk_of(&Set::new(vec![data::chain(4096)]), "chain of 4096", 200);
}

// ---------------------------------------------------------------------------------------------------------
// d. rewrite-all after a row insert
// ---------------------------------------------------------------------------------------------------------

#[inline]
fn hit(n: NodeRef<'_, Expr>, edit: InsertRows) -> bool {
    matches!(n.get(), ExprRef::Ref(r) if matches!(r.sheet, SheetSelRef::Current) && adjust_kind(r.kind, edit) != Some(r.kind))
}

/// The view-side `adjust`: a changed reference is written straight from the view.
fn adjust_packed(tree: &Tree<Expr>, edit: InsertRows, scratch: &mut Rewriter<Expr>) -> Option<Tree<Expr>> {
    tree.rewrite(scratch, |b, n, _kids| match n.get() {
        ExprRef::Ref(r) if matches!(r.sheet, SheetSelRef::Current) => Some(match adjust_kind(r.kind, edit) {
            Some(kind) => b.push(ExprNew::Ref(ReferenceRef { sheet: r.sheet, kind })),
            None => b.push(ExprNew::Error(CellError::Ref)),
        }),
        _ => None,
    })
    .unwrap_or(None)
}

/// Scenario d (gate at 1% affected: at least 3x faster than clone + map + compare, and no slower than
/// `adjust_if_changed`).
pub fn rewrite() {
    let set = shape();
    let rows = rows();
    let mut t = Table::new(
        format!("rewrite-all after a row insert, {} formulas", set.len()),
        &["varenum (scan, then rewrite)", "nativ (clone + map + compare)", "nativ (adjust_if_changed)", "varenum (rewrite only)"],
    );
    for percent in [0u32, 1, 50, 100] {
        // Formulas of row r read row r; everything at or below `at` moves.
        let at = (u64::from(rows) * u64::from(100 - percent) / 100) as u32;
        let edit = InsertRows { at: if percent == 0 { rows + 10 } else { at }, count: 1 };
        let mut scratch = Rewriter::new();
        let packed = |scratch: &mut Rewriter<Expr>| {
            let mut out = Vec::new();
            for tree in &set.packed {
                if tree.nodes().any(|n| hit(n, edit)) {
                    if let Some(new) = adjust_packed(tree, edit, scratch) {
                        out.push(new);
                    }
                }
            }
            out
        };
        let packed_only = |scratch: &mut Rewriter<Expr>| {
            let mut out = Vec::new();
            for tree in &set.packed {
                if let Some(new) = adjust_packed(tree, edit, scratch) {
                    out.push(new);
                }
            }
            out
        };
        let clone_map = || {
            let mut out = Vec::new();
            for e in &set.owned {
                let new = adjust((**e).clone(), edit);
                if new != **e {
                    out.push(Arc::new(new));
                }
            }
            out
        };
        let if_changed = || {
            let mut out = Vec::new();
            for e in &set.owned {
                if let Some(new) = adjust_if_changed(e, edit) {
                    out.push(Arc::new(new));
                }
            }
            out
        };
        // All paths must change the same formulas into the same trees.
        let (p, p2, o, o2) = (packed(&mut scratch), packed_only(&mut scratch), clone_map(), if_changed());
        assert!(p.len() == o.len() && o.len() == o2.len() && p == p2, "{percent}%");
        assert!(p.iter().zip(&o).all(|(p, o)| *p == Tree::pack(o)), "{percent}%: results differ");
        let changed = p.len();
        drop((p, p2, o, o2));
        let a = time(|| packed(&mut scratch));
        let b = time(clone_map);
        let c = time(if_changed);
        let d = time(|| packed_only(&mut scratch));
        t.times(format!("{percent}% affected ({changed} trees change)"), &[Some(a), Some(b), Some(c), Some(d)]);
    }
    t.print();
    // Bytes touched per formula by the two read-only scans (pointer walk vs linear scan).
    let n = set.len() as f64;
    let packed_bytes: usize = set.packed.iter().map(Tree::byte_len).sum();
    let owned_bytes = set.nodes() * size_of::<Expr>();
    println!(
        "\nbytes touched per formula by the read-only scan: varenum {:.1} B (one buffer), nativ about {:.1} B ({} B per node, one chunk per node)",
        packed_bytes as f64 / n,
        owned_bytes as f64 / n,
        size_of::<Expr>()
    );
}

// ---------------------------------------------------------------------------------------------------------
// e. shifted copy   f. print   g. equality   h. clone
// ---------------------------------------------------------------------------------------------------------

fn shift_packed(tree: &Tree<Expr>, dr: i64, dc: i64, scratch: &mut Rewriter<Expr>) -> Tree<Expr> {
    let new = tree.rewrite(scratch, |b, n, _| match n.get() {
        ExprRef::Ref(r) => Some(match shift_kind(r.kind, dr, dc) {
            Some(kind) => b.push(ExprNew::Ref(ReferenceRef { sheet: r.sheet, kind })),
            None => b.push(ExprNew::Error(CellError::Ref)),
        }),
        _ => None,
    });
    // `None` = nothing moved (only absolute references): the copy shares the original.
    new.unwrap_or(None).unwrap_or_else(|| tree.clone())
}

/// Scenario e: fill-down copies, one row lower.
pub fn shift() {
    let mut t = Table::new("shift-relative copy (fill down by one row)", COLS2);
    for (title, set) in [("100k-row shape", shape()), ("mixed set", mixed())] {
        let mut scratch = Rewriter::new();
        let p: Vec<_> = set.packed.iter().map(|tr| shift_packed(tr, 1, 0, &mut scratch)).collect();
        let o: Vec<_> = set.owned.iter().map(|e| shift_relative((**e).clone(), 1, 0)).collect();
        assert!(p.iter().zip(&o).all(|(p, o)| *p == Tree::pack(o)), "{title}: results differ");
        drop((p, o));
        let a = time(|| set.packed.iter().map(|tr| shift_packed(tr, 1, 0, &mut scratch)).collect::<Vec<_>>());
        let b = time(|| set.owned.iter().map(|e| Arc::new(shift_relative((**e).clone(), 1, 0))).collect::<Vec<_>>());
        t.times(format!("{title}, {} formulas", set.len()), &[Some(a), Some(b)]);
    }
    t.print();
}

/// Scenario f.
pub fn print() {
    let mut t = Table::new("print-shaped traversal into a String", COLS2);
    for (title, set, times) in [("100k-row shape", shape(), 1), ("mixed set", mixed(), 100)] {
        let mut out = String::with_capacity(1 << 24);
        let (mut a, mut b) = (String::new(), String::new());
        set.packed.iter().for_each(|tr| print_view(tr.root(), &mut a));
        set.owned.iter().for_each(|e| print_owned(e, &mut b));
        assert!(a == b, "{title}: printers disagree");
        let p = time(|| {
            for _ in 0..times {
                out.clear();
                set.packed.iter().for_each(|tr| print_view(tr.root(), &mut out));
            }
            out.len()
        });
        let o = time(|| {
            for _ in 0..times {
                out.clear();
                set.owned.iter().for_each(|e| print_owned(e, &mut out));
            }
            out.len()
        });
        t.times(format!("{title}, {} formulas x{times}", set.len()), &[Some(p), Some(o)]);
    }
    t.print();
}

/// Scenario g: each tree against an equal tree in another allocation.
pub fn eq() {
    let mut t = Table::new("equality with an equal tree stored elsewhere", COLS2);
    for (title, texts, times) in [
        ("100k-row shape", data::shape_rows(rows()), 1),
        ("mixed set", data::mixed(), 100),
        ("chain of 4096", vec![data::chain(4096)], 1000),
    ] {
        let (x, y) = (Set::new(texts.clone()), Set::new(texts));
        let p = time(|| (0..times).map(|_| x.packed.iter().zip(&y.packed).filter(|(a, b)| a == b).count()).sum::<usize>());
        let o = time(|| (0..times).map(|_| x.owned.iter().zip(&y.owned).filter(|(a, b)| ***a == ***b).count()).sum::<usize>());
        t.times(format!("{title}, {} pairs x{times}", x.len()), &[Some(p), Some(o)]);
    }
    t.print();
}

/// Scenario h (gate: clone at least 10x faster).
pub fn clone() {
    let set = shape();
    let mut t = Table::new(format!("clone and drop of {} trees", set.len()), COLS3);
    let clone_arena = |a: &Arena| {
        let out = Arena::new();
        for node in a.iter() {
            out.push(match node {
                ANode::Number(n) => ANode::Number(*n),
                ANode::Text(t) => ANode::Text(t.clone()),
                ANode::Bool(b) => ANode::Bool(*b),
                ANode::Error(e) => ANode::Error(*e),
                ANode::Array(rows) => ANode::Array(rows.clone()),
                ANode::Ref(r) => ANode::Ref(r.clone()),
                ANode::Name(n) => ANode::Name(n.clone()),
                ANode::Unary(op, x) => ANode::Unary(*op, *x),
                ANode::Binary(op, a, b) => ANode::Binary(*op, *a, *b),
                ANode::Call(n, args) => ANode::Call(n.clone(), args.clone()),
                ANode::Missing => ANode::Missing,
                ANode::Paren(x) => ANode::Paren(*x),
            });
        }
        out
    };
    let p = time(|| set.packed.iter().map(Tree::clone).collect::<Vec<_>>());
    let o = time(|| set.owned.iter().map(|e| Arc::new((**e).clone())).collect::<Vec<_>>());
    let a = time(|| set.arena.iter().map(clone_arena).collect::<Vec<_>>());
    t.times("clone (varenum: refcount bump; nativ: deep clone, as today's rewrite does)", &[Some(p), Some(o), Some(a)]);
    let copy = time(|| set.packed.iter().map(|tr| tr.root().to_tree()).collect::<Vec<_>>());
    t.times("independent copy (varenum: `root().to_tree()`, one memcpy)", &[Some(copy), Some(o), Some(a)]);
    let p = time_with(|| set.packed.to_vec(), drop);
    let o = time_with(|| set.owned.iter().map(|e| Arc::new((**e).clone())).collect::<Vec<_>>(), drop);
    let a = time_with(|| set.arena.iter().map(clone_arena).collect::<Vec<_>>(), drop);
    t.times("drop of the clones", &[Some(p), Some(o), Some(a)]);
    black_box(&set);
    t.print();
}

/// Profiling aid: the cost of each decoding step on the 4096-operand chain, in nanoseconds per node.
pub fn hot() {
    let grid = Grid::new(5000);
    let env = Env { grid: &grid, names: Vec::new() };
    let set = Set::new(vec![data::chain(4096)]);
    let tree = &set.packed[0];
    let nodes = tree.nodes().count() as f64;
    let per = |(min, _): (f64, f64)| min / nodes / 200.0;
    let scan = time(|| (0..200).map(|_| tree.nodes().count()).sum::<usize>());
    let kids = time(|| (0..200).map(|_| tree.nodes().map(|n| n.children().len()).sum::<usize>()).sum::<usize>());
    let get = time(|| (0..200).map(|_| tree.nodes().filter(|n| matches!(n.get(), ExprRef::Binary(..))).count()).sum::<usize>());
    let refs = time(|| {
        (0..200)
            .map(|_| {
                tree.nodes()
                    .map(|n| match n.get() {
                        ExprRef::Ref(r) => ref_digest(r.kind),
                        ExprRef::Binary(op, _, _) => u64::from(op as u8),
                        _ => 0,
                    })
                    .sum::<u64>()
            })
            .sum::<u64>()
    });
    let ev_p = time(|| (0..200).map(|_| eval_packed(&env, tree.root()).digest()).sum::<f64>());
    let ev_o = time(|| (0..200).map(|_| eval_owned(&env, &set.owned[0]).digest()).sum::<f64>());
    println!("per node: scan {:.1} ns, children() {:.1} ns, get()+tag {:.1} ns, get()+fields {:.1} ns", per(scan), per(kids), per(get), per(refs));
    println!("per node: eval packed {:.1} ns, eval owned {:.1} ns", per(ev_p), per(ev_o));
}
