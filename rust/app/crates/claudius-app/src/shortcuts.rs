//! The shell's keyboard shortcuts: the shell-level part of
//! `lib/client/shortcuts.ts`'s registry, with its default bindings and the
//! user's overrides, as GPUI actions and key bindings.
//!
//! A binding is the registry's shape (`mod` / `alt` / `shift` plus a
//! `KeyboardEvent.code`); `mod` is ⌘ on macOS and Ctrl elsewhere. The
//! bindings fire wherever focus is in the window, as the Electron menu's do.
//!
//! [`REGISTRY`] is the whole `SHORTCUT_ACTIONS` (labels, descriptions,
//! categories, defaults), which the command palette's shortcut rows and
//! the keyboard cheatsheet list ([`palette_rows`]); [`shortcuts`] binds the
//! part the app handles (U10a added `nav.commandPalette` and
//! `nav.cheatsheet`).
//!
//! The overrides (U13, Settings → App shortcuts) are [`Overrides`]: the
//! TS `claudius.shortcuts.v1` object, kept in the app's store under the
//! same key and in the same JSON shape. The effective binding is the
//! override when there is one (`null` is off), else the default
//! (`resolveBinding`), everywhere a chord is bound or shown: [`apply`]
//! rebinds the keymap live, and [`binding_of`] / [`palette_rows`] read the
//! overrides it applied ([`active`]).

use std::collections::{BTreeMap, HashSet};
use std::rc::Rc;
use std::sync::{LazyLock, Mutex, PoisonError};

use claudius_composer::focus::WEB_PAGE;
use gpui_kit::{Action, App, Global, KeyBinding, KeyBindingContextPredicate, Keystroke};
use indexmap::IndexMap;
use serde_json::{Map, Value, json};

use crate::pane::PaneId;

/// The key context of the shell's root element.
pub const CONTEXT: &str = "ClaudiusShell";

/// The key context of the other windows: a popped-out chat, a Git file, the
/// in-app browser.
pub const WINDOW_CONTEXT: &str = claudius_git::view::WINDOW_CONTEXT;

/// The shortcuts that work in those windows too. On a Mac the menu bar
/// serves them in every window; elsewhere there is none (GF348).
const WINDOW_SHORTCUTS: [&str; 4] = [
    "tab.close",
    "app.preferences",
    "app.openWorkspace",
    "nav.commandPalette",
];

gpui_kit::actions!(
    shell,
    [
        NextTab,
        PrevTab,
        NewTab,
        CloseTab,
        ReopenTab,
        LastTab,
        GoTab1,
        GoTab2,
        GoTab3,
        GoTab4,
        GoTab5,
        GoTab6,
        GoTab7,
        GoTab8,
        SelectTab1,
        SelectTab2,
        SelectTab3,
        SelectTab4,
        SelectTab5,
        SelectTab6,
        SelectTab7,
        SelectTab8,
        SelectTab9,
        NextWorkspace,
        PrevWorkspace,
        GoWorkspace1,
        GoWorkspace2,
        GoWorkspace3,
        GoWorkspace4,
        GoWorkspace5,
        GoWorkspace6,
        GoWorkspace7,
        GoWorkspace8,
        GoWorkspace9,
        NavChat,
        NavGit,
        NavSessions,
        NavFiles,
        NavMemory,
        NavAssets,
        NavCost,
        NavAgents,
        NavSkills,
        NavMcp,
        NavHooks,
        NavSchedule,
        NavPermissions,
        NavDocker,
        NavTracker,
        NavDatabase,
        NavNotebooks,
        NavWorkspace,
        CycleFocus,
        OpenSettings,
        GoBack,
        GoForward,
        CycleAppearance,
        ToggleCommandPalette,
        ToggleCheatsheet,
        OpenWorkspace,
        ToggleSidebar,
        ToggleSplitChat,
    ]
);

/// A registry binding (`ShortcutBinding`). `code: None` is a
/// modifier-only binding whose handler owns the keys (1–9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    /// `mod`: ⌘ on macOS, Ctrl elsewhere.
    pub cmd: bool,
    /// `ctrl`: the Control key itself (⌃), apart from `mod`. Only a menu
    /// role's fixed chord has it (`window.toggleFullscreen`'s ⌃⌘F); the
    /// recorder never sets it and the store doesn't keep it. Off macOS
    /// `mod` already is Ctrl, so there the two are one key.
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub code: Option<&'static str>,
}

const fn b(cmd: bool, alt: bool, shift: bool, code: &'static str) -> Binding {
    Binding {
        cmd,
        ctrl: false,
        alt,
        shift,
        code: Some(code),
    }
}

/// Whether the app is built for macOS: the platform each registry action's
/// default is read for ([`RegistryAction::default_for`]) where no `mac` is
/// passed.
const MAC: bool = cfg!(target_os = "macos");

/// A registry action the app handles.
pub struct Shortcut {
    /// The registry id (`"tab.next"`).
    pub id: &'static str,
    pub label: &'static str,
    pub binding: Binding,
    /// The action it dispatches.
    pub action: fn() -> Box<dyn Action>,
    /// The key context it is bound in: the shell's root ([`CONTEXT`]), or
    /// the page that handles it.
    pub context: &'static str,
}

fn boxed<A: Action + Default>() -> Box<dyn Action> {
    Box::new(A::default())
}

macro_rules! shortcut {
    ($id:literal, $label:literal, $binding:expr, $action:ty) => {
        Shortcut {
            id: $id,
            label: $label,
            binding: $binding,
            action: boxed::<$action>,
            context: CONTEXT,
        }
    };
}

/// The app's shortcuts with their default bindings, in the registry's
/// order. `tab.selectByNumber` (⌘⇧ + 1–9) is listed per digit; the browser
/// history's ⌘[ / ⌘] and the appearance toggle are the native shell's own.
/// `nav.findSession` is the Sessions page's, in its key context.
pub fn shortcuts() -> Vec<Shortcut> {
    let (t, f) = (true, false);
    vec![
        shortcut!("tab.next", "Next tab", b(t, t, f, "ArrowRight"), NextTab),
        shortcut!("tab.prev", "Previous tab", b(t, t, f, "ArrowLeft"), PrevTab),
        shortcut!(
            "tab.selectByNumber",
            "Select tab 1",
            b(t, f, t, "Digit1"),
            SelectTab1
        ),
        shortcut!(
            "tab.selectByNumber",
            "Select tab 2",
            b(t, f, t, "Digit2"),
            SelectTab2
        ),
        shortcut!(
            "tab.selectByNumber",
            "Select tab 3",
            b(t, f, t, "Digit3"),
            SelectTab3
        ),
        shortcut!(
            "tab.selectByNumber",
            "Select tab 4",
            b(t, f, t, "Digit4"),
            SelectTab4
        ),
        shortcut!(
            "tab.selectByNumber",
            "Select tab 5",
            b(t, f, t, "Digit5"),
            SelectTab5
        ),
        shortcut!(
            "tab.selectByNumber",
            "Select tab 6",
            b(t, f, t, "Digit6"),
            SelectTab6
        ),
        shortcut!(
            "tab.selectByNumber",
            "Select tab 7",
            b(t, f, t, "Digit7"),
            SelectTab7
        ),
        shortcut!(
            "tab.selectByNumber",
            "Select tab 8",
            b(t, f, t, "Digit8"),
            SelectTab8
        ),
        shortcut!(
            "tab.selectByNumber",
            "Select tab 9 (the last past 9)",
            b(t, f, t, "Digit9"),
            SelectTab9
        ),
        shortcut!(
            "workspace.next",
            "Next workspace",
            b(t, f, t, "BracketRight"),
            NextWorkspace
        ),
        shortcut!(
            "workspace.prev",
            "Previous workspace",
            b(t, f, t, "BracketLeft"),
            PrevWorkspace
        ),
        shortcut!(
            "workspace.go1",
            "Go to workspace 1",
            b(t, t, f, "Digit1"),
            GoWorkspace1
        ),
        shortcut!(
            "workspace.go2",
            "Go to workspace 2",
            b(t, t, f, "Digit2"),
            GoWorkspace2
        ),
        shortcut!(
            "workspace.go3",
            "Go to workspace 3",
            b(t, t, f, "Digit3"),
            GoWorkspace3
        ),
        shortcut!(
            "workspace.go4",
            "Go to workspace 4",
            b(t, t, f, "Digit4"),
            GoWorkspace4
        ),
        shortcut!(
            "workspace.go5",
            "Go to workspace 5",
            b(t, t, f, "Digit5"),
            GoWorkspace5
        ),
        shortcut!(
            "workspace.go6",
            "Go to workspace 6",
            b(t, t, f, "Digit6"),
            GoWorkspace6
        ),
        shortcut!(
            "workspace.go7",
            "Go to workspace 7",
            b(t, t, f, "Digit7"),
            GoWorkspace7
        ),
        shortcut!(
            "workspace.go8",
            "Go to workspace 8",
            b(t, t, f, "Digit8"),
            GoWorkspace8
        ),
        shortcut!(
            "workspace.go9",
            "Go to workspace 9",
            b(t, t, f, "Digit9"),
            GoWorkspace9
        ),
        shortcut!("nav.chat", "Open Chat", b(t, t, f, "KeyC"), NavChat),
        shortcut!(
            "nav.sessions",
            "Open Sessions",
            b(t, t, f, "KeyS"),
            NavSessions
        ),
        shortcut!("nav.files", "Open Files", b(t, t, f, "KeyF"), NavFiles),
        shortcut!("nav.git", "Open Git", b(t, t, f, "KeyG"), NavGit),
        shortcut!("nav.memory", "Open Memory", b(t, t, f, "KeyM"), NavMemory),
        shortcut!("nav.assets", "Open Assets", b(t, t, f, "KeyI"), NavAssets),
        shortcut!("nav.cost", "Open Cost", b(t, t, f, "KeyB"), NavCost),
        shortcut!("nav.agents", "Open Agents", b(t, t, f, "KeyA"), NavAgents),
        shortcut!("nav.skills", "Open Skills", b(t, t, f, "KeyK"), NavSkills),
        shortcut!("nav.mcp", "Open MCP", b(t, t, f, "KeyN"), NavMcp),
        shortcut!("nav.hooks", "Open Hooks", b(t, t, f, "KeyH"), NavHooks),
        shortcut!(
            "nav.schedule",
            "Open Schedule",
            b(t, t, f, "KeyL"),
            NavSchedule
        ),
        shortcut!(
            "nav.permissions",
            "Open Permissions",
            b(t, t, f, "KeyP"),
            NavPermissions
        ),
        shortcut!("nav.docker", "Open Docker", b(t, t, f, "KeyD"), NavDocker),
        shortcut!(
            "nav.tracker",
            "Open Tracker",
            b(t, t, f, "KeyR"),
            NavTracker
        ),
        shortcut!(
            "nav.database",
            "Open Database",
            b(t, t, f, "KeyE"),
            NavDatabase
        ),
        shortcut!(
            "nav.notebooks",
            "Open Notebooks",
            b(t, t, f, "KeyJ"),
            NavNotebooks
        ),
        shortcut!(
            "nav.workspace",
            "Open Workspace settings",
            b(t, t, f, "KeyW"),
            NavWorkspace
        ),
        shortcut!("tab.new", "New tab", b(t, f, f, "KeyT"), NewTab),
        shortcut!("tab.close", "Close tab", b(t, f, f, "KeyW"), CloseTab),
        shortcut!(
            "tab.reopen",
            "Reopen closed tab",
            b(t, f, t, "KeyT"),
            ReopenTab
        ),
        shortcut!("tab.last", "Last tab", b(t, f, f, "Digit9"), LastTab),
        shortcut!("tab.go1", "Go to tab 1", b(t, f, f, "Digit1"), GoTab1),
        shortcut!("tab.go2", "Go to tab 2", b(t, f, f, "Digit2"), GoTab2),
        shortcut!("tab.go3", "Go to tab 3", b(t, f, f, "Digit3"), GoTab3),
        shortcut!("tab.go4", "Go to tab 4", b(t, f, f, "Digit4"), GoTab4),
        shortcut!("tab.go5", "Go to tab 5", b(t, f, f, "Digit5"), GoTab5),
        shortcut!("tab.go6", "Go to tab 6", b(t, f, f, "Digit6"), GoTab6),
        shortcut!("tab.go7", "Go to tab 7", b(t, f, f, "Digit7"), GoTab7),
        shortcut!("tab.go8", "Go to tab 8", b(t, f, f, "Digit8"), GoTab8),
        shortcut!(
            "view.splitChat",
            "Toggle split view",
            b(t, f, f, "Backslash"),
            ToggleSplitChat
        ),
        shortcut!(
            "view.focusMode",
            "Cycle focus mode",
            b(t, f, f, "Period"),
            CycleFocus
        ),
        shortcut!(
            "app.preferences",
            "Open Settings",
            b(t, f, f, "Comma"),
            OpenSettings
        ),
        shortcut!("history.back", "Back", b(t, f, f, "BracketLeft"), GoBack),
        shortcut!(
            "history.forward",
            "Forward",
            b(t, f, f, "BracketRight"),
            GoForward
        ),
        shortcut!(
            "view.appearance",
            "Cycle appearance (system, light, dark)",
            b(t, t, t, "KeyL"),
            CycleAppearance
        ),
        shortcut!(
            "nav.commandPalette",
            "Open command palette",
            b(t, f, f, "KeyK"),
            ToggleCommandPalette
        ),
        shortcut!(
            "nav.cheatsheet",
            "Show keyboard cheatsheet",
            b(t, f, f, "Slash"),
            ToggleCheatsheet
        ),
        // The menu bar's (U18a): File → Open Workspace… opens
        // the new-workspace form; View → Toggle Sidebar hides and shows
        // the left navigation rail (U18a2, `crate::menu_bar::on_actions`).
        shortcut!(
            "app.openWorkspace",
            "Open Workspace\u{2026}",
            b(t, f, f, "KeyO"),
            OpenWorkspace
        ),
        shortcut!(
            "nav.toggleSidebar",
            "Toggle sidebar",
            b(t, f, f, "KeyB"),
            ToggleSidebar
        ),
        Shortcut {
            id: "nav.findSession",
            label: "Find session",
            binding: b(t, f, f, "KeyF"),
            action: boxed::<crate::sessions::view::FindSession>,
            context: crate::sessions::view::CONTEXT,
        },
    ]
}

