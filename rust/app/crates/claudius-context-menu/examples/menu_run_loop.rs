//! What a loop started for a native menu holds up (GF867), without a menu or
//! a window: started with `run_outside_main_queue`, the main queue, where
//! GPUI's tasks and timers run, goes on during it; started from a main-queue
//! block it doesn't. Exits 1 when that isn't so. By hand:
//! `cargo run -p claudius-context-menu --example menu_run_loop`. macOS.

#[cfg(target_os = "macos")]
mod mac {
    use std::ffi::c_void;
    use std::ptr::null_mut;
    use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

    use gpui_kit::component::native_menu::run_outside_main_queue;

    type Work = extern "C" fn(*mut c_void);

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static _dispatch_main_q: c_void;
        static kCFRunLoopDefaultMode: *const c_void;
        fn dispatch_async_f(queue: *const c_void, context: *mut c_void, work: Work);
        fn CFRunLoopRunInMode(mode: *const c_void, seconds: f64, once: u8) -> i32;
    }

    static RAN: AtomicUsize = AtomicUsize::new(0);
    static DURING: AtomicUsize = AtomicUsize::new(usize::MAX);

    fn later(work: Work) {
        // SAFETY: the main queue is a static of libdispatch's; no context.
        unsafe { dispatch_async_f(&raw const _dispatch_main_q, null_mut(), work) }
    }

    fn run_loop(seconds: f64) {
        // SAFETY: a constant of CoreFoundation's.
        unsafe { CFRunLoopRunInMode(kCFRunLoopDefaultMode, seconds, 0) };
    }

    extern "C" fn count(_: *mut c_void) {
        RAN.fetch_add(1, SeqCst);
    }

    /// Stands for the menu's loop: the main-queue blocks that ran inside.
    extern "C" fn nested(_: *mut c_void) {
        RAN.store(0, SeqCst);
        for _ in 0..5 {
            later(count);
        }
        run_loop(0.2);
        DURING.store(RAN.load(SeqCst), SeqCst);
    }

    pub fn run() -> bool {
        run_outside_main_queue(|| nested(null_mut()));
        run_loop(1.);
        let outside = DURING.swap(usize::MAX, SeqCst);
        later(nested);
        run_loop(1.);
        let inside = DURING.load(SeqCst);
        println!("main-queue blocks during the loop: {outside} (from a task: {inside})");
        outside == 5 && inside == 0
    }
}

fn main() {
    #[cfg(target_os = "macos")]
    if !mac::run() {
        std::process::exit(1);
    }
}
