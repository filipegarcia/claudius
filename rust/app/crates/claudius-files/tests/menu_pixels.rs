//! The Files page's context menu as it is drawn (U22k6): the frames of
//! `examples/files_menu_shots.rs`, read back pixel by pixel from gpui's
//! headless Metal renderer (no window on screen).
//!
//! - Each item draws its icon and its label (a text child of the item,
//!   FilePathContextMenu.tsx:131-132) on the panel, and nothing after the
//!   label.
//! - While the reveal request runs the item is drawn at half strength
//!   (`disabled:opacity-50`, :128).
//! - The keyboard's focus draws the toolkit's 2 px ring inside the focused
//!   item's edge, and on no other.
//!
//! Skipped without Metal.

#![cfg(target_os = "macos")]

#[path = "support/menu_stage.rs"]
mod menu_stage;

use claudius_gpui_theme::{ThemeName, hsla};
use claudius_theme::Theme as Tokens;
use gpui::{Bounds, Hsla, Pixels, point, px, size};
use menu_stage::{Frame, Stage, metal, stage};

const THEME: ThemeName = ThemeName::Dark;

fn rgb(c: Hsla) -> [u8; 3] {
    let c = gpui::Rgba::from(c);
    let byte = |v: f32| (v * 255.).round() as u8;
    [byte(c.r), byte(c.g), byte(c.b)]
}

fn panel() -> [u8; 3] {
    rgb(hsla(Tokens::of(THEME).palette.panel))
}

fn foreground() -> [u8; 3] {
    rgb(hsla(Tokens::of(THEME).palette.foreground))
}

fn accent() -> [u8; 3] {
    rgb(hsla(Tokens::of(THEME).palette.accent))
}

/// How far a pixel is from a colour: the largest channel difference.
fn off(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter().zip(b).map(|(x, y)| x.abs_diff(y)).max().unwrap()
}

/// Equal within what the renderer's colour conversion rounds off.
fn is(a: [u8; 3], b: [u8; 3]) -> bool {
    off(a, b) <= 3
}

/// The part of an item `from..to` px right of its left edge, inside its
/// `py-1.5`.
fn part(item: Bounds<Pixels>, from: f32, to: f32) -> Bounds<Pixels> {
    Bounds::new(
        point(item.left() + px(from), item.top() + px(6.)),
        size(px(to - from), item.size.height - px(12.)),
    )
}

/// The item's icon (`px-3`, then `h-3 w-3`) and where its label starts
/// (`gap-2` after the icon).
const ICON: (f32, f32) = (12., 24.);
const LABEL: (f32, f32) = (32., 150.);
/// `gap-2` between them (a pixel in from each, for the antialiasing).
const GAP: (f32, f32) = (25., 31.);
/// Past the longest label ("Reveal in Finder" ends near 125 px).
const AFTER: (f32, f32) = (150., 210.);

/// How many pixels of `area` are ink (not the panel), and the strongest
/// ink's distance from the panel.
fn ink(frame: &Frame, area: Bounds<Pixels>) -> (usize, u8) {
    let pixels = frame.pixels(area);
    let strengths: Vec<u8> = pixels.iter().map(|p| off(*p, panel())).collect();
    (
        strengths.iter().filter(|s| **s > 24).count(),
        strengths.into_iter().max().unwrap_or(0),
    )
}

fn folder_menu() -> Stage {
    let mut s = stage(THEME);
    s.open_menu("src/", true);
    s
}

#[test]
fn each_item_draws_its_icon_and_its_label_on_the_panel() {
    if !metal() {
        return;
    }
    let mut s = folder_menu();
    let items = [s.bounds("files-menu-reveal"), s.bounds("files-menu-find")];
    let menu = s.bounds("file-path-context-menu");
    let f = s.frame();
    // The panel's own surface, inside its border and between the items'
    // padding.
    assert!(is(
        f.at(f32::from(menu.left()) + 3., f32::from(menu.top()) + 3.),
        panel()
    ));
    for (i, item) in items.into_iter().enumerate() {
        let (icon, _) = ink(&f, part(item, ICON.0, ICON.1));
        assert!(icon >= 8, "item {i}: its icon ({icon} px of ink)");
        let (gap, _) = ink(&f, part(item, GAP.0, GAP.1));
        assert_eq!(gap, 0, "item {i}: ink between its icon and its label");
        let (label, strongest) = ink(&f, part(item, LABEL.0, LABEL.1));
        assert!(label >= 60, "item {i}: its label ({label} px of ink)");
        // `text-[var(--foreground)]`: the glyphs' cores reach the
        // foreground.
        let full = off(foreground(), panel());
        assert!(
            strongest >= full - 24,
            "item {i}: the label's ink is {strongest} from the panel, the foreground {full}"
        );
        // Nothing after the label: the rest of the row is the panel.
        let (after, _) = ink(&f, part(item, AFTER.0, AFTER.1));
        assert_eq!(after, 0, "item {i}: ink after its label");
        // No ring without the keyboard's focus.
        let mid = f32::from(item.top()) + 14.;
        assert!(is(f.at(f32::from(item.left()), mid), panel()), "item {i}");
    }
    // "Find in folder" is the shorter label: less ink than Reveal's.
    let reveal = ink(&f, part(items[0], LABEL.0, LABEL.1)).0;
    let find = ink(&f, part(items[1], LABEL.0, LABEL.1)).0;
    assert_ne!(reveal, find, "two different labels");
}

