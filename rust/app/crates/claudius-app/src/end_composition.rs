//! The app writes a field's text while the user composes in it with an input
//! method, such as a picture's token once it has loaded (GF754): macOS drops
//! its half of the composition, or the next key would put it in again. The
//! inputs say when (`gpui_kit::base::input::set_end_composition`).

/// Installs it. Not in `init`: no test asks macOS for it.
pub fn install() {
    #[cfg(target_os = "macos")]
    gpui_kit::base::input::set_end_composition(Some(std::rc::Rc::new(|| {
        let Some(main) = objc2::MainThreadMarker::new() else {
            return;
        };
        if let Some(input) = objc2_app_kit::NSTextInputContext::currentInputContext(main) {
            input.discardMarkedText();
        }
    })));
}