/// The shortcuts under their effective bindings (`resolveBinding`): the
/// override when there is one, else the default; a disabled one is left
/// out. A modifier-only action's override keeps each digit's key and takes
/// its modifiers.
pub fn effective(overrides: &Overrides) -> Vec<Shortcut> {
    shortcuts()
        .into_iter()
        .filter_map(|mut s| {
            s.binding = match overrides.0.get(s.id) {
                None => s.binding,
                Some(None) => return None,
                Some(Some(o)) if action(s.id).is_some_and(|a| a.modifier_only) => Binding {
                    code: s.binding.code,
                    ..*o
                },
                Some(Some(o)) => *o,
            };
            Some(s)
        })
        .collect()
}

/// The effective binding of an action id, for tooltips (`tab.selectByNumber`
/// is its digit 1's); `None` when it's off or not the app's.
pub fn binding_of(id: &str, overrides: &Overrides) -> Option<Binding> {
    effective(overrides)
        .into_iter()
        .find(|s| s.id == id)
        .map(|s| s.binding)
}

/// A workspace tile's direct-jump binding (`goBindingByIndex.get(idx + 1)`,
/// WorkspaceSwitcher.tsx:368): `workspace.go<n>` for the first nine tiles
/// of the rail, while it is bound.
pub fn workspace_go(idx: usize, overrides: &Overrides) -> Option<Binding> {
    binding_of(&format!("workspace.go{}", idx + 1), overrides).filter(|_| idx < 9)
}

/// The text of a workspace tile's number chip (`{idx + 1}` under
/// `goBinding &&`, WorkspaceSwitcher.tsx:472-479): the tile's place in the
/// rail while it has a [`workspace_go`] binding, else no chip.
pub fn workspace_chip(idx: usize, overrides: &Overrides) -> Option<String> {
    workspace_go(idx, overrides).map(|_| (idx + 1).to_string())
}

/// The chip's test selector, the TS `data-testid`
/// (`workspace-shortcut-number-${w.id}`, WorkspaceSwitcher.tsx:475).
pub fn workspace_chip_selector(workspace_id: &str) -> String {
    format!("workspace-shortcut-number-{workspace_id}")
}

/// Whether the app handles the registry action, so a new chord takes
/// effect: the keymap's ([`shortcuts`]) and the key listener's
/// ([`KEY_LISTENED`]). The rest (the Electron menu's window and view items,
/// Quit) aren't rebindable: the menu bar's fixed chords (U18a) are menu.ts's
/// literal ones.
pub fn rebindable(id: &str) -> bool {
    shortcuts().iter().any(|s| s.id == id) || KEY_LISTENED.contains(&id)
}

/// The registry actions the shell matches in its window's key listener
/// rather than through the keymap, as the TS matches them in a `keydown`
/// listener: `session.focusTitle` (ChatSurface.tsx:999-1009; U22d,
/// `crate::chrome::on_key`). A new chord takes effect at once: the listener
/// reads the overrides on each key.
pub const KEY_LISTENED: [&str; 1] = ["session.focusTitle"];

/// `matchBinding(resolveBinding(id, overrides), e)` (shortcuts.ts):
/// whether a key press is the action's effective chord, never while it's
/// off. The modifiers must be the binding's (`mod` is ⌘ or Ctrl; with
/// `ctrl`, Control must be down and ⌘ exactly when `mod` asks), and the key
/// its code unless it has none. A bare modifier's press is no chord.
pub fn matches(id: &str, keystroke: &Keystroke, overrides: &Overrides) -> bool {
    matches_on(id, keystroke, overrides, &Layout::default())
}

/// [`matches`] for a key typed on `layout`.
pub fn matches_on(id: &str, keystroke: &Keystroke, overrides: &Overrides, layout: &Layout) -> bool {
    let Some(b) = overrides.resolve(id) else {
        return false;
    };
    let (mods, code) = match record_on(keystroke, layout) {
        Recorded::Chord(k) => (Binding { code: None, ..k }, k.code),
        Recorded::Unknown { mods, .. } => (mods, None),
        Recorded::Modifier => return false,
    };
    let held = if b.ctrl {
        let m = keystroke.modifiers;
        m.control && m.platform == b.cmd && mods.alt == b.alt && mods.shift == b.shift
    } else {
        Binding { code: None, ..b } == mods
    };
    held && (b.code.is_none() || b.code == code)
}

/// What the keyboard types where the US one has a digit or a symbol, as
/// macOS places key equivalents (GPUI's table for the layout; empty for the
/// US one and off macOS): `1` is `&` on a French keyboard, `!` (Shift) is
/// `1`. A binding names the key's position, as the TS's
/// `KeyboardEvent.code` does (GF331). Letters stay the printed ones, but
/// for the few layouts without some of them (Azeri, Sami, Turkmen), where
/// the table gives the key in their place.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Layout(BTreeMap<char, char>);

impl FromIterator<(char, char)> for Layout {
    fn from_iter<T: IntoIterator<Item = (char, char)>>(pairs: T) -> Self {
        Layout(pairs.into_iter().collect())
    }
}

/// The only character of a key's name.
fn single(key: &str) -> Option<char> {
    let mut chars = key.chars();
    chars.next().filter(|_| chars.next().is_none())
}

impl Layout {
    /// The keyboard in use.
    pub fn current(cx: &App) -> Layout {
        let table = cx.keyboard_mapper().get_key_equivalents();
        table.into_iter().flatten().map(|(k, v)| (*k, *v)).collect()
    }

    /// What this keyboard types on the US layout's key `us`.
    fn typed(&self, us: &str) -> String {
        single(us)
            .and_then(|c| self.0.get(&c))
            .map_or_else(|| us.to_owned(), char::to_string)
    }

    /// The US layout's key where this keyboard types `key`; none when the
    /// table doesn't say (a character the US key of that name has, which
    /// types another one here).
    fn us(&self, key: &str) -> Option<String> {
        let Some(c) = single(key) else {
            return Some(key.to_owned());
        };
        match self.0.iter().find(|(_, typed)| **typed == c) {
            Some((us, _)) => Some(us.to_string()),
            None => (!self.0.contains_key(&c)).then(|| key.to_owned()),
        }
    }
}

/// The registry entry of an id (`SHORTCUT_BY_ID`).
pub fn action(id: &str) -> Option<&'static RegistryAction> {
    let all: &'static [RegistryAction] = &REGISTRY;
    all.iter().find(|a| a.id == id)
}

/// Every `KeyboardEvent.code` the native keymap knows, with GPUI's name for
/// the key: the letters, digits, arrows and punctuation `formatCode`
/// prints, and the editing, navigation and function keys. These are the
/// codes the recorder can produce and the keymap can bind; a code outside
/// the table (only a hand-edited store has one) shows, but binds nothing.
const KEYS: [(&str, &str); 73] = [
    ("KeyA", "a"),
    ("KeyB", "b"),
    ("KeyC", "c"),
    ("KeyD", "d"),
    ("KeyE", "e"),
    ("KeyF", "f"),
    ("KeyG", "g"),
    ("KeyH", "h"),
    ("KeyI", "i"),
    ("KeyJ", "j"),
    ("KeyK", "k"),
    ("KeyL", "l"),
    ("KeyM", "m"),
    ("KeyN", "n"),
    ("KeyO", "o"),
    ("KeyP", "p"),
    ("KeyQ", "q"),
    ("KeyR", "r"),
    ("KeyS", "s"),
    ("KeyT", "t"),
    ("KeyU", "u"),
    ("KeyV", "v"),
    ("KeyW", "w"),
    ("KeyX", "x"),
    ("KeyY", "y"),
    ("KeyZ", "z"),
    ("Digit0", "0"),
    ("Digit1", "1"),
    ("Digit2", "2"),
    ("Digit3", "3"),
    ("Digit4", "4"),
    ("Digit5", "5"),
    ("Digit6", "6"),
    ("Digit7", "7"),
    ("Digit8", "8"),
    ("Digit9", "9"),
    ("ArrowLeft", "left"),
    ("ArrowRight", "right"),
    ("ArrowUp", "up"),
    ("ArrowDown", "down"),
    ("BracketLeft", "["),
    ("BracketRight", "]"),
    ("Comma", ","),
    ("Period", "."),
    ("Slash", "/"),
    ("Backslash", "\\"),
    ("Semicolon", ";"),
    ("Quote", "'"),
    ("Minus", "-"),
    ("Equal", "="),
    ("Backquote", "`"),
    ("Space", "space"),
    ("Enter", "enter"),
    ("Escape", "escape"),
    ("Tab", "tab"),
    ("Backspace", "backspace"),
    ("Delete", "delete"),
    ("Home", "home"),
    ("End", "end"),
    ("PageUp", "pageup"),
    ("PageDown", "pagedown"),
    ("F1", "f1"),
    ("F2", "f2"),
    ("F3", "f3"),
    ("F4", "f4"),
    ("F5", "f5"),
    ("F6", "f6"),
    ("F7", "f7"),
    ("F8", "f8"),
    ("F9", "f9"),
    ("F10", "f10"),
    ("F11", "f11"),
    ("F12", "f12"),
];

