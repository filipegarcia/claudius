//! The overlays' accessibility (U22h), headless under gpui-kit's `Root` (its
//! Tab / Shift-Tab, as the app's windows) with claudius-a11y's probe: the
//! frame is a modal Dialog named by its title with a Tab trap, its X a
//! "Close" Button; the palette's results a ListBox of options with their
//! selection, position and set size; the help overlay's and the
//! cheatsheet's headings, lists and items; the skills toggle and the diff
//! file rows. macOS (the CoreText text system).

#![cfg(target_os = "macos")]

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use claudius_a11y::{A11yExt as _, Pressable as _, Role, Toggled, probe};
use claudius_git::fixture::FixtureGitData;
use claudius_gpui_theme::ThemeName;
use claudius_overlays::fixture::FixtureOverlayData;
use claudius_overlays::frame::FrameProps;
use claudius_overlays::help::{CheatsheetModel, HelpModel};
use claudius_overlays::palette::{Item, ItemKind};
use claudius_overlays::skills::SkillsModel;
use claudius_overlays::view::frame::CONTEXT;
use claudius_overlays::view::help::HelpContent;
use claudius_overlays::view::palette::{RESULTS_LABEL, SEARCH_LABEL};
use claudius_overlays::view::style::Colors;
use claudius_overlays::{
    CommandPaletteView, DiffOverlayView, HelpOverlayView, Overlay, PaletteEvent, ShortcutRow,
    SkillsOverlayView,
};
use gpui::{
    AppContext as _, Context, Entity, FocusHandle, InteractiveElement as _, IntoElement,
    KeyDownEvent, KeyUpEvent, Keystroke, Modifiers, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, TestAppContext, TestDispatcher,
    VisualTestContext, Window, WindowOptions, div, px, size,
};
use gpui_apple::AppleTextSystem;

fn app() -> TestAppContext {
    TestAppContext::build_with_text_system(
        TestDispatcher::new(0),
        None,
        Arc::new(AppleTextSystem::new()),
    )
}

fn settle(cx: &mut VisualTestContext) {
    for _ in 0..3 {
        cx.run_until_parked();
        cx.update(|window, cx| {
            window.refresh();
            window.draw(cx).clear(cx);
        });
    }
    cx.run_until_parked();
}

fn item(label: &str, detail: Option<&str>, href: Option<&str>) -> Item {
    Item {
        id: format!("id:{label}"),
        kind: if href.is_some() {
            ItemKind::Nav
        } else {
            ItemKind::Slash
        },
        label: label.into(),
        detail: detail.map(Into::into),
        href: href.map(Into::into),
    }
}

fn items() -> Vec<Item> {
    vec![
        item("Chat", None, Some("/w/chat")),
        item("Git", None, Some("/w/git")),
        item("/clear", Some("Clear the conversation"), None),
    ]
}

/// A page with a tab stop of its own ("page-button") under an overlay:
/// the palette, the help overlay, or a bare frame.
struct Host {
    /// The page's own focus (not a tab stop), as the shell's root.
    focus: FocusHandle,
    button: FocusHandle,
    /// The bare frame's own focus (Escape's, and the trap's container).
    trap: FocusHandle,
    palette: Option<Entity<CommandPaletteView>>,
    help: Option<Entity<HelpOverlayView>>,
    /// A bare frame with these props and a pressable in its body.
    frame: Option<FrameProps>,
    closed: Rc<Cell<u32>>,
    /// The bare frame's body holds this many buttons more, in a column.
    rows: usize,
    text_height: Option<f32>,
    /// The last of them pressed.
    pressed: Rc<Cell<Option<usize>>>,
    diff: Option<Entity<DiffOverlayView>>,
}

impl Host {
    fn new(cx: &mut Context<Self>) -> Host {
        Host {
            focus: cx.focus_handle(),
            button: cx.focus_handle().tab_stop(true),
            trap: cx.focus_handle(),
            palette: None,
            help: None,
            frame: None,
            closed: Rc::default(),
            rows: 0,
            text_height: None,
            pressed: Rc::default(),
            diff: None,
        }
    }
}

