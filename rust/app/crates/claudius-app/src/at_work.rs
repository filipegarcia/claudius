//! What Claude is running when the app goes (GF854). Closing the last window
//! and Quit in the Dock ask first, with the question for unsaved text
//! (`unsaved.rs`). ⌘Q already takes two presses, and a logout, a shutdown or
//! a signal isn't held up: then the next start says which chats were cut off.
//! Electron says nothing in any of these.

use std::sync::Arc;

use gpui_kit::{App, Global};

use crate::shell::{Confirm, OnYes, Shell};

/// The chats the quit would cut off, by title. Empty with the engine in
/// another process, which goes on. Any thread.
pub type Chats = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

struct AtWork {
    chats: Chats,
    /// The user has said yes to the quit.
    answered: bool,
}

impl Global for AtWork {}

/// The store's key for the chats the last quit cut off.
pub const CUT_OFF_KEY: &str = "claudius.cutOffChats";

/// The most chats named.
const NAMED: usize = 5;

/// Where the app asks what is running: once, at launch.
pub fn watch(chats: Chats, cx: &mut App) {
    cx.set_global(AtWork {
        chats,
        answered: false,
    });
}

fn chats(cx: &App) -> Vec<String> {
    cx.try_global::<AtWork>()
        .map_or_else(Vec::new, |w| (w.chats)())
}

/// The user wants the quit, whatever runs.
pub(crate) fn answered(cx: &mut App) {
    if cx.has_global::<AtWork>() {
        cx.global_mut::<AtWork>().answered = true;
    }
}

/// `“A”`, or `3 chats: “A”, “B” and 1 more`.
fn named(chats: &[String]) -> String {
    let quoted = |title: &String| {
        let mut short: String = title.chars().take(60).collect();
        if short.len() < title.len() {
            short.push('\u{2026}');
        }
        format!("\u{201c}{short}\u{201d}")
    };
    if let [one] = chats {
        return quoted(one);
    }
    let names: Vec<String> = chats.iter().take(NAMED).map(quoted).collect();
    let more = match chats.len().saturating_sub(NAMED) {
        0 => String::new(),
        n => format!(" and {n} more"),
    };
    format!("{} chats: {}{more}", chats.len(), names.join(", "))
}

/// The question before a quit, `None` while nothing runs.
pub(crate) fn question(cx: &App) -> Option<String> {
    let chats = chats(cx);
    (!chats.is_empty()).then(|| {
        format!(
            "Claude is still at work in {}. Quitting stops it. Quit anyway?",
            named(&chats)
        )
    })
}

/// What the next start says.
fn told(chats: &[String]) -> String {
    format!(
        "Claudius closed while Claude was at work in {}. What was running has stopped. Send a message to go on.",
        named(chats)
    )
}

/// The app quits: what it cuts off without a yes is kept for the next start.
pub(crate) fn note(cx: &mut App) {
    if cx.try_global::<AtWork>().is_none_or(|w| w.answered) {
        return;
    }
    let chats = chats(cx);
    if chats.is_empty() {
        return;
    }
    let text = serde_json::json!(chats).to_string();
    if let Some(shell) = crate::unsaved::shells(cx).into_iter().next() {
        shell.update(cx, |s, _| s.store.set(CUT_OFF_KEY, &text));
    }
}

impl Shell {
    /// Says once what the last quit cut off.
    pub fn tell_cut_off(&mut self, cx: &mut gpui_kit::Context<Self>) {
        let Some(kept) = self.store.get(CUT_OFF_KEY).map(str::to_owned) else {
            return;
        };
        if self.confirm.is_some() {
            return;
        }
        self.store.remove(CUT_OFF_KEY);
        let chats: Vec<String> = serde_json::from_str(&kept).unwrap_or_default();
        if chats.is_empty() {
            return;
        }
        self.confirm = Some(Confirm {
            message: told(&chats),
            yes: OnYes::About,
        });
        cx.notify();
    }
}

/// Quit in the Dock's menu, or from a script (macOS).
#[cfg(target_os = "macos")]
pub mod dock_quit {
    use std::sync::{Arc, Mutex, OnceLock, PoisonError};

    use futures::channel::mpsc;
    use gpui_kit::App;
    use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
    use objc2::{class, ffi, msg_send, sel};

