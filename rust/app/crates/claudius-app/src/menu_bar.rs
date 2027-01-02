//! The app menu bar (U18a): `electron/menu.ts` as GPUI menus.
//!
//! [`model`] is the menu as a pure list: each menu's items in menu.ts's
//! order, with the label, the accelerator, whether it's enabled and the
//! [`Command`] it fires. It needs no window, so the tests check it against
//! menu.ts (`tests/fixtures/menu_golden.json`, from
//! `scripts/menu-golden.mjs`). [`install`] turns it into GPUI menus
//! (`cx.set_menus`); [`bind`] adds the chords of the items that aren't
//! shortcuts, and the app-wide handlers; [`on_actions`] adds the shell's.
//!
//! **One source of truth.** A menu item fires the same GPUI action as the
//! keyboard shortcut (`tab.new`'s item fires [`NewTab`](crate::shortcuts::NewTab),
//! handled on the shell's root as the chord is), and GPUI takes a menu
//! item's key equivalent from the keymap, so the accelerator the menu
//! shows is the chord that fires. GPUI hands a key to the window before
//! the menu: a chord the keymap handles never reaches the menu as well,
//! so nothing fires twice (menu.ts needs `useKeydownBinding` for that).
//! A user override (Settings → App shortcuts) rebinds the keymap
//! ([`shortcuts::apply`]), which calls [`refresh`]: the menu is built
//! again and shows the new chord.
//!
//! Native mapping of menu.ts's items:
//! - The macOS roles (About, Services, Hide, Hide Others, Show All, Undo …
//!   Select All, Minimize, Zoom, Bring All to Front, Toggle Full Screen)
//!   are GPUI calls or gpui-component's input actions, under Electron's
//!   role labels and accelerators. A menu named "Window" gets macOS's
//!   window list (the `window` role).
//! - Reload, Force Reload and Toggle Developer Tools are dropped: there is
//!   no page to reload and no web inspector.
//! - Actual Size, Zoom In and Zoom Out zoom every window as Electron's
//!   roles do (U18a1, [`crate::zoom`]): the level ±0.5 or 0, drawn at
//!   `1.2 ^ level`, handled app-wide so they reach every window.
//! - Quit is menu.ts's double press (`handleQuitChord`): the first shows
//!   the "Press again to quit" HUD for [`QUIT_WARNING_MS`], a second press
//!   inside it quits.
//! - The app menu's About (`role: "about"`) is AppKit's standard About
//!   panel, as Electron's role shows it, once the app's `main` installs
//!   [`AboutPanel`] (macOS; U18a4); Help → About Claudius is menu.ts's
//!   About dialog. Without the hook (tests, other platforms) both show the
//!   dialog.
//! - What's New opens `/release-notes` until the What's new window exists
//!   (U14e1).

use std::time::{Duration, Instant};

use claudius_a11y::{Live, Message, Messages as _, PaneExt as _};
use gpui_kit::component::input;
use gpui_kit::{
    Action, AnyElement, App, Context, Div, FontWeight, Global, InteractiveElement as _,
    IntoElement as _, KeyBinding, KeyBindingContextPredicate, Menu as GpuiMenu, MenuItem, OsAction,
    ParentElement as _, Styled as _, SystemMenuType, Window, deferred, div, px,
};

use crate::shell::{Confirm, OnYes, Shell, unasked};
use crate::shortcuts::{self, Binding, Overrides};

gpui_kit::actions!(
    menu,
    [
        AboutApp,
        HideApp,
        HideOthers,
        ShowAll,
        Quit,
        PasteAndMatchStyle,
        DeleteSelection,
        ResetZoom,
        ZoomIn,
        ZoomOut,
        ToggleFullscreen,
        Minimize,
        ZoomWindow,
        BringAllToFront,
        ShowMainWindow,
        CloseWindow,
        WhatsNew,
        OpenGitHub,
        ReportIssue,
        AboutClaudius,
    ]
);

/// Help → Claudius on GitHub.
pub const GITHUB_URL: &str = "https://github.com/filipegarcia/claudius";
/// Help → Report an issue.
pub const ISSUES_URL: &str = "https://github.com/filipegarcia/claudius/issues/new";
/// Where What's New goes until the What's new window exists (U14e1).
pub const WHATS_NEW_URL: &str = "/release-notes";
/// The quit chord's window (`QUIT_WARNING_MS`): a second press inside it
/// quits, and the HUD shows for as long.
pub const QUIT_WARNING_MS: u64 = 2500;
/// The app's name (`app.name`).
const APP: &str = "Claudius";

/// What a menu item does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    /// A shortcut-registry action (`send(id)`): the item fires the GPUI
    /// action the shortcut does.
    Shortcut(&'static str),
    /// The app menu's About (`role: "about"`).
    About,
    /// macOS's Services submenu.
    Services,
    Hide,
    HideOthers,
    /// `role: "unhide"`.
    ShowAll,
    /// The quit chord (`handleQuitChord`).
    Quit,
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    PasteAndMatchStyle,
    Delete,
    SelectAll,
    ResetZoom,
    ZoomIn,
    ZoomOut,
    ToggleFullscreen,
    Minimize,
    /// The window's zoom (`role: "zoom"`).
    Zoom,
    /// `role: "front"`.
    BringAllToFront,
    /// `role: "window"`: macOS lists the windows here.
    WindowList,
    /// `role: "close"` (not on macOS).
    Close,
    /// `send("app.whatsNew")`.
    WhatsNew,
    /// `shell.openExternal(GITHUB_URL)`.
    OpenGitHub,
    /// `shell.openExternal(ISSUES_URL)`.
    ReportIssue,
    /// Help → About Claudius (`dialog.showMessageBox`).
    AboutClaudius,
}