impl Render for Host {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let mut root = div().track_focus(&self.focus).size_full().child(
            div()
                .id("page-button")
                .track_focus(&self.button)
                .pressable(Role::Button, "Page", ThemeName::Dark)
                .on_click(|_, _, _| {})
                .w(px(80.))
                .h(px(24.))
                .child("Page"),
        );
        if let Some(p) = &self.palette {
            root = root.child(p.clone());
        }
        if let Some(h) = &self.help {
            root = root.child(h.clone());
        }
        if let Some(height) = self.text_height {
            root = root.child(
                Overlay::new(
                    "info",
                    FrameProps::default(),
                    Colors::of(ThemeName::Dark),
                    Rc::new(|_, _| {}),
                )
                .title("Context")
                .track_focus(&self.trap)
                .child(
                    div()
                        .debug_selector(|| "info-text".into())
                        .flex_none()
                        .h(px(height))
                        .child("Context usage"),
                )
                .render(window, cx),
            );
        }
        if let Some(props) = self.frame {
            let closed = self.closed.clone();
            root = root.child(
                Overlay::new(
                    "bare",
                    props,
                    Colors::of(ThemeName::Dark),
                    Rc::new(move |_, _| closed.set(closed.get() + 1)),
                )
                .title(String::from("Bare frame"))
                .track_focus(&self.trap)
                .child(
                    div()
                        .id("bare-inner")
                        .pressable(Role::Button, "Inner", ThemeName::Dark)
                        .on_click(|_, _, _| {})
                        .w(px(80.))
                        .h(px(24.))
                        .child("Inner"),
                )
                .child(div().flex().flex_col().children((0..self.rows).map(|n| {
                    let pressed = self.pressed.clone();
                    div()
                        .id(gpui::ElementId::Name(format!("bare-row-{n}").into()))
                        .pressable(Role::Button, format!("Row {n}"), ThemeName::Dark)
                        .on_click(move |_, _, _| pressed.set(Some(n)))
                        .flex_none()
                        .w(px(80.))
                        .h(px(24.))
                        .child("Row")
                        .a11y()
                })))
                .render(window, cx),
            );
        }
        if let Some(d) = &self.diff {
            root = root.child(d.clone());
        }
        root
    }
}

struct Ui {
    host: Entity<Host>,
    cx: VisualTestContext,
}

fn open(app: &mut TestAppContext) -> Ui {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
    probe::enable();
    let (handle, host) = app
        .update(|cx| gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(Host::new)))
        .unwrap();
    let cx = VisualTestContext::from_window(handle, app);
    cx.simulate_resize(size(px(1000.), px(800.)));
    let mut ui = Ui { host, cx };
    ui.cx.update(|window, cx| {
        let focus = ui.host.read(cx).focus.clone();
        window.focus(&focus, cx);
    });
    ui.settle();
    ui
}

impl Ui {
    fn settle(&mut self) {
        settle(&mut self.cx);
    }

    fn keys(&mut self, keys: &str) {
        self.cx.simulate_keystrokes(keys);
        self.settle();
    }

    /// A key's press and release (GPUI clicks on the release).
    fn press(&mut self, key: &'static str) {
        let keystroke = Keystroke::parse(key).unwrap();
        self.cx.simulate_event(KeyDownEvent {
            keystroke: keystroke.clone(),
            is_held: false,
            prefer_character_input: false,
        });
        self.cx.simulate_event(KeyUpEvent { keystroke });
        self.settle();
    }

    fn palette(&mut self) -> Entity<CommandPaletteView> {
        let host = self.host.clone();
        let palette = self.cx.update(|window, cx| {
            let palette =
                cx.new(|cx| CommandPaletteView::new(items(), ThemeName::Dark, window, cx));
            let closed = host.read(cx).closed.clone();
            cx.subscribe(&palette, move |_, e: &PaletteEvent, _| {
                if *e == PaletteEvent::Close {
                    closed.set(closed.get() + 1);
                }
            })
            .detach();
            host.update(cx, |h, cx| {
                h.palette = Some(palette.clone());
                cx.notify();
            });
            palette
        });
        self.settle();
        palette
    }

    fn frame(&mut self, props: FrameProps) {
        self.host.update(&mut self.cx, |h, cx| {
            h.frame = Some(props);
            cx.notify();
        });
        self.settle();
    }

    fn find(&mut self, id: &str) -> probe::Snapshot {
        self.cx
            .update(|window, _| probe::find(window, id))
            .unwrap_or_else(|| panic!("{id} wasn't drawn"))
    }

    fn focused(&mut self) -> Option<FocusHandle> {
        self.cx.update(|window, cx| window.focused(cx))
    }

    /// Whether the focus is inside an overlay's layer (its key context).
    fn in_overlay(&mut self) -> bool {
        self.cx
            .update(|window, _| window.context_stack().iter().any(|c| c.contains(CONTEXT)))
    }

    fn page_focused(&mut self) -> bool {
        let button = self.host.read_with(&self.cx, |h, _| h.button.clone());
        self.focused() == Some(button)
    }