/// A `KeyboardEvent.code` as GPUI's key name.
fn key_name(code: &str) -> Option<&'static str> {
    KEYS.iter().find(|(c, _)| *c == code).map(|(_, k)| *k)
}

/// `code` as a `&'static str`, so a parsed [`Binding`] stays `Copy`: the
/// table's own string for a known code. A code the table lacks (a
/// hand-edited store) is leaked once per distinct string and reused after,
/// so the store's text round-trips; such a binding shows but binds nothing.
fn intern(code: &str) -> &'static str {
    if let Some((c, _)) = KEYS.iter().find(|(c, _)| *c == code) {
        return c;
    }
    static OTHERS: Mutex<Vec<&'static str>> = Mutex::new(Vec::new());
    let mut others = OTHERS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(c) = others.iter().find(|c| **c == code) {
        return c;
    }
    let c: &'static str = Box::leak(code.into());
    others.push(c);
    c
}

/// The US-layout characters the shifted keys type, which macOS can report
/// as the key (`⌘⇧]` as `⌘}`).
const SHIFTED: [(&str, &str); 21] = [
    ("1", "!"),
    ("2", "@"),
    ("3", "#"),
    ("4", "$"),
    ("5", "%"),
    ("6", "^"),
    ("7", "&"),
    ("8", "*"),
    ("9", "("),
    ("0", ")"),
    ("[", "{"),
    ("]", "}"),
    (",", "<"),
    (".", ">"),
    ("/", "?"),
    ("\\", "|"),
    (";", ":"),
    ("'", "\""),
    ("-", "_"),
    ("=", "+"),
    ("`", "~"),
];

/// The character a key types with Shift.
fn shifted(key: &str) -> Option<&'static str> {
    SHIFTED.iter().find(|(k, _)| *k == key).map(|(_, s)| *s)
}

/// The code of a GPUI key, and whether the key implies Shift (`}` is
/// `BracketRight` shifted, `A` is `KeyA` shifted).
fn code_of_key(key: &str) -> Option<(&'static str, bool)> {
    if let Some((code, _)) = KEYS.iter().find(|(_, k)| *k == key) {
        return Some((code, false));
    }
    if let Some((base, _)) = SHIFTED.iter().find(|(_, s)| *s == key) {
        return code_of_key(base).map(|(code, _)| (code, true));
    }
    if key.len() == 1 && key.as_bytes()[0].is_ascii_uppercase() {
        return code_of_key(&key.to_ascii_lowercase()).map(|(code, _)| (code, true));
    }
    None
}

/// What the press-to-record widget makes of a keystroke
/// (`bindingFromEvent`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Recorded {
    /// A bare modifier: the chord isn't done yet.
    Modifier,
    /// The chord, `mod` being ⌘ or Ctrl.
    Chord(Binding),
    /// A key the keymap has no code for (`key` as GPUI names it), with the
    /// modifiers held (`code: None`).
    Unknown { key: String, mods: Binding },
}

/// `bindingFromEvent` over a GPUI keystroke: `mod` is ⌘ or Ctrl, and a
/// shifted character (`}`) is its key with Shift (`⇧]`).
pub fn record(keystroke: &Keystroke) -> Recorded {
    record_on(keystroke, &Layout::default())
}

/// [`record`] for a key typed on `layout`.
pub fn record_on(keystroke: &Keystroke, layout: &Layout) -> Recorded {
    if keystroke.is_modifier_key() {
        return Recorded::Modifier;
    }
    let m = keystroke.modifiers;
    let mods = Binding {
        cmd: m.platform || m.control,
        ctrl: false,
        alt: m.alt,
        shift: m.shift,
        code: None,
    };
    match layout.us(&keystroke.key).as_deref().and_then(code_of_key) {
        Some((code, implied_shift)) => Recorded::Chord(Binding {
            shift: mods.shift || implied_shift,
            code: Some(code),
            ..mods
        }),
        None => Recorded::Unknown {
            key: keystroke.key.clone(),
            mods,
        },
    }
}

/// The GPUI keystrokes a binding matches: `cmd-alt-right`, and for a
/// shifted digit or bracket also the typed form (`cmd-}`). `mac` picks ⌘
/// or Ctrl for `mod`.
pub fn keystrokes(binding: Binding, mac: bool) -> Vec<String> {
    keystrokes_on(binding, mac, &Layout::default())
}

/// [`keystrokes`] as they are typed on `layout`.
fn keystrokes_on(binding: Binding, mac: bool, layout: &Layout) -> Vec<String> {
    let Some(key) = binding.code.and_then(key_name) else {
        return Vec::new();
    };
    let mut mods = Vec::new();
    if mac && binding.ctrl {
        mods.push("ctrl");
    }
    if binding.cmd {
        mods.push(if mac { "cmd" } else { "ctrl" });
    } else if binding.ctrl && !mac {
        mods.push("ctrl");
    }
    if binding.alt {
        mods.push("alt");
    }
    let join = |mods: &[&str], key: &str| {
        let mut parts = mods.to_vec();
        parts.push(key);
        parts.join("-")
    };
    let mut out = Vec::new();
    if binding.shift {
        let mut with_shift = mods.clone();
        with_shift.push("shift");
        out.push(join(&with_shift, &layout.typed(key)));
        if let Some(typed) = shifted(key) {
            out.push(join(&mods, &layout.typed(typed)));
        }
    } else {
        out.push(join(&mods, &layout.typed(key)));
    }
    out
}

/// Whether the TS handles `id` in a window `keydown` listener via
/// `matchBinding` (`shortcuts.ts:536`) rather than through the Electron OS
/// menu (`ELECTRON_MENU_OWNED_IDS`, `useKeydownBinding.ts:38-41`).
///
/// `matchBinding` accepts `metaKey || ctrlKey` for any `mod` binding, so on
/// macOS these actions bind `ctrl-` in addition to `cmd-`. Menu-owned actions
/// (`tab.*`, `nav.commandPalette`, `nav.toggleSidebar`, `nav.cheatsheet`,
/// `app.preferences`, `app.openWorkspace`) and native-only chords
/// (`history.*`, `view.appearance`) stay ⌘-only on macOS — matching Electron's
/// `CommandOrControl+…` accelerators and avoiding collisions with macOS
/// readline/composer Ctrl editing bindings (`Ctrl+K`, `Ctrl+B`, `Ctrl+O`,
/// `Ctrl+T`, `Ctrl+W`).
pub fn binds_ctrl_on_mac(id: &str) -> bool {
    matches!(
        id,
        "view.focusMode"
            | "nav.findSession"
            | "workspace.next"
            | "workspace.prev"
            | "workspace.go1"
            | "workspace.go2"
            | "workspace.go3"
            | "workspace.go4"
            | "workspace.go5"
            | "workspace.go6"
            | "workspace.go7"
            | "workspace.go8"
            | "workspace.go9"
            | "nav.chat"
            | "nav.sessions"
            | "nav.files"
            | "nav.git"
            | "nav.memory"
            | "nav.assets"
            | "nav.cost"
            | "nav.agents"
            | "nav.skills"
            | "nav.mcp"
            | "nav.hooks"
            | "nav.schedule"
            | "nav.permissions"
            | "nav.docker"
            | "nav.tracker"
            | "nav.database"
            | "nav.notebooks"
            | "nav.workspace"
            | "view.splitChat"
    )
}

/// Where a shortcut of the shell is bound too, for a chord a text field has
/// its own binding of: the field's is deeper, so it would win.
///
/// - `tab.*` are the Electron menu's, whose accelerators go before the page
///   (GF334);
/// - Back and Forward win over a plain field's indenting, as in a browser; a
///   code editor keeps it (GF336).
fn field_context(id: &str) -> Option<&'static str> {
    match id {
        "history.back" | "history.forward" => Some("ClaudiusShell > (Input && mode != editor)"),
        _ if id.starts_with("tab.") => Some("ClaudiusShell > Input"),
        _ => None,
    }
}

/// The context `s` is bound in. A workspace shortcut that could be typing
/// (`isPlainKey`, WorkspaceSwitcher.tsx:46) leaves the text fields alone
/// (GF334).
fn context_of(s: &Shortcut) -> &'static str {
    let plain = !(s.binding.cmd || s.binding.ctrl || s.binding.alt);
    if plain && s.id.starts_with("workspace.") && s.context == CONTEXT {
        "ClaudiusShell && !Input"
    } else {
        s.context
    }
}

/// The GPUI keystrokes bound for a shortcut action: [`keystrokes`] for the
/// platform, plus the `ctrl-` equivalents on macOS for window-listener
/// shortcuts whose TS `matchBinding` accepts `metaKey || ctrlKey`
/// ([`binds_ctrl_on_mac`]). The `cmd-` keystrokes come first so any menu
/// lookup (`bindings_for_action().next()`) sees ⌘ first.
pub fn shortcut_keystrokes(id: &str, binding: Binding, mac: bool) -> Vec<String> {
    shortcut_keystrokes_on(id, binding, mac, &Layout::default())
}

/// [`shortcut_keystrokes`] as they are typed on `layout`.
pub fn shortcut_keystrokes_on(
    id: &str,
    binding: Binding,
    mac: bool,
    layout: &Layout,
) -> Vec<String> {
    let mut out = keystrokes_on(binding, mac, layout);
    if mac && binding.cmd && binds_ctrl_on_mac(id) {
        out.extend(keystrokes_on(binding, false, layout));
    }
    out
}

/// The bindings of [`WINDOW_SHORTCUTS`] in [`WINDOW_CONTEXT`]: none on a Mac.
pub fn window_bindings(mac: bool, overrides: &Overrides, cx: &App) -> Vec<KeyBinding> {
    if mac {
        return Vec::new();
    }
    let layout = Layout::current(cx);
    let context = Rc::new(
        KeyBindingContextPredicate::parse(WINDOW_CONTEXT).expect("a context is a predicate"),
    );
    effective(overrides)
        .into_iter()
        .filter(|s| WINDOW_SHORTCUTS.contains(&s.id))
        .flat_map(|s| {
            shortcut_keystrokes_on(s.id, s.binding, mac, &layout)
                .into_iter()
                .map(move |keys| (keys, (s.action)()))
        })
        .filter_map(|(keys, action)| {
            KeyBinding::load(&keys, action, Some(context.clone()), false, None, cx).ok()
        })
        .collect()
}

