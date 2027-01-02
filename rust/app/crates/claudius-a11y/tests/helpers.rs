//! The helpers' AccessKit nodes, through the probe's `node_of` (the node an
//! element writes, before it is drawn): `pressable`, `toggle`,
//! `disclosure`, each `A11yExtra` field, and the `Ring` (inset and outer).

use claudius_a11y::probe::{Snapshot, node_of};
use claudius_a11y::{
    A11yExt as _, Invalid, Live, Messages as _, Place, Pressable as _, Ring, Role, Toggled,
};
use claudius_gpui_theme::{ThemeName, hsla};
use claudius_theme::Theme as Tokens;
use gpui::{
    Hsla, InteractiveElement as _, StatefulInteractiveElement as _, StyleRefinement, Styled as _,
    div, px,
};

fn button() -> gpui::Stateful<gpui::Div> {
    div()
        .id("refresh")
        .pressable(Role::Button, "Refresh", ThemeName::Dark)
}

#[test]
fn a_pressable_is_a_named_focusable_control() {
    let n = node_of(button().on_click(|_, _, _| {}));
    assert_eq!(n.role(), Some(Role::Button));
    assert_eq!(n.name(), Some("Refresh"));
    assert!(n.focusable(), "focusable: AccessKit's Focus action");
    assert!(n.clickable(), "on_click: AccessKit's Click action");
    // Not drawn: no path, so not "in the tree" (`find` gives drawn ones).
    assert!(n.path.is_empty() && n.bounds.is_none());
    assert!(!n.in_tree());
    // Nothing it didn't set.
    assert_eq!(n.toggled(), None);
    assert_eq!(n.expanded(), None);
    assert_eq!(n.selected(), None);
    assert_eq!(n.description(), None);
    assert_eq!(n.live(), None);
    assert!(!n.modal() && !n.disabled() && !n.busy() && !n.required());
    assert_eq!(n.invalid(), None);
}

#[test]
fn a_plain_clickable_div_has_no_node_and_no_name() {
    // What ~690 controls are today: clickable, but no role (GPUI adds no
    // node), no name and no Focus action.
    let n = node_of(div().id("raw").on_click(|_, _, _| {}));
    assert_eq!(n.role(), None);
    assert_eq!(n.name(), None);
    assert!(!n.focusable());
    assert!(n.clickable());
    // `node_of` has no path, so nothing it returns is "in the tree".
    assert!(!n.in_tree());
}

#[test]
fn the_role_and_the_name_are_the_ones_given() {
    for role in [Role::Button, Role::Link, Role::Tab, Role::MenuItem] {
        let n = node_of(
            div()
                .id("x")
                .pressable(role, format!("{role:?} x"), ThemeName::Light),
        );
        assert_eq!(n.role(), Some(role));
        assert_eq!(n.name(), Some(format!("{role:?} x").as_str()));
    }
}

#[test]
fn a_toggle_carries_its_state() {
    let of = |state: Toggled| -> Snapshot {
        node_of(
            div()
                .id("auto")
                .pressable(Role::Switch, "Auto-save", ThemeName::Dark)
                .toggle(state),
        )
    };
    assert_eq!(of(Toggled::True).toggled(), Some(Toggled::True));
    assert_eq!(of(Toggled::False).toggled(), Some(Toggled::False));
    assert_eq!(of(Toggled::Mixed).toggled(), Some(Toggled::Mixed));
    // A bool converts.
    let on = node_of(
        div()
            .id("c")
            .pressable(Role::CheckBox, "Hide", ThemeName::Dark)
            .toggle(true),
    );
    assert_eq!(on.role(), Some(Role::CheckBox));
    assert_eq!(on.toggled(), Some(Toggled::True));
    let off = node_of(
        div()
            .id("c")
            .pressable(Role::CheckBox, "Hide", ThemeName::Dark)
            .toggle(false),
    );
    assert_eq!(off.toggled(), Some(Toggled::False));
    assert_eq!(off.expanded(), None);
}

#[test]
fn a_disclosure_carries_expanded() {
    for open in [true, false] {
        let n = node_of(
            div()
                .id("more")
                .pressable(Role::Button, "Show more", ThemeName::Dark)
                .disclosure(open),
        );
        assert_eq!(n.expanded(), Some(open));
        assert_eq!(n.toggled(), None);
    }
}