    fn closed(&mut self) -> u32 {
        self.host.read_with(&self.cx, |h, _| h.closed.get())
    }
}

#[test]
fn the_frame_is_a_modal_dialog_named_by_its_title_with_a_close_button() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.palette();
    let panel = ui.find("command-palette");
    assert_eq!(panel.role(), Some(Role::Dialog));
    assert_eq!(panel.name(), Some("Command palette"));
    assert!(panel.modal());
    assert!(panel.focusable(), "the trap's container");
    let x = ui.find("command-palette-close");
    assert_eq!(x.role(), Some(Role::Button));
    assert_eq!(x.name(), Some("Close"));
    assert!(x.focusable() && x.clickable());
}

#[test]
fn a_frame_without_a_backdrop_is_not_modal_and_a_string_title_names_it() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.frame(FrameProps {
        backdrop: false,
        ..Default::default()
    });
    let panel = ui.find("bare");
    assert_eq!(panel.role(), Some(Role::Dialog));
    assert_eq!(panel.name(), Some("Bare frame"));
    assert!(!panel.modal());
}

#[test]
fn the_palette_results_are_a_listbox_of_options() {
    let mut app = app();
    let mut ui = open(&mut app);
    let palette = ui.palette();
    let list = ui.find("command-palette-results");
    assert_eq!(list.role(), Some(Role::ListBox));
    assert_eq!(list.name(), Some(RESULTS_LABEL));
    assert_eq!(SEARCH_LABEL, "Command palette search");
    let names = ["Chat", "Git", "/clear"];
    for (i, name) in names.iter().enumerate() {
        let row = ui.find(&format!("command-palette-row-{i}"));
        assert_eq!(row.role(), Some(Role::ListBoxOption), "row {i}");
        assert_eq!(row.name(), Some(*name));
        assert_eq!(row.selected(), Some(i == 0), "row {i}");
        assert_eq!(row.node().position_in_set(), Some(i + 1));
        assert_eq!(row.node().size_of_set(), Some(3));
        assert!(row.clickable());
    }
    assert_eq!(
        ui.find("command-palette-row-2").description(),
        Some("Clear the conversation")
    );
    assert_eq!(ui.find("command-palette-row-0").description(), None);
    // ↓ moves the selection, and its option.
    ui.keys("down");
    assert_eq!(ui.cx.read(|cx| palette.read(cx).model().active()), 1);
    assert_eq!(ui.find("command-palette-row-0").selected(), Some(false));
    assert_eq!(ui.find("command-palette-row-1").selected(), Some(true));
    // A narrower query: the set shrinks.
    ui.cx.update(|window, cx| {
        palette.update(cx, |p, cx| p.type_query("gi", window, cx));
    });
    ui.settle();
    let row = ui.find("command-palette-row-0");
    assert_eq!(row.name(), Some("Git"));
    assert_eq!(row.node().size_of_set(), Some(1));
}

#[test]
fn a_press_on_a_row_leaves_the_focus_in_the_field() {
    let mut app = app();
    let mut ui = open(&mut app);
    let palette = ui.palette();
    let field = ui.cx.read(|cx| palette.read(cx).focus(cx));
    // An informational row: a click closes the palette.
    let row = ui.cx.debug_bounds("command-palette-row-2").expect("row 2");
    ui.cx
        .simulate_mouse_down(row.center(), gpui::MouseButton::Left, Modifiers::none());
    ui.settle();
    assert_eq!(ui.focused(), Some(field));
    ui.cx
        .simulate_mouse_up(row.center(), gpui::MouseButton::Left, Modifiers::none());
    ui.settle();
    // The click activated it: the palette asked to close.
    assert_eq!(ui.closed(), 1);
}

#[test]
fn tab_and_shift_tab_stay_inside_the_open_palette() {
    let mut app = app();
    let mut ui = open(&mut app);
    let palette = ui.palette();
    let field = ui.cx.read(|cx| palette.read(cx).focus(cx));
    assert_eq!(ui.focused(), Some(field.clone()));
    // The field, then the header's X, then the field again: never the page.
    ui.keys("tab");
    assert!(ui.in_overlay(), "Tab: in the overlay");
    assert!(!ui.page_focused());
    assert_ne!(ui.focused(), Some(field.clone()), "Tab: the X");
    ui.keys("tab");
    assert_eq!(ui.focused(), Some(field.clone()), "Tab wraps to the field");
    ui.keys("shift-tab");
    assert!(ui.in_overlay() && !ui.page_focused(), "Shift-Tab: the X");
    ui.keys("shift-tab");
    assert_eq!(ui.focused(), Some(field), "Shift-Tab wraps to the field");
    for _ in 0..5 {
        ui.keys("tab");
        assert!(ui.in_overlay() && !ui.page_focused());
    }
    // Escape asks the host to close it.
    ui.keys("escape");
    assert_eq!(ui.closed(), 1);
}

