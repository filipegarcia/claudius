//! The overlays' rules the golden and the unit tests don't pin down (U09f:
//! each test kills a mutant that survived them), named after the rule and
//! citing the TS line it mirrors: the palette's workspace scope, the
//! merged slash list, the usage line, and on screen (macOS, CoreText) the
//! palette's hover and the filter boxes.

use claudius_overlays::palette::workspace_id_from_pathname;
use claudius_overlays::slash::{
    Category, Handler, SdkCommandInfo, SlashSuggestion, Source, merge_suggestions, usage_line,
};

/// `WORKSPACE_PATH_RE = /^\/(wks_[a-f0-9]{12})(\/|$)/`
/// (route-params.ts:35): lower-case hex only.
#[test]
fn a_workspace_id_is_lower_case_hex() {
    assert_eq!(
        workspace_id_from_pathname("/wks_3f2a9c81d0e4/chat"),
        Some("wks_3f2a9c81d0e4")
    );
    assert_eq!(workspace_id_from_pathname("/wks_3F2A9C81D0E4/chat"), None);
    assert_eq!(workspace_id_from_pathname("/wks_3f2a9c81d0eA"), None);
}

/// `richByName.set(rc.name, rc)` (slash-commands.ts:461-463): a name the
/// rich list repeats keeps its first place and its last entry.
#[test]
fn a_repeated_rich_command_takes_its_last_entry() {
    let rich = [
        SdkCommandInfo {
            name: "deploy".into(),
            description: Some("first".into()),
            ..SdkCommandInfo::default()
        },
        SdkCommandInfo {
            name: "deploy".into(),
            description: Some("second".into()),
            argument_hint: Some("<env>".into()),
            ..SdkCommandInfo::default()
        },
    ];
    let all = merge_suggestions(&[], &[], Some(&rich));
    let deploy: Vec<_> = all.iter().filter(|c| c.name == "deploy").collect();
    assert_eq!(deploy.len(), 1);
    assert_eq!(deploy[0].description, "second");
    assert_eq!(deploy[0].args_hint.as_deref(), Some("<env>"));
}

/// `` `/${cmd.name}${cmd.argsHint ? ` ${cmd.argsHint}` : ""}` ``
/// (slash-help.ts:42): a blank hint is no hint.
#[test]
fn a_blank_args_hint_adds_nothing_to_the_usage_line() {
    let mut c = SlashSuggestion {
        id: "sdk:deploy".into(),
        name: "deploy".into(),
        aliases: Vec::new(),
        description: "Deploy".into(),
        category: Category::Experimental,
        handler: Handler::Sdk,
        args_hint: Some(String::new()),
        source: Source::Sdk,
        builtin: false,
    };
    assert_eq!(usage_line(&c), "/deploy");
    c.args_hint = Some("<env>".into());
    assert_eq!(usage_line(&c), "/deploy <env>");
}

#[cfg(target_os = "macos")]
mod on_screen {
    use std::sync::Arc;

    use claudius_gpui_theme::ThemeName;
    use claudius_overlays::help::HelpModel;
    use claudius_overlays::palette::{PaletteKey, build_items};
    use claudius_overlays::view::help::HelpContent;
    use claudius_overlays::{CommandPaletteView, HelpOverlayView};
    use gpui::{Entity, Modifiers, TestAppContext, TestDispatcher, VisualTestContext, px, size};
    use gpui_apple::AppleTextSystem;

    fn app() -> TestAppContext {
        let cx = TestAppContext::build_with_text_system(
            TestDispatcher::new(0),
            None,
            Arc::new(AppleTextSystem::new()),
        );
        cx.update(|cx| {
            gpui_kit::init(cx);
            claudius_gpui_theme::init(ThemeName::Dark, cx);
        });
        cx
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

    fn palette(app: &mut TestAppContext) -> (Entity<CommandPaletteView>, &mut VisualTestContext) {
        let (v, cx) = app.add_window_view(|window, cx| {
            CommandPaletteView::new(build_items(None, &[], &[]), ThemeName::Dark, window, cx)
        });
        cx.simulate_resize(size(px(1280.), px(900.)));
        settle(cx);
        (v, cx)
    }

    fn active(v: &Entity<CommandPaletteView>, cx: &mut VisualTestContext) -> i64 {
        v.read_with(cx, |p, _| p.model().active())
    }

    /// A row selects on the pointer's entry only (`onMouseEnter={onHover}`,
    /// CommandPalette.tsx:379, `onHover={() => setActiveIndex(i)}`, :344):
    /// the pointer leaving a row keeps the arrows' selection.
    #[test]
    fn the_pointer_leaving_a_row_keeps_the_selection() {
        let mut app = app();
        let (v, cx) = palette(&mut app);
        let row1 = cx
            .debug_bounds("command-palette-row-1")
            .expect("row 1")
            .center();
        cx.simulate_mouse_move(row1, None, Modifiers::default());
        settle(cx);
        assert_eq!(active(&v, cx), 1);
        v.update(cx, |p, cx| p.key(PaletteKey::Down, cx));
        settle(cx);
        assert_eq!(active(&v, cx), 2);
        let input = cx
            .debug_bounds("command-palette-input")
            .expect("the search box")
            .center();
        cx.simulate_mouse_move(input, None, Modifiers::default());
        settle(cx);
        assert_eq!(active(&v, cx), 2);
    }

    /// Typing filters the rows (`onChange={(e) =>
    /// setQuery(e.target.value)}`, CommandPalette.tsx:318).
    #[test]
    fn typing_in_the_palette_filters_its_rows() {
        let mut app = app();
        let (v, cx) = palette(&mut app);
        let all = v.read_with(cx, |p, _| p.model().rows().len());
        cx.update(|window, cx| v.update(cx, |p, cx| p.type_query("usage", window, cx)));
        settle(cx);
        let rows: Vec<String> = v.read_with(cx, |p, _| {
            p.model().rows().iter().map(|r| r.label.clone()).collect()
        });
        assert!(!rows.is_empty() && rows.len() < all, "{rows:?}");
        assert_eq!(
            v.read_with(cx, |p, _| p.model().query().to_owned()),
            "usage"
        );
    }

    /// The help overlay's box filters the commands (`onChange={(e) =>
    /// setFilter(e.target.value)}`, HelpOverlay.tsx:65).
    #[test]
    fn typing_in_the_help_overlay_filters_its_commands() {
        let mut app = app();
        let (v, cx) = app.add_window_view(|window, cx| {
            HelpOverlayView::new(
                HelpContent::Commands(HelpModel::new(Vec::new(), Vec::new(), None)),
                ThemeName::Dark,
                window,
                cx,
            )
        });
        cx.simulate_resize(size(px(1280.), px(900.)));
        settle(cx);
        let count = |v: &Entity<HelpOverlayView>, cx: &mut VisualTestContext| {
            v.read_with(cx, |h, _| match h.content() {
                HelpContent::Commands(m) => (
                    m.filter().to_owned(),
                    m.groups().iter().map(|g| g.commands.len()).sum::<usize>(),
                ),
                HelpContent::Shortcuts(_) => panic!("the commands"),
            })
        };
        let (_, all) = count(&v, cx);
        cx.update(|window, cx| v.update(cx, |h, cx| h.type_filter("compact", window, cx)));
        settle(cx);
        let (filter, kept) = count(&v, cx);
        assert_eq!(filter, "compact");
        assert!(kept > 0 && kept < all, "{kept} of {all}");
    }
}
