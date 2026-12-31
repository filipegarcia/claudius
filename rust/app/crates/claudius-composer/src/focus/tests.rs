//! One test per focus rule, named after it, citing its PromptInput.tsx
//! line. (No golden: the rules read the DOM, not values a recorder can
//! replay; the TS lines are quoted instead.)

use super::*;

const NONE: HostFocus = HostFocus {
    permission_up: false,
    overlay_open: false,
};
const CARD: HostFocus = HostFocus {
    permission_up: true,
    overlay_open: false,
};
const OVERLAY: HostFocus = HostFocus {
    permission_up: false,
    overlay_open: true,
};

fn deps(id: Option<&str>, ready: bool) -> ReadyDeps {
    ReadyDeps {
        session_id: id.map(str::to_owned),
        ready,
    }
}

#[test]
fn in_other_editor_is_a_text_field_other_than_the_box() {
    // :489–493: `ae !== document.body && ae !== taRef.current && (INPUT
    // || TEXTAREA || isContentEditable)`.
    assert!(in_other_editor(FocusAt::Field));
    assert!(!in_other_editor(FocusAt::Box));
    // `document.body`, a button (the permission card's decline), nothing.
    assert!(!in_other_editor(FocusAt::Elsewhere));
}

#[test]
fn become_ready_queues_a_frame_for_a_bound_ready_session() {
    // :485–486: `if (!ready) return; if (!sessionId) return;`.
    let none = deps(None, false);
    let mut p = Pending::default();
    p.on_ready_deps(&none, &deps(Some("s1"), true), FocusAt::Elsewhere);
    assert!(p.ready);
    let mut p = Pending::default();
    p.on_ready_deps(&none, &deps(Some("s1"), false), FocusAt::Elsewhere);
    assert!(!p.ready, "not ready");
    let mut p = Pending::default();
    p.on_ready_deps(
        &deps(Some("s1"), false),
        &deps(None, true),
        FocusAt::Elsewhere,
    );
    assert!(!p.ready, "no session");
    // The box already focused still queues (`focus()` is then a no-op).
    let mut p = Pending::default();
    p.on_ready_deps(&none, &deps(Some("s1"), true), FocusAt::Box);
    assert!(p.ready);
}

#[test]
fn become_ready_skips_while_another_editor_holds_focus() {
    // :495: `if (inOtherEditor()) return;` before scheduling.
    let mut p = Pending::default();
    p.on_ready_deps(&deps(None, false), &deps(Some("s1"), true), FocusAt::Field);
    assert!(!p.ready);
}

#[test]
fn become_ready_reruns_only_when_its_deps_change() {
    // `[sessionId, ready]` (:511): an unchanged pair doesn't re-run the
    // effect, so a frame it queued stays queued and none is added.
    let d = deps(Some("s1"), true);
    let mut p = Pending {
        ready: true,
        ..Pending::default()
    };
    p.on_ready_deps(&d, &d, FocusAt::Field);
    assert!(p.ready, "an unchanged pair leaves the queued frame");
    let mut p = Pending::default();
    p.on_ready_deps(&d, &d, FocusAt::Elsewhere);
    assert!(!p.ready, "an unchanged pair queues nothing");
    // A session switch while ready re-runs it.
    let mut p = Pending::default();
    p.on_ready_deps(&d, &deps(Some("s2"), true), FocusAt::Elsewhere);
    assert!(p.ready);
}

#[test]
fn become_ready_cleanup_cancels_the_queued_frame() {
    // :511 `return () => cancelAnimationFrame(handle)`: ready flipping
    // back (or the session going) before the frame cancels it.
    let mut p = Pending {
        ready: true,
        ..Pending::default()
    };
    p.on_ready_deps(
        &deps(Some("s1"), true),
        &deps(Some("s1"), false),
        FocusAt::Elsewhere,
    );
    assert!(!p.ready);
    // Another editor taking focus by the re-run cancels it too.
    let mut p = Pending {
        ready: true,
        ..Pending::default()
    };
    p.on_ready_deps(
        &deps(Some("s1"), true),
        &deps(Some("s2"), true),
        FocusAt::Field,
    );
    assert!(!p.ready);
    // The other slots are other effects': untouched.
    let mut p = Pending {
        ready: true,
        activation: true,
        action: true,
    };
    p.on_ready_deps(
        &deps(Some("s1"), true),
        &deps(None, true),
        FocusAt::Elsewhere,
    );
    assert_eq!(
        p,
        Pending {
            ready: false,
            activation: true,
            action: true,
        }
    );
}

