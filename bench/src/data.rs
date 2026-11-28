// smcstylus-varenum – formula sets of the benchmark.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! The formula sets of the benchmark, parsed into the three layouts.

use crate::replica::expr::Expr;
use crate::replica::parser::{self, Arena, InArena, Owned, Packed};
use smcstylus_varenum::{Tree, TreeBuilder};
use std::sync::Arc;

/// Where the committed fixtures live (`VARENUM_FIXTURES` overrides it).
pub fn fixtures() -> std::path::PathBuf {
    match std::env::var_os("VARENUM_FIXTURES") {
        Some(dir) => dir.into(),
        None => std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../fixtures"),
    }
}

/// The 100k-row shape of GridCraft's own benchmark (`engine/examples/bench.rs:312`): three formulas per row.
pub fn shape_rows(rows: u32) -> Vec<String> {
    let mut v = Vec::with_capacity(rows as usize * 3);
    for r in 1..=rows {
        v.push(format!("=A{r}*2"));
        v.push(format!("=B{r}+A{r}"));
        v.push(format!("=SUM(A{r}:C{r})"));
    }
    v
}

/// Evaluation mix: text literals, lazy IF, call dispatch by name, sheet-qualified references.
pub fn eval_mix(rows: u32) -> Vec<String> {
    let mut v = Vec::with_capacity(rows as usize * 5);
    for r in 1..=rows {
        v.push(format!("=ROUND(A{r}*1.5,2)+ABS(B{r})"));
        v.push(format!("=IF(A{r}>50,\"high\",\"low\")"));
        v.push(format!("=Data!A{r}+Data!$B$1"));
        v.push(format!("=IF(AND(A{r}>10,B{r}<90),SUM(A{r}:D{r}),MAX(A{r},B{r}))"));
        v.push(format!("=(C{r}-D{r})/MAX(1,SQRT(E{r}))*100%"));
    }
    v
}

/// The formula literals GridCraft tests itself with (`fixtures/formulas-gridcraft.txt`).
pub fn mixed() -> Vec<String> {
    let path = fixtures().join("formulas-gridcraft.txt");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines().filter(|l| !l.starts_with('#') && !l.is_empty()).map(str::to_string).collect()
}

/// `A1+A2+...+A{n}`.
pub fn chain(n: u32) -> String {
    let mut s = String::from("=A1");
    for i in 2..=n {
        s.push_str(&format!("+A{i}"));
    }
    s
}

/// `SUM(A1,A2,..)` with `n` arguments.
pub fn wide_call(n: u32) -> String {
    let args: Vec<String> = (1..=n).map(|i| format!("A{i}")).collect();
    format!("=SUM({})", args.join(","))
}

/// `{1;2;..}` with `n` elements, 64 per row.
pub fn big_array(n: u32) -> String {
    let rows: Vec<String> =
        (0..n).collect::<Vec<_>>().chunks(64).map(|c| c.iter().map(u32::to_string).collect::<Vec<_>>().join(",")).collect();
    format!("={{{}}}", rows.join(";"))
}

pub fn parse_owned(text: &str) -> Option<Expr> {
    parser::parse(text, &mut Owned)
}

pub fn parse_packed(text: &str, b: &mut TreeBuilder<Expr>) -> Option<Tree<Expr>> {
    b.clear();
    let root = parser::parse(text, &mut Packed(b))?;
    b.finish(root).ok()
}

pub fn parse_arena(text: &str) -> Option<Arena> {
    let arena = Arena::new();
    parser::parse(text, &mut InArena(&arena))?;
    Some(arena)
}

/// One formula set in the three layouts. Unparsable formulas are dropped (and counted).
pub struct Set {
    pub texts: Vec<String>,
    pub owned: Vec<Arc<Expr>>,
    pub packed: Vec<Tree<Expr>>,
    pub arena: Vec<Arena>,
    pub skipped: usize,
}

impl Set {
    pub fn new(texts: Vec<String>) -> Set {
        let total = texts.len();
        let mut b = TreeBuilder::new();
        let (mut kept, mut owned, mut packed, mut arena) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        for t in texts {
            let Some(e) = parse_owned(&t) else { continue };
            let p = parse_packed(&t, &mut b).expect("the packed back end parses what the owned one does");
            let a = parse_arena(&t).expect("the arena back end parses what the owned one does");
            // The three layouts must describe the same tree.
            assert_eq!(p.unpack(), e, "{t}");
            assert_eq!(Tree::pack(&e), p, "{t}");
            owned.push(Arc::new(e));
            packed.push(p);
            arena.push(a);
            kept.push(t);
        }
        Set { skipped: total - kept.len(), texts: kept, owned, packed, arena }
    }

    pub fn len(&self) -> usize {
        self.texts.len()
    }

    pub fn nodes(&self) -> usize {
        self.owned.iter().map(|e| e.count()).sum()
    }
}
