#![expect(
    unsafe_code,
    reason = "Allocation-failure tests must implement GlobalAlloc and delegate to System."
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;
use std::ptr;
use std::thread_local;

thread_local! {
    pub(super) static ALLOCATIONS: Cell<Option<usize>> = const { Cell::new(None) };
    pub(super) static FAIL_AFTER: Cell<Option<usize>> = const { Cell::new(None) };
}

#[derive(Debug)]
struct Tracking;

fn allocated() -> bool {
    let _ = ALLOCATIONS.try_with(|count| {
        if let Some(n) = count.get() {
            count.set(Some(n + 1));
        }
    });
    FAIL_AFTER
        .try_with(|count| match count.get() {
            Some(0) => {
                count.set(None);
                true
            }
            Some(n) => {
                count.set(Some(n - 1));
                false
            }
            None => false,
        })
        .unwrap_or(false)
}

// SAFETY: Successful operations delegate unchanged to System. Failure returns null.
unsafe impl GlobalAlloc for Tracking {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        if allocated() {
            return ptr::null_mut();
        }
        // SAFETY: The caller provides the allocator contract's valid layout.
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        if allocated() {
            return ptr::null_mut();
        }
        // SAFETY: The caller provides the allocator contract's valid layout.
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: The caller provides the original pointer and allocation layout.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        if allocated() {
            return ptr::null_mut();
        }
        // SAFETY: The caller provides a live pointer, its layout, and a valid size.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static ALLOCATOR: Tracking = Tracking;
