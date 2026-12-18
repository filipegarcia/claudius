//! The HTML preview's inline `style=` subset (U08g), parsed by hand.
//!
//! The CLI asks the model for "a self-contained HTML fragment (no
//! <html>/<body> wrapper, no <script> or <style> tags, use inline style
//! attributes instead)", so a preview's layout lives in `style=`. This
//! module reads the subset the native renderer draws:
//!
//! - flex: `display` (`none`, `block`, `inline`, `inline-block`, `flex`,
//!   `inline-flex`), `flex-direction`, `flex-wrap`, `gap` / `row-gap` /
//!   `column-gap`, `align-items`, `align-self`, `justify-content`, `flex` /
//!   `flex-grow` / `flex-shrink` / `flex-basis`;
//! - the box: `padding`, `margin`, `border` (width / style / color, per
//!   side), `border-radius`, `background` / `background-color`, `width` /
//!   `height` / `min-*` / `max-*`, `opacity`, `overflow: hidden`;
//! - text: `color`, `font-weight`, `font-size`, `font-style`,
//!   `font-family` (monospace or not), `text-align`, `line-height`,
//!   `text-decoration`, `text-transform`, `white-space` (`nowrap`, `pre`,
//!   `pre-wrap`, `pre-line`, `break-spaces` as `pre-wrap`);
//! - lists (U08q): `list-style`, `list-style-type` (`disc`, `circle`,
//!   `square`, `decimal`, `decimal-leading-zero`, `lower-` / `upper-alpha`
//!   and `-latin`, `lower-` / `upper-roman`, `none`), `list-style-position`
//!   and `list-style-image: none` (CSS Lists 3 §3), and `display:
//!   list-item`.
//!
//! Lengths are `px`, `%`, `em` and `rem` (and a bare `0`); colors are CSS
//! named colors, `#rgb` / `#rgba` / `#rrggbb` / `#rrggbbaa`, `rgb()` /
//! `rgba()` / `hsl()` / `hsla()` (resvg's `svgtypes` parser, already in the
//! tree through usvg), `transparent` and `currentColor`. Everything is a
//! hand-written scan: user input never becomes a regex.
//!
//! As in a browser, an unknown property or an invalid value drops that one
//! declaration (an earlier valid one stays), the last valid declaration of
//! a property wins, and `!important` changes nothing (with no style sheet
//! there is nothing for it to beat). `url()`, `expression()`, escapes and
//! at-rules are never valid here.
//!
//! [`Computed`] is the cascade: color and the font (and the other inherited
//! text properties) come from the parent, the box properties don't. The
//! root is the TS's canvas (`text-sm text-[#1a1a1a]`), and the per-element
//! defaults are the browser's under Tailwind's preflight, which the React
//! card renders inside (`margin: 0`, `border: 0 solid`, headings and links
//! inherit their font and color).

use std::str::FromStr as _;

/// A length as written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Len {
    Px(f32),
    /// Percent (of the containing block, or of the parent's font size for
    /// `font-size`).
    Pct(f32),
    Em(f32),
    Rem(f32),
}

/// A width, height, margin or flex basis: a length or `auto`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Size {
    Len(Len),
    Auto,
}

/// An 8-bit RGBA color.
pub type Rgba = [u8; 4];

/// A color value: a color, or `currentColor` (the element's text color).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paint {
    Rgba(Rgba),
    Current,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Display {
    None,
    Block,
    /// CSS's initial value.
    #[default]
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
}

impl Display {
    pub fn is_flex(self) -> bool {
        matches!(self, Display::Flex | Display::InlineFlex)
    }

    pub fn is_inline_level(self) -> bool {
        matches!(
            self,
            Display::Inline | Display::InlineBlock | Display::InlineFlex
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Row,
    RowReverse,
    Column,
    ColumnReverse,
}

/// `align-items` / `align-self`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Start,
    End,
    Center,
    Stretch,
    Baseline,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Justify {
    Start,
    End,
    Center,
    Between,
    Around,
    Evenly,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextAlign {
    Left,
    Right,
    Center,
    Justify,
}

/// A border's line style (`border-style`), drawn as Chromium draws it
/// ([`crate::preview_border`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    /// `none`: no border (its width counts as 0).
    None,
    /// `hidden` (U08k9): no border either (its width computes to 0), but in
    /// a collapsed table it wins every conflict at its edge and suppresses
    /// the edge (CSS 2.1 §17.6.2.1 rule 1; Blink's
    /// `IsSourceMoreSpecificThanEdge`). Anywhere else it draws as `none`.
    Hidden,
    /// `solid`.
    Solid,
    /// `dashed`.
    Dashed,
    /// `dotted` (U08k): square dots up to 3 px wide, round ones above, as
    /// Chromium draws them (`view::preview_border`).
    Dotted,
    /// `double` (U08k3): two lines a third of the width each, a third
    /// apart; solid under 3 px.
    Double,
    /// `groove` (U08k3): the outer half shaded as `inset`, the inner half
    /// as `outset`; solid under 2 px.
    Groove,
    /// `ridge` (U08k3): the outer half shaded as `outset`, the inner half
    /// as `inset`; solid under 2 px.
    Ridge,
    /// `inset` (U08k3): the top and left sides darkened.
    Inset,
    /// `outset` (U08k3): the bottom and right sides darkened.
    Outset,
}

impl Line {
    /// `groove`, `ridge`, `inset` or `outset`: the styles drawn in a
    /// darkened and a light shade of their colour.
    pub fn is_3d(self) -> bool {
        matches!(
            self,
            Line::Groove | Line::Ridge | Line::Inset | Line::Outset
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Weight {
    Abs(f32),
    Bolder,
    Lighter,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FontSize {
    Len(Len),
    Smaller,
    Larger,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    Normal,
    /// A unitless factor, inherited as a factor.
    Factor(f32),
    Len(Len),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Transform {
    None,
    Upper,
    Lower,
    Capitalize,
}

/// `text-decoration-line`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Decoration {
    pub underline: bool,
    pub line_through: bool,
}

/// The specified values of one `style` attribute: `None` where the
/// attribute doesn't set the property. Box sides are top, right, bottom,
/// left; corners top-left, top-right, bottom-right, bottom-left.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Decls {
    pub display: Option<Display>,
    pub direction: Option<Direction>,
    pub wrap: Option<bool>,
    pub row_gap: Option<Len>,
    pub column_gap: Option<Len>,
    pub align_items: Option<Align>,
    pub align_self: Option<Align>,
    pub justify: Option<Justify>,
    pub grow: Option<f32>,
    pub shrink: Option<f32>,
    pub basis: Option<Size>,
    pub padding: [Option<Len>; 4],
    pub margin: [Option<Size>; 4],
    pub border_width: [Option<Len>; 4],
    pub border_style: [Option<Line>; 4],
    pub border_color: [Option<Paint>; 4],
    /// Horizontal and vertical radii, clockwise from the top left.
    pub radius: [Option<Len>; 4],
    pub radius_y: [Option<Len>; 4],
    pub background: Option<Paint>,
    pub color: Option<Rgba>,
    pub weight: Option<Weight>,
    pub font_size: Option<FontSize>,
    pub italic: Option<bool>,
    pub mono: Option<bool>,
    pub text_align: Option<TextAlign>,
    pub line_height: Option<LineHeight>,
    pub decoration: Option<Decoration>,
    pub transform: Option<Transform>,
    pub nowrap: Option<bool>,
    /// `white-space`'s collapsing half (CSS Text 3 §3).
    pub space: Option<Space>,
    pub width: Option<Size>,
    pub height: Option<Size>,
    pub min_width: Option<Size>,
    pub min_height: Option<Size>,
    /// `Some(None)` is `none`.
    pub max_width: Option<Option<Len>>,
    pub max_height: Option<Option<Len>>,
    pub opacity: Option<f32>,
    pub overflow_hidden: Option<bool>,
    /// `list-style-type` (U08q).
    pub list_type: Option<ListType>,
    /// `list-style-position: inside`.
    pub list_inside: Option<bool>,
    /// Whether `display` makes a list item (`list-item`); set with
    /// `display`.
    pub list_item: Option<bool>,
}

/// A list item's marker style (`list-style-type`, CSS Lists 3 §3.1; the
/// counter styles of CSS Counter Styles 3 §6–7 this preview draws).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ListType {
    None,
    /// CSS's initial value.
    #[default]
    Disc,
    Circle,
    Square,
    Decimal,
    DecimalLeadingZero,
    LowerAlpha,
    UpperAlpha,
    LowerRoman,
    UpperRoman,
}

impl ListType {
    /// The keyword's type (`lower-latin` / `upper-latin` are the alpha
    /// styles' aliases).
    pub fn parse(s: &str) -> Option<ListType> {
        Some(match s.to_ascii_lowercase().as_str() {
            "none" => ListType::None,
            "disc" => ListType::Disc,
            "circle" => ListType::Circle,
            "square" => ListType::Square,
            "decimal" => ListType::Decimal,
            "decimal-leading-zero" => ListType::DecimalLeadingZero,
            "lower-alpha" | "lower-latin" => ListType::LowerAlpha,
            "upper-alpha" | "upper-latin" => ListType::UpperAlpha,
            "lower-roman" => ListType::LowerRoman,
            "upper-roman" => ListType::UpperRoman,
            _ => return None,
        })
    }
}

/// Lengths past this are not a mockup's; they're dropped as invalid.
const MAX_LEN: f32 = 100_000.0;

/// `css` (a `style` attribute) as its allowlisted declarations, and the
/// declarations kept, each as `name:value` (see [`sanitize_style`]).
pub fn parse_style(css: &str) -> Decls {
    let mut d = Decls::default();
    for (name, value) in declarations(css) {
        apply(&mut d, &name, &value);
    }
    d
}

/// The `style` attribute the sanitizer keeps: only the declarations this
/// module reads and that parse, `name:value;...` with lowercase names, no
/// `!important`, no comments; a font family list becomes `monospace` or
/// `sans-serif`. Empty when nothing survives.
pub fn sanitize_style(css: &str) -> String {
    let mut out = Vec::new();
    for (name, value) in declarations(css) {
        let mut scratch = Decls::default();
        if !apply(&mut scratch, &name, &value) {
            continue;
        }
        let value = if name == "font-family" {
            if scratch.mono == Some(true) {
                "monospace".to_owned()
            } else {
                "sans-serif".to_owned()
            }
        } else {
            value
        };
        out.push(format!("{name}:{value}"));
    }
    out.join(";")
}

/// `css` with its comments removed (outside strings).
fn strip_comments(css: &str) -> String {
    let mut out = String::with_capacity(css.len());
    let mut chars = css.chars().peekable();
    let mut quote: Option<char> = None;
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                out.push(c);
                if c == q {
                    quote = None;
                }
            }
            None if c == '"' || c == '\'' => {
                quote = Some(c);
                out.push(c);
            }
            None if c == '/' && chars.peek() == Some(&'*') => {
                chars.next();
                let mut prev = '\0';
                for c in chars.by_ref() {
                    if prev == '*' && c == '/' {
                        break;
                    }
                    prev = c;
                }
                // A comment separates tokens.
                out.push(' ');
            }
            None => out.push(c),
        }
    }
    out
}

/// The `name: value` pairs of a declaration list: split at `;` outside
/// strings and parentheses, the name lowercased, the value trimmed and
/// without `!important`. A declaration without a `:` or with an empty name
/// or value is skipped.
pub fn declarations(css: &str) -> Vec<(String, String)> {
    let css = strip_comments(css);
    let mut parts = Vec::new();
    let mut start = 0;
    let mut depth = 0usize;
    let mut quote: Option<char> = None;
    for (i, c) in css.char_indices() {
        match quote {
            Some(q) => {
                if c == q {
                    quote = None;
                }
            }
            None => match c {
                '"' | '\'' => quote = Some(c),
                '(' => depth += 1,
                ')' => depth = depth.saturating_sub(1),
                ';' if depth == 0 => {
                    parts.push(&css[start..i]);
                    start = i + 1;
                }
                _ => {}
            },
        }
    }
    parts.push(&css[start..]);
    parts
        .into_iter()
        .filter_map(|p| {
            let (name, value) = p.split_once(':')?;
            let name = name.trim().to_ascii_lowercase();
            let mut value = value.trim();
            if let Some(i) = important_at(value) {
                value = value[..i].trim_end();
            }
            (!name.is_empty() && !value.is_empty()).then(|| (name, value.to_owned()))
        })
        .collect()
}

/// Where a trailing `! important` starts in `value`, if it has one.
fn important_at(value: &str) -> Option<usize> {
    let lower = value.to_ascii_lowercase();
    let rest = lower.strip_suffix("important")?;
    let bang = rest.trim_end();
    bang.ends_with('!').then(|| bang.len() - 1)
}

/// `value`'s space-separated tokens, keeping a function's arguments
/// (`rgb(1, 2, 3)`) in one token.
fn tokens(value: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut depth = 0usize;
    let mut start: Option<usize> = None;
    for (i, c) in value.char_indices() {
        match c {
            '(' => {
                depth += 1;
                start.get_or_insert(i);
            }
            ')' => depth = depth.saturating_sub(1),
            c if c.is_ascii_whitespace() && depth == 0 => {
                if let Some(s) = start.take() {
                    out.push(&value[s..i]);
                }
            }
            _ => {
                start.get_or_insert(i);
            }
        }
    }
    if let Some(s) = start {
        out.push(&value[s..]);
    }
    out
}

/// A plain decimal number (`12`, `-1.5`, `.5`, `1e2`): no `inf`, `NaN`,
/// hex or trailing text; finite.
pub fn number(s: &str) -> Option<f32> {
    // With only these characters, `f32`'s grammar is a plain number: a
    // sign, digits around an optional `.` (at least one), an exponent.
    if !s
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | '+' | '-' | 'e' | 'E'))
    {
        return None;
    }
    let n = f32::from_str(s).ok()?;
    n.is_finite().then_some(n)
}