    use super::AtWork;
    use crate::unsaved::{self, Leaving};

    const fn code(c: &[u8; 4]) -> u32 {
        u32::from_be_bytes(*c)
    }

    /// `NSTerminateCancel`, `NSTerminateNow`.
    const CANCEL: usize = 0;
    const NOW: usize = 1;

    /// The Apple event the app is told to quit by: its class and id, and
    /// whether it gives a reason (`kAEQuitReason`), as logout, restart and
    /// shutdown do.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub struct Told {
        pub class: u32,
        pub id: u32,
        pub reason: bool,
    }

    impl Told {
        pub const QUIT: Told = Told {
            class: code(b"aevt"),
            id: code(b"quit"),
            reason: false,
        };
    }

    /// Whether the quit waits for an answer: only the user's own, and only
    /// while something runs. The app's own quits come without an event.
    pub fn waits(told: Option<Told>, at_work: bool) -> bool {
        told == Some(Told::QUIT) && at_work
    }

    fn told() -> Option<Told> {
        // SAFETY: Foundation's own signatures; the event is null outside one.
        unsafe {
            let manager: *mut AnyObject =
                msg_send![class!(NSAppleEventManager), sharedAppleEventManager];
            let event: *mut AnyObject = msg_send![manager, currentAppleEvent];
            if event.is_null() {
                return None;
            }
            let why = code(b"why?");
            let attribute: *mut AnyObject = msg_send![event, attributeDescriptorForKeyword: why];
            let param: *mut AnyObject = msg_send![event, paramDescriptorForKeyword: why];
            Some(Told {
                class: msg_send![event, eventClass],
                id: msg_send![event, eventID],
                reason: !attribute.is_null() || !param.is_null(),
            })
        }
    }

    type Busy = Arc<dyn Fn() -> bool + Send + Sync>;

    static BUSY: Mutex<Option<Busy>> = Mutex::new(None);
    static ASK: OnceLock<mpsc::UnboundedSender<()>> = OnceLock::new();

    /// Adds the delegate's `applicationShouldTerminate:`, which GPUI's has
    /// not. Before the app runs.
    pub fn watch() {
        if let Some(delegate) = AnyClass::get(c"GPUIApplicationDelegate") {
            watch_class(delegate);
        }
    }

    pub fn watch_class(delegate: &AnyClass) -> bool {
        type Terminate = unsafe extern "C-unwind" fn(&AnyObject, Sel, *mut AnyObject) -> usize;
        // SAFETY: the selector's signature: an `NSUInteger` for an object.
        unsafe {
            ffi::class_addMethod(
                std::ptr::from_ref(delegate).cast_mut(),
                sel!(applicationShouldTerminate:),
                std::mem::transmute::<Terminate, Imp>(should_terminate),
                c"Q@:@".as_ptr(),
            )
            .as_bool()
        }
    }

    unsafe extern "C-unwind" fn should_terminate(
        _: &AnyObject,
        _: Sel,
        _: *mut AnyObject,
    ) -> usize {
        let busy = BUSY.lock().unwrap_or_else(PoisonError::into_inner).clone();
        // Cancelled only when somebody asks.
        let asks = waits(told(), busy.is_some_and(|b| b()))
            && ASK.get().is_some_and(|ask| ask.unbounded_send(()).is_ok());
        if asks { CANCEL } else { NOW }
    }

    /// The question, each time the Dock's Quit waits for one. After
    /// [`super::watch`].
    pub fn listen(cx: &mut App) {
        use futures::StreamExt as _;
        let Some(chats) = cx.try_global::<AtWork>().map(|w| w.chats.clone()) else {
            return;
        };
        let (ask, mut asked) = mpsc::unbounded();
        if ASK.set(ask).is_err() {
            return;
        }
        *BUSY.lock().unwrap_or_else(PoisonError::into_inner) =
            Some(Arc::new(move || !chats().is_empty()));
        cx.spawn(async move |cx| {
            while asked.next().await.is_some() {
                cx.update(|cx| {
                    cx.activate(true);
                    // What ran may have ended meanwhile.
                    if !unsaved::ask(Leaving::Quit, cx) {
                        crate::menu_bar::quit(cx);
                    }
                });
            }
        })
        .detach();
    }
}
