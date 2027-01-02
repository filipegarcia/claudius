//! The main window closed while another window stays open (GF519, GF536): a
//! popped-out chat, a Git file window or the in-app browser.
//!
//! The browser's popup is the reference: it goes on by itself, with its own
//! notifications, and "Move to main window" makes it the main chat. Here the
//! alerts, the `claudius://` links, the updater and the pop-outs' way back
//! belong to [`Shell`], so its window is hidden instead of closed and keeps
//! them. Docking, an alert's click, a link, a second launch, Window → Main
//! Window, and the Dock's icon ([`dock`]) show it again. The app quits when its
//! last window on screen closes, as before.
//!
//! GPUI hides no single window: macOS orders it out, elsewhere it is
//! minimized.

use std::rc::Rc;

use gpui_kit::{AnyWindowHandle, App, Context, Entity, Global, WeakEntity, Window};

use crate::shell::Shell;
use crate::unsaved::{self, Leaving};

type Hide = Rc<dyn Fn(&mut Window, &mut App)>;

struct MainWindow {
    window: AnyWindowHandle,
    shell: WeakEntity<Shell>,
    hide: Hide,
    closed: bool,
}

impl Global for MainWindow {}

/// Keeps `shell`'s window as the main one: closed while another window is
/// open it is hidden with `hide` ([`hide`]), and `quit` runs once no window
/// is left on screen.
pub fn keep(
    shell: &Entity<Shell>,
    hide: impl Fn(&mut Window, &mut App) + 'static,
    quit: impl Fn(&mut App) + 'static,
    cx: &mut App,
) {
    let window = shell.read(cx).main_window;
    cx.set_global(MainWindow {
        window,
        shell: shell.downgrade(),
        hide: Rc::new(hide),
        closed: false,
    });
    let _ = window.update(cx, |_, window, cx| {
        window.on_window_should_close(cx, |_, cx| {
            !hide_for_others(cx) && !unsaved::ask(Leaving::CloseWindow, cx)
        });
        shell.update(cx, |_, cx| {
            // Shown some other way (the taskbar's button of a minimized one).
            cx.observe_window_activation(window, |_, window, cx| {
                if window.is_window_active() {
                    set_closed(false, cx);
                }
            })
            .detach();
        });
    });
    cx.on_window_closed(move |cx, _| {
        let main = cx
            .try_global::<MainWindow>()
            .filter(|m| m.closed)
            .map(|m| m.window);
        if cx.windows().iter().all(|w| Some(*w) == main) {
            // The hidden main window comes back with its question.
            if main.is_some() && unsaved::ask(Leaving::CloseWindow, cx) {
                return;
            }
            quit(cx);
        }
    })
    .detach();
}

/// Whether the user closed the main window and it wasn't shown since.
pub fn is_closed(cx: &App) -> bool {
    cx.try_global::<MainWindow>().is_some_and(|m| m.closed)
}

/// Close Window on the main window.
pub(crate) fn close(window: &mut Window, cx: &mut App) {
    let main = cx.try_global::<MainWindow>().map(|m| m.window);
    if main != Some(window.window_handle())
        || (!hide_for_others(cx) && !unsaved::ask(Leaving::CloseWindow, cx))
    {
        window.remove_window();
    }
}

/// The main window to the front, closed or not.
pub(crate) fn show(window: AnyWindowHandle, cx: &mut App) {
    set_closed(false, cx);
    let _ = window.update(cx, |_, window, _| window.activate_window());
}

/// [`show`] for the app's own handlers, outside the shell.
pub fn show_main(cx: &mut App) {
    if let Some(window) = cx.try_global::<MainWindow>().map(|m| m.window) {
        cx.activate(true);
        show(window, cx);
    }
}

/// A menu item or its keys with another window in front, which has no handler
/// for it (GF537): `f` runs in the main window, brought to the front. Under a
/// question there, it is only shown (GF201). Deferred: the window in front is
/// being updated.
pub(crate) fn run(
    f: impl FnOnce(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    cx: &mut App,
) {
    let Some(main) = cx.try_global::<MainWindow>() else {
        return;
    };
    let (window, shell) = (main.window, main.shell.clone());
    cx.defer(move |cx| {
        show(window, cx);
        let _ = window.update(cx, |_, window, cx| {
            let _ = shell.update(cx, |s, cx| {
                if !s.confirm_open(cx) {
                    f(s, window, cx);
                }
            });
        });
    });
}

/// Hides the main window, if another one is open. Deferred: the window is
/// being updated when it is closed.
fn hide_for_others(cx: &mut App) -> bool {
    let Some(main) = cx.try_global::<MainWindow>() else {
        return false;
    };
    let (window, hide) = (main.window, main.hide.clone());
    if cx.windows().iter().all(|w| *w == window) {
        return false;
    }
    set_closed(true, cx);
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| hide(window, cx));
    });
    true
}