/// A length: `<n>px`, `<n>%`, `<n>em`, `<n>rem` or `0`.
pub fn length(s: &str) -> Option<Len> {
    let s = s.to_ascii_lowercase();
    let (n, unit): (&str, fn(f32) -> Len) = if let Some(n) = s.strip_suffix("rem") {
        (n, Len::Rem)
    } else if let Some(n) = s.strip_suffix("em") {
        (n, Len::Em)
    } else if let Some(n) = s.strip_suffix("px") {
        (n, Len::Px)
    } else if let Some(n) = s.strip_suffix('%') {
        (n, Len::Pct)
    } else {
        return (number(&s)? == 0.0).then_some(Len::Px(0.0));
    };
    let v = number(n)?;
    (v.abs() <= MAX_LEN).then(|| unit(v))
}

fn non_negative(l: Len) -> Option<Len> {
    let v = match l {
        Len::Px(v) | Len::Pct(v) | Len::Em(v) | Len::Rem(v) => v,
    };
    (v >= 0.0).then_some(l)
}

fn length_nn(s: &str) -> Option<Len> {
    length(s).and_then(non_negative)
}

/// A width, height or margin: a length or `auto`.
fn size(s: &str, negative_ok: bool) -> Option<Size> {
    if s.eq_ignore_ascii_case("auto") {
        return Some(Size::Auto);
    }
    let l = length(s)?;
    if negative_ok {
        Some(Size::Len(l))
    } else {
        non_negative(l).map(Size::Len)
    }
}

/// A CSS color (see the module doc).
pub fn color(s: &str) -> Option<Paint> {
    let s = s.trim();
    if s.eq_ignore_ascii_case("currentcolor") {
        return Some(Paint::Current);
    }
    if s.eq_ignore_ascii_case("transparent") {
        return Some(Paint::Rgba([0, 0, 0, 0]));
    }
    // CSS Color 4's one addition to SVG 1.1's names.
    if s.eq_ignore_ascii_case("rebeccapurple") {
        return Some(Paint::Rgba([102, 51, 153, 255]));
    }
    // svgtypes also reads `hwb()`, which a browser does too; and it treats
    // a function name case-insensitively, as CSS does.
    let c = svgtypes::Color::from_str(s).ok()?;
    Some(Paint::Rgba([c.red, c.green, c.blue, c.alpha]))
}

fn rgba(s: &str) -> Option<Rgba> {
    match color(s)? {
        Paint::Rgba(c) => Some(c),
        Paint::Current => None,
    }
}

/// One to four values, expanded to the four sides (CSS's shorthand rule).
fn sides<T: Copy>(values: &[T]) -> Option<[T; 4]> {
    match *values {
        [a] => Some([a, a, a, a]),
        [a, b] => Some([a, b, a, b]),
        [a, b, c] => Some([a, b, c, b]),
        [a, b, c, d] => Some([a, b, c, d]),
        _ => None,
    }
}

fn all<T>(tokens: &[&str], f: impl Fn(&str) -> Option<T>) -> Option<Vec<T>> {
    tokens.iter().map(|t| f(t)).collect()
}

fn line(s: &str) -> Option<Line> {
    Some(match s.to_ascii_lowercase().as_str() {
        "none" => Line::None,
        "hidden" => Line::Hidden,
        "solid" => Line::Solid,
        "dashed" => Line::Dashed,
        "dotted" => Line::Dotted,
        "double" => Line::Double,
        "groove" => Line::Groove,
        "ridge" => Line::Ridge,
        "inset" => Line::Inset,
        "outset" => Line::Outset,
        _ => return None,
    })
}

/// A border width: a length or `thin` / `medium` / `thick`.
fn border_width(s: &str) -> Option<Len> {
    match s.to_ascii_lowercase().as_str() {
        "thin" => Some(Len::Px(1.0)),
        "medium" => Some(Len::Px(3.0)),
        "thick" => Some(Len::Px(5.0)),
        _ => length_nn(s).filter(|l| !matches!(l, Len::Pct(_))),
    }
}

/// `border` / `border-top` / ...: a width, a style and a color in any order,
/// each at most once; the missing ones reset (`medium`, `none`,
/// `currentColor`).
fn border(value: &str) -> Option<(Len, Line, Paint)> {
    let (mut w, mut st, mut c) = (None, None, None);
    for t in tokens(value) {
        if w.is_none()
            && let Some(v) = border_width(t)
        {
            w = Some(v);
        } else if st.is_none()
            && let Some(v) = line(t)
        {
            st = Some(v);
        } else if c.is_none()
            && let Some(v) = color(t)
        {
            c = Some(v);
        } else {
            return None;
        }
    }
    if w.is_none() && st.is_none() && c.is_none() {
        return None;
    }
    Some((
        w.unwrap_or(Len::Px(3.0)),
        st.unwrap_or(Line::None),
        c.unwrap_or(Paint::Current),
    ))
}

fn align(s: &str) -> Option<Align> {
    Some(match s.to_ascii_lowercase().as_str() {
        "flex-start" | "start" | "self-start" => Align::Start,
        "flex-end" | "end" | "self-end" => Align::End,
        "center" => Align::Center,
        "stretch" | "normal" => Align::Stretch,
        "baseline" | "first baseline" => Align::Baseline,
        _ => return None,
    })
}

fn justify(s: &str) -> Option<Justify> {
    Some(match s.to_ascii_lowercase().as_str() {
        "flex-start" | "start" | "left" | "normal" => Justify::Start,
        "flex-end" | "end" | "right" => Justify::End,
        "center" => Justify::Center,
        "space-between" => Justify::Between,
        "space-around" => Justify::Around,
        "space-evenly" => Justify::Evenly,
        _ => return None,
    })
}

fn weight(s: &str) -> Option<Weight> {
    Some(match s.to_ascii_lowercase().as_str() {
        "normal" => Weight::Abs(400.0),
        "bold" => Weight::Abs(700.0),
        "bolder" => Weight::Bolder,
        "lighter" => Weight::Lighter,
        n => {
            let v = number(n)?;
            if !(1.0..=1000.0).contains(&v) {
                return None;
            }
            Weight::Abs(v)
        }
    })
}

fn font_size(s: &str) -> Option<FontSize> {
    let px = |v: f32| Some(FontSize::Len(Len::Px(v)));
    match s.to_ascii_lowercase().as_str() {
        "xx-small" => px(9.0),
        "x-small" => px(10.0),
        "small" => px(13.0),
        "medium" => px(16.0),
        "large" => px(18.0),
        "x-large" => px(24.0),
        "xx-large" => px(32.0),
        "xxx-large" => px(48.0),
        "smaller" => Some(FontSize::Smaller),
        "larger" => Some(FontSize::Larger),
        _ => length_nn(s).map(FontSize::Len),
    }
}

/// Monospace families a mockup names (the generic keywords and the usual
/// code fonts); any other family list is the sans text.
fn is_mono_family(list: &str) -> bool {
    list.split(',').any(|f| {
        let f = f
            .trim()
            .trim_matches(['"', '\''])
            .trim()
            .to_ascii_lowercase();
        matches!(
            f.as_str(),
            "monospace"
                | "ui-monospace"
                | "menlo"
                | "monaco"
                | "consolas"
                | "courier"
                | "courier new"
                | "sfmono-regular"
                | "sf mono"
                | "geist mono"
                | "fira code"
                | "fira mono"
                | "jetbrains mono"
                | "source code pro"
                | "liberation mono"
                | "dejavu sans mono"
                | "roboto mono"
                | "ibm plex mono"
                | "cascadia code"
                | "cascadia mono"
        )
    })
}

/// A family list: names (quoted or not) separated by commas; no escapes,
/// functions or unbalanced quotes.
fn family_list(s: &str) -> Option<bool> {
    let ok = s.split(',').all(|f| {
        let f = f.trim();
        let inner = if (f.starts_with('"') && f.ends_with('"') && f.len() >= 2)
            || (f.starts_with('\'') && f.ends_with('\'') && f.len() >= 2)
        {
            &f[1..f.len() - 1]
        } else {
            f
        };
        !inner.is_empty()
            && inner
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.'))
    });
    ok.then(|| is_mono_family(s))
}