impl Command {
    /// The Electron role menu.ts gives the item, if it is one.
    pub fn role(self) -> Option<&'static str> {
        Some(match self {
            Command::About => "about",
            Command::Services => "services",
            Command::Hide => "hide",
            Command::HideOthers => "hideOthers",
            Command::ShowAll => "unhide",
            Command::Undo => "undo",
            Command::Redo => "redo",
            Command::Cut => "cut",
            Command::Copy => "copy",
            Command::Paste => "paste",
            Command::PasteAndMatchStyle => "pasteAndMatchStyle",
            Command::Delete => "delete",
            Command::SelectAll => "selectAll",
            Command::ResetZoom => "resetZoom",
            Command::ZoomIn => "zoomIn",
            Command::ZoomOut => "zoomOut",
            Command::ToggleFullscreen => "togglefullscreen",
            Command::Minimize => "minimize",
            Command::Zoom => "zoom",
            Command::BringAllToFront => "front",
            Command::WindowList => "window",
            Command::Close => "close",
            _ => return None,
        })
    }

    /// The GPUI action the item fires; `None` for the Services submenu and
    /// the window list, which macOS fills.
    pub fn action(self) -> Option<Box<dyn Action>> {
        Some(match self {
            Command::Shortcut(id) => return shortcut_action(id),
            Command::About => Box::new(AboutApp),
            Command::Services | Command::WindowList => return None,
            Command::Hide => Box::new(HideApp),
            Command::HideOthers => Box::new(HideOthers),
            Command::ShowAll => Box::new(ShowAll),
            Command::Quit => Box::new(Quit),
            Command::Undo => Box::new(input::Undo),
            Command::Redo => Box::new(input::Redo),
            Command::Cut => Box::new(input::Cut),
            Command::Copy => Box::new(input::Copy),
            Command::Paste => Box::new(input::Paste),
            Command::PasteAndMatchStyle => Box::new(PasteAndMatchStyle),
            Command::Delete => Box::new(DeleteSelection),
            Command::SelectAll => Box::new(input::SelectAll),
            Command::ResetZoom => Box::new(ResetZoom),
            Command::ZoomIn => Box::new(ZoomIn),
            Command::ZoomOut => Box::new(ZoomOut),
            Command::ToggleFullscreen => Box::new(ToggleFullscreen),
            Command::Minimize => Box::new(Minimize),
            Command::Zoom => Box::new(ZoomWindow),
            Command::BringAllToFront => Box::new(BringAllToFront),
            Command::Close => Box::new(CloseWindow),
            Command::WhatsNew => Box::new(WhatsNew),
            Command::OpenGitHub => Box::new(OpenGitHub),
            Command::ReportIssue => Box::new(ReportIssue),
            Command::AboutClaudius => Box::new(AboutClaudius),
        })
    }

    /// The shortcut-registry action (`SHORTCUT_ACTIONS`) the item stands
    /// for: a [`Command::Shortcut`]'s own, and for a role item the registry
    /// row that names the same thing (`window.minimize` is the Minimize
    /// role). The Settings card reads its menu-fixed rows from here
    /// ([`fixed_item`]). No wildcard arm: a new command has to say.
    pub fn registry_id(self) -> Option<&'static str> {
        match self {
            Command::Shortcut(id) => Some(id),
            Command::Quit => Some("app.quit"),
            Command::Minimize => Some("window.minimize"),
            Command::Zoom => Some("window.zoom"),
            Command::ToggleFullscreen => Some("window.toggleFullscreen"),
            Command::ResetZoom => Some("view.zoomReset"),
            Command::ZoomIn => Some("view.zoomIn"),
            Command::ZoomOut => Some("view.zoomOut"),
            Command::About
            | Command::Services
            | Command::Hide
            | Command::HideOthers
            | Command::ShowAll
            | Command::Undo
            | Command::Redo
            | Command::Cut
            | Command::Copy
            | Command::Paste
            | Command::PasteAndMatchStyle
            | Command::Delete
            | Command::SelectAll
            | Command::BringAllToFront
            | Command::WindowList
            | Command::Close
            | Command::WhatsNew
            | Command::OpenGitHub
            | Command::ReportIssue
            | Command::AboutClaudius => None,
        }
    }

    /// macOS's own handling of the item, where AppKit has one.
    fn os_action(self) -> Option<OsAction> {
        match self {
            Command::Undo => Some(OsAction::Undo),
            Command::Redo => Some(OsAction::Redo),
            Command::Cut => Some(OsAction::Cut),
            Command::Copy => Some(OsAction::Copy),
            Command::Paste => Some(OsAction::Paste),
            Command::SelectAll => Some(OsAction::SelectAll),
            _ => None,
        }
    }

    /// Whether the keymap gets the item's chord from here: the items that
    /// are neither shortcuts (the shortcuts bind their own, with the
    /// overrides) nor the text inputs' own editing keys.
    fn binds_here(self) -> bool {
        !matches!(
            self,
            Command::Shortcut(_)
                | Command::Undo
                | Command::Redo
                | Command::Cut
                | Command::Copy
                | Command::Paste
                | Command::SelectAll
        )
    }
}

/// The GPUI action of a registry id the shell binds.
pub fn shortcut_action(id: &str) -> Option<Box<dyn Action>> {
    shortcuts::shortcuts()
        .into_iter()
        .find(|s| s.id == id)
        .map(|s| (s.action)())
}