#[test]
fn enter_on_the_focused_close_button_closes() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.palette();
    ui.keys("tab");
    assert!(ui.in_overlay() && !ui.page_focused());
    ui.press("space");
    assert_eq!(ui.closed(), 1);
}

#[test]
fn without_a_backdrop_tab_leaves_the_frame() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.frame(FrameProps {
        backdrop: false,
        ..Default::default()
    });
    let mut reached_page = false;
    for _ in 0..4 {
        ui.keys("tab");
        reached_page |= ui.page_focused();
    }
    assert!(reached_page, "a non-modal frame traps nothing");
    // With a backdrop, the same frame keeps Tab in: its X and the inner
    // button.
    let mut app = self::app();
    let mut ui = open(&mut app);
    ui.frame(FrameProps::default());
    // The host moves the focus in, as the shell does.
    let trap = ui.host.read_with(&ui.cx, |h, _| h.trap.clone());
    ui.cx.update(|window, cx| window.focus(&trap, cx));
    ui.settle();
    for _ in 0..4 {
        ui.keys("tab");
        assert!(ui.in_overlay() && !ui.page_focused());
    }
}

fn shortcut(id: &str, label: &str, chord: Option<&str>, desc: Option<&str>) -> ShortcutRow {
    ShortcutRow {
        id: id.into(),
        label: label.into(),
        description: desc.map(Into::into),
        category: "tabs".into(),
        chord: chord.map(Into::into),
    }
}

fn help(ui: &mut Ui, content: HelpContent) -> Entity<HelpOverlayView> {
    let host = ui.host.clone();
    let view = ui.cx.update(|window, cx| {
        let view = cx.new(|cx| HelpOverlayView::new(content, ThemeName::Dark, window, cx));
        host.update(cx, |h, cx| {
            h.help = Some(view.clone());
            cx.notify();
        });
        view
    });
    ui.settle();
    view
}

#[test]
fn the_help_overlay_s_sections_are_headings_and_lists_of_named_items() {
    let mut app = app();
    let mut ui = open(&mut app);
    let view = help(
        &mut ui,
        HelpContent::Commands(HelpModel::new(Vec::new(), Vec::new(), None)),
    );
    let panel = ui.find("help-overlay");
    assert_eq!(panel.name(), Some("Slash commands"));
    assert!(panel.modal());
    let groups: Vec<(String, String)> = ui.cx.read(|cx| match view.read(cx).content() {
        HelpContent::Commands(m) => m
            .groups()
            .iter()
            .map(|g| (g.category.id().to_owned(), g.heading.clone()))
            .collect(),
        HelpContent::Shortcuts(_) => unreachable!(),
    });
    assert!(!groups.is_empty());
    for (cat, heading) in &groups {
        let h = ui.find(&format!("help-group-{cat}-heading"));
        assert_eq!(h.role(), Some(Role::Heading));
        assert_eq!(h.node().level(), Some(3));
        assert_eq!(
            h.name(),
            Some(heading.as_str()),
            "the text before `uppercase`"
        );
        assert_eq!(
            ui.find(&format!("help-group-{cat}-list")).role(),
            Some(Role::List)
        );
    }
    let clear = ui.find("help-command-clear");
    assert_eq!(clear.role(), Some(Role::ListItem));
    assert_eq!(clear.name(), Some("/clear"));
    assert!(clear.description().is_some_and(|d| !d.is_empty()));
    // A command with an args hint is named with it.
    let hinted: Option<(String, String, String)> = ui.cx.read(|cx| match view.read(cx).content() {
        HelpContent::Commands(m) => m.all().iter().find_map(|c| {
            c.args_hint
                .clone()
                .map(|h| (c.id.clone(), c.name.clone(), h))
        }),
        HelpContent::Shortcuts(_) => None,
    });
    let (id, name, hint) = hinted.expect("a command with an args hint");
    assert_eq!(
        ui.find(&format!("help-command-{id}")).name(),
        Some(format!("/{name} {hint}").as_str())
    );
}