/// Applies one declaration; `false` (and `d` unchanged) when the property
/// isn't in the subset or the value doesn't parse.
pub fn apply(d: &mut Decls, name: &str, value: &str) -> bool {
    // Never valid here, whatever the property.
    let lower = value.to_ascii_lowercase();
    if lower.contains("url(")
        || lower.contains("expression(")
        || lower.contains("var(")
        || lower.contains("calc(")
        || value.contains(['\\', '@', '{', '}', '<', '>'])
    {
        return false;
    }
    let t = tokens(value);
    let one = || (t.len() == 1).then(|| t[0]);
    macro_rules! set {
        ($field:expr, $v:expr) => {{
            match $v {
                Some(v) => {
                    $field = Some(v);
                    true
                }
                None => false,
            }
        }};
    }
    match name {
        "display" => {
            let v = one().map(str::to_ascii_lowercase);
            let disp = v.as_deref().and_then(|v| {
                Some(match v {
                    "none" => Display::None,
                    "block" | "list-item" | "flow-root" => Display::Block,
                    "inline" => Display::Inline,
                    "inline-block" => Display::InlineBlock,
                    "flex" => Display::Flex,
                    "inline-flex" => Display::InlineFlex,
                    _ => return None,
                })
            });
            if disp.is_some() {
                // CSS Display 3 §2.4: `list-item` is a block that makes a
                // marker; any other value makes none.
                d.list_item = Some(v.as_deref() == Some("list-item"));
            }
            set!(d.display, disp)
        }
        // CSS Lists 3 §3: the marker's style, inherited.
        "list-style-type" => set!(d.list_type, one().and_then(ListType::parse)),
        "list-style-position" => set!(
            d.list_inside,
            one().and_then(|v| match v.to_ascii_lowercase().as_str() {
                "inside" => Some(true),
                "outside" => Some(false),
                _ => None,
            })
        ),
        // Only `none` (an image would be fetched; `url(` never gets here).
        "list-style-image" => one().is_some_and(|v| v.eq_ignore_ascii_case("none")),
        "list-style" => match list_style(&t) {
            Some((ty, inside)) => {
                d.list_type = Some(ty);
                d.list_inside = Some(inside);
                true
            }
            None => false,
        },
        "flex-direction" => set!(
            d.direction,
            one().and_then(|v| Some(match v.to_ascii_lowercase().as_str() {
                "row" => Direction::Row,
                "row-reverse" => Direction::RowReverse,
                "column" => Direction::Column,
                "column-reverse" => Direction::ColumnReverse,
                _ => return None,
            }))
        ),
        "flex-wrap" => set!(
            d.wrap,
            one().and_then(|v| match v.to_ascii_lowercase().as_str() {
                "wrap" | "wrap-reverse" => Some(true),
                "nowrap" => Some(false),
                _ => None,
            })
        ),
        "flex-flow" => {
            let mut dir = None;
            let mut wrap = None;
            for v in &t {
                let mut probe = Decls::default();
                if apply(&mut probe, "flex-direction", v) && dir.is_none() {
                    dir = probe.direction;
                } else if apply(&mut probe, "flex-wrap", v) && wrap.is_none() {
                    wrap = probe.wrap;
                } else {
                    return false;
                }
            }
            if t.is_empty() {
                return false;
            }
            d.direction = Some(dir.unwrap_or(Direction::Row));
            d.wrap = Some(wrap.unwrap_or(false));
            true
        }
        "gap" | "grid-gap" => match all(&t, length_nn).as_deref() {
            Some([a]) => {
                d.row_gap = Some(*a);
                d.column_gap = Some(*a);
                true
            }
            Some([a, b]) => {
                d.row_gap = Some(*a);
                d.column_gap = Some(*b);
                true
            }
            _ => false,
        },
        "row-gap" => set!(d.row_gap, one().and_then(length_nn)),
        "column-gap" => set!(d.column_gap, one().and_then(length_nn)),
        "align-items" => set!(
            d.align_items,
            (!t.is_empty())
                .then(|| t.join(" "))
                .as_deref()
                .and_then(align)
        ),
        "align-self" => set!(
            d.align_self,
            (!t.is_empty())
                .then(|| t.join(" "))
                .as_deref()
                .and_then(align)
        ),
        "justify-content" => set!(d.justify, one().and_then(justify)),
        "flex-grow" => set!(d.grow, one().and_then(number).filter(|v| *v >= 0.0)),
        "flex-shrink" => set!(d.shrink, one().and_then(number).filter(|v| *v >= 0.0)),
        "flex-basis" => set!(
            d.basis,
            one().and_then(|v| {
                if v.eq_ignore_ascii_case("content") {
                    Some(Size::Auto)
                } else {
                    size(v, false)
                }
            })
        ),
        "flex" => {
            let (g, s, b) = match t.as_slice() {
                [v] if v.eq_ignore_ascii_case("none") => (0.0, 0.0, Size::Auto),
                [v] if v.eq_ignore_ascii_case("auto") => (1.0, 1.0, Size::Auto),
                [v] if v.eq_ignore_ascii_case("initial") => (0.0, 1.0, Size::Auto),
                [v] => match number(v) {
                    Some(g) if g >= 0.0 => (g, 1.0, Size::Len(Len::Pct(0.0))),
                    Some(_) => return false,
                    None => match size(v, false) {
                        Some(b) => (1.0, 1.0, b),
                        None => return false,
                    },
                },
                [g, x] => {
                    let Some(g) = number(g).filter(|v| *v >= 0.0) else {
                        return false;
                    };
                    match number(x) {
                        Some(s) if s >= 0.0 => (g, s, Size::Len(Len::Pct(0.0))),
                        Some(_) => return false,
                        None => match size(x, false) {
                            Some(b) => (g, 1.0, b),
                            None => return false,
                        },
                    }
                }
                [g, s, b] => match (
                    number(g).filter(|v| *v >= 0.0),
                    number(s).filter(|v| *v >= 0.0),
                    size(b, false),
                ) {
                    (Some(g), Some(s), Some(b)) => (g, s, b),
                    _ => return false,
                },
                _ => return false,
            };
            d.grow = Some(g);
            d.shrink = Some(s);
            d.basis = Some(b);
            true
        }
        "padding" => match all(&t, length_nn).as_deref().and_then(sides) {
            Some(v) => {
                d.padding = v.map(Some);
                true
            }
            None => false,
        },
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            set!(d.padding[side(name)], one().and_then(length_nn))
        }
        "margin" => match all(&t, |v| size(v, true)).as_deref().and_then(sides) {
            Some(v) => {
                d.margin = v.map(Some);
                true
            }
            None => false,
        },
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
            set!(d.margin[side(name)], one().and_then(|v| size(v, true)))
        }
        "border" => match border(value) {
            Some((w, s, c)) => {
                d.border_width = [Some(w); 4];
                d.border_style = [Some(s); 4];
                d.border_color = [Some(c); 4];
                true
            }
            None => false,
        },
        "border-top" | "border-right" | "border-bottom" | "border-left" => match border(value) {
            Some((w, s, c)) => {
                let i = side(name);
                d.border_width[i] = Some(w);
                d.border_style[i] = Some(s);
                d.border_color[i] = Some(c);
                true
            }
            None => false,
        },
        "border-width" => match all(&t, border_width).as_deref().and_then(sides) {
            Some(v) => {
                d.border_width = v.map(Some);
                true
            }
            None => false,
        },
        "border-style" => match all(&t, line).as_deref().and_then(sides) {
            Some(v) => {
                d.border_style = v.map(Some);
                true
            }
            None => false,
        },
        "border-color" => match all(&t, color).as_deref().and_then(sides) {
            Some(v) => {
                d.border_color = v.map(Some);
                true
            }
            None => false,
        },
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => {
            set!(d.border_width[side(name)], one().and_then(border_width))
        }
        "border-top-style" | "border-right-style" | "border-bottom-style" | "border-left-style" => {
            set!(d.border_style[side(name)], one().and_then(line))
        }
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => {
            set!(d.border_color[side(name)], one().and_then(color))
        }
        "border-radius" => {
            // Expand each axis independently before committing either.
            let axis = |v: &str| all(&tokens(v), length_nn).as_deref().and_then(sides);
            let (horizontal, vertical) = value.split_once('/').unwrap_or((value, value));
            let (Some(x), Some(y)) = (axis(horizontal), axis(vertical)) else {
                return false;
            };
            d.radius = x.map(Some);
            d.radius_y = y.map(Some);
            true
        }
        "border-top-left-radius"
        | "border-top-right-radius"
        | "border-bottom-right-radius"
        | "border-bottom-left-radius" => {
            let i = match name {
                "border-top-left-radius" => 0,
                "border-top-right-radius" => 1,
                "border-bottom-right-radius" => 2,
                _ => 3,
            };
            let (x, y) = match all(&t, length_nn).as_deref() {
                Some([r]) => (*r, *r),
                Some([x, y]) => (*x, *y),
                _ => return false,
            };
            d.radius[i] = Some(x);
            d.radius_y[i] = Some(y);
            true
        }
        "background-color" => set!(d.background, one().and_then(color)),
        "background" => {
            // The shorthand's color layer; images (gradients) aren't drawn,
            // so a gradient keeps its first color stop as a flat fill, and
            // wins over the color (the image is drawn over it).
            let (mut plain, mut image) = (None, None);
            for tok in &t {
                if let Some(c) = color(tok) {
                    plain = Some(c);
                } else if let Some(c) = gradient_first_stop(tok) {
                    image = Some(c);
                } else if !is_background_keyword(tok) {
                    return false;
                }
            }
            match image.or(plain) {
                Some(c) => {
                    d.background = Some(c);
                    true
                }
                None if t.len() == 1 && t[0].eq_ignore_ascii_case("none") => {
                    d.background = Some(Paint::Rgba([0, 0, 0, 0]));
                    true
                }
                None => false,
            }
        }
        "color" => set!(d.color, one().and_then(rgba)),
        "font-weight" => set!(d.weight, one().and_then(weight)),
        "font-size" => set!(d.font_size, one().and_then(font_size)),
        "font-style" => set!(
            d.italic,
            t.first()
                .and_then(|v| match v.to_ascii_lowercase().as_str() {
                    "italic" | "oblique" => Some(true),
                    "normal" if t.len() == 1 => Some(false),
                    _ => None,
                })
        ),
        "font-family" => set!(d.mono, family_list(value)),
        "text-align" => set!(
            d.text_align,
            one().and_then(|v| Some(match v.to_ascii_lowercase().as_str() {
                "left" | "start" => TextAlign::Left,
                "right" | "end" => TextAlign::Right,
                "center" => TextAlign::Center,
                "justify" => TextAlign::Justify,
                _ => return None,
            }))
        ),
        "line-height" => set!(
            d.line_height,
            one().and_then(|v| {
                if v.eq_ignore_ascii_case("normal") {
                    Some(LineHeight::Normal)
                } else if let Some(n) = number(v) {
                    (0.0..=100.0).contains(&n).then_some(LineHeight::Factor(n))
                } else {
                    length_nn(v).map(LineHeight::Len)
                }
            })
        ),
        "text-decoration" | "text-decoration-line" => {
            let mut deco = Decoration::default();
            for v in &t {
                match v.to_ascii_lowercase().as_str() {
                    "underline" => deco.underline = true,
                    "line-through" => deco.line_through = true,
                    "none" => {}
                    // `text-decoration`'s color and style parts: drawn
                    // in the text color, solid.
                    "solid" | "double" | "dotted" | "dashed" | "wavy" | "overline"
                        if name == "text-decoration" => {}
                    other if name == "text-decoration" && color(other).is_some() => {}
                    _ => return false,
                }
            }
            if t.is_empty() {
                return false;
            }
            d.decoration = Some(deco);
            true
        }
        "text-transform" => set!(
            d.transform,
            one().and_then(|v| Some(match v.to_ascii_lowercase().as_str() {
                "none" => Transform::None,
                "uppercase" => Transform::Upper,
                "lowercase" => Transform::Lower,
                "capitalize" => Transform::Capitalize,
                _ => return None,
            }))
        ),
        "white-space" => {
            // CSS Text 3 §3: the shorthand of how spaces collapse and
            // whether lines wrap.
            let ws = one().and_then(|v| match v.to_ascii_lowercase().as_str() {
                "normal" => Some((Space::Collapse, false)),
                "nowrap" => Some((Space::Collapse, true)),
                "pre" => Some((Space::Pre, true)),
                "pre-wrap" | "break-spaces" => Some((Space::Pre, false)),
                "pre-line" => Some((Space::PreLine, false)),
                _ => None,
            });
            match ws {
                Some((space, nowrap)) => {
                    d.space = Some(space);
                    d.nowrap = Some(nowrap);
                    true
                }
                None => false,
            }
        }
        "width" => set!(d.width, one().and_then(|v| size(v, false))),
        "height" => set!(d.height, one().and_then(|v| size(v, false))),
        "min-width" => set!(d.min_width, one().and_then(|v| size(v, false))),
        "min-height" => set!(d.min_height, one().and_then(|v| size(v, false))),
        "max-width" | "max-height" => {
            let v = one().and_then(|v| {
                if v.eq_ignore_ascii_case("none") {
                    Some(None)
                } else {
                    length_nn(v).map(Some)
                }
            });
            if name == "max-width" {
                set!(d.max_width, v)
            } else {
                set!(d.max_height, v)
            }
        }
        "opacity" => set!(
            d.opacity,
            one()
                .and_then(|v| match v.strip_suffix('%') {
                    Some(p) => number(p).map(|n| n / 100.0),
                    None => number(v),
                })
                .map(|n| n.clamp(0.0, 1.0))
        ),
        "overflow" => set!(
            d.overflow_hidden,
            one().and_then(|v| match v.to_ascii_lowercase().as_str() {
                "hidden" | "clip" | "auto" | "scroll" => Some(true),
                "visible" => Some(false),
                _ => None,
            })
        ),
        _ => false,
    }
}

/// The `list-style` shorthand (CSS Lists 3 §3.4): a type, a position and
/// an image (`none` only) in any order, each at most once; what's left out
/// is its initial value (`disc`, `outside`). A lone `none` is the type
/// (the image is `none` anyway); two are the type and the image.
fn list_style(tokens: &[&str]) -> Option<(ListType, bool)> {
    if tokens.is_empty() || tokens.len() > 3 {
        return None;
    }
    let mut ty = None;
    let mut inside = None;
    let mut nones = 0;
    for t in tokens {
        let lower = t.to_ascii_lowercase();
        match lower.as_str() {
            "inside" | "outside" if inside.is_none() => inside = Some(lower == "inside"),
            "none" => nones += 1,
            _ => match ListType::parse(&lower) {
                Some(l) if ty.is_none() && l != ListType::None => ty = Some(l),
                _ => return None,
            },
        }
    }
    // `none` fills the image first when a type is given, else the type.
    let ty = match (ty, nones) {
        (Some(_), n) if n > 1 => return None,
        (Some(l), _) => l,
        (None, 0) => ListType::Disc,
        (None, 1 | 2) => ListType::None,
        (None, _) => return None,
    };
    Some((ty, inside.unwrap_or(false)))
}

fn side(name: &str) -> usize {
    if name.contains("top") {
        0
    } else if name.contains("right") {
        1
    } else if name.contains("bottom") {
        2
    } else {
        3
    }
}

fn is_background_keyword(t: &str) -> bool {
    matches!(
        t.to_ascii_lowercase().as_str(),
        "none"
            | "repeat"
            | "no-repeat"
            | "repeat-x"
            | "repeat-y"
            | "center"
            | "top"
            | "bottom"
            | "left"
            | "right"
            | "scroll"
            | "fixed"
            | "local"
            | "padding-box"
            | "border-box"
            | "content-box"
    )
}

/// A `linear-gradient(...)` / `radial-gradient(...)`'s first color stop.
fn gradient_first_stop(t: &str) -> Option<Paint> {
    let lower = t.to_ascii_lowercase();
    let args = [
        "linear-gradient(",
        "radial-gradient(",
        "repeating-linear-gradient(",
    ]
    .iter()
    .find_map(|f| lower.strip_prefix(f))?;
    let args = &t[t.len() - args.len()..];
    let args = args.strip_suffix(')')?;
    // Split at top-level commas.
    let mut depth = 0usize;
    let mut start = 0;
    let mut parts = Vec::new();
    for (i, c) in args.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(&args[start..i]);
                start = i + 1;
            }
            _ => {}
        }
    }
    parts.push(&args[start..]);
    parts
        .into_iter()
        .find_map(|p| tokens(p.trim()).first().and_then(|c| color(c)))
}

/// The cascade's inherited text properties, resolved.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Text {
    pub color: Rgba,
    /// px.
    pub font_size: f32,
    pub weight: f32,
    pub italic: bool,
    pub mono: bool,
    pub align: TextAlign,
    /// A factor of the font size, or px.
    pub line_height: ResolvedLineHeight,
    pub transform: Transform,
    pub nowrap: bool,
    pub space: Space,
    /// `list-style-type` and `list-style-position: inside` (U08q).
    pub list_type: ListType,
    pub list_inside: bool,
}

/// How white space collapses (`white-space`, CSS Text 3 §4.1.1).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Space {
    /// `normal` / `nowrap`: runs of spaces, tabs and newlines become one
    /// space.
    #[default]
    Collapse,
    /// `pre-line`: newlines break the line; spaces and tabs collapse.
    PreLine,
    /// `pre` / `pre-wrap`: every space, tab and newline kept.
    Pre,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ResolvedLineHeight {
    Factor(f32),
    Px(f32),
}