/// An accelerator: the modifiers and the key, the key as Electron names it
/// (`T`, `,`, `Right`, `F4`). On macOS `cmd` is ⌘ and `ctrl` is ⌃;
/// elsewhere `mod` is Ctrl, so `cmd` is never set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Accel {
    pub cmd: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub key: String,
}

impl Accel {
    fn new(cmd: bool, ctrl: bool, alt: bool, shift: bool, key: &str) -> Accel {
        Accel {
            cmd,
            ctrl,
            alt,
            shift,
            key: key.to_owned(),
        }
    }

    /// `mod` + key: ⌘ on macOS, Ctrl elsewhere (`CommandOrControl+…`).
    fn cmd_or_ctrl(mac: bool, alt: bool, shift: bool, key: &str) -> Accel {
        Accel::new(mac, !mac, alt, shift, key)
    }

    /// A shortcut binding's accelerator (`toElectronAccelerator`, with the
    /// keys it has no token for added: the native menu can show them).
    /// `None` for a modifier-only binding or a key the keymap can't bind.
    /// The binding's own ⌃ (`ctrl`) is Control (off macOS, `mod`'s key).
    pub fn from_binding(b: Binding, mac: bool) -> Option<Accel> {
        let key = key_token(b.code?)?;
        let mut a = Accel::cmd_or_ctrl(mac, b.alt, b.shift, key).with_cmd(b.cmd, mac);
        a.ctrl |= b.ctrl;
        Some(a)
    }

    fn with_cmd(mut self, on: bool, mac: bool) -> Accel {
        if mac {
            self.cmd = on;
        } else {
            self.ctrl = on;
        }
        self
    }

    /// An Electron accelerator string (`CommandOrControl+Shift+T`,
    /// `Alt+Cmd+I`), read for the platform: `CommandOrControl` is ⌘ on
    /// macOS and Ctrl elsewhere. Case-insensitive, in any order.
    pub fn parse(s: &str, mac: bool) -> Option<Accel> {
        let mut a = Accel::new(false, false, false, false, "");
        let parts: Vec<&str> = s.split('+').collect();
        let (key, mods) = parts.split_last()?;
        for m in mods {
            match m.to_ascii_lowercase().as_str() {
                "commandorcontrol" | "cmdorctrl" => {
                    if mac {
                        a.cmd = true;
                    } else {
                        a.ctrl = true;
                    }
                }
                "command" | "cmd" | "super" | "meta" => a.cmd = true,
                "control" | "ctrl" => a.ctrl = true,
                "alt" | "option" => a.alt = true,
                "shift" => a.shift = true,
                _ => return None,
            }
        }
        a.key = match *key {
            "" => return None,
            "Plus" | "plus" => "=".to_owned(),
            k if k.len() == 1 => k.to_ascii_uppercase(),
            k => k.to_owned(),
        };
        Some(a)
    }

    /// The GPUI keystroke (`cmd-shift-t`, `ctrl-cmd-f`).
    pub fn keystroke(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.ctrl {
            parts.push("ctrl".into());
        }
        if self.alt {
            parts.push("alt".into());
        }
        if self.shift {
            parts.push("shift".into());
        }
        if self.cmd {
            parts.push("cmd".into());
        }
        let key = match self.key.as_str() {
            "Return" => "enter".to_owned(),
            "Esc" => "escape".to_owned(),
            k => k.to_ascii_lowercase(),
        };
        parts.push(key);
        parts.join("-")
    }
}

/// `codeToAcceleratorToken`, plus the keys the native keymap binds that it
/// has no token for (F1–F12 and the navigation keys).
pub fn key_token(code: &str) -> Option<&str> {
    if let Some(k) = code.strip_prefix("Key") {
        return Some(k);
    }
    if let Some(d) = code.strip_prefix("Digit") {
        return Some(d);
    }
    Some(match code {
        "ArrowLeft" => "Left",
        "ArrowRight" => "Right",
        "ArrowUp" => "Up",
        "ArrowDown" => "Down",
        "BracketLeft" => "[",
        "BracketRight" => "]",
        "Comma" => ",",
        "Period" => ".",
        "Slash" => "/",
        "Backslash" => "\\",
        "Semicolon" => ";",
        "Quote" => "'",
        "Backquote" => "`",
        "Minus" => "-",
        "Equal" => "=",
        "Space" => "Space",
        "Enter" => "Return",
        "Escape" => "Esc",
        "Tab" => "Tab",
        "Backspace" => "Backspace",
        "Delete" => "Delete",
        "Home" => "Home",
        "End" => "End",
        "PageUp" => "PageUp",
        "PageDown" => "PageDown",
        f if f.len() <= 3
            && f.starts_with('F')
            && f[1..].parse::<u8>().is_ok_and(|n| (1..=12).contains(&n)) =>
        {
            f
        }
        _ => return None,
    })
}

/// A menu item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub label: String,
    pub accel: Option<Accel>,
    pub enabled: bool,
    pub command: Command,
}

/// A menu entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Item(Item),
    Separator,
}

/// A top-level menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Menu {
    /// The title, without menu.ts's `&` mnemonic.
    pub label: &'static str,
    pub entries: Vec<Entry>,
}

impl Menu {
    /// The menu's items, separators left out.
    pub fn items(&self) -> impl Iterator<Item = &Item> {
        self.entries.iter().filter_map(|e| match e {
            Entry::Item(i) => Some(i),
            Entry::Separator => None,
        })
    }
}