#[test]
fn the_cheatsheet_s_items_carry_their_chord_and_description() {
    let mut app = app();
    let mut ui = open(&mut app);
    help(
        &mut ui,
        HelpContent::Shortcuts(CheatsheetModel::new(vec![
            shortcut(
                "tab.next",
                "Next tab",
                Some("⌃Tab"),
                Some("Switch to the next tab"),
            ),
            shortcut("tab.none", "Unbound", None, None),
        ])),
    );
    let next = ui.find("help-shortcut-tab.next");
    assert_eq!(next.role(), Some(Role::ListItem));
    assert_eq!(next.name(), Some("Next tab"));
    assert_eq!(next.keyboard_shortcut(), Some("⌃Tab"));
    assert_eq!(next.description(), Some("Switch to the next tab"));
    let none = ui.find("help-shortcut-tab.none");
    assert_eq!(none.keyboard_shortcut(), None);
    assert_eq!(none.description(), None);
}

/// `make`'s view as a plain window's root, focused (the skills and diff
/// overlays' rows).
fn open_view<V: Render + 'static>(
    app: &mut TestAppContext,
    make: impl FnOnce(&mut Context<V>) -> V + 'static,
    focus: impl Fn(&V, &gpui::App) -> FocusHandle + 'static,
) -> (Entity<V>, &mut VisualTestContext) {
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
    probe::enable();
    let (view, cx) = app.add_window_view(move |window, cx| {
        let v = make(cx);
        let f = focus(&v, cx);
        window.focus(&f, cx);
        v
    });
    cx.simulate_resize(size(px(1200.), px(900.)));
    settle(cx);
    (view, cx)
}

fn skills<'a>(app: &'a mut TestAppContext, cwd: Option<&str>) -> &'a mut VisualTestContext {
    let model = SkillsModel::new(
        vec!["reviewer".into()],
        vec!["pdf".into(), "release".into(), "lint".into()],
        vec![],
        cwd.map(str::to_owned),
    );
    let data: Arc<dyn claudius_overlays::data::OverlayData> = Arc::new(FixtureOverlayData::demo());
    open_view(
        app,
        move |cx| SkillsOverlayView::new(model, Some("s1".into()), Some(data), ThemeName::Dark, cx),
        |v, cx| v.focus(cx),
    )
    .1
}

fn found(cx: &mut VisualTestContext, id: &str) -> probe::Snapshot {
    cx.update(|window, _| probe::find(window, id))
        .unwrap_or_else(|| panic!("{id} isn't probed"))
}

#[test]
fn a_skill_s_toggle_is_a_switch_named_by_its_title_with_its_state() {
    let mut app = app();
    let cx = skills(&mut app, Some("/repo"));
    // The fixture's pdf is off, release on.
    let pdf = found(cx, "skills-overlay-toggle-pdf");
    assert_eq!(pdf.role(), Some(Role::Switch));
    assert!(pdf.name().is_some_and(|n| !n.is_empty()), "named");
    assert_eq!(pdf.toggled(), Some(Toggled::False));
    assert!(pdf.focusable() && pdf.clickable());
    assert!(!pdf.disabled());
    let release = found(cx, "skills-overlay-toggle-release");
    assert_eq!(release.toggled(), Some(Toggled::True));
    assert_ne!(pdf.name(), release.name(), "each its own title");
    // Pressed: the state follows.
    let b = cx.debug_bounds("skills-overlay-toggle-pdf").unwrap();
    cx.simulate_click(b.center(), Modifiers::none());
    settle(cx);
    assert_eq!(
        found(cx, "skills-overlay-toggle-pdf").toggled(),
        Some(Toggled::True)
    );
}

#[test]
fn without_a_cwd_the_toggles_are_disabled_and_out_of_the_tab_order() {
    let mut app = app();
    let cx = skills(&mut app, None);
    let pdf = found(cx, "skills-overlay-toggle-pdf");
    assert_eq!(pdf.role(), Some(Role::Switch));
    assert!(pdf.name().is_some_and(|n| !n.is_empty()), "still named");
    assert!(pdf.disabled());
    assert!(!pdf.focusable());
    // No overrides are fetched without a cwd: every skill shows on.
    assert_eq!(pdf.toggled(), Some(Toggled::True));
}

#[test]
fn a_diff_file_row_is_a_button_named_by_its_path_described_by_its_title() {
    let mut app = app();
    let git: Arc<dyn claudius_git::data::GitData> = Arc::new(FixtureGitData::demo());
    let (view, cx) = open_view(
        &mut app,
        move |cx| DiffOverlayView::new(Some("w".into()), "0:0", Some(git), ThemeName::Dark, cx),
        |v, cx| v.focus(cx),
    );
    let rows = cx.read(|cx| view.read(cx).model().rows());
    assert!(rows.len() > 1, "the fixture's files");
    for r in &rows {
        let row = found(cx, &format!("diff-overlay-file-{}", r.path));
        assert_eq!(row.role(), Some(Role::Button), "{}", r.path);
        assert_eq!(row.name(), Some(r.label.as_str()));
        assert_eq!(row.description(), Some(r.title.as_str()));
        assert!(row.focusable() && row.clickable());
    }
}

