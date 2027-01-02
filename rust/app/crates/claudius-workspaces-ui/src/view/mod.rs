//! The dialogs on screen, light and dark, after the React components'
//! Tailwind classes. Each is an entity its host draws over the window (the
//! overlays are `absolute inset-0`: the host puts them in a full-window
//! layer), emitting what it needs from the host.
//!
//! Where GPUI draws differently from the browser:
//! - the form's Permission mode and Agent `<select>`s are
//!   `claudius-select`'s (U37a): the list drops down in the window, with
//!   Chromium's keys on macOS; the Model field's `ModelPicker` is the
//!   floating `ModelPicker` overlay (`source="global"`, `showInherit`,
//!   "More models"), without the session-only effort / fast-mode / advisor
//!   rows;
//! - `prompt()` and `confirm()` are dialogs over the menu, as the Git and
//!   Skills pages';
//! - the file input is the platform's open dialog;
//! - no backdrop blur (GPUI has no backdrop filter), and the TCC heads-up
//!   doesn't also post an OS notification.
//!
//! Accessibility (U22j): every control is a `claudius-a11y` pressable with
//! the role and name the DOM gives it, reached by Tab in the TS DOM order
//! and pressed by Enter or Space; a `disabled` one is marked and out of
//! the Tab order. A control the TS gives no name (the icon section's color
//! swatches) has none here either. The three overlays are Dialogs named by
//! their titles (the shared frame, U22h), the context menu a Menu of
//! MenuItems, the form's selects are named by their `<label>`s.

pub mod form;
pub mod icon_picker;
pub mod menu;
pub mod move_sessions;
pub mod picker;
pub mod welcome;

use std::sync::Arc;

use claudius_gpui_theme::picture::{CHIP, Picture};
use claudius_gpui_theme::{ThemeName, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color, tailwind};
use gpui_kit::component::Icon;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, Div, ElementId, Hsla, Image, ImageFormat, InteractiveElement as _,
    IntoElement, ParentElement as _, Stateful, Styled, Window, div, px,
};

/// The palette colors the dialogs use.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Colors {
    pub background: Rgba,
    pub foreground: Rgba,
    pub panel: Rgba,
    pub panel_2: Rgba,
    pub border: Rgba,
    pub muted: Rgba,
    pub accent: Rgba,
    pub theme: ThemeName,
}

impl Colors {
    pub fn of(theme: ThemeName) -> Colors {
        let p = Tokens::of(theme).palette;
        Colors {
            background: p.background,
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
            theme,
        }
    }

    /// The overlay frame's colors.
    pub fn frame(&self) -> claudius_overlays::view::style::Colors {
        claudius_overlays::view::style::Colors::of(self.theme)
    }
}

/// A theme color for gpui.
pub fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N`.
pub(crate) fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

pub(crate) fn step(name: &str) -> Rgba {
    tailwind::color(name).unwrap_or_else(|| panic!("{name} is a Tailwind step"))
}

/// `#rrggbb` as a color (a swatch's `background`).
pub fn hex(s: &str) -> Option<Hsla> {
    color::parse(s).map(hsla)
}

pub(crate) fn icon(name: &str, size: f32, color: Hsla) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

pub(crate) fn tooltip(text: String) -> impl Fn(&mut Window, &mut App) -> gpui_kit::AnyView {
    move |window, cx| Tooltip::new(text.clone()).build(window, cx)
}

/// [`icon`] turning as Tailwind's `animate-spin` (`spin 1s linear
/// infinite`), as claudius-release-notes' spinner.
pub(crate) fn spinner(size: f32, color: Hsla, id: &'static str) -> AnyElement {
    match icons::icon("Loader2") {
        Some(i) => {
            claudius_gpui_theme::motion::spin(Icon::new(i).size(px(size)).text_color(color), id)
                .into_any_element()
        }
        None => div().size(px(size)).into_any_element(),
    }
}

/// A clickable element with a test selector.
pub(crate) fn hit(id: impl Into<String>) -> Stateful<Div> {
    let id: String = id.into();
    let sel = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || sel.clone())
}

/// A test selector on a plain element.
pub(crate) fn tag(d: Div, selector: impl Into<String>) -> Div {
    let s: String = selector.into();
    d.debug_selector(move || s.clone())
}

