//! Global allocator wrapper that counts allocation traffic.
//!
//! The counters use relaxed atomics, so the wrapper is cheap enough to remain
//! enabled in release builds. [`snapshot`] and [`reset`] allow measuring a
//! scope and tracking down code paths with an excessive number or volume of
//! allocations (for example during UI repaints). Setting `BLAZE_ALLOC_STATS=1`
//! prints a final summary when the launcher exits.

#![allow(dead_code)] // Profiling helpers are intentionally available in every build.

use std::alloc::{GlobalAlloc, Layout, System};
use std::fmt::Write as _;
use std::sync::atomic::{AtomicU64, Ordering};

/// Wraps the system allocator and records allocation statistics.
pub struct TrackingAllocator;

static ALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static ALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
static DEALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static DEALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
static REALLOC_COUNT: AtomicU64 = AtomicU64::new(0);
static REALLOC_BYTES: AtomicU64 = AtomicU64::new(0);
static LARGEST_ALLOCATION: AtomicU64 = AtomicU64::new(0);

/// Point-in-time view of the allocation counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AllocSnapshot {
    pub allocations: u64,
    pub allocated_bytes: u64,
    pub deallocations: u64,
    pub deallocated_bytes: u64,
    pub reallocations: u64,
    pub reallocated_bytes: u64,
    /// Largest single allocation or reallocation observed so far.
    pub largest_allocation: u64,
}

impl AllocSnapshot {
    /// Bytes still owned by the process according to the counters.
    pub fn live_bytes(self) -> u64 {
        self.allocated_bytes.saturating_sub(self.deallocated_bytes)
    }

    /// Number of live allocation calls according to the counters.
    pub fn live_allocations(self) -> u64 {
        self.allocations.saturating_sub(self.deallocations)
    }

    /// Allocation traffic between an earlier snapshot and this one.
    pub fn since(self, earlier: Self) -> Self {
        Self {
            allocations: self.allocations.saturating_sub(earlier.allocations),
            allocated_bytes: self.allocated_bytes.saturating_sub(earlier.allocated_bytes),
            deallocations: self.deallocations.saturating_sub(earlier.deallocations),
            deallocated_bytes: self
                .deallocated_bytes
                .saturating_sub(earlier.deallocated_bytes),
            reallocations: self.reallocations.saturating_sub(earlier.reallocations),
            reallocated_bytes: self
                .reallocated_bytes
                .saturating_sub(earlier.reallocated_bytes),
            largest_allocation: if self.largest_allocation > earlier.largest_allocation {
                self.largest_allocation
            } else {
                0
            },
        }
    }
}

/// Reads the current allocation counters.
pub fn snapshot() -> AllocSnapshot {
    AllocSnapshot {
        allocations: ALLOC_COUNT.load(Ordering::Relaxed),
        allocated_bytes: ALLOC_BYTES.load(Ordering::Relaxed),
        deallocations: DEALLOC_COUNT.load(Ordering::Relaxed),
        deallocated_bytes: DEALLOC_BYTES.load(Ordering::Relaxed),
        reallocations: REALLOC_COUNT.load(Ordering::Relaxed),
        reallocated_bytes: REALLOC_BYTES.load(Ordering::Relaxed),
        largest_allocation: LARGEST_ALLOCATION.load(Ordering::Relaxed),
    }
}

/// Resets all counters to zero.
pub fn reset() {
    ALLOC_COUNT.store(0, Ordering::Relaxed);
    ALLOC_BYTES.store(0, Ordering::Relaxed);
    DEALLOC_COUNT.store(0, Ordering::Relaxed);
    DEALLOC_BYTES.store(0, Ordering::Relaxed);
    REALLOC_COUNT.store(0, Ordering::Relaxed);
    REALLOC_BYTES.store(0, Ordering::Relaxed);
    LARGEST_ALLOCATION.store(0, Ordering::Relaxed);
}

/// Measures allocation traffic for a scope. Use [`AllocScope::finish`] to get
/// the delta for the enclosed work.
pub struct AllocScope {
    start: AllocSnapshot,
}

impl AllocScope {
    pub fn start() -> Self {
        Self { start: snapshot() }
    }

    pub fn finish(self) -> AllocSnapshot {
        snapshot().since(self.start)
    }
}

/// Formats the counters as a single human-readable line.
pub fn report() -> String {
    let stats = snapshot();
    let mut out = String::with_capacity(192);
    let _ = write!(
        out,
        "allocs={} ({} B), frees={} ({} B), reallocs={} ({} B), live={} ({} B), largest={} B",
        stats.allocations,
        stats.allocated_bytes,
        stats.deallocations,
        stats.deallocated_bytes,
        stats.reallocations,
        stats.reallocated_bytes,
        stats.live_allocations(),
        stats.live_bytes(),
        stats.largest_allocation,
    );
    out
}

unsafe impl GlobalAlloc for TrackingAllocator {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc(layout) };
        if !ptr.is_null() {
            record_alloc(layout.size() as u64);
        }
        ptr
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        let ptr = unsafe { System.alloc_zeroed(layout) };
        if !ptr.is_null() {
            record_alloc(layout.size() as u64);
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        DEALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
        DEALLOC_BYTES.fetch_add(layout.size() as u64, Ordering::Relaxed);
        unsafe { System.dealloc(ptr, layout) };
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
        if !new_ptr.is_null() {
            let size = new_size as u64;
            REALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
            REALLOC_BYTES.fetch_add(size, Ordering::Relaxed);
            LARGEST_ALLOCATION.fetch_max(size, Ordering::Relaxed);
        }
        new_ptr
    }
}

fn record_alloc(size: u64) {
    ALLOC_COUNT.fetch_add(1, Ordering::Relaxed);
    ALLOC_BYTES.fetch_add(size, Ordering::Relaxed);
    LARGEST_ALLOCATION.fetch_max(size, Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scopes_measure_positive_allocation_traffic() {
        let before = snapshot();
        let scope = AllocScope::start();
        let data = vec![0_u8; 4096];
        std::hint::black_box(&data);
        drop(data);
        let delta = scope.finish();
        assert!(delta.allocations > 0 || delta.reallocations > 0);
        assert!(delta.allocated_bytes >= 4096);
        assert!(snapshot().allocations >= before.allocations);
    }

    #[test]
    fn snapshots_expose_live_totals() {
        let stats = AllocSnapshot {
            allocations: 10,
            allocated_bytes: 1000,
            deallocations: 8,
            deallocated_bytes: 400,
            ..Default::default()
        };
        assert_eq!(stats.live_allocations(), 2);
        assert_eq!(stats.live_bytes(), 600);
    }
}
