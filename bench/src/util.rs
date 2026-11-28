// smcstylus-varenum – timing loops and result table of the benchmark.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Timing loops and the result table (columns `varenum | nativ`, a green dot on the better value).

use std::hint::black_box;
use std::time::Instant;

/// Repetitions inside one process (the method of `docs/benchmarks/`: 7, minimum and median reported).
pub fn reps() -> usize {
    std::env::var("VARENUM_REPS").ok().and_then(|v| v.parse().ok()).unwrap_or(7)
}

/// Minimum and median wall time of `f`, in nanoseconds.
pub fn time<R>(mut f: impl FnMut() -> R) -> (f64, f64) {
    let mut samples: Vec<f64> = (0..reps())
        .map(|_| {
            let t = Instant::now();
            let r = black_box(f());
            let ns = t.elapsed().as_nanos() as f64;
            // The result is dropped outside the clock.
            drop(r);
            ns
        })
        .collect();
    samples.sort_by(|a, b| a.total_cmp(b));
    (samples[0], samples[samples.len() / 2])
}

/// Rotate the first implementation on each repetition so a warm CPU or a quiet interval benefits each in turn.
pub fn interleaved<const N: usize, R>(mut run: impl FnMut(usize) -> R) -> [(f64, f64); N] {
    let repeats = reps().max(1);
    let mut samples: [Vec<f64>; N] = std::array::from_fn(|_| Vec::with_capacity(repeats));
    for round in 0..repeats {
        for offset in 0..N {
            let case = (round + offset) % N;
            let start = Instant::now();
            let result = black_box(run(case));
            samples[case].push(start.elapsed().as_nanos() as f64);
            drop(result);
        }
    }
    samples.map(|mut times| {
        times.sort_by(f64::total_cmp);
        (times[0], times[repeats / 2])
    })
}

/// Like [`time`], but `setup` runs outside the clock before every repetition.
pub fn time_with<S, R>(mut setup: impl FnMut() -> S, mut f: impl FnMut(S) -> R) -> (f64, f64) {
    let mut samples: Vec<f64> = (0..reps())
        .map(|_| {
            let s = setup();
            let t = Instant::now();
            let r = f(s);
            let ns = t.elapsed().as_nanos() as f64;
            black_box(r);
            ns
        })
        .collect();
    samples.sort_by(|a, b| a.total_cmp(b));
    (samples[0], samples[samples.len() / 2])
}

pub fn ms(ns: f64) -> String {
    if ns >= 1e6 {
        format!("{:.2} ms", ns / 1e6)
    } else if ns >= 1e3 {
        format!("{:.1} us", ns / 1e3)
    } else {
        format!("{ns:.0} ns")
    }
}

type TableCell = Option<(f64, String)>;

/// One table: a title and rows of cells; lower is better in every row.
pub struct Table {
    title: String,
    cols: Vec<&'static str>,
    rows: Vec<(String, Vec<TableCell>)>,
}

impl Table {
    pub fn new(title: impl Into<String>, cols: &[&'static str]) -> Self {
        Table { title: title.into(), cols: cols.to_vec(), rows: Vec::new() }
    }

    /// A row of timings: each cell is `(min, median)` in nanoseconds; the minimum decides the dot.
    pub fn times(&mut self, label: impl Into<String>, cells: &[Option<(f64, f64)>]) {
        let cells = cells.iter().map(|c| c.map(|(min, med)| (min, format!("{} (med {})", ms(min), ms(med))))).collect();
        self.rows.push((label.into(), cells));
    }

    /// A row of plain numbers with a unit.
    pub fn values(&mut self, label: impl Into<String>, unit: &str, cells: &[Option<f64>]) {
        let cells = cells.iter().map(|c| c.map(|v| (v, format!("{v:.1} {unit}")))).collect();
        self.rows.push((label.into(), cells));
    }

    pub fn print(&self) {
        println!("\n| {} | {} |", self.title, self.cols.join(" | "));
        println!("|---|{}", "---|".repeat(self.cols.len()));
        for (label, cells) in &self.rows {
            let best = cells.iter().flatten().map(|c| c.0).fold(f64::INFINITY, f64::min);
            let text: Vec<String> = cells
                .iter()
                .map(|c| match c {
                    Some((v, s)) if *v <= best => format!("🟢 {s}"),
                    Some((_, s)) => s.clone(),
                    None => "–".to_string(),
                })
                .collect();
            // The ratio of the first two columns (varenum / nativ), the number the gates are written in.
            let ratio = match (cells.first(), cells.get(1)) {
                (Some(Some(a)), Some(Some(b))) if a.0 > 0.0 && b.0 > 0.0 => {
                    if a.0 <= b.0 { format!(" ({:.2}x better)", b.0 / a.0) } else { format!(" ({:.2}x worse)", a.0 / b.0) }
                }
                _ => String::new(),
            };
            println!("| {label}{ratio} | {} |", text.join(" | "));
        }
    }
}