/// The GPUI key bindings of the effective shortcuts, each in its context.
fn key_bindings(overrides: &Overrides, layout: &Layout, cx: &App) -> Vec<KeyBinding> {
    let mac = cfg!(target_os = "macos");
    let mut contexts: Vec<(&str, Rc<KeyBindingContextPredicate>)> = Vec::new();
    let mut bindings = Vec::new();
    for s in effective(overrides) {
        for name in [Some(context_of(&s)), field_context(s.id)]
            .into_iter()
            .flatten()
        {
            let context = match contexts.iter().find(|(c, _)| *c == name) {
                Some((_, p)) => p.clone(),
                None => {
                    let p = Rc::new(
                        KeyBindingContextPredicate::parse(name).expect("a context is a predicate"),
                    );
                    contexts.push((name, p.clone()));
                    p
                }
            };
            for keys in shortcut_keystrokes_on(s.id, s.binding, mac, layout) {
                // Every key in `KEYS` parses (a test checks), so this keeps all.
                if let Ok(binding) =
                    KeyBinding::load(&keys, (s.action)(), Some(context.clone()), false, None, cx)
                {
                    bindings.push(binding);
                }
            }
        }
    }
    bindings.extend(window_bindings(mac, overrides, cx));
    bindings
}

/// The overrides the keymap was last built from, and where in the keymap
/// the app's block of bindings sits (how many bindings precede it).
struct ActiveKeymap {
    overrides: Overrides,
    /// The keyboard it was built for.
    layout: Layout,
    anchor: usize,
}

impl Global for ActiveKeymap {}

/// Binds every shortcut under its default. Call once, at startup, after
/// gpui-component's bindings; [`apply`] swaps in the user's overrides.
pub fn bind(cx: &mut App) {
    let anchor = cx.key_bindings().borrow().bindings().len();
    let overrides = Overrides::default();
    let layout = Layout::current(cx);
    cx.bind_keys(key_bindings(&overrides, &layout, cx));
    cx.set_global(ActiveKeymap {
        overrides,
        layout,
        anchor,
    });
    // Another keyboard picked in the menu bar: its own keys.
    cx.on_keyboard_layout_change(|cx| apply(active(cx).clone(), cx))
        .detach();
}

/// Rebinds the keymap under `overrides`, live: the old chords stop firing
/// and the new ones start. A no-op when they are the ones applied.
///
/// GPUI has no per-binding removal. Its two other routes don't fit:
/// `clear_key_bindings` and running every binder again would re-run
/// gpui-component's `init` (globals, themes, its observers), and layering
/// `NoAction` / `Unbind` bindings over the defaults only ever grows the
/// keymap, needing another layer to restore a chord. So this takes the
/// keymap's bindings (a `KeyBinding` clones), drops the app's own (by their
/// action names), and binds the rest again with the new block where the
/// old one sat: the precedence among equal-depth bindings is their order,
/// so every other binding (gpui-component's inputs, the pages' and the
/// overlays' keys) keeps its place. Clearing and binding bump the keymap's
/// version and refresh the windows.
pub fn apply(overrides: Overrides, cx: &mut App) {
    let keymap = cx.key_bindings();
    let layout = Layout::current(cx);
    let anchor = match cx.try_global::<ActiveKeymap>() {
        Some(active) if active.overrides == overrides && active.layout == layout => return,
        Some(active) => active.anchor,
        None => keymap.borrow().bindings().len(),
    };
    let ours: HashSet<&'static str> = shortcuts().iter().map(|s| (s.action)().name()).collect();
    let mut kept: Vec<KeyBinding> = keymap
        .borrow()
        .bindings()
        .filter(|b| !ours.contains(b.action().name()))
        .cloned()
        .collect();
    let anchor = anchor.min(kept.len());
    let after = kept.split_off(anchor);
    kept.extend(key_bindings(&overrides, &layout, cx));
    kept.extend(after);
    cx.clear_key_bindings();
    cx.bind_keys(kept);
    cx.set_global(ActiveKeymap {
        overrides,
        layout,
        anchor,
    });
    // The menu's key equivalents come from the keymap (U18a).
    crate::menu_bar::refresh(cx);
}

/// The overrides the keymap is under (none before [`bind`]).
pub fn active(cx: &App) -> &Overrides {
    static NONE: LazyLock<Overrides> = LazyLock::new(Overrides::default);
    cx.try_global::<ActiveKeymap>()
        .map_or(&*NONE, |k| &k.overrides)
}

/// `formatBinding`: `⌘⌥→` on macOS, `Ctrl+Alt+Right` elsewhere; a
/// modifier-only binding ends in `1…9` / `1-9`. `ctrl` leads on macOS
/// (`⌃⌘F`); elsewhere it is `mod`'s key, so "Ctrl" shows once.
pub fn format_binding(binding: Binding, mac: bool) -> String {
    let mut parts: Vec<String> = Vec::new();
    if binding.ctrl && mac {
        parts.push("⌃".into());
    }
    if binding.cmd || (binding.ctrl && !mac) {
        parts.push(if mac { "⌘" } else { "Ctrl" }.into());
    }
    if binding.alt {
        parts.push(if mac { "⌥" } else { "Alt" }.into());
    }
    if binding.shift {
        parts.push(if mac { "⇧" } else { "Shift" }.into());
    }
    match binding.code {
        Some(code) => parts.push(format_code(code, mac)),
        None => parts.push(if mac { "1…9" } else { "1-9" }.into()),
    }
    if mac { parts.concat() } else { parts.join("+") }
}

/// `formatCode`.
fn format_code(code: &str, mac: bool) -> String {
    if let Some(k) = code.strip_prefix("Key") {
        return k.into();
    }
    if let Some(d) = code.strip_prefix("Digit") {
        return d.into();
    }
    let s = match code {
        "ArrowLeft" if mac => "←",
        "ArrowLeft" => "Left",
        "ArrowRight" if mac => "→",
        "ArrowRight" => "Right",
        "ArrowUp" if mac => "↑",
        "ArrowUp" => "Up",
        "ArrowDown" if mac => "↓",
        "ArrowDown" => "Down",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Comma" => ",",
        "Period" => ".",
        "Slash" => "/",
        "Backslash" => "\\",
        "Semicolon" => ";",
        "Quote" => "'",
        "Minus" => "-",
        "Equal" => "=",
        "Backquote" => "`",
        "Space" => "Space",
        "Enter" if mac => "\u{21a9}\u{fe0e}",
        "Enter" => "Enter",
        "Escape" => "Esc",
        "Tab" => "Tab",
        "Backspace" if mac => "\u{232b}",
        "Backspace" => "Backspace",
        other => other,
    };
    s.into()
}

/// `ShortcutCategory`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    Tabs,
    Workspaces,
    Navigation,
    Window,
    View,
    App,
}

impl Category {
    /// The TS id (`"tabs"`).
    pub fn id(self) -> &'static str {
        match self {
            Category::Tabs => "tabs",
            Category::Workspaces => "workspaces",
            Category::Navigation => "navigation",
            Category::Window => "window",
            Category::View => "view",
            Category::App => "app",
        }
    }
}

/// A `SHORTCUT_ACTIONS` entry (`ShortcutAction`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RegistryAction {
    pub id: &'static str,
    pub label: &'static str,
    pub description: Option<&'static str>,
    pub category: Category,
    /// The default binding; `None` is "no default (off)".
    pub default: Option<Binding>,
    /// `defaultOther`: the default off macOS when it isn't [`Self::default`]
    /// (a menu chord Electron spells per platform: full screen is ⌃⌘F on
    /// macOS and F11 elsewhere). Read both through [`Self::default_for`].
    pub default_other: Option<Binding>,
    /// The handler owns the key range (`tab.selectByNumber`'s 1–9).
    pub modifier_only: bool,
    /// `electronMenuOwned`.
    pub menu_owned: bool,
}

impl RegistryAction {
    /// `defaultBinding(action, platform)`: [`Self::default_other`] off macOS
    /// when the action has one, else [`Self::default`].
    pub fn default_for(&self, mac: bool) -> Option<Binding> {
        match self.default_other {
            Some(other) if !mac => Some(other),
            _ => self.default,
        }
    }

    /// The same action with a default of its own off macOS.
    const fn or_off_mac(self, other: Binding) -> RegistryAction {
        RegistryAction {
            default_other: Some(other),
            ..self
        }
    }
}

const fn reg(
    id: &'static str,
    label: &'static str,
    description: Option<&'static str>,
    category: Category,
    default: Option<Binding>,
    modifier_only: bool,
    menu_owned: bool,
) -> RegistryAction {
    RegistryAction {
        id,
        label,
        description,
        category,
        default,
        default_other: None,
        modifier_only,
        menu_owned,
    }
}