#[test]
fn each_extra_lands_on_the_node() {
    let base = || div().id("x").role(Role::Dialog).aria_label("Confirm");

    let n = node_of(base().a11y_live(Live::Polite, "Saved"));
    assert_eq!(n.live(), Some(Live::Polite));
    let n = node_of(base().a11y_live(Live::Assertive, "Saved"));
    assert_eq!(n.live(), Some(Live::Assertive));
    let n = node_of(base().a11y_live(Live::Off, "Saved"));
    assert_eq!(n.live(), Some(Live::Off));

    assert!(node_of(base().a11y_modal(true)).modal());
    assert!(node_of(base().a11y_disabled(true)).disabled());
    assert!(node_of(base().a11y_busy(true)).busy());
    assert!(node_of(base().a11y_required(true)).required());
    assert_eq!(
        node_of(base().a11y_invalid(Invalid::True)).invalid(),
        Some(Invalid::True)
    );
    assert_eq!(
        node_of(base().a11y_invalid(Invalid::Spelling)).invalid(),
        Some(Invalid::Spelling)
    );

    // `false` / `None` write nothing.
    let n = node_of(
        base()
            .a11y_modal(false)
            .a11y_disabled(false)
            .a11y_busy(false)
            .a11y_required(false)
            .a11y_invalid(None),
    );
    assert!(!n.modal() && !n.disabled() && !n.busy() && !n.required());
    assert_eq!(n.invalid(), None);
    assert_eq!(n.live(), None);

    // `.a11y()` alone adds nothing.
    let n = node_of(base().a11y());
    assert_eq!(n.role(), Some(Role::Dialog));
    assert_eq!(n.name(), Some("Confirm"));
    assert_eq!(n.live(), None);
    assert!(!n.modal());
}

#[test]
fn the_extras_combine_and_keep_the_inner_node() {
    let n = node_of(
        div()
            .id("send")
            .pressable(Role::Button, "Send", ThemeName::Dark)
            .aria_description("Sends the prompt")
            .a11y_disabled(true)
            .a11y_busy(true)
            .a11y_live(Live::Polite, "Saved")
            .a11y_modal(true)
            .a11y_required(true)
            .a11y_invalid(Invalid::Grammar)
            // The chain goes on after the wrapper (it forwards
            // `StatefulInteractiveElement`).
            .on_click(|_, _, _| {}),
    );
    assert_eq!(n.role(), Some(Role::Button));
    assert_eq!(n.name(), Some("Send"));
    assert_eq!(n.description(), Some("Sends the prompt"));
    assert!(n.focusable() && n.clickable());
    assert!(n.disabled() && n.busy() && n.modal() && n.required());
    assert_eq!(n.live(), Some(Live::Polite));
    assert_eq!(n.invalid(), Some(Invalid::Grammar));
}

/// `<button disabled>` (T07b2d6): disabled, the role, the name and the
/// disabled flag, and neither focusable (no Tab stop) nor clickable;
/// enabled, a pressable with its click. `pressable_or_disabled` is the same
/// without the click, which its caller adds.
#[test]
fn a_disabled_control_keeps_its_role_and_name_and_nothing_else() {
    let control = |disabled: bool| {
        node_of(div().id("send").clickable_or_disabled(
            disabled,
            Role::Button,
            "Send",
            ThemeName::Dark,
            |_, _, _| {},
        ))
    };
    let off = control(true);
    assert_eq!(off.role(), Some(Role::Button));
    assert_eq!(off.name(), Some("Send"));
    assert!(off.disabled());
    assert!(!off.focusable(), "no focus handle, so no Tab stop");
    assert!(!off.clickable(), "no click while disabled");

    let on = control(false);
    assert_eq!(on.role(), Some(Role::Button));
    assert_eq!(on.name(), Some("Send"));
    assert!(!on.disabled());
    assert!(on.focusable() && on.clickable());

    let bare = |disabled: bool| {
        node_of(div().id("next").pressable_or_disabled(
            disabled,
            Role::MenuItem,
            "Next",
            ThemeName::Light,
        ))
    };
    let off = bare(true);
    assert_eq!(off.role(), Some(Role::MenuItem));
    assert_eq!(off.name(), Some("Next"));
    assert!(off.disabled() && !off.focusable() && !off.clickable());
    let on = bare(false);
    assert_eq!(on.role(), Some(Role::MenuItem));
    assert!(!on.disabled() && on.focusable() && !on.clickable());
    // Its caller's click lands on the wrapper.
    let clicked = node_of(
        div()
            .id("next")
            .pressable_or_disabled(false, Role::Button, "Next", ThemeName::Light)
            .on_click(|_, _, _| {}),
    );
    assert!(clicked.focusable() && clicked.clickable());
}

/// One 2 px unblurred shadow in `color`, not offset.
#[track_caller]
fn ring_shadow(ring: Ring, color: Hsla) -> gpui::BoxShadow {
    let s = ring.style(StyleRefinement::default());
    let shadows = s.box_shadow.expect("the ring is a box shadow");
    assert_eq!(shadows.len(), 1);
    let shadow = shadows[0].clone();
    assert_eq!(shadow.color, color);
    assert_eq!(shadow.spread_radius, px(2.));
    assert_eq!(shadow.blur_radius, px(0.));
    assert_eq!(shadow.offset, gpui::point(px(0.), px(0.)));
    shadow
}