/// The text fields drawn, top to bottom, as the editors gpui-component
/// draws name them (U22k4, through U22h5's probe).
fn field_names(cx: &mut VisualTestContext) -> Vec<String> {
    cx.update(|window, _| {
        probe::fields(window)
            .iter()
            .map(|f| f.name().unwrap_or_default().to_owned())
            .collect()
    })
}

/// The palette's field carries the TS's `aria-label`
/// (CommandPalette.tsx:321), not its placeholder (U22h's mutant P10).
#[test]
fn the_palette_s_field_is_named() {
    let mut app = app();
    let mut ui = open(&mut app);
    assert!(
        field_names(&mut ui.cx).is_empty(),
        "no field until it opens"
    );
    let _palette = ui.palette();
    assert_eq!(field_names(&mut ui.cx), [SEARCH_LABEL]);
    let field = ui
        .cx
        .update(|window, _| probe::field(window, SEARCH_LABEL))
        .expect("the palette's field");
    assert_eq!(field.role(), Some(Role::TextInput));
    assert_ne!(field.placeholder(), Some(SEARCH_LABEL));
}

#[test]
fn an_overflowing_text_only_frame_takes_tab_and_scrolls_with_down() {
    let mut app = app();
    let mut ui = open(&mut app);
    let trap = ui.host.update(&mut ui.cx, |h, cx| {
        h.text_height = Some(1200.);
        cx.notify();
        h.trap.clone()
    });
    ui.settle();
    ui.cx.update(|window, cx| window.focus(&trap, cx));
    ui.settle();
    let body = ui.find("info-body");
    assert_eq!(body.role(), Some(Role::Group));
    assert!(body.focusable());
    let top = |ui: &mut Ui| ui.cx.debug_bounds("info-text").unwrap().top();
    let start = top(&mut ui);
    ui.press("tab"); // Close
    ui.press("tab"); // Body
    ui.press("down");
    // Past the keyboard scroll's motion (U22k2d1m13).
    ui.cx
        .executor()
        .advance_clock(claudius_a11y::scroller::GLIDE);
    ui.settle();
    assert_eq!(top(&mut ui), start - px(40.));
    ui.host.update(&mut ui.cx, |h, cx| {
        h.text_height = Some(24.);
        cx.notify();
    });
    ui.settle();
    assert!(!ui.find("info-body").focusable());
}

#[test]
fn the_help_list_shares_the_filters_tab_stop_even_when_it_overflows() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.cx.simulate_resize(size(px(1000.), px(400.)));
    let view = help(
        &mut ui,
        HelpContent::Commands(HelpModel::new(Vec::new(), Vec::new(), None)),
    );
    let field = ui.cx.read(|cx| view.read(cx).focus(cx));
    // The TS filter lives inside the scrollable area. Its native sibling
    // help-body must not add another stop between the filter and Close.
    ui.press("tab");
    assert_ne!(ui.focused(), Some(field.clone()));
    ui.press("tab");
    assert_eq!(ui.focused(), Some(field));
}

/// Overlay.tsx's body (`overflow-y-auto`): a control below the fold comes
/// into view by its end when Tab reaches it, and is the one Enter then
/// presses. A frame drawn again starts at its top.
#[test]
fn tab_scrolls_the_focused_control_into_the_frame_s_body() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.cx.simulate_resize(size(px(1000.), px(400.)));
    ui.host.update(&mut ui.cx, |h, _| h.rows = 40);
    ui.frame(FrameProps::default());
    let trap = ui.host.read_with(&ui.cx, |h, _| h.trap.clone());
    ui.cx.update(|window, cx| window.focus(&trap, cx));
    ui.settle();
    assert!(!ui.find("bare-body").focusable());
    let area = ui.cx.debug_bounds("bare-body").unwrap();
    let row = |ui: &mut Ui, n: usize| ui.find(&format!("bare-row-{n}")).bounds.unwrap();
    // The inner button (24 px) is above them.
    assert_eq!(row(&mut ui, 0).top(), area.top() + px(24.));
    assert!(row(&mut ui, 30).top() > area.bottom(), "below the fold");
    let mut steps = 0;
    while row(&mut ui, 30).bottom() != area.bottom() {
        assert!(row(&mut ui, 30).bottom() > area.bottom(), "step {steps}");
        assert!(steps < 80, "never came into view");
        ui.press("tab");
        steps += 1;
    }
    // The X, the inner button, rows 0 to 30.
    assert_eq!(steps, 33);
    ui.press("enter");
    let pressed = ui.host.read_with(&ui.cx, |h, _| h.pressed.get());
    assert_eq!(pressed, Some(30), "the button Tab focused");
    // Closed and drawn again: at its top.
    ui.host.update(&mut ui.cx, |h, cx| {
        h.frame = None;
        cx.notify();
    });
    ui.settle();
    ui.frame(FrameProps::default());
    let area = ui.cx.debug_bounds("bare-body").unwrap();
    assert_eq!(row(&mut ui, 0).top(), area.top() + px(24.));
}

