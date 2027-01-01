//! macOS's secure keyboard entry while a masked field has the focus (GF132):
//! other apps don't get the keys then, as in a browser's password field. The
//! inputs say when (`gpui_kit::base::input::set_secure_entry`, always on and
//! off in turns); the system itself ends it with the process.

/// Installs it. Not in `init`: no test asks macOS for it.
pub fn install() {
    #[cfg(target_os = "macos")]
    gpui_kit::base::input::set_secure_entry(Some(Box::new(|on| {
        #[link(name = "Carbon", kind = "framework")]
        unsafe extern "C" {
            fn EnableSecureEventInput() -> i32;
            fn DisableSecureEventInput() -> i32;
        }
        // SAFETY: neither takes anything; both are for the main thread, where
        // GPUI's windows and so the inputs are.
        let status = unsafe {
            if on {
                EnableSecureEventInput()
            } else {
                DisableSecureEventInput()
            }
        };
        if status != 0 {
            eprintln!("claudius-app: secure keyboard entry {on}: status {status}");
        }
    })));
}
