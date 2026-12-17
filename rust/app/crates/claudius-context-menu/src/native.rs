//! The menu on screen: `Menu.buildFromTemplate(template).popup({ window })`
//! (`context-menu.ts:342-343`) as gpui-kit's [`NativeMenu`], an `NSMenu`
//! on macOS, as Electron's was. Each item carries a GPUI action that the
//! menu dispatches through [`Window::dispatch_action`] when picked, the
//! way the menu bar and the key bindings do; [`init`] registers what the
//! actions do.

use gpui_kit::base::TextSelection;
use gpui_kit::component::input;
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::{
    Action, App, ClickEvent, ClipboardItem, Global, MouseButton, Pixels, Point, SharedString,
    Window,
};

use crate::rules::{Command, Entry, Host, Target, build};

/// "Open Link in Browser" and the web searches: the link opener.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = context_menu, no_json)]
pub struct OpenLink {
    pub url: String,
}

/// "Copy Link Address", "Copy as Quoted Markdown", and Copy over read-only
/// text: the text, as captured when the menu opened, to the clipboard.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = context_menu, no_json)]
pub struct CopyText {
    pub text: String,
}

/// A spelling suggestion (`wc.replaceMisspelling`). No handler until the
/// spell checker lands (U18c1); the rules never offer it before then.
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = context_menu, no_json)]
pub struct ReplaceMisspelling {
    pub word: String,
}

/// "Add to Dictionary" (`session.addWordToSpellCheckerDictionary`). As
/// [`ReplaceMisspelling`].
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = context_menu, no_json)]
pub struct AddToDictionary {
    pub word: String,
}

/// "Start New Chat With …" and the quick actions (`chat:new-with-text`).
/// The host that handles it says so with [`Host::chat`].
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = context_menu, no_json)]
pub struct StartNewChatWithText {
    pub text: String,
}

/// "Append Selection to Current Chat" (`chat:append-to-composer`). As
/// [`StartNewChatWithText`].
#[derive(Clone, Debug, PartialEq, Action)]
#[action(namespace = context_menu, no_json)]
pub struct AppendToComposer {
    pub text: String,
}

gpui_kit::actions!(
    context_menu,
    [
        /// The disabled "No spelling suggestions" row's (never dispatched).
        Note
    ]
);

/// The last menu shown, for the view tests: the OS menu itself can't be
/// read back (and isn't drawn in a headless window).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shown {
    pub entries: Vec<Entry>,
    pub position: Point<Pixels>,
}

#[derive(Default)]
struct LastShown(Option<Shown>);

impl Global for LastShown {}

/// What the host handles beyond the clipboard and the opener.
#[derive(Default)]
struct HostCaps(Host);

impl Global for HostCaps {}

/// Registers the handlers of the actions above, and binds Shift-F10
/// ([`crate::keys::bind`]). Call once at startup.
pub fn init(cx: &mut App) {
    crate::keys::bind(cx);
    cx.set_global(LastShown::default());
    cx.set_global(HostCaps::default());
    cx.on_action(|a: &OpenLink, cx| open_link(&a.url, cx));
    cx.on_action(|a: &CopyText, cx| {
        cx.write_to_clipboard(ClipboardItem::new_string(a.text.clone()));
    });
}

/// Says what the host handles (see [`Host`]).
pub fn set_host(host: Host, cx: &mut App) {
    cx.set_global(HostCaps(host));
}

/// What the host handles (the default: the clipboard and the opener only).
pub fn host(cx: &App) -> Host {
    cx.try_global::<HostCaps>().map(|h| h.0).unwrap_or_default()
}

/// The menu last shown (and where), if any.
pub fn last_shown(cx: &App) -> Option<Shown> {
    cx.try_global::<LastShown>().and_then(|l| l.0.clone())
}

/// The opener a left click on a link uses (gpui-kit's `TextView` default:
/// `cx.open_url`, the OS's URL handler, no shell), so "Open Link" opens
/// exactly what the click would.
pub fn open_link(url: &str, cx: &mut App) {
    cx.open_url(url);
}