/// DiffOverlay.tsx's file list (`overflow-y-auto`): the same for the last
/// changed file, which Enter then selects.
#[test]
fn tab_scrolls_the_focused_file_into_the_diff_overlay_s_list() {
    let mut app = app();
    let mut ui = open(&mut app);
    ui.cx.simulate_resize(size(px(1000.), px(400.)));
    let mut repo = FixtureGitData::demo().repo();
    for n in 0..40 {
        let path = format!("zz/extra_{n:02}.rs");
        repo.status
            .files
            .push(claudius_git::types::GitFileChange::new(&path, " ", "M"));
    }
    let git: Arc<dyn claudius_git::data::GitData> = Arc::new(FixtureGitData::new(repo));
    let host = ui.host.clone();
    let view = ui.cx.update(|window, cx| {
        let view = cx.new(|cx| {
            DiffOverlayView::new(Some("w".into()), "0:0", Some(git), ThemeName::Dark, cx)
        });
        host.update(cx, |h, cx| {
            h.diff = Some(view.clone());
            cx.notify();
        });
        let focus = view.read(cx).focus(cx);
        window.focus(&focus, cx);
        view
    });
    ui.settle();
    let area = ui.cx.debug_bounds("diff-overlay-file-list").unwrap();
    let rows = ui.cx.read(|cx| view.read(cx).model().rows());
    let last = rows.last().unwrap().path.clone();
    assert!(!rows.last().unwrap().selected);
    let id = format!("diff-overlay-file-{last}");
    let row = |ui: &mut Ui| ui.find(&id).bounds.unwrap();
    assert!(row(&mut ui).top() > area.bottom(), "below the fold");
    let mut steps = 0;
    while row(&mut ui).bottom() != area.bottom() {
        assert!(row(&mut ui).bottom() > area.bottom(), "step {steps}");
        assert!(steps < 120, "never came into view");
        ui.press("tab");
        steps += 1;
    }
    assert!(steps > 0);
    ui.press("enter");
    let rows = ui.cx.read(|cx| view.read(cx).model().rows());
    assert!(rows.last().unwrap().selected, "the file Tab focused");
    assert_eq!(rows.iter().filter(|r| r.selected).count(), 1);
}

#[test]
fn palette_active_and_hover_fills_follow_the_panel_corners() {
    use claudius_overlays::view::style::{a, h};
    let mut app = app();
    let mut ui = open(&mut app);
    let palette = ui.palette();
    let colors = ui.cx.read(|cx| palette.read(cx).colors());
    let last = ui.cx.debug_bounds("command-palette-row-2").unwrap();
    let panel = ui.cx.debug_bounds("command-palette").unwrap();
    ui.cx
        .simulate_mouse_move(last.center(), None, Modifiers::none());
    ui.settle();
    for color in [a(colors.accent, 12.), h(colors.panel_2)] {
        ui.cx.update(|window, _| {
            let scale = window.scale_factor();
            let row = last.scale(scale);
            let fill = window
                .painted_quads()
                .into_iter()
                .find(|q| {
                    q.background.as_solid() == Some(color)
                        && q.bounds
                            .intersect(&q.content_mask.bounds)
                            .contains(&row.center())
                })
                .expect("highlight over the last result");
            assert_eq!(fill.corner_radii.bottom_left, px(11.).scale(scale));
            assert_eq!(fill.corner_radii.bottom_right, px(11.).scale(scale));
            assert_eq!(fill.bounds.bottom(), (panel.bottom() - px(1.)).scale(scale));
            assert_eq!(fill.bounds.intersect(&fill.content_mask.bounds), row);
        });
        // Exercise the hover style independently of selection while
        // keeping GPUI in mouse modality.
        ui.cx.update(|_, cx| {
            palette.update(cx, |p, cx| {
                p.key(claudius_overlays::palette::PaletteKey::Up, cx)
            })
        });
        ui.settle();
    }
}

