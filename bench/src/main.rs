// smcstylus-varenum – benchmark runner.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Benchmark of smcstylus-varenum on replicas of the storytold types.
//!
//! `bench <scenario>`: one scenario per process (see the README). `bench list` prints the names.
//! Tables use the columns `varenum | nativ` (and `anchorvec` for formulas), with a dot on the better value.

mod alloc;
mod data;
mod eval;
mod formulas;
mod pdf;
mod printer;
mod program;
mod replica;
mod small;
mod util;

#[global_allocator]
static GLOBAL: alloc::Counting = alloc::Counting;

const SCENARIOS: &[(&str, fn())] = &[
    ("sizes", formulas::sizes),
    ("hot", formulas::hot),
    ("mem", formulas::mem),
    ("build", formulas::build),
    ("eval", formulas::eval),
    ("walk", formulas::walk),
    ("rewrite", formulas::rewrite),
    ("shift", formulas::shift),
    ("print", formulas::print),
    ("eq", formulas::eq),
    ("clone", formulas::clone),
    ("pdf-hot", pdf::hot),
    ("pdf-mem", pdf::mem),
    ("pdf-build", pdf::build),
    ("pdf-scan", pdf::scan),
    ("pdf-get", pdf::get),
    ("pdf-range", pdf::range),
    ("pdf-clone", pdf::clone_eq),
    ("pdf-retain", pdf::retain),
    ("pdf-write", pdf::write),
    ("seg", small::seg),
    ("value", small::value),
];

fn main() {
    let arg = std::env::args().nth(1).unwrap_or_else(|| "list".into());
    if arg == "all" {
        for (name, run) in SCENARIOS {
            println!("\n## {name}");
            run();
        }
        return;
    }
    match SCENARIOS.iter().find(|(name, _)| *name == arg) {
        Some((_, run)) => run(),
        None => {
            println!("scenarios: all {}", SCENARIOS.iter().map(|s| s.0).collect::<Vec<_>>().join(" "));
            println!("env: VARENUM_REPS (default 7), VARENUM_ROWS (default 100000), VARENUM_FIXTURES,");
            println!("     VARENUM_PDF_OPS (directory with extra .ops files, e.g. your own PDF pages)");
        }
    }
}