/// A checkbox (`h-3 w-3`, the accent when checked).
pub(crate) fn checkbox(checked: bool, c: &Colors) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(px(12.))
        .rounded(px(3.))
        .border_1()
        .border_color(if checked { h(c.accent) } else { h(c.border) })
        .bg(h(c.panel_2))
        .when(checked, |d| {
            d.bg(h(c.accent)).child(icon("Check", 9., h(step("white"))))
        })
}

/// `Field`'s label: `mb-1 text-[10px] uppercase tracking-wide muted`.
pub(crate) fn label(text: &str, c: &Colors) -> Div {
    div()
        .mb(px(4.))
        .text_size(px(10.))
        .line_height(px(14.))
        .text_color(h(c.muted))
        .child(text.to_uppercase())
}

/// The frame of a text field: `rounded-md border bg-[var(--panel-2)]`.
pub(crate) fn input_frame(selector: impl Into<String>, c: &Colors) -> Div {
    tag(div(), selector)
        .w_full()
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .text_size(px(12.))
}

/// A footer button: the accent one, or `border bg-[var(--panel-2)]`.
pub(crate) fn button(
    id: impl Into<String>,
    label: &str,
    primary: bool,
    disabled: bool,
    c: &Colors,
) -> Stateful<Div> {
    let (panel, panel_2) = (h(c.panel), h(c.panel_2));
    hit(id)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .px(px(12.))
        .py(px(6.))
        .rounded(px(6.))
        .text_size(px(12.))
        .line_height(px(16.))
        .when(primary, |d| d.bg(h(c.accent)).text_color(h(step("white"))))
        .when(!primary, |d| {
            d.border_1()
                .border_color(h(c.border))
                .bg(panel_2)
                .when(!disabled, |d| d.hover(move |d| d.bg(panel)))
        })
        .when(disabled, |d| d.opacity(0.4))
        .when(!disabled, |d| d.cursor_pointer())
        .child(label.to_owned())
}

/// The red error box (`border-red-500/30 bg-red-500/10 text-red-300`).
pub(crate) fn error_box(selector: impl Into<String>, text: &str, size: f32) -> Div {
    tag(div(), selector)
        .rounded(px(6.))
        .border_1()
        .border_color(a(step("red-500"), 30.))
        .bg(a(step("red-500"), 10.))
        .px(px(8.))
        .py(px(4.))
        .text_size(px(size))
        .text_color(h(step("red-300")))
        .child(text.to_owned())
}

/// An image's format by its magic bytes (the icon route's `sniffExt`).
pub fn sniff_format(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.len() > 8 && bytes.starts_with(&[0x89, 0x50, 0x4e, 0x47]) {
        return Some(ImageFormat::Png);
    }
    if bytes.len() > 3 && bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    None
}

/// The bytes as a GPUI image (`None`: not PNG / JPEG / WebP).
pub fn image_of(bytes: &[u8], cx: &mut App) -> Option<Picture> {
    let image = Image::from_bytes(sniff_format(bytes)?, bytes.to_vec());
    Some(Picture::open(Arc::new(image), CHIP, cx))
}

/// The largest icon the server takes (`MAX`, app/api/workspaces/[id]/icon).
const ICON_MAX: usize = 2 * 1024 * 1024;

/// Why the server would refuse `bytes` as an icon, in its own words. The
/// browser's file dialog offers only the three types (`accept`); this one
/// offers every file (GF320).
pub fn icon_problem(bytes: &[u8]) -> Option<&'static str> {
    if bytes.len() > ICON_MAX {
        Some("image too large (>2MB)")
    } else if sniff_format(bytes).is_none() {
        Some("unsupported image (PNG/JPEG/WebP only)")
    } else {
        None
    }
}

/// The name and the bytes of the file picked in the open dialog, no more of
/// it than shows it is too large; or what to tell the user.
pub fn read_icon(path: &std::path::Path) -> (String, Result<Vec<u8>, String>) {
    use std::io::Read as _;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut bytes = Vec::new();
    let read =
        std::fs::File::open(path).and_then(|f| f.take(ICON_MAX as u64 + 1).read_to_end(&mut bytes));
    let read = match read {
        Ok(_) => Ok(bytes),
        Err(e) => Err(format!("couldn\u{2019}t read {name}: {e}")),
    };
    (name, read)
}

/// The full-window layer the host draws a dialog in.
pub fn layer(child: impl IntoElement) -> Div {
    div().absolute().top_0().left_0().size_full().child(child)
}
