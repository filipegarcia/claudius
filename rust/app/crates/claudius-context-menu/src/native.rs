//! The menu on screen: `Menu.buildFromTemplate(template).popup({ window })`
//! (`context-menu.ts:342-343`) as gpui-kit's [`NativeMenu`], an `NSMenu`
//! on macOS, as Electron's was. Each item carries a GPUI action that the
//! menu dispatches through [`Window::dispatch_action`] when picked, the
//! way the menu bar and the key bindings do; [`init`] registers what the
//! actions do.

use std::rc::Rc;

use gpui_kit::base::TextSelection;
use gpui_kit::base::input::{
    InputBaseState, InputContextMenuCapabilities, InputModeKind, spell_checker,
};
use gpui_kit::component::WindowExt as _;
use gpui_kit::component::input::{self, AnyInputState};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::{
    Action, App, ClickEvent, ClipboardItem, Entity, Global, MouseButton, Pixels, Point,
    SharedString, Window,
};

use crate::rules::{Command, EditFlags, Entry, Host, Target, build};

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

/// A spelling suggestion (`wc.replaceMisspelling`) and "Add to Dictionary"
/// (`session.addWordToSpellCheckerDictionary`): the field's own actions
/// (gpui-base's, U18c1b), which the focused input handles: it replaces the
/// marked word under its selection, or has the spelling service learn the
/// word.
pub use gpui_kit::base::input::{AddToDictionary, ReplaceMisspelling};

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

/// What the app routes a clicked link's URL with (U18e): see
/// [`set_click_opener`].
pub type ClickRouter = Rc<dyn Fn(&str, &mut App)>;

/// Where a click on a link goes, when the app routes it.
#[derive(Default)]
struct ClickOpener(Option<ClickRouter>);

impl Global for ClickOpener {}

/// Registers the handlers of the actions above, binds Shift-F10
/// ([`crate::keys::bind`]) and makes [`field_menu`] every text field's
/// menu. Call once at startup.
pub fn init(cx: &mut App) {
    crate::keys::bind(cx);
    cx.set_global(LastShown::default());
    cx.set_global(HostCaps::default());
    input::set_input_menu(Some(Rc::new(field_menu)), cx);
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

/// "Open Link in Browser"'s opener, and a click's without
/// [`set_click_opener`]: the OS's URL handler, no shell, and only for an
/// `http`, `https` or `mailto` link ([`crate::links::open_external`],
/// U18c4); any other scheme is refused.
pub fn open_link(url: &str, cx: &mut App) {
    crate::links::open_external(url, cx);
}

/// Routes a click on a link through `router` (or, with `None`, through
/// [`open_link`] again). The app installs its link-target routing (U18e:
/// `link_target::open`, the TS's `setWindowOpenHandler`, which honours
/// Settings → Link target and opens the in-app browser), so a click goes
/// where the preference says while "Open Link in Browser" keeps going to
/// the OS, as `context-menu.ts`'s `openExternal`.
pub fn set_click_opener(router: Option<ClickRouter>, cx: &mut App) {
    cx.set_global(ClickOpener(router));
}

/// What a click on a link does: the installed router's, else [`open_link`].
pub fn click_link(url: &str, cx: &mut App) {
    match cx.try_global::<ClickOpener>().and_then(|o| o.0.clone()) {
        Some(router) => router(url, cx),
        None => open_link(url, cx),
    }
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
                click_link(url, cx);
            }
        }
        ClickEvent::Keyboard(_) => click_link(url, cx),
        ClickEvent::Touch(touch) => {
            if !touch.long_press {
                click_link(url, cx);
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
/// field's menu ([`field_target`]: the keyboard changes no selection but
/// the marked word's, as Blink's); otherwise does nothing. Returns whether
/// a menu was shown.
pub fn show_input_menu(position: Point<Pixels>, window: &mut Window, cx: &mut App) -> bool {
    if !window.context_stack().iter().any(|c| c.contains("Input")) {
        return false;
    }
    let target = match window.focused_input(cx) {
        Some(input) => field_target(&input, cx),
        None => Target {
            is_editable: true,
            ..Target::default()
        },
    };
    show(&target, position, window, cx)
}

/// What a menu over a text field shows for, as Electron's
/// `ContextMenuParams` over an editable element (U18c1b, U18c3), read after
/// Blink's `SelectMisspellingAsync` (a selection inside a marked word
/// selects that word): the selection (none in a masked field), the marked
/// word with the spelling service's corrections, and Blink's edit flags
/// (`context_menu_controller.cc`, `editor.cc`): Cut and Copy over a
/// selection that isn't masked, Paste while the text can change, Select
/// All while the field has text. A field the user can't edit is no
/// editable target: Copy and Select All over its selection only.
pub fn field_target(input: &AnyInputState, cx: &mut App) -> Target {
    fn read<M: InputModeKind>(
        state: &Entity<InputBaseState<M>>,
        cx: &mut App,
    ) -> (String, String, bool, InputContextMenuCapabilities) {
        state.update(cx, |s, cx| {
            let word = s.select_misspelling(cx).unwrap_or_default();
            let selection = s.selected_value().to_string();
            (
                selection,
                word,
                s.text().len() > 0,
                s.context_menu_capabilities(),
            )
        })
    }
    let (selection, word, has_text, caps) = match input {
        AnyInputState::Input(s) => read(s, cx),
        AnyInputState::Textarea(s) => read(s, cx),
        AnyInputState::Editor(s) => read(s, cx),
        AnyInputState::Otp(_) => return Target::default(),
    };
    let editable = caps.is_editable();
    let suggestions = match spell_checker(cx) {
        Some(checker) if !word.is_empty() => checker.suggestions(&word),
        _ => Vec::new(),
    };
    Target {
        selection_text: if caps.is_masked() {
            String::new()
        } else {
            selection
        },
        is_editable: editable,
        edit_flags: Some(EditFlags {
            can_cut: editable && caps.is_copyable(),
            can_copy: caps.is_copyable(),
            can_paste: editable,
            can_select_all: has_text,
        }),
        misspelled_word: word,
        dictionary_suggestions: suggestions,
        ..Target::default()
    }
}

/// Every text field's right-click menu (gpui-component's
/// `set_input_menu`, U18c1b): the rules over [`field_target`], in place of
/// gpui-kit's built-in Cut / Copy / Paste / Select All. A read-only field
/// without a selection shows none, as the TS (whose Reload and Inspect
/// Element are left out). A code editor with a language server's Go to
/// Definition or Code Actions keeps gpui-kit's menu, which has them.
pub fn field_menu(
    input: &AnyInputState,
    capabilities: InputContextMenuCapabilities,
    position: Point<Pixels>,
    _: &mut Window,
    cx: &mut App,
) -> Option<NativeMenu> {
    if capabilities.has_definition() || capabilities.has_code_actions() {
        return None;
    }
    let entries = build(&field_target(input, cx), host(cx));
    if entries.is_empty() {
        return Some(NativeMenu::new());
    }
    let menu = native(&entries);
    cx.set_global(LastShown(Some(Shown { entries, position })));
    Some(menu)
}