fn set_closed(closed: bool, cx: &mut App) {
    if is_closed(cx) != closed {
        cx.global_mut::<MainWindow>().closed = closed;
        #[cfg(target_os = "macos")]
        dock::set_main_closed(closed);
        // Window → Main Window comes and goes.
        crate::menu_bar::refresh(cx);
    }
}

/// Takes `window` off the screen, out of full screen first: ordered out in
/// it, macOS keeps its empty space.
#[cfg(target_os = "macos")]
pub fn hide(window: &mut Window, cx: &mut App) {
    use std::time::Duration;

    use objc2::rc::Retained;
    use objc2_app_kit::NSView;
    use raw_window_handle::RawWindowHandle;

    let Ok(raw) = raw_window_handle::HasWindowHandle::window_handle(window) else {
        return;
    };
    let RawWindowHandle::AppKit(raw) = raw.as_raw() else {
        return;
    };
    // SAFETY: the pointer is the open window's own view.
    let Some(view) = (unsafe { Retained::<NSView>::retain(raw.ns_view.as_ptr().cast()) }) else {
        return;
    };
    let full_screen = window.is_fullscreen();
    if full_screen {
        window.toggle_fullscreen();
    }
    let handle = Window::window_handle(window);
    // A task: AppKit tells GPUI about the new key window from inside
    // `orderOut:`, which must not find the app borrowed.
    cx.spawn(async move |cx| {
        if full_screen {
            for _ in 0..30 {
                cx.background_executor()
                    .timer(Duration::from_millis(100))
                    .await;
                let still = cx.update(|cx| {
                    handle
                        .update(cx, |_, window, _| window.is_fullscreen())
                        .unwrap_or(false)
                });
                if !still {
                    break;
                }
            }
        }
        // Shown again meanwhile.
        if cx.update(|cx| is_closed(cx))
            && let Some(window) = view.window()
        {
            window.orderOut(None);
        }
    })
    .detach();
}

#[cfg(not(target_os = "macos"))]
pub fn hide(window: &mut Window, _: &mut App) {
    window.minimize_window();
}

/// The Dock's icon while another window is on screen (GF1123): GPUI tells of
/// a click on it only when no window is, so it is told that none is while the
/// main one is closed.
#[cfg(target_os = "macos")]
pub mod dock {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

    use objc2::runtime::{AnyClass, AnyObject, Bool, Imp, Sel};
    use objc2::sel;

    /// `applicationShouldHandleReopen:hasVisibleWindows:`.
    type Reopen =
        unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject, has_visible: Bool) -> Bool;

    static MAIN_CLOSED: AtomicBool = AtomicBool::new(false);
    static GPUI: OnceLock<Reopen> = OnceLock::new();

    pub fn set_main_closed(closed: bool) {
        MAIN_CLOSED.store(closed, Relaxed);
    }

    /// Puts [`reopen`] before GPUI's own answer, once.
    pub fn watch() {
        if let Some(delegate) = AnyClass::get(c"GPUIApplicationDelegate") {
            watch_class(delegate);
        }
    }

    pub fn watch_class(delegate: &AnyClass) {
        let selector = sel!(applicationShouldHandleReopen:hasVisibleWindows:);
        let Some(method) = delegate.instance_method(selector) else {
            return;
        };
        GPUI.get_or_init(|| {
            // SAFETY: the selector's own signature, on both sides.
            unsafe {
                let before = method.implementation();
                method.set_implementation(std::mem::transmute::<Reopen, Imp>(reopen));
                std::mem::transmute::<Imp, Reopen>(before)
            }
        });
    }

    unsafe extern "C-unwind" fn reopen(
        this: &AnyObject,
        selector: Sel,
        app: *mut AnyObject,
        has_visible: Bool,
    ) -> Bool {
        let has_visible = Bool::new(has_visible.as_bool() && !MAIN_CLOSED.load(Relaxed));
        match GPUI.get() {
            // SAFETY: the arguments AppKit called with.
            Some(gpui) => unsafe { gpui(this, selector, app, has_visible) },
            None => Bool::YES,
        }
    }
}
