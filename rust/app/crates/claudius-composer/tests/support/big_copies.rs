//! Counts a thread's big allocations: what a copy of a long text or of a
//! picture's data costs. A test binary that includes this allocates through
//! [`Counting`].

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

thread_local! {
    /// From how many bytes on, and how many there were.
    static WATCH: Cell<(usize, usize)> = const { Cell::new((usize::MAX, 0)) };
}

struct Counting;

#[global_allocator]
static COUNTING: Counting = Counting;

fn note(size: usize) {
    let _ = WATCH.try_with(|w| {
        let (from, seen) = w.get();
        if size >= from {
            w.set((from, seen + 1));
        }
    });
}

// SAFETY: `System`'s own, and `note` allocates nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        note(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        note(size);
        unsafe { System.realloc(ptr, layout, size) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) }
    }
}

/// How many allocations of at least `bytes` this thread made in `f`.
pub fn of_at_least(bytes: usize, f: impl FnOnce()) -> usize {
    WATCH.set((bytes, 0));
    f();
    WATCH.replace((usize::MAX, 0)).1
}