/// An item with a fixed accelerator (a role's, or menu.ts's literal one).
fn fixed(label: &str, accel: Option<Accel>, command: Command) -> Entry {
    Entry::Item(Item {
        label: label.to_owned(),
        accel,
        enabled: true,
        command,
    })
}

/// A registry-dispatched item (`accelFor(accelerators, id, fallback)`): its
/// accelerator is the action's effective binding, so a user override shows,
/// and a disabled action shows none.
fn shortcut(label: &str, id: &'static str, mac: bool, overrides: &Overrides) -> Entry {
    Entry::Item(Item {
        label: label.to_owned(),
        accel: overrides
            .resolve_on(id, mac)
            .and_then(|b| Accel::from_binding(b, mac)),
        enabled: true,
        command: Command::Shortcut(id),
    })
}

/// The menu bar (`installAppMenu`'s template), for macOS (`mac`) or not,
/// under the user's overrides.
pub fn model(mac: bool, overrides: &Overrides) -> Vec<Menu> {
    let cc = |alt, shift, key| Some(Accel::cmd_or_ctrl(mac, alt, shift, key));
    let sep = || Entry::Separator;
    let mut menus = Vec::new();
    if mac {
        menus.push(Menu {
            label: APP,
            entries: vec![
                fixed(&format!("About {APP}"), None, Command::About),
                sep(),
                shortcut("Settings\u{2026}", "app.preferences", mac, overrides),
                sep(),
                fixed("Services", None, Command::Services),
                sep(),
                fixed(
                    &format!("Hide {APP}"),
                    Some(Accel::new(true, false, false, false, "H")),
                    Command::Hide,
                ),
                fixed(
                    "Hide Others",
                    Some(Accel::new(true, false, true, false, "H")),
                    Command::HideOthers,
                ),
                fixed("Show All", None, Command::ShowAll),
                sep(),
                fixed(
                    &format!("Quit {APP}"),
                    Some(Accel::new(true, false, false, false, "Q")),
                    Command::Quit,
                ),
            ],
        });
    }
    let mut file = vec![
        shortcut("New Tab", "tab.new", mac, overrides),
        shortcut(
            "Open Workspace\u{2026}",
            "app.openWorkspace",
            mac,
            overrides,
        ),
        shortcut("Reopen Closed Tab", "tab.reopen", mac, overrides),
        sep(),
        shortcut("Close Tab", "tab.close", mac, overrides),
    ];
    if !mac {
        file.extend([
            sep(),
            shortcut("Settings", "app.preferences", mac, overrides),
            sep(),
            fixed(
                &format!("Quit {APP}"),
                Some(Accel::new(false, true, false, false, "Q")),
                Command::Quit,
            ),
        ]);
    }
    menus.push(Menu {
        label: "File",
        entries: file,
    });
    let mut edit = vec![
        fixed("Undo", cc(false, false, "Z"), Command::Undo),
        fixed("Redo", cc(false, true, "Z"), Command::Redo),
        sep(),
        fixed("Cut", cc(false, false, "X"), Command::Cut),
        fixed("Copy", cc(false, false, "C"), Command::Copy),
        fixed("Paste", cc(false, false, "V"), Command::Paste),
    ];
    if mac {
        edit.extend([
            fixed(
                "Paste and Match Style",
                cc(true, true, "V"),
                Command::PasteAndMatchStyle,
            ),
            fixed("Delete", None, Command::Delete),
            fixed("Select All", cc(false, false, "A"), Command::SelectAll),
        ]);
    } else {
        edit.extend([
            fixed("Delete", None, Command::Delete),
            sep(),
            fixed("Select All", cc(false, false, "A"), Command::SelectAll),
        ]);
    }
    menus.push(Menu {
        label: "Edit",
        entries: edit,
    });
    // Reload, Force Reload and Toggle Developer Tools (and the separator
    // after them) are Electron's: dropped. The zoom items are the roles
    // with menu.ts's accelerators (U18a1).
    let zoom = |label: &str, key, command| fixed(label, cc(false, false, key), command);
    menus.push(Menu {
        label: "View",
        entries: vec![
            zoom("Actual Size", "0", Command::ResetZoom),
            zoom("Zoom In", "=", Command::ZoomIn),
            zoom("Zoom Out", "-", Command::ZoomOut),
            sep(),
            fixed(
                "Toggle Full Screen",
                Some(if mac {
                    Accel::new(true, true, false, false, "F")
                } else {
                    Accel::new(false, false, false, false, "F11")
                }),
                Command::ToggleFullscreen,
            ),
            sep(),
            shortcut(
                "Command Palette\u{2026}",
                "nav.commandPalette",
                mac,
                overrides,
            ),
            shortcut("Toggle Sidebar", "nav.toggleSidebar", mac, overrides),
            shortcut("Keyboard Shortcuts", "nav.cheatsheet", mac, overrides),
        ],
    });
    let mut tab = vec![
        shortcut("Next Tab", "tab.next", mac, overrides),
        shortcut("Previous Tab", "tab.prev", mac, overrides),
        sep(),
    ];
    for (i, id) in [
        "tab.go1", "tab.go2", "tab.go3", "tab.go4", "tab.go5", "tab.go6", "tab.go7", "tab.go8",
    ]
    .into_iter()
    .enumerate()
    {
        tab.push(shortcut(
            &format!("Go to Tab {}", i + 1),
            id,
            mac,
            overrides,
        ));
    }
    tab.push(shortcut("Last Tab", "tab.last", mac, overrides));
    menus.push(Menu {
        label: "Tab",
        entries: tab,
    });
    let mut window = vec![fixed("Minimize", cc(false, false, "M"), Command::Minimize)];
    if mac {
        window.extend([
            fixed("Zoom", None, Command::Zoom),
            sep(),
            fixed("Bring All to Front", None, Command::BringAllToFront),
            sep(),
            fixed("Window", None, Command::WindowList),
        ]);
    } else {
        window.push(fixed(
            "Close",
            Some(Accel::new(false, false, true, false, "F4")),
            Command::Close,
        ));
    }
    menus.push(Menu {
        label: "Window",
        entries: window,
    });
    menus.push(Menu {
        label: "Help",
        entries: vec![
            fixed(&format!("What's New in {APP}"), None, Command::WhatsNew),
            sep(),
            fixed(&format!("{APP} on GitHub"), None, Command::OpenGitHub),
            fixed("Report an issue", None, Command::ReportIssue),
            sep(),
            fixed(&format!("About {APP}"), None, Command::AboutClaudius),
        ],
    });
    menus
}