/// `SHORTCUT_ACTIONS` (lib/client/shortcuts.ts:92-374), in the registry's
/// order. `tests/palette_golden.rs` checks it against the TS entry by
/// entry, and the shell's bindings ([`shortcuts`]) against it.
pub const REGISTRY: [RegistryAction; 62] = [
    reg(
        "tab.next",
        "Next tab",
        Some("Cycle to the next session tab. Wraps at the end."),
        Category::Tabs,
        Some(b(true, true, false, "ArrowRight")),
        false,
        true,
    ),
    reg(
        "tab.prev",
        "Previous tab",
        Some("Cycle to the previous session tab. Wraps at the start."),
        Category::Tabs,
        Some(b(true, true, false, "ArrowLeft")),
        false,
        true,
    ),
    reg(
        "tab.selectByNumber",
        "Select tab by number",
        Some(
            "Pressed with 1\u{2013}9 selects that tab (or the last tab when 9 is pressed and >9 tabs are open).",
        ),
        Category::Tabs,
        Some(Binding {
            cmd: true,
            ctrl: false,
            alt: false,
            shift: true,
            code: None,
        }),
        true,
        false,
    ),
    reg(
        "workspace.next",
        "Next workspace",
        Some("Cycle to the next workspace in the rail."),
        Category::Workspaces,
        Some(b(true, false, true, "BracketRight")),
        false,
        false,
    ),
    reg(
        "workspace.prev",
        "Previous workspace",
        Some("Cycle to the previous workspace in the rail."),
        Category::Workspaces,
        Some(b(true, false, true, "BracketLeft")),
        false,
        false,
    ),
    reg(
        "workspace.go1",
        "Go to workspace 1",
        Some(
            "Jump to the workspace in position 1 of the rail. No-op when fewer workspaces are configured.",
        ),
        Category::Workspaces,
        Some(b(true, true, false, "Digit1")),
        false,
        false,
    ),
    reg(
        "workspace.go2",
        "Go to workspace 2",
        Some(
            "Jump to the workspace in position 2 of the rail. No-op when fewer workspaces are configured.",
        ),
        Category::Workspaces,
        Some(b(true, true, false, "Digit2")),
        false,
        false,
    ),
    reg(
        "workspace.go3",
        "Go to workspace 3",
        Some(
            "Jump to the workspace in position 3 of the rail. No-op when fewer workspaces are configured.",
        ),
        Category::Workspaces,
        Some(b(true, true, false, "Digit3")),
        false,
        false,
    ),
    reg(
        "workspace.go4",
        "Go to workspace 4",
        Some(
            "Jump to the workspace in position 4 of the rail. No-op when fewer workspaces are configured.",
        ),
        Category::Workspaces,
        Some(b(true, true, false, "Digit4")),
        false,
        false,
    ),
    reg(
        "workspace.go5",
        "Go to workspace 5",
        Some(
            "Jump to the workspace in position 5 of the rail. No-op when fewer workspaces are configured.",
        ),
        Category::Workspaces,
        Some(b(true, true, false, "Digit5")),
        false,
        false,
    ),
    reg(
        "workspace.go6",
        "Go to workspace 6",
        Some(
            "Jump to the workspace in position 6 of the rail. No-op when fewer workspaces are configured.",
        ),
        Category::Workspaces,
        Some(b(true, true, false, "Digit6")),
        false,
        false,
    ),
    reg(
        "workspace.go7",
        "Go to workspace 7",
        Some(
            "Jump to the workspace in position 7 of the rail. No-op when fewer workspaces are configured.",
        ),
        Category::Workspaces,
        Some(b(true, true, false, "Digit7")),
        false,
        false,
    ),
    reg(
        "workspace.go8",
        "Go to workspace 8",
        Some(
            "Jump to the workspace in position 8 of the rail. No-op when fewer workspaces are configured.",
        ),
        Category::Workspaces,
        Some(b(true, true, false, "Digit8")),
        false,
        false,
    ),
    reg(
        "workspace.go9",
        "Go to workspace 9",
        Some(
            "Jump to the workspace in position 9 of the rail. No-op when fewer workspaces are configured.",
        ),
        Category::Workspaces,
        Some(b(true, true, false, "Digit9")),
        false,
        false,
    ),
    reg(
        "nav.chat",
        "Open Chat",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyC")),
        false,
        false,
    ),
    reg(
        "nav.sessions",
        "Open Sessions",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyS")),
        false,
        false,
    ),
    reg(
        "nav.files",
        "Open Files",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyF")),
        false,
        false,
    ),
    reg(
        "nav.git",
        "Open Git",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyG")),
        false,
        false,
    ),
    reg(
        "nav.memory",
        "Open Memory",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyM")),
        false,
        false,
    ),
    reg(
        "nav.assets",
        "Open Assets",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyI")),
        false,
        false,
    ),
    reg(
        "nav.cost",
        "Open Cost",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyB")),
        false,
        false,
    ),
    reg(
        "nav.agents",
        "Open Agents",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyA")),
        false,
        false,
    ),
    reg(
        "nav.skills",
        "Open Skills",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyK")),
        false,
        false,
    ),
    reg(
        "nav.mcp",
        "Open MCP",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyN")),
        false,
        false,
    ),
    reg(
        "nav.hooks",
        "Open Hooks",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyH")),
        false,
        false,
    ),
    reg(
        "nav.schedule",
        "Open Schedule",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyL")),
        false,
        false,
    ),
    reg(
        "nav.permissions",
        "Open Permissions",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyP")),
        false,
        false,
    ),
    reg(
        "nav.docker",
        "Open Docker",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyD")),
        false,
        false,
    ),
    reg(
        "nav.tracker",
        "Open Tracker",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyR")),
        false,
        false,
    ),
    reg(
        "nav.database",
        "Open Database",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyE")),
        false,
        false,
    ),
    reg(
        "nav.notebooks",
        "Open Notebooks",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyJ")),
        false,
        false,
    ),
    reg(
        "nav.workspace",
        "Open Workspace settings",
        None,
        Category::Navigation,
        Some(b(true, true, false, "KeyW")),
        false,
        false,
    ),
    reg(
        "tab.new",
        "New tab",
        Some(
            "Open a new chat session in a new tab. In the browser build this chord is reserved \u{2014} remap to Cmd+Shift+N if needed.",
        ),
        Category::Tabs,
        Some(b(true, false, false, "KeyT")),
        false,
        true,
    ),
    reg(
        "tab.close",
        "Close tab",
        Some(
            "Close the active tab. On the last remaining tab, opens a fresh chat instead of closing the window.",
        ),
        Category::Tabs,
        Some(b(true, false, false, "KeyW")),
        false,
        true,
    ),
    reg(
        "tab.reopen",
        "Reopen closed tab",
        Some("Restore the most recently closed tab."),
        Category::Tabs,
        Some(b(true, false, true, "KeyT")),
        false,
        true,
    ),
    reg(
        "tab.last",
        "Last tab",
        Some("Jump to the rightmost tab."),
        Category::Tabs,
        Some(b(true, false, false, "Digit9")),
        false,
        true,
    ),
    reg(
        "tab.go1",
        "Go to tab 1",
        None,
        Category::Tabs,
        Some(b(true, false, false, "Digit1")),
        false,
        true,
    ),
    reg(
        "tab.go2",
        "Go to tab 2",
        None,
        Category::Tabs,
        Some(b(true, false, false, "Digit2")),
        false,
        true,
    ),
    reg(
        "tab.go3",
        "Go to tab 3",
        None,
        Category::Tabs,
        Some(b(true, false, false, "Digit3")),
        false,
        true,
    ),
    reg(
        "tab.go4",
        "Go to tab 4",
        None,
        Category::Tabs,
        Some(b(true, false, false, "Digit4")),
        false,
        true,
    ),
    reg(
        "tab.go5",
        "Go to tab 5",
        None,
        Category::Tabs,
        Some(b(true, false, false, "Digit5")),
        false,
        true,
    ),
    reg(
        "tab.go6",
        "Go to tab 6",
        None,
        Category::Tabs,
        Some(b(true, false, false, "Digit6")),
        false,
        true,
    ),
    reg(
        "tab.go7",
        "Go to tab 7",
        None,
        Category::Tabs,
        Some(b(true, false, false, "Digit7")),
        false,
        true,
    ),
    reg(
        "tab.go8",
        "Go to tab 8",
        None,
        Category::Tabs,
        Some(b(true, false, false, "Digit8")),
        false,
        true,
    ),
    reg(
        "nav.commandPalette",
        "Open command palette",
        Some("Fuzzy-search across nav, sessions, slash commands, and shortcuts."),
        Category::Navigation,
        Some(b(true, false, false, "KeyK")),
        false,
        false,
    ),
    reg(
        "nav.toggleSidebar",
        "Toggle sidebar",
        Some("Show or hide the left navigation rail."),
        Category::Navigation,
        Some(b(true, false, false, "KeyB")),
        false,
        false,
    ),
    reg(
        "nav.cheatsheet",
        "Show keyboard cheatsheet",
        Some("Open the keyboard-shortcut help overlay."),
        Category::Navigation,
        Some(b(true, false, false, "Slash")),
        false,
        false,
    ),
    reg(
        "nav.findSession",
        "Find session",
        Some("Focus the search box on the Sessions page."),
        Category::Navigation,
        Some(b(true, false, false, "KeyF")),
        false,
        false,
    ),
    reg(
        "view.focusMode",
        "Cycle focus mode",
        Some("Cycle off \u{2192} focus \u{2192} zen (hide rails, then everything but chat)."),
        Category::Navigation,
        Some(b(true, false, false, "Period")),
        false,
        false,
    ),
    // The split view's toggle (VS Code's split-editor chord, U40).
    reg(
        "view.splitChat",
        "Toggle split view",
        Some(
            "Show two chats side by side (opens the next tab in a right-hand pane), or close the split.",
        ),
        Category::View,
        Some(b(true, false, false, "Backslash")),
        false,
        false,
    ),
    reg(
        "session.focusTitle",
        "Rename session",
        Some("Focus the session title input so you can rename the current session."),
        Category::Navigation,
        Some(b(true, true, false, "KeyT")),
        false,
        false,
    ),
    reg(
        "window.minimize",
        "Minimize window",
        None,
        Category::Window,
        Some(b(true, false, false, "KeyM")),
        false,
        true,
    ),
    reg(
        "window.zoom",
        "Zoom window",
        Some("macOS only \u{2014} toggle the green traffic-light zoom."),
        Category::Window,
        None,
        false,
        true,
    ),
    // The `togglefullscreen` role's chord: ⌃⌘F on macOS, F11 elsewhere
    // (U18a5; it said ⌘F, which collided with Find session).
    reg(
        "window.toggleFullscreen",
        "Toggle fullscreen",
        None,
        Category::Window,
        Some(Binding {
            ctrl: true,
            ..b(true, false, false, "KeyF")
        }),
        false,
        true,
    )
    .or_off_mac(b(false, false, false, "F11")),
    // menu.ts's accelerator: ⌥⌘I on macOS, Ctrl+Shift+I elsewhere.
    reg(
        "view.toggleDevTools",
        "Toggle developer tools",
        None,
        Category::View,
        Some(b(true, true, false, "KeyI")),
        false,
        true,
    )
    .or_off_mac(b(true, false, true, "KeyI")),
    reg(
        "view.reload",
        "Reload window",
        None,
        Category::View,
        Some(b(true, false, false, "KeyR")),
        false,
        true,
    ),
    reg(
        "view.zoomIn",
        "Zoom in",
        None,
        Category::View,
        Some(b(true, false, false, "Equal")),
        false,
        true,
    ),
    reg(
        "view.zoomOut",
        "Zoom out",
        None,
        Category::View,
        Some(b(true, false, false, "Minus")),
        false,
        true,
    ),
    reg(
        "view.zoomReset",
        "Actual size",
        None,
        Category::View,
        Some(b(true, false, false, "Digit0")),
        false,
        true,
    ),
    reg(
        "app.preferences",
        "Open Settings",
        None,
        Category::App,
        Some(b(true, false, false, "Comma")),
        false,
        true,
    ),
    reg(
        "app.openWorkspace",
        "Open Workspace\u{2026}",
        Some("Pick a folder to add as a workspace."),
        Category::App,
        Some(b(true, false, false, "KeyO")),
        false,
        true,
    ),
    reg(
        "app.quit",
        "Quit Claudius",
        None,
        Category::App,
        Some(b(true, false, false, "KeyQ")),
        false,
        true,
    ),
];

/// The registry as the command palette's shortcut rows list it: each
/// action's chord is `formatBinding` of its effective binding for the
/// platform (`mac`), `None` when it has none. (The TS palette prints the
/// default; here the chord is the one that fires.)
pub fn palette_rows(mac: bool, overrides: &Overrides) -> Vec<claudius_overlays::ShortcutRow> {
    REGISTRY
        .iter()
        .map(|a| claudius_overlays::ShortcutRow {
            id: a.id.into(),
            label: a.label.into(),
            description: a.description.map(Into::into),
            category: a.category.id().into(),
            chord: overrides
                .resolve_on(a.id, mac)
                .map(|b| format_binding(b, mac)),
        })
        .collect()
}

/// The registry actions the native app has no counterpart for at all:
/// Electron's page reload and its web inspector, whose menu items U18a
/// dropped. The Settings card and the keyboard cheatsheet leave their rows
/// out (U18a6); the command palette keeps them, as the TS lists them.
pub const NOT_IN_NATIVE_APP: [&str; 2] = ["view.toggleDevTools", "view.reload"];

/// Whether the native app lists action `id` on the Settings card and the
/// cheatsheet ([`NOT_IN_NATIVE_APP`]).
pub fn in_native_app(id: &str) -> bool {
    !NOT_IN_NATIVE_APP.contains(&id)
}

/// The cheatsheet's rows: [`palette_rows`] without the actions the native
/// app doesn't have ([`in_native_app`]).
pub fn cheatsheet_rows(mac: bool, overrides: &Overrides) -> Vec<claudius_overlays::ShortcutRow> {
    palette_rows(mac, overrides)
        .into_iter()
        .filter(|r| in_native_app(&r.id))
        .collect()
}

/// The `localStorage` key the overrides live under (`STORAGE_KEY`).
pub const STORAGE_KEY: &str = "claudius.shortcuts.v1";

/// The user's overrides (`Overrides`): an action id to its binding, `None`
/// for "disabled". In insertion order, as `JSON.stringify` writes the TS
/// object.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overrides(IndexMap<String, Option<Binding>>);

/// A change the Settings card asks for (`useShortcutRegistry`'s mutations).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    /// `setBinding(id, binding)`; `None` disables it.
    Set(&'static str, Option<Binding>),
    /// `resetOne(id)`.
    Reset(&'static str),
    /// `resetAll()`.
    ResetAll,
}

/// JavaScript's `Boolean(v)` on a JSON value (`undefined` is `None`).
fn truthy(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => false,
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(_) | Value::Object(_)) => true,
    }
}

