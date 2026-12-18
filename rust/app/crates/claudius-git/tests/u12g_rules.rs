//! U12g / U12i's pure rules against the TS: the three drag handles' limits,
//! reads, stores and names (page.tsx:174-250, :1859-1862, CommitBox.tsx
//! :121-160, :351-354, GitConsole.tsx:109-126, :267-270), which busy
//! indicator moves when (the `animate-spin` / `animate-pulse` classes), and
//! what FileEditor's Tab types (FileEditor.tsx:679-686). `animate-pulse`'s
//! curve is the shared one (`claudius-gpui-theme/tests/effects.rs`).

use claudius_git::changes::DiffMode;
use claudius_git::console::CONSOLE_DEFAULT;
use claudius_git::editor::{FileEditor, TAB_TEXT};
use claudius_git::motion::{SPIN, Spinners, spinners};
use claudius_git::page::{GitPage, Scope};
use claudius_git::resize::{
    Button, Buttons, COMMIT_BOX_HEIGHT_KEY, COMMIT_BOX_MAX, COMMIT_BOX_MIN, Drag, PANEL_DEFAULT,
    PANEL_MAX, PANEL_MIN, PANEL_WIDTH_KEY, Strip, commit_box_drag, commit_box_height, console_drag,
    panel_drag, panel_width, stored_on_release,
};
use claudius_git::view::Prefs;

fn page() -> GitPage {
    GitPage::new(Scope {
        id: "wks_1".into(),
        name: "claudius".into(),
        root_path: "/repo".into(),
        commit_prefix: None,
    })
    .0
}

// ---- the drag handles -------------------------------------------------------

#[test]
fn the_panel_width_key_and_limits_are_the_pages() {
    // page.tsx:177-180.
    assert_eq!(PANEL_WIDTH_KEY, "claudius.git.changesPanelWidth");
    assert_eq!((PANEL_MIN, PANEL_MAX, PANEL_DEFAULT), (200., 720., 320.));
    // CommitBox.tsx:125-127.
    assert_eq!(COMMIT_BOX_HEIGHT_KEY, "claudius.git.commitBoxHeight");
    assert_eq!((COMMIT_BOX_MIN, COMMIT_BOX_MAX), (60., 600.));
}

#[test]
fn the_panel_width_reads_as_number_of_the_stored_string() {
    // page.tsx:181-188: `!raw` or not finite is the default, else clamped.
    assert_eq!(panel_width(None), 320.);
    assert_eq!(panel_width(Some("")), 320.);
    assert_eq!(panel_width(Some("abc")), 320.);
    assert_eq!(panel_width(Some("Infinity")), 320.);
    assert_eq!(panel_width(Some("450")), 450.);
    assert_eq!(panel_width(Some(" 450.5 ")), 450.5, "Number() trims");
    assert_eq!(panel_width(Some("0x1f4")), 500., "Number() reads hex");
    assert_eq!(panel_width(Some("199")), 200.);
    assert_eq!(panel_width(Some("721")), 720.);
    // `Number("  ")` is 0 (not `!raw`): clamped up to the minimum.
    assert_eq!(panel_width(Some("  ")), 200.);
}

#[test]
fn the_commit_box_height_is_null_until_one_is_stored() {
    // CommitBox.tsx:128-135: `null` (the rows' own height) when missing.
    assert_eq!(commit_box_height(None), None);
    assert_eq!(commit_box_height(Some("")), None);
    assert_eq!(commit_box_height(Some("tall")), None);
    assert_eq!(commit_box_height(Some("-Infinity")), None);
    assert_eq!(commit_box_height(Some("120")), Some(120.));
    assert_eq!(commit_box_height(Some("59")), Some(60.));
    assert_eq!(commit_box_height(Some("601")), Some(600.));
    assert_eq!(commit_box_height(Some("1e2")), Some(100.));
}

