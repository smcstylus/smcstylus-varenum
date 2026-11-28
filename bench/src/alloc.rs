// smcstylus-varenum – counting allocator of the benchmark binary.
//
// @author    Mihai Calin Simion <simion.mihai.calin@gmail.com> | https://smcstylus.com
// @copyright Copyright (c) 2026 Mihai Calin Simion
// @license   MIT OR Apache-2.0, see the LICENSE-MIT and LICENSE-APACHE files
// @link      https://github.com/smcstylus/smcstylus-varenum

//! Counting allocator of the benchmark binary: requested bytes, bytes after glibc's chunk rounding, and
//! the number of live allocations. This is the only `unsafe` in the repository.
//!
//! Counting is off by default, so the timed scenarios pay one relaxed load per allocation and nothing else.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed};

pub struct Counting;

static ON: AtomicBool = AtomicBool::new(false);
static BYTES: AtomicIsize = AtomicIsize::new(0);
static CHUNKS: AtomicIsize = AtomicIsize::new(0);
static COUNT: AtomicIsize = AtomicIsize::new(0);
static TOTAL: AtomicIsize = AtomicIsize::new(0);

/// glibc malloc: a request of `n` bytes takes a chunk of `max(32, (n + 8 + 15) & !15)` bytes.
pub fn chunk(n: usize) -> usize {
    ((n + 8 + 15) & !15).max(32)
}

#[inline]
fn record(size: usize, sign: isize) {
    if ON.load(Relaxed) {
        BYTES.fetch_add(sign * size as isize, Relaxed);
        CHUNKS.fetch_add(sign * chunk(size) as isize, Relaxed);
        COUNT.fetch_add(sign, Relaxed);
        if sign > 0 {
            TOTAL.fetch_add(1, Relaxed);
        }
    }
}

// SAFETY: every method forwards to `System` with the caller's arguments unchanged, so `System`'s own
// contract is the only one in play; the counters are plain atomics and never touch the memory.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        record(layout.size(), 1);
        // SAFETY: same layout as received; the caller upholds `GlobalAlloc::alloc`'s contract.
        unsafe { System.alloc(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        record(layout.size(), -1);
        // SAFETY: `ptr` was returned by `System.alloc`/`realloc` with this layout (forwarded unchanged).
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        record(layout.size(), -1);
        record(new_size, 1);
        // SAFETY: arguments forwarded unchanged; the caller upholds `GlobalAlloc::realloc`'s contract.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

/// A snapshot of the live heap.
#[derive(Clone, Copy, Debug, Default)]
pub struct Heap {
    /// Requested bytes.
    pub bytes: isize,
    /// Bytes after the glibc chunk rule.
    pub chunks: isize,
    /// Live allocations.
    pub count: isize,
    /// Allocations made (never decremented).
    pub total: isize,
}

pub fn now() -> Heap {
    Heap { bytes: BYTES.load(Relaxed), chunks: CHUNKS.load(Relaxed), count: COUNT.load(Relaxed), total: TOTAL.load(Relaxed) }
}

/// What `f` left on the heap (its result is kept alive while measuring) and how many allocations it made.
pub fn measure<R>(f: impl FnOnce() -> R) -> (R, Heap) {
    ON.store(true, Relaxed);
    let before = now();
    let r = f();
    let after = now();
    ON.store(false, Relaxed);
    let d = Heap {
        bytes: after.bytes - before.bytes,
        chunks: after.chunks - before.chunks,
        count: after.count - before.count,
        total: after.total - before.total,
    };
    (r, d)
}