/// The canvas's text: `text-sm` (14 px on a 20 px line, a factor that
/// children inherit) in `#1a1a1a`, the sans face at 400.
pub const ROOT_TEXT: Text = Text {
    color: [0x1a, 0x1a, 0x1a, 0xff],
    font_size: 14.0,
    weight: 400.0,
    italic: false,
    mono: false,
    align: TextAlign::Left,
    line_height: ResolvedLineHeight::Factor(20.0 / 14.0),
    transform: Transform::None,
    nowrap: false,
    space: Space::Collapse,
    list_type: ListType::Disc,
    list_inside: false,
};

/// `rem`: the document's root font size (the app doesn't change it).
pub const REM_PX: f32 = 16.0;

/// A box length resolved: px, or a percent of the containing block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Px {
    Px(f32),
    Pct(f32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PxSize {
    Px(f32),
    Pct(f32),
    Auto,
}

/// One element's computed style: the inherited text plus its own box.
#[derive(Clone, Debug, PartialEq)]
pub struct Computed {
    pub text: Text,
    pub display: Display,
    pub direction: Direction,
    pub wrap: bool,
    pub row_gap: Px,
    pub column_gap: Px,
    pub align_items: Option<Align>,
    pub align_self: Option<Align>,
    pub justify: Option<Justify>,
    pub grow: f32,
    pub shrink: f32,
    pub basis: PxSize,
    pub padding: [Px; 4],
    pub margin: [PxSize; 4],
    /// px; 0 where the side's style is `none`.
    pub border_width: [f32; 4],
    /// Each side's line (top, right, bottom, left): [`Line::None`] where
    /// the side draws nothing (U08k: the sides may differ), or
    /// [`Line::Hidden`] (width 0) where its style is `hidden`, for the
    /// collapsed-border conflicts (U08k9).
    pub border_lines: [Line; 4],
    /// Each side's computed border colour (`border-*-color`, U08k), kept
    /// even when its width is 0 so a child `<table>` can inherit it
    /// (preflight's `table { border-color: inherit }`). `None`: the page's
    /// border colour (`* { border-color: var(--border) }`).
    pub border_colors: [Option<Rgba>; 4],
    /// Unresolved form of [`Self::border_colors`] so an inherited
    /// `currentColor` resolves against the inheriting `<table>`'s own `color`.
    pub border_paints: [Option<Paint>; 4],
    pub radius: [Px; 4],
    pub radius_y: [Px; 4],
    pub background: Option<Rgba>,
    /// Drawn on this element's text and its inline descendants' (CSS
    /// propagates decorations; they aren't inherited, but the effect is).
    pub decoration: Decoration,
    pub width: PxSize,
    pub height: PxSize,
    pub min_width: PxSize,
    pub min_height: PxSize,
    pub max_width: Option<Px>,
    pub max_height: Option<Px>,
    pub opacity: f32,
    pub overflow_hidden: bool,
    /// A list item (`li`, `display: list-item`): it draws a marker when
    /// its `list-style-type` isn't `none` (U08q).
    pub list_item: bool,
}

/// What a tag brings before its `style` (the browser's defaults under
/// Tailwind's preflight).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct TagDefaults {
    pub display: Display,
    pub bold: bool,
    pub italic: bool,
    pub mono: bool,
    pub underline: bool,
    pub line_through: bool,
    pub background: Option<Rgba>,
    pub color: Option<Rgba>,
    /// `th`'s `text-align: -internal-center` (U08m).
    pub align: Option<TextAlign>,
    /// `pre`'s `white-space: pre`.
    pub pre: bool,
    /// Preflight's `ol, ul, menu { list-style: none }`.
    pub list_none: bool,
}

/// The defaults of a tag the sanitizer keeps.
pub fn tag_defaults(tag: &str) -> TagDefaults {
    let block = TagDefaults {
        display: Display::Block,
        ..Default::default()
    };
    let inline = TagDefaults::default();
    match tag {
        "div" | "p" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "blockquote" | "li" | "table"
        | "svg" | "img" | "thead" | "tbody" | "tfoot" | "tr" | "td" => block,
        "ul" | "ol" => TagDefaults {
            list_none: true,
            ..block
        },
        // The UA's `pre { white-space: pre }`, preflight's monospace font.
        "pre" => TagDefaults {
            mono: true,
            pre: true,
            ..block
        },
        // The UA's `th { font-weight: bold; text-align: -internal-center }`
        // (preflight leaves both).
        "th" => TagDefaults {
            bold: true,
            align: Some(TextAlign::Center),
            ..block
        },
        "b" | "strong" => TagDefaults {
            bold: true,
            ..inline
        },
        "i" | "em" => TagDefaults {
            italic: true,
            ..inline
        },
        "u" => TagDefaults {
            underline: true,
            ..inline
        },
        "s" | "del" => TagDefaults {
            line_through: true,
            ..inline
        },
        "code" => TagDefaults {
            mono: true,
            ..inline
        },
        // The browser's `mark`: yellow, black text.
        "mark" => TagDefaults {
            background: Some([0xff, 0xff, 0x00, 0xff]),
            color: Some([0, 0, 0, 0xff]),
            ..inline
        },
        _ => inline,
    }
}

impl Text {
    /// The px line height of this text.
    pub fn line_height_px(&self) -> f32 {
        match self.line_height {
            ResolvedLineHeight::Factor(f) => f * self.font_size,
            ResolvedLineHeight::Px(p) => p,
        }
    }
}

fn bolder(w: f32) -> f32 {
    if w < 350.0 {
        400.0
    } else if w < 550.0 {
        700.0
    } else {
        900.0_f32.max(w)
    }
}

fn lighter(w: f32) -> f32 {
    if w < 550.0 {
        100.0
    } else if w < 750.0 {
        400.0
    } else {
        700.0
    }
}

impl Computed {
    /// The canvas itself: a block with the root text.
    pub fn root() -> Computed {
        Computed::of(&ROOT_TEXT, Decoration::default(), "div", &Decls::default())
    }

    /// The style of a child element `tag` with declarations `d` under `self`,
    /// carrying `text`, propagated `decoration`, and (for `<table>`,
    /// preflight's `table { border-color: inherit }`) `border_paints`.
    pub fn child(&self, tag: &str, d: &Decls) -> Computed {
        Self::of_with(&self.text, self.decoration, self.border_paints, tag, d)
    }

    /// The style of an element `tag` with declarations `d` under a parent
    /// whose text is `parent` and whose propagated decoration is `deco`.
    pub fn of(parent: &Text, deco: Decoration, tag: &str, d: &Decls) -> Computed {
        Self::of_with(parent, deco, [None; 4], tag, d)
    }

    /// The line and colour every drawn side shares, when they all agree
    /// (and at least one side is drawn): what one GPUI border can draw.
    /// `None` when the drawn sides differ in line or colour (U08k).
    pub fn uniform_border(&self) -> Option<(Line, Option<Rgba>)> {
        let mut drawn = (0..4).filter(|i| self.border_width[*i] > 0.0);
        let first = drawn.next()?;
        let edge = (self.border_lines[first], self.border_colors[first]);
        drawn
            .all(|i| (self.border_lines[i], self.border_colors[i]) == edge)
            .then_some(edge)
    }

    fn of_with(
        parent: &Text,
        deco: Decoration,
        parent_border: [Option<Paint>; 4],
        tag: &str,
        d: &Decls,
    ) -> Computed {
        let tag_d = tag_defaults(tag);
        // Inherited: start from the parent, then the tag, then the style.
        let mut text = *parent;
        if tag_d.bold {
            text.weight = bolder(text.weight);
        }
        if tag_d.italic {
            text.italic = true;
        }
        if tag_d.mono {
            text.mono = true;
        }
        if let Some(c) = tag_d.color {
            text.color = c;
        }
        if let Some(a) = tag_d.align {
            text.align = a;
        }
        if tag_d.pre {
            text.space = Space::Pre;
            text.nowrap = true;
        }
        if tag_d.list_none {
            // `list-style: none` (the shorthand: the position too).
            text.list_type = ListType::None;
            text.list_inside = false;
        }
        if let Some(l) = d.list_type {
            text.list_type = l;
        }
        if let Some(i) = d.list_inside {
            text.list_inside = i;
        }
        if let Some(c) = d.color {
            text.color = c;
        }
        match d.weight {
            Some(Weight::Abs(w)) => text.weight = w,
            Some(Weight::Bolder) => text.weight = bolder(parent.weight),
            Some(Weight::Lighter) => text.weight = lighter(parent.weight),
            None => {}
        }
        if let Some(i) = d.italic {
            text.italic = i;
        }
        if let Some(m) = d.mono {
            text.mono = m;
        }
        if let Some(fs) = d.font_size {
            text.font_size = match fs {
                FontSize::Len(Len::Px(v)) => v,
                FontSize::Len(Len::Em(v)) => v * parent.font_size,
                FontSize::Len(Len::Pct(v)) => v / 100.0 * parent.font_size,
                FontSize::Len(Len::Rem(v)) => v * REM_PX,
                FontSize::Smaller => parent.font_size / 1.2,
                FontSize::Larger => parent.font_size * 1.2,
            }
            .min(MAX_LEN);
        }
        if let Some(a) = d.text_align {
            text.align = a;
        }
        if let Some(lh) = d.line_height {
            text.line_height = match lh {
                LineHeight::Normal => ResolvedLineHeight::Factor(1.2),
                LineHeight::Factor(f) => ResolvedLineHeight::Factor(f),
                LineHeight::Len(Len::Px(v)) => ResolvedLineHeight::Px(v),
                LineHeight::Len(Len::Em(v)) => ResolvedLineHeight::Px(v * text.font_size),
                LineHeight::Len(Len::Pct(v)) => ResolvedLineHeight::Px(v / 100.0 * text.font_size),
                LineHeight::Len(Len::Rem(v)) => ResolvedLineHeight::Px(v * REM_PX),
            };
        }
        if let Some(t) = d.transform {
            text.transform = t;
        }
        if let Some(n) = d.nowrap {
            text.nowrap = n;
        }
        if let Some(sp) = d.space {
            text.space = sp;
        }

        let em = text.font_size;
        let px = |l: Len| -> Px {
            match l {
                Len::Px(v) => Px::Px(v),
                Len::Em(v) => Px::Px(v * em),
                Len::Rem(v) => Px::Px(v * REM_PX),
                Len::Pct(v) => Px::Pct(v),
            }
        };
        let px_size = |s: Option<Size>| -> PxSize {
            match s {
                None | Some(Size::Auto) => PxSize::Auto,
                Some(Size::Len(l)) => match px(l) {
                    Px::Px(v) => PxSize::Px(v),
                    Px::Pct(v) => PxSize::Pct(v),
                },
            }
        };
        let zero = Px::Px(0.0);
        let mut deco = deco;
        if tag_d.underline {
            deco.underline = true;
        }
        if tag_d.line_through {
            deco.line_through = true;
        }
        if let Some(own) = d.decoration {
            // Propagated decorations add up; `none` can't remove an
            // ancestor's.
            deco.underline |= own.underline;
            deco.line_through |= own.line_through;
        }
        // Preflight: `border: 0 solid`, so a width alone draws a solid line.
        let mut border_width = [0.0; 4];
        let mut border_lines = [Line::None; 4];
        for i in 0..4 {
            let style = d.border_style[i].unwrap_or(Line::Solid);
            let w = match d.border_width[i].map(px) {
                Some(Px::Px(v)) => v,
                _ => 0.0,
            };
            // `hidden` computes to width 0 (CSS Backgrounds 3 §3.3) and
            // draws nothing, but a collapsed table's conflicts still see it
            // (U08k9).
            if style == Line::Hidden {
                border_lines[i] = Line::Hidden;
                continue;
            }
            if style == Line::None || w <= 0.0 {
                continue;
            }
            border_width[i] = w;
            border_lines[i] = style;
        }
        // Each side keeps its own colour (U08k), declared or not drawn, so a
        // child `<table>` can inherit it. Preflight's `table { border-color:
        // inherit }`: a `<table>` side without its own colour takes its
        // parent's computed paint (so an inherited `currentColor` resolves
        // against the table's own `color`).
        let table = tag == "table";
        let border_paints: [Option<Paint>; 4] = std::array::from_fn(|i| {
            d.border_color[i].or(if table { parent_border[i] } else { None })
        });
        // A 3-D side in `currentColor` is rgb(238, 238, 238) (U08k3; Blink's
        // `ComputedStyleUtils::BorderSideColor`, measured on Chromium's
        // shot): `border: 4px inset` draws light grey, not the text colour.
        let border_colors: [Option<Rgba>; 4] = std::array::from_fn(|i| {
            border_paints[i].map(|p| match p {
                Paint::Rgba(c) => c,
                Paint::Current if d.border_style[i].is_some_and(Line::is_3d) => {
                    [238, 238, 238, 255]
                }
                Paint::Current => text.color,
            })
        });
        let background = match d.background {
            Some(Paint::Rgba(c)) => Some(c),
            Some(Paint::Current) => Some(text.color),
            None => tag_d.background,
        }
        .filter(|c| c[3] > 0);
        Computed {
            text,
            display: d.display.unwrap_or(tag_d.display),
            direction: d.direction.unwrap_or(Direction::Row),
            wrap: d.wrap.unwrap_or(false),
            row_gap: d.row_gap.map(px).unwrap_or(zero),
            column_gap: d.column_gap.map(px).unwrap_or(zero),
            align_items: d.align_items,
            align_self: d.align_self,
            justify: d.justify,
            grow: d.grow.unwrap_or(0.0),
            shrink: d.shrink.unwrap_or(1.0),
            basis: px_size(d.basis),
            padding: d.padding.map(|p| p.map(px).unwrap_or(zero)),
            margin: d.margin.map(px_size),
            border_width,
            border_lines,
            border_colors,
            border_paints,
            radius: d.radius.map(|r| r.map(px).unwrap_or(zero)),
            radius_y: d.radius_y.map(|r| r.map(px).unwrap_or(zero)),
            background,
            decoration: deco,
            width: px_size(d.width),
            height: px_size(d.height),
            min_width: px_size(d.min_width),
            min_height: px_size(d.min_height),
            max_width: d.max_width.flatten().map(px),
            max_height: d.max_height.flatten().map(px),
            opacity: d.opacity.unwrap_or(1.0),
            overflow_hidden: d.overflow_hidden.unwrap_or(false),
            // The UA's `li { display: list-item }`; a `display` of its own
            // decides.
            list_item: d.list_item.unwrap_or(tag == "li"),
        }
        .fix_margins(d)
    }