#[test]
fn the_drags_follow_the_pointer_from_the_press_clamped() {
    // page.tsx:196-201: right widens.
    assert_eq!(panel_drag(320., 100., 150.), 370.);
    assert_eq!(panel_drag(320., 100., 40.), 260.);
    assert_eq!(panel_drag(320., 100., -900.), 200.);
    assert_eq!(panel_drag(320., 100., 900.), 720.);
    // CommitBox.tsx:150-151: up grows.
    assert_eq!(commit_box_drag(78., 500., 460.), 118.);
    assert_eq!(commit_box_drag(78., 500., 520.), 60.);
    assert_eq!(commit_box_drag(78., 500., -900.), 600.);
    assert_eq!(commit_box_drag(100., 500., 500.), 100.);
    // GitConsole.tsx:118-119 with MIN 80 / MAX 600 (:56-57).
    assert_eq!(console_drag(200., 700., 650.), 250.);
    assert_eq!(console_drag(200., 700., 900.), 80.);
    assert_eq!(console_drag(200., 700., -900.), 600.);
}

#[test]
fn a_drag_reads_the_axis_of_its_strip() {
    assert!(Strip::Panel.horizontal());
    assert!(!Strip::CommitBox.horizontal());
    assert!(!Strip::Console.horizontal());
    // Each separator's `aria-label` (page.tsx:1861, CommitBox.tsx:354,
    // GitConsole.tsx:270).
    assert_eq!(Strip::Panel.label(), "Resize changes panel");
    assert_eq!(Strip::CommitBox.label(), "Resize commit box");
    assert_eq!(Strip::Console.label(), "Resize console");
    let d = |strip, start, start_size| Drag {
        strip,
        start,
        start_size,
    };
    assert_eq!(d(Strip::Panel, 10., 320.).size_at(30.), 340.);
    assert_eq!(d(Strip::CommitBox, 10., 100.).size_at(0.), 110.);
    assert_eq!(d(Strip::CommitBox, 10., 100.).size_at(70.), 60.);
    assert_eq!(d(Strip::Console, 10., 100.).size_at(0.), 110.);
    assert_eq!(d(Strip::Console, 10., 100.).size_at(40.), 80.);
}

#[test]
fn the_release_stores_the_panel_and_the_commit_box_not_the_console() {
    // page.tsx:205-211 (`String(panelWidth)` on pointer up), CommitBox.tsx
    // :154-160 (only `boxHeight != null`), page.tsx:247-250 (the console's
    // effect stores on every change instead).
    assert_eq!(
        stored_on_release(Strip::Panel, Some(400.)),
        Some(("claudius.git.changesPanelWidth", 400.))
    );
    assert_eq!(
        stored_on_release(Strip::CommitBox, Some(90.)),
        Some(("claudius.git.commitBoxHeight", 90.))
    );
    assert_eq!(stored_on_release(Strip::CommitBox, None), None);
    assert_eq!(stored_on_release(Strip::Console, Some(250.)), None);
}

#[test]
fn the_pointer_comes_up_with_its_last_button() {
    // U12g2. Under `setPointerCapture` (page.tsx:193, CommitBox.tsx:145,
    // GitConsole.tsx:113) a second button's press and release are chorded
    // `pointermove`s; `pointerup`, which ends each drag (`onPointerUp`),
    // fires when no button is left down, whichever came up last.
    let mut b = Buttons::of(Button::Left);
    b.down(Button::Right);
    assert!(!b.up(Button::Right), "a second button's release");
    assert!(b.has(Button::Left));
    assert!(b.up(Button::Left), "the last one");
    let mut b = Buttons::of(Button::Left);
    b.down(Button::Middle);
    b.down(Button::Right);
    assert!(!b.up(Button::Left), "the first button isn't the last");
    assert!(!b.up(Button::Middle));
    assert!(b.has(Button::Right) && !b.has(Button::Left));
    assert!(b.up(Button::Right));
    // A press counts once; a button that went down before the handle's
    // press wasn't counted, and its release ends nothing.
    let mut b = Buttons::of(Button::Middle);
    b.down(Button::Middle);
    assert!(!b.up(Button::Right));
    assert!(!b.up(Button::Left));
    assert!(b.up(Button::Middle));
}