/// The action an item dispatches.
pub fn action(command: &Command) -> Box<dyn Action> {
    match command {
        Command::ReplaceMisspelling(word) => Box::new(ReplaceMisspelling { word: word.clone() }),
        Command::AddToDictionary(word) => Box::new(AddToDictionary { word: word.clone() }),
        Command::OpenExternal(url) => Box::new(OpenLink { url: url.clone() }),
        Command::CopyText(text) | Command::CopySelection(text) => {
            Box::new(CopyText { text: text.clone() })
        }
        // The text field's own actions, as its key bindings and the Edit
        // menu dispatch them.
        Command::Cut => Box::new(input::Cut),
        Command::Copy => Box::new(input::Copy),
        Command::Paste => Box::new(input::Paste),
        // Over read-only text too: a selectable `TextView` binds ⌘A to it
        // and selects all of its text.
        Command::SelectAll | Command::SelectAllText => Box::new(input::SelectAll),
        Command::StartNewChatWithText(text) => {
            Box::new(StartNewChatWithText { text: text.clone() })
        }
        Command::AppendToComposer(text) => Box::new(AppendToComposer { text: text.clone() }),
    }
}

fn native(entries: &[Entry]) -> NativeMenu {
    entries.iter().fold(NativeMenu::new(), |menu, e| match e {
        Entry::Separator => menu.separator(),
        Entry::Item {
            label,
            enabled,
            command,
        } => match command {
            Some(c) => menu.menu_with_disabled(label.clone(), !enabled, action(c)),
            // The "No spelling suggestions" note: a disabled item whose
            // action is never dispatched.
            None => menu.menu_with_disabled(label.clone(), true, Box::new(Note)),
        },
        Entry::Submenu { label, items } => menu.submenu(label.clone(), native(items)),
    })
}

/// Builds the menu for `target` and pops it up at `position` (window
/// coordinates); whether it showed one (`template.length === 0` shows
/// nothing).
pub fn show(target: &Target, position: Point<Pixels>, window: &mut Window, cx: &mut App) -> bool {
    let entries = build(target, host(cx));
    if entries.is_empty() {
        return false;
    }
    let menu = native(&entries);
    cx.set_global(LastShown(Some(Shown { entries, position })));
    menu.show(position, window, cx);
    true
}

/// A `TextView`'s `on_link_click`: a right click opens the link menu; any
/// other click does what gpui-kit's default does without a handler (the
/// left and middle buttons, a key, a tap that isn't a long press open the
/// link).
pub fn on_link_click(url: &SharedString, event: &ClickEvent, window: &mut Window, cx: &mut App) {
    match event {
        ClickEvent::Mouse(click) if click.up.button == MouseButton::Right => {
            show(
                &Target::link(url.to_string()),
                click.up.position,
                window,
                cx,
            );
        }
        ClickEvent::Mouse(click) => {
            if matches!(click.up.button, MouseButton::Left | MouseButton::Middle) {
                open_link(url, cx);
            }
        }
        ClickEvent::Keyboard(_) => open_link(url, cx),
        ClickEvent::Touch(touch) => {
            if !touch.long_press {
                open_link(url, cx);
            }
        }
    }
}

/// A right press over read-only selectable text: the selection menu when
/// the window has a selection (`selectionText.trim()` non-empty; `build`
/// offers nothing for a blank one); whether it showed one.
pub fn show_selection_menu(position: Point<Pixels>, window: &mut Window, cx: &mut App) -> bool {
    let text = TextSelection::selected_text(window, cx);
    show(&Target::selection(text), position, window, cx)
}

/// Shift-F10 / VO-Shift-M inside a text field: when the focused element is
/// a gpui-kit `Input` (`"Input"` on the key-context stack), opens the
/// editable Cut / Copy / Paste / Select All menu; otherwise does nothing.
/// Returns whether a menu was shown.
pub fn show_input_menu(position: Point<Pixels>, window: &mut Window, cx: &mut App) -> bool {
    if !window.context_stack().iter().any(|c| c.contains("Input")) {
        return false;
    }
    show(
        &Target {
            is_editable: true,
            ..Target::default()
        },
        position,
        window,
        cx,
    )
}