/// The default ring (U22c3): inside the control's edge, so it is a ring on
/// a control without a background too (GPUI fills the box under an outer
/// shadow; `ring_pixels.rs` reads the drawn pixels).
#[test]
fn the_ring_is_the_palettes_accent_two_pixels_inside_the_edge() {
    assert_eq!(Place::default(), Place::Inset);
    let inset = |color| Ring {
        color,
        place: Place::Inset,
    };
    for theme in [ThemeName::Dark, ThemeName::Light] {
        let accent = hsla(Tokens::of(theme).palette.accent);
        assert_eq!(Ring::of(theme), inset(accent));
        assert_eq!(Ring::from(theme), inset(accent));
        assert_eq!(Ring::from(Tokens::of(theme).palette.accent), inset(accent));
    }
    let red: Hsla = gpui::red();
    assert_eq!(Ring::from(red), inset(red));
    assert!(ring_shadow(Ring::from(red), red).inset);
}

/// `outer()` is the same ring outside the edge (Tailwind's `ring-2`), for
/// a control its content covers.
#[test]
fn an_outer_ring_is_the_same_two_pixels_outside_the_edge() {
    let red: Hsla = gpui::red();
    let outer = Ring::from(red).outer();
    assert_eq!(
        outer,
        Ring {
            color: red,
            place: Place::Outer
        }
    );
    assert_eq!(outer.outer(), outer);
    assert!(!ring_shadow(outer, red).inset);
    let accent = Ring::of(ThemeName::Light);
    assert_eq!(accent.outer().color, accent.color);
}

/// U05l's math view (`claudius-chat/src/view/math_view.rs` ~290-300,
/// ~370-380) draws each formula as `div().id(..).role(Role::Math)
/// .aria_label(tex)`. Its mutants M10 (no role) and M11 (no label) survived
/// because nothing headless could read either. The probe can: each mutant's
/// node differs from the real one. (The math div itself is drawn inside
/// gpui-kit's `TextView` from a private module, so killing them in
/// `claudius-chat`'s own tests needs its `src/` to end that chain in
/// `.a11y()`: U22e / U22f.)
#[test]
fn the_probe_tells_the_math_views_m10_and_m11_mutants_apart() {
    let tex = r"\frac{a}{b}";
    let real = node_of(div().id("math-block-1").role(Role::Math).aria_label(tex));
    let m10 = node_of(div().id("math-block-1").aria_label(tex));
    let m11 = node_of(div().id("math-block-1").role(Role::Math));
    assert_eq!(real.role(), Some(Role::Math));
    assert_eq!(real.name(), Some(tex));
    assert_ne!(m10.role(), real.role(), "M10 (no role) is caught");
    assert_ne!(m11.name(), real.name(), "M11 (no label) is caught");
}

#[test]
fn a11y_url_writes_the_links_target_url() {
    let url = "https://claudius.network/notes";
    let n = node_of(
        div()
            .id("msg-link")
            .pressable(Role::Link, url, ThemeName::Dark)
            .a11y_url(url),
    );
    assert_eq!(n.role(), Some(Role::Link));
    assert_eq!(n.name(), Some(url));
    assert_eq!(n.url(), Some(url));
}

#[test]
fn block_a11y_exposes_generic_container_only_with_non_empty_plan() {
    use std::sync::Arc;

    use claudius_a11y::block::{A11yNode, Kind, block_a11y, encode};
    use gpui::{Element as _, IntoElement as _};

    let empty = block_a11y(
        "empty",
        div().into_any_element(),
        Some(Arc::new(encode(&[]))),
    );
    assert_eq!(empty.a11y_role(), None);

    let none = block_a11y("none", div().into_any_element(), None);
    assert_eq!(none.a11y_role(), None);

    let plan = encode(&[A11yNode::new(Kind::Paragraph, "See docs").with(vec![
        A11yNode::new(Kind::Text, "See "),
        A11yNode::new(
            Kind::Link {
                url: "https://example.com".into(),
            },
            "docs",
        ),
    ])]);
    assert_eq!(plan.len(), 3);
    assert_eq!(plan.links().len(), 1);
    assert_eq!(plan.links()[0].1.as_ref(), "https://example.com");

    let wrapped = block_a11y("p1", div().into_any_element(), Some(Arc::new(plan)));
    assert_eq!(wrapped.a11y_role(), Some(Role::GenericContainer));
}

/// GF577: a browser's own cursors, the hand over a link and the arrow over a
/// `<button>`; a cursor the element sets itself stays.
#[test]
fn a_link_has_the_hand_and_a_button_the_arrow() {
    let cursor = |mut d: gpui::Stateful<gpui::Div>| d.interactivity().base_style.mouse_cursor;
    let link = |d: gpui::Stateful<gpui::Div>| d.pressable(Role::Link, "Docs", ThemeName::Dark);
    assert_eq!(cursor(button()), None);
    assert_eq!(
        cursor(link(div().id("docs"))),
        Some(gpui::CursorStyle::PointingHand)
    );
    for own in [
        link(div().id("docs")).cursor_grab(),
        link(div().id("docs").cursor_grab()),
    ] {
        assert_eq!(cursor(own), Some(gpui::CursorStyle::OpenHand));
    }
}