/// The menu item that owns registry action `id` with a chord of its own (a
/// role's, or menu.ts's literal one), which no override reaches: Quit, the
/// window items and the zoom items. `None` for an action the menu
/// dispatches through the registry (its chord follows the overrides) and
/// for one the menu doesn't have.
pub fn fixed_item(id: &str, mac: bool) -> Option<Item> {
    model(mac, &Overrides::default())
        .iter()
        .flat_map(|m| m.items().cloned().collect::<Vec<_>>())
        .find(|i| !matches!(i.command, Command::Shortcut(_)) && i.command.registry_id() == Some(id))
}

/// The model as GPUI menus. The key equivalents GPUI shows come from the
/// keymap (each action's binding), which is why [`bind`] binds the fixed
/// chords and [`refresh`] runs after an override.
pub fn gpui_menus(model: &[Menu]) -> Vec<GpuiMenu> {
    model
        .iter()
        .map(|m| GpuiMenu {
            name: m.label.into(),
            items: m
                .entries
                .iter()
                .filter_map(|e| match e {
                    Entry::Separator => Some(MenuItem::separator()),
                    Entry::Item(i) if i.command == Command::Services => Some(MenuItem::os_submenu(
                        i.label.clone(),
                        SystemMenuType::Services,
                    )),
                    Entry::Item(i) => Some(MenuItem::Action {
                        name: i.label.clone().into(),
                        action: i.command.action()?,
                        os_action: i.command.os_action(),
                        checked: false,
                        disabled: !i.enabled,
                    }),
                })
                .collect(),
            disabled: false,
        })
        .collect()
}

/// The menu bar is in place (so [`refresh`] rebuilds it): how many times
/// it was set.
struct Installed(usize);

impl Global for Installed {}

/// Sets the menu bar, under the overrides the keymap is under.
pub fn install(cx: &mut App) {
    let menus = model(cfg!(target_os = "macos"), shortcuts::active(cx));
    let times = cx.try_global::<Installed>().map_or(0, |i| i.0);
    cx.set_global(Installed(times + 1));
    let mut menus = gpui_menus(&menus);
    // The way back to a closed main window while another one is open
    // (GF536); menu.ts has none.
    if crate::main_window::is_closed(cx)
        && let Some(window) = menus.iter_mut().find(|m| m.name == "Window")
    {
        window.items.push(MenuItem::separator());
        window
            .items
            .push(MenuItem::action("Main Window", ShowMainWindow));
    }
    cx.set_menus(menus);
    #[cfg(target_os = "macos")]
    crate::native_undo::menu_was_set();
}

/// Builds the menu bar again (after the keymap changed), if it is set.
pub fn refresh(cx: &mut App) {
    if cx.has_global::<Installed>() {
        install(cx);
    }
}

/// How many times the menu bar was set (GPUI reads the key equivalents
/// from the keymap only then; the tests' witness of a rebuild).
pub fn installs(cx: &App) -> usize {
    cx.try_global::<Installed>().map_or(0, |i| i.0)
}

/// The chords of the items that aren't shortcuts or the inputs' editing
/// keys, in the shell's key context, each to its item's action. Bound
/// before the shortcuts, so a shortcut on the same chord (`nav.hooks` is
/// ⌘⌥H, as Hide Others) wins it and the item keeps it for the menu's
/// display and a click.
pub fn fixed_bindings(mac: bool) -> Vec<(String, Command)> {
    model(mac, &Overrides::default())
        .iter()
        .flat_map(|m| m.items().cloned().collect::<Vec<_>>())
        .filter(|i| i.command.binds_here())
        .filter_map(|i| Some((i.accel?.keystroke(), i.command)))
        .collect()
}

/// The fixed chords' bindings in the key context `context`.
pub fn bindings_in(context: &str, mac: bool, cx: &App) -> Vec<KeyBinding> {
    let context = std::rc::Rc::new(
        KeyBindingContextPredicate::parse(context).expect("a context is a predicate"),
    );
    fixed_bindings(mac)
        .into_iter()
        .filter_map(|(keys, command)| {
            let action = command.action()?;
            KeyBinding::load(&keys, action, Some(context.clone()), false, None, cx).ok()
        })
        .collect()
}

/// Closes the window in front if it is a Git file window or the in-app
/// browser's (GF350): with the keyboard in its page, nothing in that window has
/// GPUI's focus, and its own handlers hear nothing. Deferred: it is being
/// updated.
fn close_front(cx: &mut App) {
    if let Some(window) = cx.active_window() {
        let browser = window
            .downcast::<claudius_webview::browser::BrowserView>()
            .is_some();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                if browser {
                    window.remove_window();
                } else {
                    claudius_git::view::GitScreen::close_file_window(window, cx)
                }
            });
        });
    }
}