#[test]
fn a_left_or_middle_press_starts_a_drag_a_right_one_none() {
    // The handlers take any button (no `e.button` test); a right press
    // opens the window's context menu instead (context-menu.ts:281-339).
    assert!(Button::Left.starts_drag());
    assert!(Button::Middle.starts_drag());
    assert!(!Button::Right.starts_drag());
}

#[test]
fn the_stored_sizes_join_the_toggles() {
    let none = Prefs::read(|_| None);
    assert_eq!(
        (
            none.panel_width,
            none.commit_box_height,
            none.console_height
        ),
        (320., None, CONSOLE_DEFAULT)
    );
    let p = Prefs::read(|k| {
        Some(
            match k {
                "claudius.git.changesPanelWidth" => "512",
                "claudius.git.commitBoxHeight" => "700",
                _ => return None,
            }
            .to_owned(),
        )
    });
    assert_eq!((p.panel_width, p.commit_box_height), (512., Some(600.)));
    assert_eq!(Prefs::default().panel_width, 320.);
    assert_eq!(Prefs::default().commit_box_height, None);
    // A new page starts at the default width with no box height.
    let pg = page();
    assert_eq!((pg.panel_width, pg.commit_box_height), (320., None));
}

// ---- the busy indicators ----------------------------------------------------

#[test]
fn animate_spin_is_one_linear_turn_a_second() {
    // Tailwind's `--animate-spin: spin 1s linear infinite`.
    assert_eq!(SPIN.as_millis(), 1000);
}

#[test]
fn each_indicator_moves_with_its_busy_flag() {
    let mut p = page();
    assert_eq!(spinners(&p), Spinners::default(), "an idle page");
    // page.tsx:1782 / ChangesList.tsx:491 / GitFileWindow.tsx:69.
    p.status_loading = true;
    assert_eq!(
        spinners(&p),
        Spinners {
            status: true,
            ..Spinners::default()
        }
    );
    p.status_loading = false;
    // BranchSwitcher.tsx:487.
    p.branches.loading = true;
    assert_eq!(
        spinners(&p),
        Spinners {
            branches: true,
            ..Spinners::default()
        }
    );
    p.branches.loading = false;
    // CommitBox.tsx:427 (pulse) and :492 (Loader2 while cancelling).
    p.commit_box.generating = true;
    assert_eq!(
        spinners(&p),
        Spinners {
            generating: true,
            ..Spinners::default()
        }
    );
    p.commit_box.generating = false;
    p.commit_box.cancelling = true;
    assert_eq!(
        spinners(&p),
        Spinners {
            cancelling: true,
            ..Spinners::default()
        }
    );
    p.commit_box.cancelling = false;
    // GitConsole.tsx:448.
    p.console.prompt.running = true;
    assert_eq!(
        spinners(&p),
        Spinners {
            prompt: true,
            ..Spinners::default()
        }
    );
    p.console.prompt.running = false;
    // FileEditor.tsx:754 (Save) and :793 (the old side's header).
    let mut e = FileEditor::mount("a.ts", true, DiffMode::Worktree);
    e.loading = false;
    e.saving = true;
    p.editor = Some(e);
    assert_eq!(
        spinners(&p),
        Spinners {
            saving: true,
            ..Spinners::default()
        }
    );
    let e = p.editor.as_mut().unwrap();
    e.saving = false;
    e.old_loading = true;
    assert_eq!(
        spinners(&p),
        Spinners {
            old_side: true,
            ..Spinners::default()
        }
    );
}

// ---- FileEditor's Tab -------------------------------------------------------

#[test]
fn tab_types_exactly_two_spaces() {
    // FileEditor.tsx:682: `draft.slice(0, selectionStart) + "  " +
    // draft.slice(selectionEnd)`. The view replaces the selection with it
    // (`u12g_view.rs::tab_in_the_editor_types_two_spaces_over_the_selection`).
    assert_eq!(TAB_TEXT, "  ");
}