#[test]
fn the_reveal_item_is_drawn_at_half_strength_while_its_request_runs() {
    if !metal() {
        return;
    }
    let mut s = stage(THEME);
    s.open_menu("README.md", false);
    let item = s.bounds("files-menu-reveal");
    let idle = s.frame();
    s.hold_reveal();
    assert_eq!(s.bounds("files-menu-reveal"), item, "the item stays put");
    let busy = s.frame();
    for (what, (from, to)) in [("label", LABEL), ("icon", ICON)] {
        let (n_idle, full) = ink(&idle, part(item, from, to));
        let (n_busy, half) = ink(&busy, part(item, from, to));
        assert!(n_idle > 0 && n_busy > 0, "the {what} is drawn in both");
        // `disabled:opacity-50`: the ink is half way to the panel.
        let ratio = f32::from(half) / f32::from(full);
        assert!(
            (0.4..=0.6).contains(&ratio),
            "the {what}: {half} of {full} from the panel"
        );
    }
}

/// The first 2 px inside `item`'s left edge, half way down, and the third.
fn left_edge(f: &Frame, item: Bounds<Pixels>) -> [[u8; 3]; 3] {
    let (x, y) = (f32::from(item.left()), f32::from(item.top()) + 14.);
    [f.at(x, y), f.at(x + 1., y), f.at(x + 2., y)]
}

fn ringed(f: &Frame, item: Bounds<Pixels>) -> bool {
    let [a, b, c] = left_edge(f, item);
    let (x, y) = (f32::from(item.right()) - 1., f32::from(item.top()) + 14.);
    is(a, accent()) && is(b, accent()) && is(c, panel()) && is(f.at(x, y), accent())
}

fn bare(f: &Frame, item: Bounds<Pixels>) -> bool {
    left_edge(f, item).iter().all(|p| is(*p, panel()))
}

#[test]
fn the_keyboard_s_focus_draws_its_ring_on_the_focused_item() {
    if !metal() {
        return;
    }
    let mut s = folder_menu();
    let (reveal, find) = (s.bounds("files-menu-reveal"), s.bounds("files-menu-find"));
    let f = s.frame();
    assert!(bare(&f, reveal) && bare(&f, find), "no ring as it opens");
    // Shift-Tab from the page: the last item, then the one before.
    s.press("shift-tab");
    let f = s.frame();
    assert!(ringed(&f, find), "{:?}", left_edge(&f, find));
    assert!(bare(&f, reveal));
    s.press("shift-tab");
    let f = s.frame();
    assert!(ringed(&f, reveal), "{:?}", left_edge(&f, reveal));
    assert!(bare(&f, find));
    // The label is still drawn inside the ring.
    assert!(ink(&f, part(reveal, LABEL.0, LABEL.1)).0 >= 60);
}

/// `a` over `under` at `alpha`, as the renderer blends it.
fn over(under: [u8; 3], a: [u8; 3], alpha: f32) -> [u8; 3] {
    let mix = |u: u8, c: u8| (f32::from(u) + (f32::from(c) - f32::from(u)) * alpha).round() as u8;
    [
        mix(under[0], a[0]),
        mix(under[1], a[1]),
        mix(under[2], a[2]),
    ]
}

/// U21p13n3: with no workspace the header's search is `disabled={!wsId}`
/// with `disabled:opacity-40` (page.tsx:376-379): the box, its fill and its
/// border, at 40 % over the header; the `Search` icon is the box's sibling
/// (`pointer-events-none absolute`, :372), so it keeps its full muted
/// colour. Not the box at full strength with gpui-component's prefix icon
/// halved.
#[test]
fn the_search_box_without_a_workspace_dims_to_40_percent_but_not_its_icon() {
    if !metal() {
        return;
    }
    let mut s = stage(THEME);
    s.without_workspace(THEME);
    // The box: its text 33 px in and 5 down (`pl-8`, `py-1`, the border).
    let line = s.field("Search files");
    let (left, top) = (f32::from(line.left()) - 33., f32::from(line.top()) - 5.);
    let f = s.frame();
    let p = Tokens::of(THEME).palette;
    // Between the icon and the text, on the top border and above the box.
    let x = left + 28.;
    let under = f.at(x, top - 3.);
    assert!(is(under, panel()), "the header: {under:?}");
    let surface = f.at(x, top + 13.);
    let want = over(under, rgb(hsla(p.panel_2)), 0.4);
    assert!(off(surface, want) <= 2, "the fill: {surface:?} vs {want:?}");
    let border = f.at(x, top);
    let want = over(under, rgb(hsla(p.border)), 0.4);
    assert!(off(border, want) <= 2, "the border: {border:?} vs {want:?}");
    // The icon: 14 px, 10 px in and 6 down; its strokes reach the muted
    // colour.
    let icon = Bounds::new(point(px(left + 10.), px(top + 6.)), size(px(14.), px(14.)));
    let strongest = f
        .pixels(icon)
        .into_iter()
        .max_by_key(|c| off(*c, surface))
        .unwrap();
    let muted = rgb(hsla(p.muted));
    assert!(
        off(strongest, muted) <= 12,
        "the icon is muted: {strongest:?} vs {muted:?}"
    );
}