impl Overrides {
    /// `readOverrides()` over the stored text. Lenient as the TS: absent,
    /// empty, not JSON or not an object is no overrides; per entry, `null`
    /// is disabled, an object is a binding (`mod` / `alt` / `shift` as
    /// `Boolean(…)`, `code` when a string), and anything else is dropped.
    /// An array is an object to `typeof`, so its entries are its indices
    /// (and an array value is a binding with nothing set).
    pub fn parse(raw: Option<&str>) -> Overrides {
        let Some(raw) = raw.filter(|r| !r.is_empty()) else {
            return Overrides::default();
        };
        let entries: Vec<(String, Value)> = match serde_json::from_str::<Value>(raw) {
            Ok(Value::Object(m)) => m.into_iter().collect(),
            Ok(Value::Array(items)) => items
                .into_iter()
                .enumerate()
                .map(|(i, v)| (i.to_string(), v))
                .collect(),
            _ => return Overrides::default(),
        };
        let mut out = IndexMap::new();
        for (id, v) in entries {
            match v {
                Value::Null => {
                    out.insert(id, None);
                }
                Value::Object(b) => {
                    let binding = Binding {
                        cmd: truthy(b.get("mod")),
                        ctrl: false,
                        alt: truthy(b.get("alt")),
                        shift: truthy(b.get("shift")),
                        code: b.get("code").and_then(Value::as_str).map(intern),
                    };
                    out.insert(id, Some(binding));
                }
                Value::Array(_) => {
                    let none = Binding {
                        cmd: false,
                        ctrl: false,
                        alt: false,
                        shift: false,
                        code: None,
                    };
                    out.insert(id, Some(none));
                }
                _ => {}
            }
        }
        Overrides(out)
    }

    /// What `writeOverrides` stores: the JSON (`{ mod, alt, shift, code }`
    /// per binding, `null` when disabled), or `None` when there are no
    /// overrides (the key is removed).
    pub fn to_storage(&self) -> Option<String> {
        if self.0.is_empty() {
            return None;
        }
        let map: Map<String, Value> = self
            .0
            .iter()
            .map(|(id, b)| {
                let v = b.map_or(
                    Value::Null,
                    |b| json!({ "mod": b.cmd, "alt": b.alt, "shift": b.shift, "code": b.code }),
                );
                (id.clone(), v)
            })
            .collect();
        Some(Value::Object(map).to_string())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// `id in overrides`: the Settings card's "customised".
    pub fn is_custom(&self, id: &str) -> bool {
        self.0.contains_key(id)
    }

    /// `resolveBinding(id, overrides)`: the override when there is one
    /// (`None` when disabled), else the registry's default for the platform
    /// the app is built for.
    pub fn resolve(&self, id: &str) -> Option<Binding> {
        self.resolve_on(id, MAC)
    }

    /// [`Self::resolve`] with the default read for macOS (`mac`) or not
    /// (`resolveBinding(id, overrides, platform)`).
    pub fn resolve_on(&self, id: &str, mac: bool) -> Option<Binding> {
        match self.0.get(id) {
            Some(b) => *b,
            None => action(id).and_then(|a| a.default_for(mac)),
        }
    }

    /// `setBinding`: a binding equal to the default drops the override.
    pub fn set(&mut self, id: &str, binding: Option<Binding>) {
        if binding == action(id).and_then(|a| a.default_for(MAC)) {
            self.0.shift_remove(id);
        } else {
            self.0.insert(id.to_owned(), binding);
        }
    }

    /// `resetOne`.
    pub fn reset(&mut self, id: &str) {
        self.0.shift_remove(id);
    }

    /// `resetAll`.
    pub fn reset_all(&mut self) {
        self.0.clear();
    }

    pub fn edit(&mut self, edit: Edit) {
        match edit {
            Edit::Set(id, binding) => self.set(id, binding),
            Edit::Reset(id) => self.reset(id),
            Edit::ResetAll => self.reset_all(),
        }
    }

    /// The `collisions` memo: each [`canonical_key`] two or more registry
    /// actions resolve to, with their ids in registry order.
    pub fn collisions(&self) -> Vec<(String, Vec<&'static str>)> {
        self.collisions_on(MAC)
    }

    /// [`Self::collisions`] with the defaults read for macOS (`mac`) or not.
    pub fn collisions_on(&self, mac: bool) -> Vec<(String, Vec<&'static str>)> {
        let mut by_key: IndexMap<String, Vec<&'static str>> = IndexMap::new();
        for a in &REGISTRY {
            if let Some(b) = self.resolve_on(a.id, mac) {
                by_key.entry(canonical_key(b)).or_default().push(a.id);
            }
        }
        by_key
            .into_iter()
            .filter(|(_, ids)| ids.len() > 1)
            .collect()
    }

    /// The other actions resolving to `id`'s key (a row's "Collides with").
    pub fn collides_with(&self, id: &str) -> Vec<&'static str> {
        let Some(key) = self.resolve(id).map(canonical_key) else {
            return Vec::new();
        };
        self.collisions()
            .into_iter()
            .find(|(k, _)| *k == key)
            .map(|(_, ids)| ids.into_iter().filter(|other| *other != id).collect())
            .unwrap_or_default()
    }
}

/// `canonicalKey`: `ctrl+mod+alt+shift+CODE`, the collision map's key.
pub fn canonical_key(b: Binding) -> String {
    let mut parts = Vec::new();
    if b.ctrl {
        parts.push("ctrl");
    }
    if b.cmd {
        parts.push("mod");
    }
    if b.alt {
        parts.push("alt");
    }
    if b.shift {
        parts.push("shift");
    }
    parts.push(b.code.unwrap_or("(modifier-only)"));
    parts.join("+")
}

/// Whether the keymap can bind `binding` for the action: a key it has a
/// code for, or a modifier-only action's modifiers. (A hand-edited store
/// can hold a code outside [`KEYS`], or no code on a keyed action.)
pub fn bindable(id: &str, binding: Binding) -> bool {
    match binding.code {
        Some(code) => key_name(code).is_some(),
        None => action(id).is_some_and(|a| a.modifier_only),
    }
}

// ---- Shift+Tab: the permission mode (U09d) --------------------------------

/// What Shift+Tab does (ChatSurface.tsx:1199, the chat page's window
/// `keydown`, which runs after the box's own handler):
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ShiftTab {
    /// Not the chord, or no chat page: the key goes on.
    Ignore,
    /// What has the focus has it (the box's list outdent, a field's own, or
    /// back to the control before it): the key goes on.
    Field,
    /// The page takes it (`preventDefault()`) and cycles the mode.
    Cycle,
}

/// Where the key landed, as the page's handler reads it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShiftTabTarget {
    /// Shift and no ⌘ / Ctrl / Alt (`e.shiftKey && !e.metaKey && …`).
    pub chord: bool,
    /// The chat page is mounted (its listener is).
    pub on_chat: bool,
    /// The composer's box has focus, and its text is empty.
    pub in_box: bool,
    pub box_empty: bool,
    /// Another text field has focus (its value unknown here).
    pub in_field: bool,
    /// Something else has the focus: a button, a card, a dialog.
    pub on_control: bool,
}

/// The handler's rule: a text field (`INPUT` / `TEXTAREA`) with a value
/// keeps the key; anything else is the page's. A field other than the box
/// is treated as holding text: the native field's value isn't readable
/// from the key's path. Anything else with the focus keeps the key too, so
/// it moves the focus back.
pub fn shift_tab(t: ShiftTabTarget) -> ShiftTab {
    if !t.chord || !t.on_chat {
        return ShiftTab::Ignore;
    }
    if (t.in_box && !t.box_empty) || (!t.in_box && (t.in_field || t.on_control)) {
        return ShiftTab::Field;
    }
    ShiftTab::Cycle
}

/// The chat page's Shift+Tab, ahead of the focused field's key bindings
/// (an interceptor: the box's empty-box Shift+Tab steps aside for it, and
/// the textarea's own outdent binding must not see the key).
pub(crate) fn intercept_shift_tab(
    cx: &mut gpui_kit::Context<crate::shell::Shell>,
) -> gpui_kit::Subscription {
    let shell = cx.entity().downgrade();
    cx.intercept_keystrokes(move |ev, window, cx| {
        let k = &ev.keystroke;
        let m = &k.modifiers;
        if k.key != "tab" || !m.shift {
            return;
        }
        if ev.context_stack.iter().any(|c| c.contains(WEB_PAGE)) {
            return;
        }
        // A dialog's own: back to its previous control.
        let in_dialog = ev.context_stack.iter().any(|c| {
            c.contains(claudius_dialog::CONTEXT) || c.contains(claudius_dialog::MODAL_CONTEXT)
        });
        if in_dialog {
            return;
        }
        let chord = !m.platform && !m.control && !m.alt;
        let in_field = ev.context_stack.iter().any(|c| c.contains("Input"));
        let Some(shell) = shell.upgrade() else { return };
        // Whose chat: the active pane's of the main window, or the pop-out's.
        // The other windows (a Git file, the browser) have none.
        let at = window.window_handle().window_id();
        let s = shell.read(cx);
        let pane = if s.main_window.window_id() == at {
            if crate::ui::browser_dialog_up(s, cx) {
                return;
            }
            s.focused_pane().into()
        } else if s.pane(PaneId::Window(at), cx).is_some() {
            PaneId::Window(at)
        } else {
            return;
        };
        // An open picker's window capture listener takes Tab, Shift or not,
        // and stops it before this bubble-phase one (U07h): the composer's
        // interceptor picks, wherever the focus is.
        if picker_first(&shell, pane, window, cx) {
            return;
        }
        let took = shell.update(cx, |s, cx| {
            s.shift_tab_in(pane, chord, in_field, window, cx)
        });
        if took {
            cx.stop_propagation();
        }
    })
}