/// Binds the fixed chords and the app-wide handlers (the ones that need no
/// window: quitting, hiding, the links). Call once from `init`, before
/// [`shortcuts::bind`].
pub fn bind(cx: &mut App) {
    let mac = cfg!(target_os = "macos");
    cx.bind_keys(bindings_in(shortcuts::CONTEXT, mac, cx));
    if !mac {
        // No menu bar serves the other windows there (GF348).
        cx.bind_keys(bindings_in(shortcuts::WINDOW_CONTEXT, mac, cx));
    }
    // A Git file window or a browser window in front (the others close
    // themselves).
    cx.on_action(|_: &shortcuts::CloseTab, cx| close_front(cx));
    cx.on_action(|_: &CloseWindow, cx| close_front(cx));
    cx.on_action(|_: &Quit, cx| quit_pressed(cx));
    cx.on_action(|_: &HideApp, cx| cx.hide());
    cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
    cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
    cx.on_action(|_: &BringAllToFront, cx| cx.activate(true));
    cx.on_action(|_: &ShowMainWindow, cx| crate::main_window::show_main(cx));
    // View's zoom items zoom every window (U18a1), from whichever window
    // has the focus, as Electron's per-host zoom does.
    cx.on_action(|_: &ResetZoom, cx| crate::zoom::step(crate::zoom::Step::Reset, cx));
    cx.on_action(|_: &ZoomIn, cx| crate::zoom::step(crate::zoom::Step::In, cx));
    cx.on_action(|_: &ZoomOut, cx| crate::zoom::step(crate::zoom::Step::Out, cx));
    // The main window's own handlers come first; these are for a pop-out, a
    // Git file window or the in-app browser in front.
    cx.on_action(|_: &Minimize, cx| in_front(|w, _| w.minimize_window(), cx));
    cx.on_action(|_: &ZoomWindow, cx| in_front(|w, _| w.zoom_window(), cx));
    cx.on_action(|_: &ToggleFullscreen, cx| in_front(|w, _| w.toggle_fullscreen(), cx));
    cx.on_action(|_: &PasteAndMatchStyle, cx| in_front(paste_plain, cx));
    cx.on_action(|_: &DeleteSelection, cx| in_front(delete, cx));
    use crate::main_window::run;
    cx.on_action(|_: &shortcuts::OpenSettings, cx| {
        run(|s, _, cx| s.navigate(crate::route::Route::Settings, cx), cx)
    });
    cx.on_action(|_: &shortcuts::OpenWorkspace, cx| run(|s, _, cx| s.open_new_workspace(cx), cx));
    cx.on_action(|_: &shortcuts::ToggleCommandPalette, cx| {
        run(
            |s, window, cx| {
                // Left open behind the other window, it is just shown.
                if s.overlay_kind() != Some(crate::overlays::OverlayKind::Palette) {
                    s.toggle_command_palette(window, cx);
                }
            },
            cx,
        )
    });
    cx.on_action(|_: &WhatsNew, cx| run(|s, window, cx| s.open_whats_new(window, cx), cx));
    cx.on_action(
        |_: &AboutApp, cx| match cx.try_global::<AboutPanel>().copied() {
            Some(AboutPanel(show)) => show(cx),
            None => run(|s, _, cx| about(s, cx), cx),
        },
    );
    cx.on_action(|_: &AboutClaudius, cx| run(|s, _, cx| about(s, cx), cx));
    cx.on_action(|_: &OpenGitHub, cx| {
        crate::link_target::open(GITHUB_URL, cx);
    });
    cx.on_action(|_: &ReportIssue, cx| {
        crate::link_target::open(ISSUES_URL, cx);
    });
}

/// Runs `f` on the window in front. Deferred: it is being updated.
fn in_front(f: impl FnOnce(&mut Window, &mut App) + 'static, cx: &mut App) {
    if let Some(window) = cx.active_window() {
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| f(window, cx));
        });
    }
}

/// Paste and Match Style: a web page that has the keyboard pastes as plain
/// text, else the focused field pastes (plain text has no style to match).
pub(crate) fn paste_plain(window: &mut Window, cx: &mut App) {
    if !to_page(PageEdit::PastePlain) {
        window.dispatch_action(Box::new(input::Paste), cx);
    }
}

/// The role's Delete: a web page's own, else the focused field deletes
/// forward (its own `input::Delete` is bound to the Delete key, which the menu
/// would show; Electron's role shows none).
pub(crate) fn delete(window: &mut Window, cx: &mut App) {
    if !to_page(PageEdit::Delete) {
        window.dispatch_action(Box::new(input::Delete), cx);
    }
}

enum PageEdit {
    PastePlain,
    Delete,
}

/// Sends `edit` to what AppKit says has the keyboard: a web page answers
/// these, GPUI's own view doesn't.
#[cfg(target_os = "macos")]
fn to_page(edit: PageEdit) -> bool {
    use objc2::sel;
    let Some(main) = objc2::MainThreadMarker::new() else {
        return false;
    };
    let action = match edit {
        PageEdit::PastePlain => sel!(pasteAsPlainText:),
        PageEdit::Delete => sel!(delete:),
    };
    let app = objc2_app_kit::NSApplication::sharedApplication(main);
    let Some(first) = app.keyWindow().and_then(|w| w.firstResponder()) else {
        return false;
    };
    // SAFETY: both actions take one sender, which may be nil.
    unsafe { first.tryToPerform_with(action, None) }
}