#[test]
fn become_ready_frame_rechecks_the_permission_modal_and_the_editor() {
    // :504 `if (document.querySelector("[data-permission-modal]")) return;`
    // :508 `if (inOtherEditor()) return;` then :509 `taRef.current?.focus()`.
    let p = Pending {
        ready: true,
        ..Pending::default()
    };
    assert!(p.lands(FocusAt::Elsewhere, NONE, false));
    assert!(
        !p.lands(FocusAt::Elsewhere, CARD, false),
        "a permission card"
    );
    assert!(
        !p.lands(FocusAt::Field, NONE, false),
        "an editor took focus"
    );
    // The decline button holding focus is no editor; the card itself is
    // what stops it.
    assert!(!p.lands(FocusAt::Elsewhere, CARD, false));
}

#[test]
fn window_focus_queues_a_frame_while_mounted() {
    // :528–529: the listener is the Electron build's (always, here);
    // :537 `if (!taRef.current) return;`: the composer is mounted.
    let mut p = Pending::default();
    p.on_activation(true);
    assert!(p.activation);
    let mut p = Pending::default();
    p.on_activation(false);
    assert!(!p.any());
    // A second focus event replaces the queued frame (:532): still one.
    let mut p = Pending::default();
    p.on_activation(true);
    p.on_activation(true);
    assert_eq!(
        p,
        Pending {
            activation: true,
            ..Pending::default()
        }
    );
}

#[test]
fn window_focus_frame_skips_only_for_another_editor() {
    // :536–544: the settled `activeElement` is read in the frame; the
    // permission card isn't looked at (mirrored: its decline button
    // loses focus to the box).
    let p = Pending {
        activation: true,
        ..Pending::default()
    };
    assert!(p.lands(FocusAt::Elsewhere, NONE, false));
    assert!(
        p.lands(FocusAt::Elsewhere, CARD, false),
        "the card doesn't stop it"
    );
    assert!(p.lands(FocusAt::Box, NONE, false));
    assert!(!p.lands(FocusAt::Field, NONE, false));
}

#[test]
fn a_handlers_focus_is_unconditional() {
    // :1160 / :1602 / :615: `taRef.current?.focus()` with no guard.
    let mut p = Pending::default();
    p.on_action();
    assert!(p.lands(FocusAt::Field, CARD, false));
}

#[test]
fn focus_on_a_disabled_box_does_nothing() {
    // `disabled={inputDisabled || bashRunning}`: the browser ignores
    // `focus()` on a disabled textarea.
    let p = Pending {
        ready: true,
        activation: true,
        action: true,
    };
    assert!(!p.lands(FocusAt::Elsewhere, NONE, true));
    assert!(p.lands(FocusAt::Elsewhere, NONE, false));
}

#[test]
fn no_focus_lands_under_a_window_overlay() {
    // Deliberate: the overlay keeps the focus for its keys (the TS's
    // listen on the window); it gives the focus back when it closes.
    let all = Pending {
        ready: true,
        activation: true,
        action: true,
    };
    assert!(!all.lands(FocusAt::Elsewhere, OVERLAY, false));
    for one in [
        Pending {
            ready: true,
            ..Pending::default()
        },
        Pending {
            activation: true,
            ..Pending::default()
        },
        Pending {
            action: true,
            ..Pending::default()
        },
    ] {
        assert!(!one.lands(FocusAt::Elsewhere, OVERLAY, false), "{one:?}");
        assert!(one.lands(FocusAt::Elsewhere, NONE, false), "{one:?}");
    }
}

#[test]
fn unmount_cancels_every_queued_frame() {
    // :511 and :550 cancel theirs; a handler's frame finds no textarea.
    let mut p = Pending {
        ready: true,
        activation: true,
        action: true,
    };
    p.cancel();
    assert!(!p.any());
    assert!(!p.lands(FocusAt::Elsewhere, NONE, false));
}

#[test]
fn key_path_is_the_box_with_focus_else_the_pickers_while_mounted() {
    // PromptInput's `onKeyDown` is the textarea's; the pickers' listeners
    // are the window's, capture phase (SlashCommandPicker.tsx:217).
    assert_eq!(key_path(true, true), KeyPath::Box);
    assert_eq!(key_path(true, false), KeyPath::Box);
    assert_eq!(key_path(false, true), KeyPath::Picker);
    assert_eq!(key_path(false, false), KeyPath::None);
}

#[test]
fn coming_back_to_the_window_leaves_a_web_page_the_focus() {
    let queued = |ready, activation, action| Pending {
        ready,
        activation,
        action,
    };
    assert!(!queued(false, true, false).lands(FocusAt::Page, NONE, false));
    // `focus()` over an `<iframe>` takes the focus all the same.
    assert!(queued(true, false, false).lands(FocusAt::Page, NONE, false));
    assert!(queued(false, false, true).lands(FocusAt::Page, NONE, false));
}