/// Whether the composer's open picker hears Tab first (its listener is the
/// window's, capture phase: SlashCommandPicker.tsx:217).
fn picker_first(
    shell: &gpui_kit::Entity<crate::shell::Shell>,
    pane: PaneId,
    window: &gpui_kit::Window,
    cx: &gpui_kit::App,
) -> bool {
    let shell = shell.read(cx);
    // Either pane's in the main window: it listens wherever the focus is.
    let composers = match pane {
        PaneId::Window(_) => [shell.pane(pane, cx).and_then(|p| p.composer), None],
        _ => [shell.composer(), shell.split_composer()],
    };
    composers
        .iter()
        .flatten()
        .any(|c| c.read(cx).picker_listens(window, cx))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// GPUI's tables (gpui-fast-macos keyboard.rs), the entries used here.
    fn french() -> Layout {
        Layout::from_iter([
            ('!', '1'),
            ('@', '2'),
            ('#', '3'),
            ('$', '4'),
            ('%', '5'),
            ('^', '6'),
            ('&', '7'),
            ('*', '8'),
            ('(', '9'),
            (')', '0'),
            ('1', '&'),
            ('2', 'é'),
            ('3', '"'),
            ('4', '\''),
            ('5', '('),
            ('6', '§'),
            ('7', 'è'),
            ('8', '!'),
            ('9', 'ç'),
            ('0', 'à'),
            ('[', '^'),
            (']', '$'),
            ('{', '¨'),
            ('}', '*'),
            ('\\', '`'),
            ('/', ':'),
            ('.', ';'),
        ])
    }

    fn german() -> Layout {
        Layout::from_iter([
            ('"', '`'),
            ('#', '§'),
            ('&', '/'),
            ('(', ')'),
            (')', '='),
            ('*', '('),
            ('/', 'ß'),
            (';', 'ü'),
            ('=', '*'),
            ('@', '"'),
            ('[', 'ö'),
            (']', 'ä'),
            ('\\', '#'),
            ('^', '&'),
            ('{', 'Ö'),
            ('}', 'Ä'),
        ])
    }

    /// The actions bound to `keys` on `layout`.
    fn bound(keys: &str, layout: &Layout) -> Vec<&'static str> {
        shortcuts()
            .into_iter()
            .filter(|s| {
                shortcut_keystrokes_on(s.id, s.binding, true, layout)
                    .iter()
                    .any(|k| k == keys)
            })
            .map(|s| s.label)
            .collect()
    }

    /// GF331. macOS reports a shifted symbol or digit as the character it
    /// types, without Shift.
    #[test]
    fn digits_and_symbols_follow_the_keyboard() {
        // By position on a French keyboard: unshifted, then with Shift.
        let row = ["&", "é", "\"", "'", "(", "§", "è", "!", "ç"];
        for (i, key) in row.iter().enumerate() {
            let n = i + 1;
            let go = if n == 9 {
                "Last tab".into()
            } else {
                format!("Go to tab {n}")
            };
            assert_eq!(bound(&format!("cmd-{key}"), &french()), [go]);
            let ws = format!("Go to workspace {n}");
            assert_eq!(bound(&format!("cmd-alt-{key}"), &french()), [ws]);
            let select = bound(&format!("cmd-{n}"), &french());
            assert_eq!(select.len(), 1, "{select:?}");
            assert!(select[0].starts_with(&format!("Select tab {n}")));
        }
        assert_eq!(bound("cmd-`", &french()), ["Toggle split view"]);
        assert_eq!(bound("cmd-*", &french()), ["Next workspace"]);
        let o = Overrides::default();
        assert!(matches_on("tab.go1", &keystroke("cmd-&"), &o, &french()));
        assert!(!matches_on("tab.go1", &keystroke("cmd-1"), &o, &french()));
        assert_eq!(bound("cmd-¨", &french()), ["Previous workspace"]);

        let row = ["!", "\"", "§", "$", "%", "&", "/", "(", ")"];
        for (i, key) in row.iter().enumerate() {
            let n = i + 1;
            // Cmd+Shift+7 types "/" there: tab 7, not the cheatsheet.
            let select = bound(&format!("cmd-{key}"), &german());
            assert_eq!(select.len(), 1, "{key} {select:?}");
            assert!(select[0].starts_with(&format!("Select tab {n}")));
        }
        assert_eq!(bound("cmd-1", &german()), ["Go to tab 1"]);
        assert_eq!(bound("cmd-ß", &german()), ["Show keyboard cheatsheet"]);
        assert_eq!(bound("cmd-#", &german()), ["Toggle split view"]);
        assert_eq!(bound("cmd-Ä", &german()), ["Next workspace"]);
        assert_eq!(bound("cmd-Ö", &german()), ["Previous workspace"]);

        // Every chord of both parses, and the recorder reads it back.
        for layout in [french(), german()] {
            for s in shortcuts() {
                for keys in keystrokes_on(s.binding, true, &layout) {
                    let k = keystroke(&keys);
                    assert_eq!(record_on(&k, &layout), Recorded::Chord(s.binding), "{keys}");
                }
            }
        }
        // A key whose place the table doesn't give isn't guessed.
        let k = keystroke("cmd-/");
        assert!(matches!(record_on(&k, &french()), Recorded::Unknown { .. }));
    }

    const fn mods(cmd: bool, alt: bool, shift: bool) -> Binding {
        Binding {
            cmd,
            ctrl: false,
            alt,
            shift,
            code: None,
        }
    }

    fn parsed(raw: &str) -> Overrides {
        Overrides::parse(Some(raw))
    }

    fn keystroke(source: &str) -> Keystroke {
        Keystroke::parse(Box::leak(source.to_owned().into_boxed_str())).expect(source)
    }

    #[test]
    fn parse_is_read_overrides() {
        // Absent, empty, not JSON, or not an object: no overrides.
        for raw in [
            None,
            Some(""),
            Some("{"),
            Some("null"),
            Some("7"),
            Some("\"x\""),
        ] {
            assert!(Overrides::parse(raw).is_empty(), "{raw:?}");
        }
        let o = parsed(
            r#"{"nav.git":{"mod":true,"alt":true,"shift":false,"code":"KeyY"},
                "nav.chat":null,
                "tab.next":{"mod":1,"alt":"","shift":[],"code":7},
                "tab.prev":[1],
                "nav.files":true,
                "nav.memory":"⌘M",
                "nav.cost":0}"#,
        );
        assert_eq!(o.resolve("nav.git"), Some(b(true, true, false, "KeyY")));
        // `null` is disabled.
        assert!(o.is_custom("nav.chat"));
        assert_eq!(o.resolve("nav.chat"), None);
        // `Boolean(…)` on each flag; a code that isn't a string is none.
        assert_eq!(o.resolve("tab.next"), Some(mods(true, false, true)));
        // An array value is an object to `typeof`: a binding with nothing.
        assert_eq!(o.resolve("tab.prev"), Some(mods(false, false, false)));
        // Any other value is dropped, and the default shows.
        for id in ["nav.files", "nav.memory", "nav.cost"] {
            assert!(!o.is_custom(id), "{id}");
            assert_eq!(o.resolve(id), action(id).unwrap().default, "{id}");
        }
        // A top-level array's entries are its indices.
        let o = parsed("[null]");
        assert!(o.is_custom("0"));
    }

    #[test]
    fn storage_is_the_ts_json() {
        let ts = r#"{"tab.next":{"mod":true,"alt":false,"shift":true,"code":"KeyN"},"nav.chat":null,"tab.selectByNumber":{"mod":true,"alt":true,"shift":false,"code":null}}"#;
        assert_eq!(parsed(ts).to_storage().as_deref(), Some(ts));
        let mut o = Overrides::default();
        assert_eq!(o.to_storage(), None);
        o.set("nav.git", Some(b(true, true, false, "KeyY")));
        o.set("nav.chat", None);
        assert_eq!(
            o.to_storage().as_deref(),
            Some(
                r#"{"nav.git":{"mod":true,"alt":true,"shift":false,"code":"KeyY"},"nav.chat":null}"#
            )
        );
        // A code the keymap doesn't know round-trips (and binds nothing).
        let odd = r#"{"nav.git":{"mod":true,"alt":false,"shift":false,"code":"F13"}}"#;
        let o = parsed(odd);
        assert_eq!(o.to_storage().as_deref(), Some(odd));
        let f13 = o.resolve("nav.git").unwrap();
        assert!(!bindable("nav.git", f13));
        assert!(keystrokes(f13, true).is_empty());
        assert!(std::ptr::eq(
            f13.code.unwrap(),
            parsed(odd).resolve("nav.git").unwrap().code.unwrap()
        ));
    }

    #[test]
    fn set_reset_and_reset_all_are_the_registry_s() {
        let mut o = Overrides::default();
        o.set("nav.git", Some(b(true, true, false, "KeyY")));
        o.set("nav.chat", None);
        o.set("tab.next", Some(b(true, false, false, "KeyJ")));
        // Setting the default drops the override.
        o.set("nav.git", Some(b(true, true, false, "KeyG")));
        assert!(!o.is_custom("nav.git"));
        // Disabling an action without a default is its default.
        o.set("window.zoom", None);
        assert!(!o.is_custom("window.zoom"));
        // Changing an override keeps its place.
        o.set("nav.chat", Some(b(true, true, false, "KeyU")));
        assert_eq!(
            o.0.keys().map(String::as_str).collect::<Vec<_>>(),
            ["nav.chat", "tab.next"]
        );
        o.edit(Edit::Reset("nav.chat"));
        assert_eq!(o.resolve("nav.chat"), Some(b(true, true, false, "KeyC")));
        o.edit(Edit::Reset("nope"));
        o.edit(Edit::Set("nav.git", None));
        assert_eq!(o.resolve("nav.git"), None);
        o.edit(Edit::ResetAll);
        assert!(o.is_empty());
        assert_eq!(o.resolve("nope"), None);
    }

    #[test]
    fn the_effective_bindings_take_the_overrides() {
        let none = Overrides::default();
        let all = effective(&none);
        assert_eq!(all.len(), shortcuts().len());
        let mut o = Overrides::default();
        o.set("nav.git", Some(b(true, true, false, "KeyY")));
        o.set("nav.chat", None);
        o.set("tab.selectByNumber", Some(mods(false, true, true)));
        o.0.insert("history.back".into(), Some(b(true, false, false, "KeyY")));
        let bound = effective(&o);
        assert_eq!(bound.len(), all.len() - 1, "nav.chat is off");
        assert!(bound.iter().all(|s| s.id != "nav.chat"));
        assert_eq!(
            binding_of("nav.git", &o),
            Some(b(true, true, false, "KeyY"))
        );
        assert_eq!(binding_of("nav.chat", &o), None);
        // The native shell's own take overrides too.
        assert_eq!(
            binding_of("history.back", &o),
            Some(b(true, false, false, "KeyY"))
        );
        // A modifier-only action keeps each digit and takes the modifiers.
        let digits: Vec<Binding> = bound
            .iter()
            .filter(|s| s.id == "tab.selectByNumber")
            .map(|s| s.binding)
            .collect();
        assert_eq!(digits.len(), 9);
        for (i, d) in digits.iter().enumerate() {
            let code = format!("Digit{}", i + 1);
            assert_eq!(*d, b(false, true, true, intern(&code)));
        }
        // The palette and the cheatsheet show the effective chord.
        let rows = palette_rows(true, &o);
        let chord = |id: &str| {
            rows.iter()
                .find(|r| r.id == id)
                .and_then(|r| r.chord.clone())
        };
        assert_eq!(chord("nav.git").as_deref(), Some("⌘⌥Y"));
        assert_eq!(chord("nav.chat"), None);
        assert_eq!(chord("tab.selectByNumber").as_deref(), Some("⌥⇧1…9"));
        assert_eq!(chord("nav.files").as_deref(), Some("⌘⌥F"));
    }

    #[test]
    fn collisions_are_the_registry_s() {
        let none = Overrides::default();
        // On macOS the TS defaults share one key: Electron's menu fires ⌥⌘I
        // for the developer tools, nav.assets' chord. Full screen is ⌃⌘F
        // (U18a5), apart from Find session's ⌘F; off macOS it is F11, and
        // the developer tools are Ctrl+Shift+I.
        assert_eq!(
            none.collisions_on(true),
            [(
                "mod+alt+KeyI".to_owned(),
                vec!["nav.assets", "view.toggleDevTools"]
            )]
        );
        assert!(none.collisions_on(false).is_empty());
        assert_eq!(none.collisions(), none.collisions_on(MAC));
        let mut o = Overrides::default();
        o.set("nav.git", Some(b(true, true, false, "KeyC")));
        o.set("view.toggleDevTools", None);
        assert_eq!(o.collides_with("nav.git"), ["nav.chat"]);
        assert_eq!(o.collides_with("nav.chat"), ["nav.git"]);
        assert!(o.collides_with("nav.assets").is_empty());
        assert!(o.collides_with("view.toggleDevTools").is_empty());
        assert!(o.collides_with("nav.findSession").is_empty());
        assert_eq!(o.collisions_on(true).len(), 1);
        assert_eq!(
            canonical_key(mods(true, false, true)),
            "mod+shift+(modifier-only)"
        );
    }

    #[test]
    fn overrides_become_keystrokes() {
        assert_eq!(
            keystrokes(b(true, false, true, "Slash"), true),
            ["cmd-shift-/", "cmd-?"]
        );
        assert_eq!(keystrokes(b(false, true, false, "Minus"), true), ["alt--"]);
        assert_eq!(
            keystrokes(b(true, false, true, "Minus"), false),
            ["ctrl-shift--", "ctrl-_"]
        );
        assert_eq!(keystrokes(b(true, false, false, "F5"), true), ["cmd-f5"]);
        assert_eq!(
            keystrokes(b(false, false, false, "PageDown"), true),
            ["pagedown"]
        );
        // Every key the keymap knows, with each modifier set, parses.
        for (code, _) in KEYS {
            for (cmd, alt, shift) in [
                (false, false, false),
                (true, false, false),
                (true, true, true),
                (false, false, true),
            ] {
                for mac in [true, false] {
                    let ks = keystrokes(b(cmd, alt, shift, code), mac);
                    assert!(!ks.is_empty(), "{code}");
                    for k in ks {
                        keystroke(&k);
                    }
                }
            }
        }
    }

    #[test]
    fn record_is_binding_from_event() {
        let chord = |s: &str| record(&keystroke(s));
        assert_eq!(
            chord("cmd-alt-y"),
            Recorded::Chord(b(true, true, false, "KeyY"))
        );
        // `mod` is ⌘ or Ctrl.
        assert_eq!(
            chord("ctrl-k"),
            Recorded::Chord(b(true, false, false, "KeyK"))
        );
        // A shifted character is its key with Shift.
        for s in ["cmd-shift-]", "cmd-}"] {
            assert_eq!(
                chord(s),
                Recorded::Chord(b(true, false, true, "BracketRight")),
                "{s}"
            );
        }
        assert_eq!(
            chord("alt-?"),
            Recorded::Chord(b(false, true, true, "Slash"))
        );
        assert_eq!(
            chord("cmd-A"),
            Recorded::Chord(b(true, false, true, "KeyA"))
        );
        assert_eq!(chord("f5"), Recorded::Chord(b(false, false, false, "F5")));
        // A bare modifier isn't a chord yet.
        for s in ["shift", "cmd", "alt", "ctrl"] {
            assert_eq!(chord(s), Recorded::Modifier, "{s}");
        }
        // A key without a code is reported with what was held.
        assert_eq!(
            chord("cmd-f13"),
            Recorded::Unknown {
                key: "f13".into(),
                mods: mods(true, false, false)
            }
        );
        // Every chord the keymap binds records back as itself.
        for (code, _) in KEYS {
            for (cmd, alt, shift) in [
                (true, false, false),
                (true, true, true),
                (false, true, true),
            ] {
                let binding = b(cmd, alt, shift, code);
                for k in keystrokes(binding, true) {
                    assert_eq!(record(&keystroke(&k)), Recorded::Chord(binding), "{k}");
                }
            }
        }
    }

    /// `defaultBinding`: full screen and the developer tools have a default
    /// of their own off macOS; every other action has one default.
    #[test]
    fn the_defaults_are_the_platforms() {
        let fs = action("window.toggleFullscreen").unwrap();
        let ctrl_cmd_f = Binding {
            ctrl: true,
            ..b(true, false, false, "KeyF")
        };
        assert_eq!(fs.default_for(true), Some(ctrl_cmd_f));
        assert_eq!(fs.default_for(false), Some(b(false, false, false, "F11")));
        let dt = action("view.toggleDevTools").unwrap();
        assert_eq!(dt.default_for(true), Some(b(true, true, false, "KeyI")));
        assert_eq!(dt.default_for(false), Some(b(true, false, true, "KeyI")));
        let split: Vec<&str> = REGISTRY
            .iter()
            .filter(|a| a.default_for(true) != a.default_for(false))
            .map(|a| a.id)
            .collect();
        assert_eq!(split, ["window.toggleFullscreen", "view.toggleDevTools"]);
        // An override wins on either platform; the default is read for the
        // platform asked.
        let none = Overrides::default();
        assert_eq!(none.resolve_on(fs.id, true), Some(ctrl_cmd_f));
        assert_eq!(
            none.resolve_on(fs.id, false),
            Some(b(false, false, false, "F11"))
        );
        assert_eq!(none.resolve(fs.id), fs.default_for(MAC));
        let mut o = Overrides::default();
        o.set(fs.id, Some(b(true, false, false, "KeyY")));
        assert_eq!(
            o.resolve_on(fs.id, false),
            Some(b(true, false, false, "KeyY"))
        );
        // Setting the platform's default drops the override.
        o.set(fs.id, fs.default_for(MAC));
        assert!(!o.is_custom(fs.id));
        // The palette shows the platform's chord.
        let chord = |mac: bool| {
            palette_rows(mac, &none)
                .into_iter()
                .find(|r| r.id == fs.id)
                .and_then(|r| r.chord)
        };
        assert_eq!(chord(true).as_deref(), Some("⌃⌘F"));
        assert_eq!(chord(false).as_deref(), Some("F11"));
    }

    /// The Control key apart from `mod`: its own part of the chord, the
    /// collision key, the keystrokes and the match.
    #[test]
    fn ctrl_is_the_control_key_apart_from_mod() {
        let ctrl_cmd_f = Binding {
            ctrl: true,
            ..b(true, false, false, "KeyF")
        };
        assert_eq!(format_binding(ctrl_cmd_f, true), "⌃⌘F");
        // Off macOS `mod` already is Ctrl: it shows once.
        assert_eq!(format_binding(ctrl_cmd_f, false), "Ctrl+F");
        assert_eq!(
            format_binding(
                Binding {
                    cmd: false,
                    ..ctrl_cmd_f
                },
                false
            ),
            "Ctrl+F"
        );
        assert_eq!(canonical_key(ctrl_cmd_f), "ctrl+mod+KeyF");
        assert_ne!(
            canonical_key(ctrl_cmd_f),
            canonical_key(b(true, false, false, "KeyF"))
        );
        assert_eq!(keystrokes(ctrl_cmd_f, true), ["ctrl-cmd-f"]);
        assert_eq!(keystrokes(ctrl_cmd_f, false), ["ctrl-f"]);
        for k in keystrokes(ctrl_cmd_f, true) {
            keystroke(&k);
        }
        // `matchBinding`: Control and ⌘ both down, nothing else.
        let hit = |bound: Binding, k: &str| {
            let mut o = Overrides::default();
            o.0.insert("nav.git".into(), Some(bound));
            matches("nav.git", &keystroke(k), &o)
        };
        assert!(hit(ctrl_cmd_f, "ctrl-cmd-f"));
        assert!(!hit(ctrl_cmd_f, "cmd-f"));
        assert!(!hit(ctrl_cmd_f, "ctrl-f"));
        assert!(!hit(ctrl_cmd_f, "ctrl-cmd-shift-f"));
        // A plain `mod` binding still takes ⌘ or Ctrl.
        let cmd_f = b(true, false, false, "KeyF");
        assert!(hit(cmd_f, "cmd-f"));
        assert!(hit(cmd_f, "ctrl-f"));
        // A bare key.
        let f11 = b(false, false, false, "F11");
        assert!(hit(f11, "f11"));
        assert!(!hit(f11, "ctrl-f11"));
    }

    /// U18a6: the cheatsheet leaves out what the native app doesn't have;
    /// the palette keeps every registry row, as the TS lists them.
    #[test]
    fn the_cheatsheet_leaves_out_the_electron_only_actions() {
        let none = Overrides::default();
        for mac in [true, false] {
            let all = palette_rows(mac, &none);
            let listed = cheatsheet_rows(mac, &none);
            assert_eq!(all.len(), REGISTRY.len());
            assert_eq!(listed.len(), REGISTRY.len() - 2);
            let gone: Vec<&str> = all
                .iter()
                .filter(|r| !listed.iter().any(|l| l.id == r.id))
                .map(|r| r.id.as_str())
                .collect();
            assert_eq!(gone, ["view.toggleDevTools", "view.reload"]);
        }
        assert!(!in_native_app("view.reload"));
        assert!(in_native_app("view.zoomIn"));
        assert!(in_native_app("window.toggleFullscreen"));
        // Neither has a handler or a menu item in the native app.
        for id in NOT_IN_NATIVE_APP {
            assert!(action(id).is_some(), "{id}");
            assert!(!rebindable(id), "{id}");
            for mac in [true, false] {
                assert!(crate::menu_bar::fixed_item(id, mac).is_none(), "{id}");
            }
        }
    }

    #[test]
    fn window_listener_shortcuts_also_bind_ctrl_on_mac() {
        assert_eq!(
            shortcut_keystrokes("view.focusMode", b(true, false, false, "Period"), true),
            ["cmd-.", "ctrl-."]
        );
        // Non-macOS already binds ctrl-; no duplicate.
        assert_eq!(
            shortcut_keystrokes("view.focusMode", b(true, false, false, "Period"), false),
            ["ctrl-."]
        );
        // Shifted punctuation includes both the shifted and typed forms for both cmd and ctrl.
        assert_eq!(
            shortcut_keystrokes("workspace.next", b(true, false, true, "BracketRight"), true),
            ["cmd-shift-]", "cmd-}", "ctrl-shift-]", "ctrl-}"]
        );
        assert_eq!(
            shortcut_keystrokes("workspace.go1", b(true, true, false, "Digit1"), true),
            ["cmd-alt-1", "ctrl-alt-1"]
        );
        assert_eq!(
            shortcut_keystrokes("nav.git", b(true, true, false, "KeyG"), true),
            ["cmd-alt-g", "ctrl-alt-g"]
        );
        assert_eq!(
            shortcut_keystrokes("nav.findSession", b(true, false, false, "KeyF"), true),
            ["cmd-f", "ctrl-f"]
        );
        // A non-mod override does not duplicate keystrokes.
        assert_eq!(
            shortcut_keystrokes("view.focusMode", b(false, true, false, "Period"), true),
            ["alt-."]
        );
        // Electron menu-owned shortcuts and native-only chords stay cmd-only on macOS
        // so they don't shadow macOS readline/composer Ctrl editing bindings.
        for id in [
            "tab.new",
            "tab.close",
            "tab.reopen",
            "tab.next",
            "tab.prev",
            "tab.last",
            "tab.go1",
            "tab.selectByNumber",
            "nav.commandPalette",
            "nav.toggleSidebar",
            "nav.cheatsheet",
            "app.preferences",
            "app.openWorkspace",
            "history.back",
            "history.forward",
            "view.appearance",
        ] {
            assert!(!binds_ctrl_on_mac(id), "{id} should be cmd-only on macOS");
        }
        // Every bound keystroke on macOS parses cleanly and has no (context, keystroke) collision.
        let mut seen = HashSet::new();
        for s in shortcuts() {
            let ks = shortcut_keystrokes(s.id, s.binding, true);
            assert!(!ks.is_empty(), "{}", s.id);
            for k in ks {
                keystroke(&k);
                assert!(
                    seen.insert((s.context, k.clone())),
                    "duplicate binding ({}, {k}) for {}",
                    s.context,
                    s.id
                );
            }
        }
    }
}