#[cfg(not(target_os = "macos"))]
fn to_page(_: PageEdit) -> bool {
    false
}

/// The shell's handlers for the items that act on it or on its window.
pub(crate) fn on_actions(el: Div, cx: &mut Context<Shell>) -> Div {
    el.on_action(unasked(cx, |this, _: &shortcuts::OpenWorkspace, _, cx| {
        this.open_new_workspace(cx)
    }))
    // View → Toggle Sidebar and its chord (`nav.toggleSidebar`, U18a2):
    // the left navigation rail hides or shows, remembered in the store.
    .on_action(unasked(cx, |this, _: &shortcuts::ToggleSidebar, _, cx| {
        this.toggle_sidebar(cx)
    }))
    .on_action(unasked(cx, |this, _: &WhatsNew, window, cx| {
        this.open_whats_new(window, cx)
    }))
    .on_action(cx.listener(|this: &mut Shell, _: &AboutApp, _, cx| about_app(this, cx)))
    .on_action(cx.listener(|this: &mut Shell, _: &AboutClaudius, _, cx| about(this, cx)))
    .on_action(cx.listener(|_: &mut Shell, _: &Minimize, window, _| window.minimize_window()))
    .on_action(cx.listener(|_: &mut Shell, _: &ZoomWindow, window, _| window.zoom_window()))
    .on_action(
        cx.listener(|_: &mut Shell, _: &ToggleFullscreen, window, _| window.toggle_fullscreen()),
    )
    // Not the shell's own listener: the close reads the shell.
    .on_action(|_: &CloseWindow, window, cx| crate::main_window::close(window, cx))
    .on_action(
        cx.listener(|_: &mut Shell, _: &PasteAndMatchStyle, window, cx| paste_plain(window, cx)),
    )
    .on_action(cx.listener(|_: &mut Shell, _: &DeleteSelection, window, cx| delete(window, cx)))
}

/// The About dialog's text (menu.ts's `detail`): the version, without
/// Electron's runtime lines.
pub fn about_detail() -> String {
    format!("Version {}", crate::VERSION_DISPLAY.trim_start_matches('v'))
}

/// menu.ts's About dialog: `message` "Claudius", the version, one OK.
/// Nothing while another question is open.
fn about(shell: &mut Shell, cx: &mut Context<Shell>) {
    if shell.confirm.is_none() {
        shell.confirm = Some(Confirm {
            message: format!("{APP}\n{}", about_detail()),
            yes: OnYes::About,
        });
        cx.notify();
    }
}

/// The packaged Electron app's copyright line: electron-builder.yml's
/// `copyright: Copyright (c) ${author}`, with package.json's `author`.
pub const COPYRIGHT: &str = "Copyright (c) Claudius Network";

/// What the app menu's About shows in place of [`about`]'s dialog: AppKit's
/// standard About panel ([`show_standard_about_panel`]), installed by the
/// app's `main` on macOS. Tests and other platforms have none.
#[derive(Clone, Copy)]
pub struct AboutPanel(pub fn(&mut App));

impl Global for AboutPanel {}

/// Installs the app menu's About panel (see [`AboutPanel`]).
pub fn set_about_panel(show: fn(&mut App), cx: &mut App) {
    cx.set_global(AboutPanel(show));
}

/// The app menu's About (`role: "about"`): Electron shows the standard
/// About panel (`app.showAboutPanel()`); without one, menu.ts's dialog.
fn about_app(shell: &mut Shell, cx: &mut Context<Shell>) {
    match cx.try_global::<AboutPanel>().copied() {
        Some(AboutPanel(show)) => show(cx),
        None => about(shell, cx),
    }
}

/// The standard About panel's options, as `(key, value)`: Electron sets none
/// (no `app.setAboutPanelOptions`), so AppKit reads the packaged app's
/// Info.plist, where electron-builder writes the product name
/// (`CFBundleName`), the version as both `CFBundleShortVersionString` and
/// `CFBundleVersion` (`buildVersion` defaults to it) and the copyright
/// (`NSHumanReadableCopyright`). The native app passes the same values, as
/// a bare binary has no such Info.plist. The keys are AppKit's
/// `NSAboutPanelOption*` strings; "Copyright" has no constant (macOS 10.13+).
pub fn about_panel_options() -> [(&'static str, String); 4] {
    let version = crate::VERSION_DISPLAY.trim_start_matches('v').to_string();
    [
        ("ApplicationName", APP.to_string()),
        ("ApplicationVersion", version.clone()),
        ("Version", version),
        ("Copyright", COPYRIGHT.to_string()),
    ]
}

/// [`about_panel_options`] as the dictionary AppKit takes.
#[cfg(target_os = "macos")]
pub fn about_panel_dictionary() -> objc2::rc::Retained<
    objc2_foundation::NSDictionary<objc2_foundation::NSString, objc2::runtime::AnyObject>,
> {
    use objc2_foundation::{NSDictionary, NSString};
    let options = about_panel_options();
    let keys: Vec<_> = options.iter().map(|(k, _)| NSString::from_str(k)).collect();
    let values: Vec<_> = options.iter().map(|(_, v)| NSString::from_str(v)).collect();
    let keys: Vec<&NSString> = keys.iter().map(|k| &**k).collect();
    let values: Vec<&objc2::runtime::AnyObject> = values.iter().map(|v| v.as_ref()).collect();
    NSDictionary::from_slices(&keys, &values)
}

/// AppKit's standard About panel with [`about_panel_options`]
/// (`orderFrontStandardAboutPanelWithOptions:`, what Electron's
/// `app.showAboutPanel()` calls). Menu actions run on the main thread.
#[cfg(target_os = "macos")]
pub fn show_standard_about_panel(_cx: &mut App) {
    let Some(mtm) = objc2::MainThreadMarker::new() else {
        return;
    };
    let app = objc2_app_kit::NSApplication::sharedApplication(mtm);
    let options = about_panel_dictionary();
    // SAFETY: the dictionary's keys are AppKit's option keys and its values
    // the NSStrings they take.
    unsafe { app.orderFrontStandardAboutPanelWithOptions(&options) };
}

// ---- the quit chord -------------------------------------------------------

/// What a press of the quit chord does (`handleQuitChord`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuitStep {
    /// The first press: arm, and show the HUD.
    Warn,
    /// A second press inside [`QUIT_WARNING_MS`]: quit.
    Quit,
}