// ---- T07b2d6a: a disabled row keeps its place ------------------------------------

/// The output-style rows are `disabled={busy != null}`
/// (OutputStyleOverlay.tsx:79): out of the Tab order while a pick is out,
/// stops again once it settles (T07b2d6a). Enter on a row sends the pick
/// and disables every row under the focus: Chromium blurs it and Tab goes
/// on after it; natively it keeps its place, so the frame's Tab still
/// works and, past the other disabled rows, comes round to Close.
#[test]
fn a_disabled_output_style_row_leaves_the_tab_order_and_keeps_its_place() {
    use claudius_overlays::OutputStyleOverlayView;
    use claudius_overlays::data::{FAILED_TO_FETCH, OverlayData};

    let app = app();
    app.update(|cx| {
        gpui_kit::init(cx);
        claudius_gpui_theme::init(ThemeName::Dark, cx);
        claudius_overlays::bind(cx);
    });
    probe::enable();
    let fx = Arc::new(FixtureOverlayData::demo());
    let data: Arc<dyn OverlayData> = fx.clone();
    let (handle, view) = app
        .update(|cx| {
            gpui_kit::open_window(WindowOptions::default(), cx, |window, cx| {
                cx.new(|cx| OutputStyleOverlayView::new("s1", data, ThemeName::Dark, window, cx))
            })
        })
        .unwrap();
    let mut cx = VisualTestContext::from_window(handle, &app);
    cx.simulate_resize(size(px(1000.), px(800.)));
    let cx = &mut cx;
    settle(cx);
    let focused = |cx: &mut VisualTestContext| cx.update(|window, cx| window.focused(cx));
    let press_focus = |cx: &mut VisualTestContext, id: &'static str| {
        let b = cx
            .debug_bounds(id)
            .unwrap_or_else(|| panic!("{id} is drawn"));
        cx.simulate_mouse_down(b.center(), gpui::MouseButton::Middle, Modifiers::none());
        cx.simulate_mouse_up(b.center(), gpui::MouseButton::Middle, Modifiers::none());
        settle(cx);
        cx.update(|window, cx| window.focused(cx))
    };
    let back_tab_from = |cx: &mut VisualTestContext, from: &FocusHandle| {
        cx.update(|window, cx| {
            window.focus(from, cx);
            window.focus_prev(cx);
        });
        settle(cx);
        cx.update(|window, cx| window.focused(cx))
    };
    let busy =
        |cx: &mut VisualTestContext| cx.read(|cx| view.read(cx).model().busy().map(str::to_owned));
    let row = press_focus(cx, "output-style-row-default").expect("a row is focusable");
    let next = press_focus(cx, "output-style-row-Explanatory").expect("a row is focusable");
    let close = press_focus(cx, "output-style-overlay-frame-close").expect("Close is focusable");
    assert_ne!(row, next);
    assert_eq!(back_tab_from(cx, &next), Some(row.clone()));

    // Enter on it: the pick is out (held), every row is disabled.
    fx.hold(true);
    fx.set_style_answer(Some(Err(FAILED_TO_FETCH.into())));
    cx.update(|window, cx| window.focus(&row, cx));
    settle(cx);
    let keystroke = Keystroke::parse("enter").unwrap();
    cx.simulate_event(KeyDownEvent {
        keystroke: keystroke.clone(),
        is_held: false,
        prefer_character_input: false,
    });
    cx.simulate_event(KeyUpEvent { keystroke });
    settle(cx);
    assert_eq!(busy(cx).as_deref(), Some("default"));
    let n = found(cx, "output-style-row-default");
    assert_eq!(n.role(), Some(Role::Button));
    assert!(n.disabled() && !n.focusable() && !n.clickable());
    assert_eq!(focused(cx), Some(row.clone()), "its place kept");
    cx.simulate_keystrokes("tab");
    settle(cx);
    assert_eq!(
        focused(cx),
        Some(close.clone()),
        "Tab goes on past the disabled rows"
    );
    let before = back_tab_from(cx, &next);
    assert!(
        before.is_some() && before != Some(row.clone()),
        "Shift-Tab passes it by"
    );

    // The pick fails: the rows are stops again, with their handles.
    assert_eq!(fx.release(), 1);
    settle(cx);
    assert_eq!(busy(cx), None);
    assert_eq!(back_tab_from(cx, &next), Some(row));
}
