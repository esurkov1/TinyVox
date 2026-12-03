//! The process allocator: buffers of `BIG` bytes and more come straight from the kernel (mmap) and go back to it on
//! free (munmap); smaller ones go to the system malloc. A recognition pass allocates and frees buffers of hundreds of
//! KiB to tens of MiB; the macOS malloc keeps freed memory of that size in its regions (per CPU, so more with more
//! threads), and the app peaked at ~200 MB for a pass whose live data peaks at ~75-90 MB. Mapped directly, the peak is
//! ~100-110 MB; a fresh zeroed page on first touch makes a pass 2-4% slower (M2 Max, en-ru-uk, 4 threads).

use std::alloc::{GlobalAlloc, Layout, System};
use std::ptr;

pub struct Alloc;

/// From this size on, a buffer is mapped.
const BIG: usize = 128 << 10;
/// mmap returns page-aligned memory (16 KiB pages on Apple Silicon; 4 KiB is what every page size satisfies).
const ALIGN: usize = 4096;

fn mapped(l: Layout) -> bool {
    l.size() >= BIG && l.align() <= ALIGN
}

unsafe fn map(size: usize) -> *mut u8 {
    let p = unsafe { libc::mmap(ptr::null_mut(), size, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_PRIVATE | libc::MAP_ANON, -1, 0) };
    if p == libc::MAP_FAILED { ptr::null_mut() } else { p.cast() }
}

unsafe fn unmap(p: *mut u8, size: usize) {
    let r = unsafe { libc::munmap(p.cast(), size) };
    assert_eq!(r, 0, "munmap");
}

unsafe impl GlobalAlloc for Alloc {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        if mapped(l) { unsafe { map(l.size()) } } else { unsafe { System.alloc(l) } }
    }

    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        // fresh anonymous pages are zero
        if mapped(l) { unsafe { map(l.size()) } } else { unsafe { System.alloc_zeroed(l) } }
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        if mapped(l) { unsafe { unmap(p, l.size()) } } else { unsafe { System.dealloc(p, l) } }
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let new = unsafe { Layout::from_size_align_unchecked(size, l.align()) };
        if !mapped(l) && !mapped(new) {
            return unsafe { System.realloc(p, l, size) };
        }
        let q = unsafe { self.alloc(new) };
        if !q.is_null() {
            unsafe {
                ptr::copy_nonoverlapping(p, q, l.size().min(size));
                self.dealloc(p, l);
            }
        }
        q
    }
}