    /// Unset margins are 0 (preflight), set ones keep `auto`.
    fn fix_margins(mut self, d: &Decls) -> Computed {
        for i in 0..4 {
            if d.margin[i].is_none() {
                self.margin[i] = PxSize::Px(0.0);
            }
        }
        self
    }

    /// Whether this element draws a box of its own (so an inline one can't
    /// just be a styled run of text).
    pub fn has_box(&self) -> bool {
        self.padding.iter().any(|p| *p != Px::Px(0.0))
            || self.margin.iter().any(|m| *m != PxSize::Px(0.0))
            || self.border_width.iter().any(|w| *w > 0.0)
            || self.radius.iter().any(|r| *r != Px::Px(0.0))
            || self.width != PxSize::Auto
            || self.height != PxSize::Auto
            || self.min_width != PxSize::Auto
            || self.min_height != PxSize::Auto
            || self.max_width.is_some()
            || self.max_height.is_some()
            || self.opacity < 1.0
            || self.overflow_hidden
    }
}

/// `text` as `text-transform` draws it.
pub fn transform_text(text: &str, t: Transform, at_word_start: bool) -> String {
    match t {
        Transform::None => text.to_owned(),
        Transform::Upper => text.to_uppercase(),
        Transform::Lower => text.to_lowercase(),
        Transform::Capitalize => {
            let mut out = String::with_capacity(text.len());
            let mut start = at_word_start;
            for c in text.chars() {
                if start && c.is_alphanumeric() {
                    out.extend(c.to_uppercase());
                    start = false;
                } else {
                    out.push(c);
                    start = c.is_whitespace();
                }
            }
            out
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(css: &str) -> Decls {
        parse_style(css)
    }

    #[test]
    fn lengths_are_px_percent_em_rem_or_zero() {
        assert_eq!(length("12px"), Some(Len::Px(12.0)));
        assert_eq!(length("12PX"), Some(Len::Px(12.0)));
        assert_eq!(length("-4.5px"), Some(Len::Px(-4.5)));
        assert_eq!(length(".5em"), Some(Len::Em(0.5)));
        assert_eq!(length("1.25rem"), Some(Len::Rem(1.25)));
        assert_eq!(length("40%"), Some(Len::Pct(40.0)));
        assert_eq!(length("0"), Some(Len::Px(0.0)));
        assert_eq!(length("1e1px"), Some(Len::Px(10.0)));
        for bad in [
            "12",
            "px",
            "12pt",
            "12 px",
            "infpx",
            "NaNpx",
            "1e40px",
            "0x10px",
            "12vh",
            "",
            "-",
            "+.px",
            "200000px",
            "calc(1px)",
        ] {
            assert_eq!(length(bad), None, "{bad}");
        }
    }

    #[test]
    fn numbers_are_plain_decimals() {
        assert_eq!(number("1"), Some(1.0));
        assert_eq!(number("-0.5"), Some(-0.5));
        assert_eq!(number("+.5"), Some(0.5));
        for bad in [
            "inf", "-inf", "NaN", "infinity", "0x1", "1_0", "", "e1", "1e999",
        ] {
            assert_eq!(number(bad), None, "{bad}");
        }
    }

    #[test]
    fn colors_in_every_form() {
        let c = |s| color(s);
        assert_eq!(c("red"), Some(Paint::Rgba([255, 0, 0, 255])));
        assert_eq!(c("RebeccaPurple"), Some(Paint::Rgba([102, 51, 153, 255])));
        assert_eq!(c("#abc"), Some(Paint::Rgba([0xaa, 0xbb, 0xcc, 255])));
        assert_eq!(c("#abcd"), Some(Paint::Rgba([0xaa, 0xbb, 0xcc, 0xdd])));
        assert_eq!(c("#A1B2C3"), Some(Paint::Rgba([0xa1, 0xb2, 0xc3, 255])));
        assert_eq!(c("#a1b2c380"), Some(Paint::Rgba([0xa1, 0xb2, 0xc3, 0x80])));
        assert_eq!(c("rgb(1, 2, 3)"), Some(Paint::Rgba([1, 2, 3, 255])));
        assert_eq!(c("rgb(1 2 3 / 0.5)"), Some(Paint::Rgba([1, 2, 3, 128])));
        assert_eq!(c("rgba(1,2,3,0)"), Some(Paint::Rgba([1, 2, 3, 0])));
        assert_eq!(c("RGB(100%, 0%, 0%)"), Some(Paint::Rgba([255, 0, 0, 255])));
        assert_eq!(
            c("hsl(120, 100%, 50%)"),
            Some(Paint::Rgba([0, 255, 0, 255]))
        );
        assert_eq!(
            c("hsla(240, 100%, 50%, 0.5)"),
            Some(Paint::Rgba([0, 0, 255, 128]))
        );
        assert_eq!(c("transparent"), Some(Paint::Rgba([0, 0, 0, 0])));
        assert_eq!(c("currentColor"), Some(Paint::Current));
        for bad in [
            "#ab",
            "#abcde",
            "#ggg",
            "rgb(1,2)",
            "rgb(1,2,3",
            "notacolor",
            "red blue",
            "inherit",
            "url(#x)",
            "",
            "#",
        ] {
            assert_eq!(c(bad), None, "{bad}");
        }
    }

    #[test]
    fn declarations_split_outside_strings_and_parens() {
        assert_eq!(
            declarations("color: red; BACKGROUND : rgb(1, 2, 3) ;; font-family: 'a;b', mono"),
            vec![
                ("color".to_owned(), "red".to_owned()),
                ("background".to_owned(), "rgb(1, 2, 3)".to_owned()),
                ("font-family".to_owned(), "'a;b', mono".to_owned()),
            ]
        );
        assert_eq!(
            declarations("color: red !important; padding: 2px ! IMPORTANT"),
            vec![
                ("color".to_owned(), "red".to_owned()),
                ("padding".to_owned(), "2px".to_owned()),
            ]
        );
        assert_eq!(
            declarations("/* c */color:/* x */red; /* never closed"),
            vec![("color".to_owned(), "red".to_owned())]
        );
        assert_eq!(
            declarations("color; :red; x:"),
            Vec::<(String, String)>::new()
        );
    }

    #[test]
    fn flex_properties() {
        let d = p(
            "display:flex; flex-direction:column; flex-wrap:wrap; gap:8px 4px; \
                   align-items:center; justify-content:space-between; align-self:flex-end",
        );
        assert_eq!(d.display, Some(Display::Flex));
        assert_eq!(d.direction, Some(Direction::Column));
        assert_eq!(d.wrap, Some(true));
        assert_eq!(d.row_gap, Some(Len::Px(8.0)));
        assert_eq!(d.column_gap, Some(Len::Px(4.0)));
        assert_eq!(d.align_items, Some(Align::Center));
        assert_eq!(d.align_self, Some(Align::End));
        assert_eq!(d.justify, Some(Justify::Between));
        for (v, want) in [
            ("none", Display::None),
            ("block", Display::Block),
            ("inline", Display::Inline),
            ("inline-block", Display::InlineBlock),
            ("INLINE-FLEX", Display::InlineFlex),
        ] {
            assert_eq!(p(&format!("display:{v}")).display, Some(want), "{v}");
        }
        assert_eq!(p("display:grid").display, None);
        assert_eq!(p("gap: 1em").row_gap, Some(Len::Em(1.0)));
        assert_eq!(p("gap: -1px").row_gap, None);
        assert_eq!(p("row-gap: 2px").row_gap, Some(Len::Px(2.0)));
        assert_eq!(p("column-gap: 3px").column_gap, Some(Len::Px(3.0)));
        assert_eq!(p("justify-content: center").justify, Some(Justify::Center));
        assert_eq!(
            p("justify-content: space-around").justify,
            Some(Justify::Around)
        );
        assert_eq!(
            p("justify-content: space-evenly").justify,
            Some(Justify::Evenly)
        );
        assert_eq!(p("justify-content: flex-end").justify, Some(Justify::End));
        assert_eq!(p("align-items: stretch").align_items, Some(Align::Stretch));
        assert_eq!(
            p("align-items: baseline").align_items,
            Some(Align::Baseline)
        );
        assert_eq!(p("align-items: start").align_items, Some(Align::Start));
        assert_eq!(
            p("flex-flow: column wrap").direction,
            Some(Direction::Column)
        );
        assert_eq!(p("flex-flow: column wrap").wrap, Some(true));
        assert_eq!(p("flex-flow: diagonal").direction, None);
    }

    #[test]
    fn the_flex_shorthand() {
        let f = |css: &str| {
            let d = p(css);
            (d.grow, d.shrink, d.basis)
        };
        assert_eq!(
            f("flex: 1"),
            (Some(1.0), Some(1.0), Some(Size::Len(Len::Pct(0.0))))
        );
        assert_eq!(f("flex: none"), (Some(0.0), Some(0.0), Some(Size::Auto)));
        assert_eq!(f("flex: auto"), (Some(1.0), Some(1.0), Some(Size::Auto)));
        assert_eq!(
            f("flex: 2 0 120px"),
            (Some(2.0), Some(0.0), Some(Size::Len(Len::Px(120.0))))
        );
        assert_eq!(
            f("flex: 1 200px"),
            (Some(1.0), Some(1.0), Some(Size::Len(Len::Px(200.0))))
        );
        assert_eq!(
            f("flex: 120px"),
            (Some(1.0), Some(1.0), Some(Size::Len(Len::Px(120.0))))
        );
        assert_eq!(f("flex: -1"), (None, None, None));
        assert_eq!(f("flex: 1 2 3 4"), (None, None, None));
        assert_eq!(p("flex-grow: 2").grow, Some(2.0));
        assert_eq!(p("flex-shrink: 0").shrink, Some(0.0));
        assert_eq!(p("flex-basis: 30%").basis, Some(Size::Len(Len::Pct(30.0))));
    }

    #[test]
    fn padding_margin_and_sides() {
        let px = |v| Some(Len::Px(v));
        assert_eq!(p("padding: 1px").padding, [px(1.0); 4]);
        assert_eq!(
            p("padding: 1px 2px").padding,
            [px(1.0), px(2.0), px(1.0), px(2.0)]
        );
        assert_eq!(
            p("padding: 1px 2px 3px").padding,
            [px(1.0), px(2.0), px(3.0), px(2.0)]
        );
        assert_eq!(
            p("padding: 1px 2px 3px 4px").padding,
            [px(1.0), px(2.0), px(3.0), px(4.0)]
        );
        assert_eq!(p("padding: 1px 2px 3px 4px 5px").padding, [None; 4]);
        assert_eq!(p("padding: -1px").padding, [None; 4]);
        assert_eq!(p("padding-left: 1em").padding[3], Some(Len::Em(1.0)));
        assert_eq!(
            p("margin: 0 auto").margin,
            [
                Some(Size::Len(Len::Px(0.0))),
                Some(Size::Auto),
                Some(Size::Len(Len::Px(0.0))),
                Some(Size::Auto)
            ]
        );
        assert_eq!(
            p("margin-top: -4px").margin[0],
            Some(Size::Len(Len::Px(-4.0)))
        );
        assert_eq!(
            p("margin-bottom: 2rem").margin[2],
            Some(Size::Len(Len::Rem(2.0)))
        );
        assert_eq!(
            p("margin-right: 5%").margin[1],
            Some(Size::Len(Len::Pct(5.0)))
        );
    }

    #[test]
    fn borders_per_side_and_radius() {
        let d = p("border: 1px solid #ddd");
        assert_eq!(d.border_width, [Some(Len::Px(1.0)); 4]);
        assert_eq!(d.border_style, [Some(Line::Solid); 4]);
        assert_eq!(
            d.border_color,
            [Some(Paint::Rgba([0xdd, 0xdd, 0xdd, 255])); 4]
        );
        let d = p("border: dashed red");
        assert_eq!(d.border_width, [Some(Len::Px(3.0)); 4]);
        assert_eq!(d.border_style, [Some(Line::Dashed); 4]);
        let d = p("border: 2px");
        assert_eq!(d.border_style, [Some(Line::None); 4]);
        assert_eq!(d.border_color, [Some(Paint::Current); 4]);
        assert_eq!(p("border: 1px solid red blue").border_width, [None; 4]);
        assert_eq!(p("border: 1px 2px").border_width, [None; 4]);
        let d = p("border-left: 3px dotted rgb(1,2,3)");
        assert_eq!(d.border_width[3], Some(Len::Px(3.0)));
        assert_eq!(d.border_style[3], Some(Line::Dotted));
        assert_eq!(d.border_color[3], Some(Paint::Rgba([1, 2, 3, 255])));
        assert_eq!(d.border_width[0], None);
        let d = p("border-width: 1px 2px; border-style: none solid; border-color: red blue");
        assert_eq!(d.border_width[1], Some(Len::Px(2.0)));
        assert_eq!(d.border_style[0], Some(Line::None));
        assert_eq!(d.border_color[1], Some(Paint::Rgba([0, 0, 255, 255])));
        assert_eq!(
            p("border-top-width: thick").border_width[0],
            Some(Len::Px(5.0))
        );
        assert_eq!(
            p("border-bottom-style: double").border_style[2],
            Some(Line::Double)
        );
        assert_eq!(
            p("border-right-color: #000").border_color[1],
            Some(Paint::Rgba([0, 0, 0, 255]))
        );
        assert_eq!(p("border-width: 10%").border_width, [None; 4]);
        assert_eq!(p("border-radius: 8px").radius, [Some(Len::Px(8.0)); 4]);
        assert_eq!(
            p("border-radius: 1px 2px / 9px").radius,
            [
                Some(Len::Px(1.0)),
                Some(Len::Px(2.0)),
                Some(Len::Px(1.0)),
                Some(Len::Px(2.0))
            ]
        );
        assert_eq!(p("border-radius: 50%").radius, [Some(Len::Pct(50.0)); 4]);
        assert_eq!(
            p("border-top-right-radius: 3px").radius[1],
            Some(Len::Px(3.0))
        );
        assert_eq!(
            p("border-bottom-left-radius: 4px 9px").radius[3],
            Some(Len::Px(4.0))
        );
    }

    #[test]
    fn elliptical_radii_expand_and_cascade_by_corner() {
        let css = "font-size:10px;border-radius:1px 2px 3px/10% 2em 30% 4px;\
                   border-bottom-right-radius:5px 6px;border-bottom-left-radius:7px";
        let d = p(css);
        assert_eq!(p(&sanitize_style(css)), d);
        let c = Computed::of(&ROOT_TEXT, Decoration::default(), "div", &d);
        assert_eq!(c.radius, [1., 2., 5., 7.].map(Px::Px));
        assert_eq!(
            c.radius_y,
            [Px::Pct(10.), Px::Px(20.), Px::Px(6.), Px::Px(7.)]
        );
        let d = p("border-radius:1px/2px;border-radius:3px 4px 5px");
        assert_eq!(d.radius_y, d.radius);
        assert_eq!(d.radius_y[3], Some(Len::Px(4.)));
    }

    #[test]
    fn invalid_radii_leave_both_axes_untouched() {
        let base = "border-radius:1px / 2px";
        for bad in [
            "border-radius:3px/",
            "border-radius:/4px",
            "border-radius:3px/4px/5px",
            "border-radius:3px / -1px",
            "border-radius:3px / 1px 2px 3px 4px 5px",
            "border-top-right-radius:3px 4px 5px",
            "border-top-left-radius:3px auto",
            "border-bottom-left-radius:3px / 4px",
        ] {
            assert_eq!(p(&format!("{base};{bad}")), p(base), "{bad}");
            assert_eq!(sanitize_style(bad), "", "{bad}");
        }
    }

    /// U08k: `dotted` is its own line (not dashed), and each side keeps its
    /// own line and colour through the cascade (`border-color`'s 1-4 value
    /// shorthand, CSS Backgrounds 3 §3.1, and the `border-*-color` /
    /// `border-*-style` longhands).
    #[test]
    fn dotted_is_its_own_line_and_sides_keep_their_colours() {
        let c = |css: &str| Computed::of(&ROOT_TEXT, Decoration::default(), "div", &p(css));
        assert_eq!(line("DOTTED"), Some(Line::Dotted));
        assert_eq!(line("dashed"), Some(Line::Dashed));
        assert_eq!(
            p("border: 2px dotted red").border_style,
            [Some(Line::Dotted); 4]
        );
        let d = c("border-width: 1px; border-style: dotted dashed");
        assert_eq!(
            d.border_lines,
            [Line::Dotted, Line::Dashed, Line::Dotted, Line::Dashed]
        );
        let (r, g, b, o) = (
            Some([255, 0, 0, 255]),
            Some([0, 128, 0, 255]),
            Some([0, 0, 255, 255]),
            Some([255, 165, 0, 255]),
        );
        let colors = |css: &str| c(&format!("border: 1px solid; {css}")).border_colors;
        assert_eq!(colors("border-color: red"), [r; 4]);
        assert_eq!(colors("border-color: red blue"), [r, b, r, b]);
        assert_eq!(colors("border-color: red blue green"), [r, b, g, b]);
        assert_eq!(colors("border-color: red blue green orange"), [r, b, g, o]);
        assert_eq!(
            colors("border-color: red; border-top-color: blue; border-left-color: green"),
            [b, r, r, g]
        );
        // A longhand side colour is only that side's; the others stay the
        // page's border colour.
        let one = c("border-width: 2px; border-right-color: orange");
        assert_eq!(one.border_colors, [None, o, None, None]);
        assert_eq!(one.uniform_border(), None);
        // A side with style `none` draws nothing and doesn't break the
        // others' agreement.
        let three = c("border: 2px dotted blue; border-top-style: none");
        assert_eq!(three.border_width, [0.0, 2.0, 2.0, 2.0]);
        assert_eq!(three.border_lines[0], Line::None);
        assert_eq!(three.uniform_border(), Some((Line::Dotted, b)));
        assert_eq!(
            c("border: 2px solid red; border-left-style: dotted").uniform_border(),
            None
        );
    }

    /// U08k3: `double` and the 3-D styles are lines of their own (they used
    /// to parse as solid), in the shorthands and the longhands; a 3-D side
    /// in `currentColor` is rgb(238, 238, 238), as Chromium draws `border:
    /// 8px outset` (its shot of the same box: #eeeeee and Dark() of it).
    #[test]
    fn double_and_the_3d_styles_are_their_own_lines() {
        let c = |css: &str| Computed::of(&ROOT_TEXT, Decoration::default(), "div", &p(css));
        for (name, l) in [
            ("double", Line::Double),
            ("Groove", Line::Groove),
            ("RIDGE", Line::Ridge),
            ("inset", Line::Inset),
            ("outset", Line::Outset),
        ] {
            assert_eq!(line(name), Some(l), "{name}");
            let d = p(&format!("border: 4px {name} #c96442"));
            assert_eq!(d.border_style, [Some(l); 4], "{name}");
            assert_eq!(d.border_width, [Some(Len::Px(4.0)); 4], "{name}");
            assert_eq!(
                c(&format!("border-left-style: {name}; border-width: 2px")).border_lines[3],
                l
            );
        }
        assert!(
            [Line::Groove, Line::Ridge, Line::Inset, Line::Outset]
                .iter()
                .all(|l| l.is_3d())
        );
        assert!(
            [
                Line::None,
                Line::Solid,
                Line::Dashed,
                Line::Dotted,
                Line::Double
            ]
            .iter()
            .all(|l| !l.is_3d())
        );
        let d = c("border: 4px double #c96442; border-top-style: ridge");
        assert_eq!(
            d.border_lines,
            [Line::Ridge, Line::Double, Line::Double, Line::Double]
        );
        assert_eq!(d.uniform_border(), None);
        assert_eq!(
            c("border: 3px double #c96442").uniform_border(),
            Some((Line::Double, Some([0xc9, 0x64, 0x42, 255])))
        );
        // `currentColor` (the shorthand's default): light grey on a 3-D
        // side, the text colour on any other.
        let grey = Some([238, 238, 238, 255]);
        let text = Some(ROOT_TEXT.color);
        assert_eq!(c("border: 8px outset").border_colors, [grey; 4]);
        assert_eq!(
            c("border: 4px groove currentColor").border_colors,
            [grey; 4]
        );
        assert_eq!(c("border: 4px double").border_colors, [text; 4]);
        assert_eq!(
            c("border: 4px solid; border-top-style: ridge").border_colors,
            [grey, text, text, text]
        );
        // A declared colour is kept.
        assert_eq!(
            c("border: 4px inset red").border_colors,
            [Some([255, 0, 0, 255]); 4]
        );
    }

    /// U08k9: `hidden` is a line of its own (it used to parse as `none`),
    /// in the shorthands and the longhands; it computes to width 0, so
    /// outside a collapsed table it draws nothing, as `none`, and doesn't
    /// break the other sides' agreement.
    #[test]
    fn hidden_is_its_own_line_with_no_width() {
        let c = |css: &str| Computed::of(&ROOT_TEXT, Decoration::default(), "div", &p(css));
        assert_eq!(line("hidden"), Some(Line::Hidden));
        assert_eq!(line("HIDDEN"), Some(Line::Hidden));
        assert_eq!(line("none"), Some(Line::None));
        let d = p("border: 4px hidden red");
        assert_eq!(d.border_style, [Some(Line::Hidden); 4]);
        assert_eq!(d.border_width, [Some(Len::Px(4.0)); 4]);
        let all = c("border: 4px hidden red");
        assert_eq!(all.border_width, [0.0; 4]);
        assert_eq!(all.border_lines, [Line::Hidden; 4]);
        assert_eq!(all.uniform_border(), None);
        let left = c("border: 3px solid red; border-left-style: hidden");
        assert_eq!(left.border_width, [3.0, 3.0, 3.0, 0.0]);
        assert_eq!(
            left.border_lines,
            [Line::Solid, Line::Solid, Line::Solid, Line::Hidden]
        );
        assert_eq!(
            left.uniform_border(),
            Some((Line::Solid, Some([255, 0, 0, 255])))
        );
        assert_eq!(
            c("border-style: solid hidden; border-width: 2px").border_lines,
            [Line::Solid, Line::Hidden, Line::Solid, Line::Hidden]
        );
        // `none` stays `none`.
        assert_eq!(
            c("border: 3px solid; border-top: none").border_lines[0],
            Line::None
        );
    }

    #[test]
    fn backgrounds_text_and_sizes() {
        assert_eq!(
            p("background: #eef2ff").background,
            Some(Paint::Rgba([0xee, 0xf2, 0xff, 255]))
        );
        assert_eq!(
            p("background-color: rgba(0,0,0,.5)").background,
            Some(Paint::Rgba([0, 0, 0, 128]))
        );
        assert_eq!(
            p("background: linear-gradient(90deg, #f00 0%, blue 100%)").background,
            Some(Paint::Rgba([255, 0, 0, 255]))
        );
        assert_eq!(
            p("background: white no-repeat").background,
            Some(Paint::Rgba([255, 255, 255, 255]))
        );
        assert_eq!(p("background: url(x.png)").background, None);
        assert_eq!(p("background: url(#x)").background, None);
        assert_eq!(p("color: #555").color, Some([0x55, 0x55, 0x55, 255]));
        assert_eq!(p("color: currentColor").color, None);
        assert_eq!(p("font-weight: 600").weight, Some(Weight::Abs(600.0)));
        assert_eq!(p("font-weight: bold").weight, Some(Weight::Abs(700.0)));
        assert_eq!(p("font-weight: bolder").weight, Some(Weight::Bolder));
        assert_eq!(p("font-weight: 0").weight, None);
        assert_eq!(
            p("font-size: 12px").font_size,
            Some(FontSize::Len(Len::Px(12.0)))
        );
        assert_eq!(
            p("font-size: large").font_size,
            Some(FontSize::Len(Len::Px(18.0)))
        );
        assert_eq!(
            p("font-size: 1.5em").font_size,
            Some(FontSize::Len(Len::Em(1.5)))
        );
        assert_eq!(p("font-size: -1px").font_size, None);
        assert_eq!(p("font-style: italic").italic, Some(true));
        assert_eq!(p("font-style: normal").italic, Some(false));
        assert_eq!(
            p("font-family: ui-monospace, Menlo, monospace").mono,
            Some(true)
        );
        assert_eq!(p("font-family: 'Courier New'").mono, Some(true));
        assert_eq!(p("font-family: system-ui, sans-serif").mono, Some(false));
        assert_eq!(p("font-family: \"unclosed").mono, None);
        assert_eq!(p("text-align: center").text_align, Some(TextAlign::Center));
        assert_eq!(p("text-align: end").text_align, Some(TextAlign::Right));
        assert_eq!(
            p("line-height: 1.5").line_height,
            Some(LineHeight::Factor(1.5))
        );
        assert_eq!(
            p("line-height: 20px").line_height,
            Some(LineHeight::Len(Len::Px(20.0)))
        );
        assert_eq!(
            p("text-decoration: underline dotted red").decoration,
            Some(Decoration {
                underline: true,
                line_through: false
            })
        );
        assert_eq!(
            p("text-transform: uppercase").transform,
            Some(Transform::Upper)
        );
        assert_eq!(p("white-space: nowrap").nowrap, Some(true));
        // CSS Text 3 §3: `white-space` is how spaces collapse and whether
        // lines wrap.
        for (v, space, nowrap) in [
            ("normal", Space::Collapse, false),
            ("nowrap", Space::Collapse, true),
            ("pre", Space::Pre, true),
            ("pre-wrap", Space::Pre, false),
            ("break-spaces", Space::Pre, false),
            ("PRE-LINE", Space::PreLine, false),
        ] {
            let d = p(&format!("white-space: {v}"));
            assert_eq!((d.space, d.nowrap), (Some(space), Some(nowrap)), "{v}");
        }
        assert_eq!(p("white-space: bogus").space, None);
        // HTML's `pre { white-space: pre }`, inherited.
        let pre = Computed::of(&ROOT_TEXT, Decoration::default(), "pre", &Decls::default());
        assert_eq!(
            (pre.text.space, pre.text.nowrap, pre.text.mono),
            (Space::Pre, true, true)
        );
        let span = Computed::of(&pre.text, Decoration::default(), "span", &Decls::default());
        assert_eq!(span.text.space, Space::Pre);
        assert_eq!(p("width: 120px").width, Some(Size::Len(Len::Px(120.0))));
        assert_eq!(p("width: 50%").width, Some(Size::Len(Len::Pct(50.0))));
        assert_eq!(p("height: 3em").height, Some(Size::Len(Len::Em(3.0))));
        assert_eq!(p("max-width: 40rem").max_width, Some(Some(Len::Rem(40.0))));
        assert_eq!(p("max-width: none").max_width, Some(None));
        assert_eq!(p("min-width: 0").min_width, Some(Size::Len(Len::Px(0.0))));
        assert_eq!(
            p("min-height: 10px").min_height,
            Some(Size::Len(Len::Px(10.0)))
        );
        assert_eq!(p("max-height: 10px").max_height, Some(Some(Len::Px(10.0))));
        assert_eq!(p("width: -1px").width, None);
        assert_eq!(p("width: auto").width, Some(Size::Auto));
        assert_eq!(p("opacity: .5").opacity, Some(0.5));
        assert_eq!(p("opacity: 50%").opacity, Some(0.5));
        assert_eq!(p("opacity: 7").opacity, Some(1.0));
        assert_eq!(p("overflow: hidden").overflow_hidden, Some(true));
    }

    #[test]
    fn hostile_and_unknown_declarations_are_dropped() {
        for css in [
            "background: url(https://evil.example/x.png)",
            "background-image: url(file:///etc/passwd)",
            "color: expression(alert(1))",
            "width: calc(100% - 1px)",
            "color: var(--x)",
            "color: r\\65 d",
            "@import 'https://evil.example/x.css'",
            "behavior: url(x.htc)",
            "-moz-binding: url(x.xml#x)",
            "position: fixed",
            "content: 'x'",
            "color: <script>",
            "font-family: \"a}b\"",
        ] {
            assert_eq!(p(css), Decls::default(), "{css}");
            assert_eq!(sanitize_style(css), "", "{css}");
        }
        // An invalid declaration doesn't undo an earlier valid one; a later
        // valid one wins.
        assert_eq!(p("color: red; color: bogus").color, Some([255, 0, 0, 255]));
        assert_eq!(p("color: red; color: blue").color, Some([0, 0, 255, 255]));
        // `!important` is ignored, not fatal.
        assert_eq!(p("color: red !important").color, Some([255, 0, 0, 255]));
    }

    #[test]
    fn the_sanitized_style_keeps_only_what_parses() {
        assert_eq!(
            sanitize_style(
                "display: FLEX; Gap: 8px !important; position: absolute; \
                 background: url(x); font-family: Menlo, monospace; color: #555"
            ),
            "display:FLEX;gap:8px;font-family:monospace;color:#555"
        );
        assert_eq!(
            sanitize_style("font-family: Georgia"),
            "font-family:sans-serif"
        );
        // What survives parses back to the same declarations.
        let css =
            "display:flex;gap:8px;border:1px solid #ddd;border-radius:8px;padding:8px;width:120px";
        assert_eq!(p(&sanitize_style(css)), p(css));
    }

    #[test]
    fn color_and_font_inherit_the_box_does_not() {
        let parent = Computed::of(
            &ROOT_TEXT,
            Decoration::default(),
            "div",
            &p(
                "color: #555; font-size: 12px; font-weight: 600; font-style: italic; \
                font-family: monospace; text-align: center; padding: 8px; \
                border: 1px solid red; background: #eee; width: 100px; opacity: .5; \
                text-decoration: underline; line-height: 1.5; text-transform: uppercase",
            ),
        );
        let child = Computed::of(&parent.text, parent.decoration, "div", &Decls::default());
        assert_eq!(child.text, parent.text);
        assert_eq!(child.text.color, [0x55, 0x55, 0x55, 255]);
        assert_eq!(child.text.font_size, 12.0);
        assert_eq!(child.text.weight, 600.0);
        assert!(child.text.italic && child.text.mono);
        assert_eq!(child.text.align, TextAlign::Center);
        assert_eq!(child.text.line_height, ResolvedLineHeight::Factor(1.5));
        assert_eq!(child.text.transform, Transform::Upper);
        assert!(child.decoration.underline);
        assert_eq!(child.padding, [Px::Px(0.0); 4]);
        assert_eq!(child.border_width, [0.0; 4]);
        assert_eq!(child.background, None);
        assert_eq!(child.width, PxSize::Auto);
        assert_eq!(child.opacity, 1.0);
        assert_eq!(child.margin, [PxSize::Px(0.0); 4]);
    }

    #[test]
    fn relative_units_resolve_against_the_right_font_size() {
        let parent = Computed::of(
            &ROOT_TEXT,
            Decoration::default(),
            "div",
            &p("font-size: 20px"),
        );
        let c = Computed::of(
            &parent.text,
            parent.decoration,
            "div",
            &p("font-size: 0.5em; padding: 2em; width: 3rem; margin-left: 10%; line-height: 2em"),
        );
        assert_eq!(c.text.font_size, 10.0);
        assert_eq!(c.padding[0], Px::Px(20.0));
        assert_eq!(c.width, PxSize::Px(48.0));
        assert_eq!(c.margin[3], PxSize::Pct(10.0));
        assert_eq!(c.text.line_height, ResolvedLineHeight::Px(20.0));
        let c = Computed::of(
            &parent.text,
            parent.decoration,
            "div",
            &p("font-size: 150%"),
        );
        assert_eq!(c.text.font_size, 30.0);
        let c = Computed::of(
            &parent.text,
            parent.decoration,
            "div",
            &p("font-size: smaller"),
        );
        assert!((c.text.font_size - 20.0 / 1.2).abs() < 1e-4);
        assert_eq!(ROOT_TEXT.line_height_px(), 20.0);
    }

    #[test]
    fn tags_bring_the_browser_defaults_under_preflight() {
        let root = Computed::root();
        assert_eq!(root.display, Display::Block);
        assert_eq!(root.text, ROOT_TEXT);
        let b = Computed::of(&ROOT_TEXT, Decoration::default(), "b", &Decls::default());
        assert_eq!(b.display, Display::Inline);
        assert_eq!(b.text.weight, 700.0);
        let bb = Computed::of(&b.text, b.decoration, "strong", &Decls::default());
        assert_eq!(bb.text.weight, 900.0);
        let semi = Computed::of(
            &ROOT_TEXT,
            Decoration::default(),
            "b",
            &p("font-weight: 600"),
        );
        assert_eq!(semi.text.weight, 600.0);
        let lighter = Computed::of(&b.text, b.decoration, "span", &p("font-weight: lighter"));
        assert_eq!(lighter.text.weight, 400.0);
        let em = Computed::of(&ROOT_TEXT, Decoration::default(), "em", &Decls::default());
        assert!(em.text.italic);
        let code = Computed::of(&ROOT_TEXT, Decoration::default(), "code", &Decls::default());
        assert!(code.text.mono);
        let u = Computed::of(&ROOT_TEXT, Decoration::default(), "u", &Decls::default());
        assert!(u.decoration.underline);
        let s = Computed::of(&ROOT_TEXT, Decoration::default(), "del", &Decls::default());
        assert!(s.decoration.line_through);
        let mark = Computed::of(&ROOT_TEXT, Decoration::default(), "mark", &Decls::default());
        assert_eq!(mark.background, Some([255, 255, 0, 255]));
        assert_eq!(mark.text.color, [0, 0, 0, 255]);
        // Headings and paragraphs: blocks with the inherited font, margin 0.
        let h = Computed::of(&ROOT_TEXT, Decoration::default(), "h3", &Decls::default());
        assert_eq!(h.display, Display::Block);
        assert_eq!(h.text, ROOT_TEXT);
        assert_eq!(h.margin, [PxSize::Px(0.0); 4]);
        let span = Computed::of(
            &ROOT_TEXT,
            Decoration::default(),
            "span",
            &p("display:block"),
        );
        assert_eq!(span.display, Display::Block);
    }

    #[test]
    fn preflight_borders_are_solid_and_colored_from_the_page() {
        let c = |css: &str| Computed::of(&ROOT_TEXT, Decoration::default(), "div", &p(css));
        // A width alone draws a solid line in the page's border color.
        let w = c("border-width: 2px");
        assert_eq!(w.border_width, [2.0; 4]);
        assert_eq!(w.border_lines, [Line::Solid; 4]);
        assert_eq!(w.border_colors, [None; 4]);
        assert_eq!(w.uniform_border(), Some((Line::Solid, None)));
        // The shorthand without a color is the text color.
        let s = c("color: #123456; border: 1px solid");
        assert_eq!(s.border_colors, [Some([0x12, 0x34, 0x56, 255]); 4]);
        // `none` (or a missing style in the shorthand) draws nothing.
        assert_eq!(c("border: 1px #ddd").border_width, [0.0; 4]);
        assert_eq!(c("border: 1px none red").border_width, [0.0; 4]);
        let one = c("border-bottom: 1px dashed #eee");
        assert_eq!(one.border_width, [0.0, 0.0, 1.0, 0.0]);
        assert_eq!(
            one.border_lines,
            [Line::None, Line::None, Line::Dashed, Line::None]
        );
        assert_eq!(one.border_colors[2], Some([0xee, 0xee, 0xee, 255]));
        // The undrawn sides don't count: one drawn side is uniform.
        assert_eq!(
            one.uniform_border(),
            Some((Line::Dashed, Some([0xee, 0xee, 0xee, 255])))
        );
        assert_eq!(c("border-color: red").uniform_border(), None);
        assert!(one.has_box());
        assert!(!c("color: red; font-weight: 700").has_box());
        assert!(c("padding: 2px").has_box());
        assert!(c("border-radius: 2px").has_box());
        assert!(c("opacity: .5").has_box());
        assert!(c("width: 10px").has_box());
        assert!(c("margin: 0 4px").has_box());
        assert!(!c("background: red").has_box());
    }

    #[test]
    fn table_inherits_parent_border_color_including_current_color() {
        let root = Computed::root();
        // Computed border colour is kept even without a border width.
        let red_div = root.child("div", &p("border-color: #ff0000"));
        assert_eq!(red_div.border_width, [0.0; 4]);
        assert_eq!(red_div.border_colors, [Some([255, 0, 0, 255]); 4]);
        assert_eq!(
            red_div.border_paints,
            [Some(Paint::Rgba([255, 0, 0, 255])); 4]
        );
        assert!(!red_div.has_box());

        // Single-side colour without width and `border: 1px none <color>` are kept too.
        let left_only = root.child("div", &p("border-left-color: #00ff00"));
        assert_eq!(
            left_only.border_colors,
            [None, None, None, Some([0, 255, 0, 255])]
        );
        let none_red = root.child("div", &p("border: 1px none #123456"));
        assert_eq!(none_red.border_width, [0.0; 4]);
        assert_eq!(none_red.border_colors, [Some([0x12, 0x34, 0x56, 255]); 4]);

        // Preflight's `table { border-color: inherit }`: a `<table>` with no
        // border colour of its own inherits its parent's computed border colour.
        let tbl = red_div.child("table", &p("border-width: 1px"));
        assert_eq!(tbl.border_colors, [Some([255, 0, 0, 255]); 4]);
        assert_eq!(tbl.border_paints, [Some(Paint::Rgba([255, 0, 0, 255])); 4]);

        // Non-table children do NOT inherit border colour (they use page border).
        let child_div = red_div.child("div", &p("border-width: 1px"));
        assert_eq!(child_div.border_colors, [None; 4]);
        assert_eq!(child_div.border_paints, [None; 4]);
        let td = tbl.child("td", &p("border-width: 1px"));
        assert_eq!(td.border_colors, [None; 4]);

        // A `<table>` with its own border colour overrides the parent's.
        let own = red_div.child("table", &p("border: 1px solid #00ff00"));
        assert_eq!(own.border_colors, [Some([0, 255, 0, 255]); 4]);

        // Inherited `currentColor` resolves against the table's OWN `color`.
        let cur_div = root.child("div", &p("color: #ff0000; border-color: currentColor"));
        assert_eq!(cur_div.border_colors, [Some([255, 0, 0, 255]); 4]);
        assert_eq!(cur_div.border_paints, [Some(Paint::Current); 4]);
        let blue_tbl = cur_div.child("table", &p("color: #0000ff; border-width: 1px"));
        assert_eq!(blue_tbl.border_paints, [Some(Paint::Current); 4]);
        assert_eq!(blue_tbl.border_colors, [Some([0, 0, 255, 255]); 4]);

        // Same when parent got `currentColor` via the `border` shorthand without a colour.
        let shorthand_div = root.child("div", &p("color: #ff0000; border: 1px solid"));
        let green_tbl = shorthand_div.child("table", &p("color: #00ff00; border-width: 2px"));
        assert_eq!(green_tbl.border_colors, [Some([0, 255, 0, 255]); 4]);

        // Each side inherits its own side's colour (U08k): a parent's left
        // colour alone reaches only the table's left side.
        let left_tbl = left_only.child("table", &p("border-width: 1px"));
        assert_eq!(
            left_tbl.border_colors,
            [None, None, None, Some([0, 255, 0, 255])]
        );

        // Parent with no border colour (`None` = page border) -> table gets `None`.
        let plain_div = root.child("div", &p(""));
        let plain_tbl = plain_div.child("table", &p("border-width: 1px"));
        assert_eq!(plain_tbl.border_colors, [None; 4]);
        assert_eq!(plain_tbl.border_paints, [None; 4]);
    }

    #[test]
    fn text_transform_cases() {
        assert_eq!(transform_text("ab cd", Transform::Upper, true), "AB CD");
        assert_eq!(transform_text("AB", Transform::Lower, true), "ab");
        assert_eq!(
            transform_text("ab cd", Transform::Capitalize, true),
            "Ab Cd"
        );
        assert_eq!(
            transform_text("ab cd", Transform::Capitalize, false),
            "ab Cd"
        );
        assert_eq!(transform_text("ab", Transform::None, true), "ab");
    }

    #[test]
    fn a_gradient_never_smuggles_what_a_value_may_not_hold() {
        for css in [
            "background: linear-gradient(url(https://evil.example/x.png), red)",
            "background: linear-gradient(var(--x), red)",
            "background: linear-gradient(calc(1px), red)",
            "background: linear-gradient(expression(x), red)",
            "background: radial-gradient(@import, red)",
            "background: linear-gradient(r\\65 d, red)",
            "background: linear-gradient({}, red)",
        ] {
            assert_eq!(p(css), Decls::default(), "{css}");
            assert_eq!(sanitize_style(css), "", "{css}");
        }
        assert_eq!(
            p("background: linear-gradient(to right, red, blue)").background,
            Some(Paint::Rgba([255, 0, 0, 255]))
        );
    }

    #[test]
    fn declarations_split_only_at_the_top_level_and_comments_separate() {
        // `;` inside parentheses doesn't end a declaration (CSS blocks).
        assert_eq!(p("x: f(a;color:blue;b)"), Decls::default());
        assert_eq!(
            declarations("x: f(a;b); color: red"),
            [
                ("x".to_owned(), "f(a;b)".to_owned()),
                ("color".to_owned(), "red".to_owned())
            ]
        );
        // A comment is a token boundary: `1px/**/2px` is two lengths.
        let pad = p("padding:1px/**/2px").padding;
        assert_eq!(
            pad,
            [Len::Px(1.0), Len::Px(2.0), Len::Px(1.0), Len::Px(2.0)].map(Some)
        );
    }

    #[test]
    fn shorthand_parts_reset_and_keywords() {
        // `border`'s missing width is `medium`, its missing style `none`.
        let d = p("border: solid red");
        assert_eq!(d.border_width, [Some(Len::Px(3.0)); 4]);
        assert_eq!(d.border_style, [Some(Line::Solid); 4]);
        let d = p("border: 2px");
        assert_eq!(d.border_style, [Some(Line::None); 4]);
        assert_eq!(d.border_color, [Some(Paint::Current); 4]);
        assert!(!apply(&mut Decls::default(), "border", " "));
        assert_eq!(
            p("border-width: thin medium thick 0").border_width,
            [
                Some(Len::Px(1.0)),
                Some(Len::Px(3.0)),
                Some(Len::Px(5.0)),
                Some(Len::Px(0.0))
            ]
        );
        // `flex-flow` resets the half it doesn't name.
        assert_eq!(p("flex-wrap: wrap; flex-flow: column").wrap, Some(false));
        assert_eq!(
            p("flex-direction: column; flex-flow: wrap").direction,
            Some(Direction::Row)
        );
        for (kw, v) in [
            ("xx-small", 9.0),
            ("x-small", 10.0),
            ("small", 13.0),
            ("medium", 16.0),
            ("large", 18.0),
            ("x-large", 24.0),
            ("xx-large", 32.0),
            ("xxx-large", 48.0),
        ] {
            assert_eq!(
                p(&format!("font-size: {kw}")).font_size,
                Some(FontSize::Len(Len::Px(v))),
                "{kw}"
            );
        }
        for bad in ["a,,b", "''", "\"\"", "a, "] {
            assert_eq!(p(&format!("font-family: {bad}")).mono, None, "{bad}");
        }
    }

    #[test]
    fn background_layers() {
        let bg = |css: &str| p(css).background;
        // The gradient is drawn over the color: its first stop shows.
        let blue = Some(Paint::Rgba([0, 0, 255, 255]));
        assert_eq!(bg("background: red linear-gradient(blue, green)"), blue);
        assert_eq!(bg("background: linear-gradient(blue, green) red"), blue);
        assert_eq!(
            bg("background: no-repeat red"),
            Some(Paint::Rgba([255, 0, 0, 255]))
        );
        assert_eq!(bg("background: none"), Some(Paint::Rgba([0, 0, 0, 0])));
        assert_eq!(bg("background: none none"), None);
        // A transparent background paints nothing (not even over a mark).
        let c = Computed::of(
            &ROOT_TEXT,
            Decoration::default(),
            "mark",
            &p("background: transparent"),
        );
        assert_eq!(c.background, None);
        assert_eq!(
            Computed::of(&ROOT_TEXT, Decoration::default(), "mark", &p("")).background,
            Some([255, 255, 0, 255])
        );
    }

    #[test]
    fn weights_and_decorations_inherit_relatively() {
        let under = |w: f32, css: &str| {
            let parent = Text {
                weight: w,
                ..ROOT_TEXT
            };
            Computed::of(&parent, Decoration::default(), "span", &p(css))
                .text
                .weight
        };
        assert_eq!(under(700.0, "font-weight: bolder"), 900.0);
        assert_eq!(under(300.0, "font-weight: bolder"), 400.0);
        assert_eq!(under(400.0, "font-weight: bolder"), 700.0);
        assert_eq!(under(950.0, "font-weight: bolder"), 950.0);
        assert_eq!(under(700.0, "font-weight: lighter"), 400.0);
        assert_eq!(under(800.0, "font-weight: lighter"), 700.0);
        assert_eq!(under(400.0, "font-weight: lighter"), 100.0);
        // `<b>` is the parent's bolder too.
        let parent = Text {
            weight: 700.0,
            ..ROOT_TEXT
        };
        assert_eq!(
            Computed::of(&parent, Decoration::default(), "b", &p(""))
                .text
                .weight,
            900.0
        );
        // Decorations add up down the tree; `none` can't take one away.
        let under_line = Decoration {
            underline: true,
            line_through: false,
        };
        let c = Computed::of(
            &ROOT_TEXT,
            under_line,
            "span",
            &p("text-decoration: line-through"),
        );
        assert!(c.decoration.underline && c.decoration.line_through);
        let c = Computed::of(&ROOT_TEXT, under_line, "span", &p("text-decoration: none"));
        assert!(c.decoration.underline && !c.decoration.line_through);
        // An element's display defaults to its tag's, `inline` for the rest.
        assert_eq!(
            Computed::of(&ROOT_TEXT, Decoration::default(), "q", &p("")).display,
            Display::Inline
        );
        assert_eq!(
            Computed::of(&ROOT_TEXT, Decoration::default(), "li", &p("")).display,
            Display::Block
        );
    }

    fn list_of(parent: &Text, tag: &str, css: &str) -> Computed {
        Computed::of(parent, Decoration::default(), tag, &p(css))
    }

    #[test]
    fn list_style_type_reads_the_predefined_styles() {
        // CSS Lists 3 §3.1 with CSS Counter Styles 3 §6's names (the
        // `-latin` ones are the `-alpha` styles' aliases).
        for (v, want) in [
            ("disc", ListType::Disc),
            ("CIRCLE", ListType::Circle),
            ("square", ListType::Square),
            ("decimal", ListType::Decimal),
            ("decimal-leading-zero", ListType::DecimalLeadingZero),
            ("lower-alpha", ListType::LowerAlpha),
            ("lower-latin", ListType::LowerAlpha),
            ("upper-alpha", ListType::UpperAlpha),
            ("upper-latin", ListType::UpperAlpha),
            ("lower-roman", ListType::LowerRoman),
            ("upper-roman", ListType::UpperRoman),
            ("none", ListType::None),
        ] {
            assert_eq!(
                p(&format!("list-style-type:{v}")).list_type,
                Some(want),
                "{v}"
            );
        }
        for bad in ["disc square", "lower-greek", "\"x\"", "", "inside"] {
            assert_eq!(
                p(&format!("list-style-type:{bad}")).list_type,
                None,
                "{bad}"
            );
        }
        assert_eq!(p("list-style-position:inside").list_inside, Some(true));
        assert_eq!(p("list-style-position:OUTSIDE").list_inside, Some(false));
        assert_eq!(p("list-style-position:center").list_inside, None);
    }

    #[test]
    fn the_list_style_shorthand_resets_what_it_leaves_out() {
        // CSS Lists 3 §3.4: any order, each once; the rest initial (`disc`,
        // `outside`, `none`); a `none` fills the image before the type.
        let ls = |v: &str| {
            let d = p(&format!("list-style:{v}"));
            d.list_type.zip(d.list_inside)
        };
        assert_eq!(ls("square"), Some((ListType::Square, false)));
        assert_eq!(ls("inside"), Some((ListType::Disc, true)));
        assert_eq!(ls("inside upper-roman"), Some((ListType::UpperRoman, true)));
        assert_eq!(ls("decimal outside none"), Some((ListType::Decimal, false)));
        assert_eq!(ls("none"), Some((ListType::None, false)));
        assert_eq!(ls("none none inside"), Some((ListType::None, true)));
        for bad in [
            "square circle",
            "inside outside",
            "none none none",
            "square none none",
            "disc inside none x",
            "image",
        ] {
            assert_eq!(ls(bad), None, "{bad}");
        }
        // An image other than `none` is never taken (it would be fetched).
        assert!(p("list-style-image:none").list_type.is_none());
        assert_eq!(
            p("list-style-image:none; list-style-type:circle").list_type,
            Some(ListType::Circle)
        );
    }

    #[test]
    fn markers_follow_preflight_and_inherit_and_list_item_makes_one() {
        // Preflight: `ol, ul, menu { list-style: none }`; `list-style` is
        // inherited (CSS Lists 3 §3); `display: list-item` makes a marker
        // (CSS Display 3 §2.4), an `li` is one by default, any other
        // display isn't.
        let ul = list_of(&ROOT_TEXT, "ul", "");
        assert_eq!(ul.text.list_type, ListType::None);
        let li = list_of(&ul.text, "li", "");
        assert!(li.list_item);
        assert_eq!(li.text.list_type, ListType::None);
        let ul = list_of(&ROOT_TEXT, "ul", "list-style:circle inside");
        let li = list_of(&ul.text, "li", "");
        assert_eq!(
            (li.text.list_type, li.text.list_inside),
            (ListType::Circle, true)
        );
        let li = list_of(&ul.text, "li", "list-style-type:upper-alpha");
        assert_eq!(
            (li.text.list_type, li.text.list_inside),
            (ListType::UpperAlpha, true)
        );
        // A div isn't a list item until its display says so; then it's the
        // initial `disc` (outside a list).
        assert!(!list_of(&ROOT_TEXT, "div", "").list_item);
        let div = list_of(&ROOT_TEXT, "div", "display:list-item");
        assert!(div.list_item);
        assert_eq!(div.display, Display::Block);
        assert_eq!(div.text.list_type, ListType::Disc);
        assert!(!list_of(&ul.text, "li", "display:block").list_item);
        assert!(!list_of(&ul.text, "li", "display:inline-block").list_item);
        // An invalid display leaves an `li` one.
        assert!(list_of(&ul.text, "li", "display:grid-ish").list_item);
    }
}