/// `quitArmedAt`: when the chord was armed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct QuitChord {
    armed_at: Option<Instant>,
}

impl QuitChord {
    /// A press at `now`: quits inside the window (`<=`, as the TS), else
    /// (re-)arms. menu.ts's timer that disarms after the window changes
    /// nothing a press can see, so there is none.
    pub fn press(&mut self, now: Instant) -> QuitStep {
        match self.armed_at {
            Some(at) if now.duration_since(at) <= Duration::from_millis(QUIT_WARNING_MS) => {
                self.armed_at = None;
                QuitStep::Quit
            }
            _ => {
                self.armed_at = Some(now);
                QuitStep::Warn
            }
        }
    }
}

/// The chord and the HUD (`QuitWarningToast`), app-wide as the TS's main
/// process state is.
#[derive(Default)]
struct QuitState {
    chord: QuitChord,
    /// The warning on screen: which one (a re-trigger restarts the timer).
    hud: Option<u64>,
    warnings: u64,
    /// The quits asked for (the headless tests' witness: the test
    /// platform's quit does nothing).
    quits: usize,
}

impl Global for QuitState {}

/// The quit the chord asked for, with nothing unsaved left to ask about.
pub(crate) fn quit(cx: &mut App) {
    cx.default_global::<QuitState>().quits += 1;
    cx.quit();
}

fn quit_pressed(cx: &mut App) {
    let now = cx.background_executor().now();
    let state = cx.default_global::<QuitState>();
    match state.chord.press(now) {
        QuitStep::Quit => {
            state.hud = None;
            if !crate::unsaved::ask(crate::unsaved::Leaving::QuitKeys, cx) {
                crate::at_work::answered(cx);
                quit(cx);
            }
        }
        QuitStep::Warn => {
            state.warnings += 1;
            let shown = state.warnings;
            state.hud = Some(shown);
            cx.refresh_windows();
            let timer = cx
                .background_executor()
                .timer(Duration::from_millis(QUIT_WARNING_MS));
            cx.spawn(async move |cx| {
                timer.await;
                cx.update(|cx| {
                    let state = cx.default_global::<QuitState>();
                    if state.hud == Some(shown) {
                        state.hud = None;
                        cx.refresh_windows();
                    }
                });
            })
            .detach();
        }
    }
}

/// Whether the "Press again to quit" HUD is up.
pub fn quit_hud_shown(cx: &App) -> bool {
    cx.try_global::<QuitState>()
        .is_some_and(|q| q.hud.is_some())
}

/// How many quits the chord asked for.
pub fn quit_requests(cx: &App) -> usize {
    cx.try_global::<QuitState>().map_or(0, |q| q.quits)
}

/// The quit warning's paint layer: over every other deferred one (the
/// menus' 1, the dialogs' 2 and 3), as the TS's `z-[200]` is over the
/// `z-50` drawer and dialogs.
pub const QUIT_HUD_PRIORITY: usize = 200;

/// `QuitWarningToast`: centred over the window, clicks pass through, drawn
/// over everything (`z-[200]`, [`QUIT_HUD_PRIORITY`]).
pub(crate) fn quit_hud(theme: claudius_gpui_theme::ThemeName, cx: &App) -> Option<AnyElement> {
    if !quit_hud_shown(cx) {
        return None;
    }
    let c = crate::ui::Colors::of(theme);
    Some(
        deferred(
            div()
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .child(
                    div()
                        .id("quit-warning-toast")
                        .a11y_message(
                            Message::Status,
                            Live::Polite,
                            "\u{2318}Q Press again to quit Claudius",
                        )
                        .debug_selector(|| "quit-warning-toast".into())
                        .flex()
                        .items_center()
                        .gap(px(20.))
                        .rounded(px(16.))
                        .border_1()
                        .border_color(c.border)
                        // `bg-[var(--panel)]/95 backdrop-blur`: GPUI has no
                        // backdrop blur, and at 95% the page reads through, so
                        // the panel is opaque.
                        .bg(c.panel)
                        .px(px(40.))
                        .py(px(28.))
                        .text_size(px(24.))
                        .text_color(c.foreground)
                        .shadow_2xl()
                        .child(
                            div()
                                .font_family(claudius_gpui_theme::fonts::MONO)
                                .text_size(px(30.))
                                .text_color(c.accent)
                                .child("\u{2318}Q"),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .child("Press again to quit Claudius"),
                        )
                        // Drawn after the pane-name overlay, it is boxed a
                        // frame late (U32a).
                        .pane("quit-warning-toast"),
                ),
        )
        .with_priority(QUIT_HUD_PRIORITY)
        .into_any_element(),
    )
}
