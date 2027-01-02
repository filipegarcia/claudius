# Vendored crates

## `ratex-layout-0.1.16/`

[RaTeX](https://github.com/erweixin/RaTeX)'s layout engine, `ratex-layout`
0.1.16 from crates.io (upstream commit `9085bdd60c67d5fa1efeb1f46e9b3dcebebf7e54`,
`crates/ratex-layout`), MIT (`LICENSE`, copied from the upstream repository at
that commit; the published crate ships none). `claudius-chat` draws the
transcript's formulas with it (U05b), and `rust/app/Cargo.toml` swaps it in
with `[patch.crates-io]`; the other `ratex-*` crates still come from crates.io,
all pinned `=0.1.16`.

### Why

The transcript must lay formulas out as the TS app's KaTeX does (the boxes in
`crates/claudius-chat/tests/math_golden.rs`, KaTeX's `.strut` read from
`katex.renderToString`). RaTeX 0.1.16 measures its references from KaTeX's
DOM in a browser and adds a few extras KaTeX's own box doesn't have. The
patch takes them out, each change commented with the KaTeX rule it follows:

- `engine.rs` `layout_op_limits_inner` (KaTeX `assembleSupSub`): no
  `2 * defaultRuleThickness` (0.08 em) strut above and below display limits
  (`\sum`, `\prod`, `\lim`, `\int\limits`, ...). U05i.
- `engine.rs` `left_right_delim_total_height` (KaTeX `makeLeftRightDelim`): the
  delimiter asked for isn't floored at the contents' height plus depth, so an
  inline `\left( \sum ... \right)` keeps the text-size `(`. U05j.
- `stacked_delim.rs` (KaTeX `makeStackedDelim`'s `realHeightTotal`): a stacked
  `( [ \{ \lfloor \lceil \lgroup` is its end pieces plus whole repeat pieces,
  never shorter than the ends. The floor above used to hide this for
  matrices. Unit tests `make_stacked_delim_real_height_total_*`. U05j.
- `engine.rs` `layout_accent` (KaTeX `accent`): no 0.78056 em floor under
  `\hat` / `\bar` / `\dot` / `\ddot`, and the macron (`\bar`, `\=`) uses the
  same clearance as every glyph accent, `min(body.height, xHeight)` (it sat
  0.093 em higher). U05j.
- `engine.rs` `make_custom_sized_delim` (KaTeX `makeCustomSizedDelim` /
  `traverseSequence`, `styleWrap`, `centerSpan`): a `\left` / `\right` /
  `\middle` / `\binom` delimiter is asked for in em of the text size
  (`left_right_delim_total_height` scales the contents and the axis by the
  style's size first) and the sequence starts at the current size: script
  tries the script-size glyph, then the text-size one, then Size1–4 drawn
  at the text size, then a stack built at the text size; the glyph is
  scaled into the current style and lowered `(1 - multiplier /
  to_multiplier) * axisHeight`, as KaTeX's box (its ink sits up to 0.032
  em lower; RaTeX keeps ink and box together). Stack-always delimiters
  (`|`, arrows, `\lgroup`) skip the Size fonts, stack-never ones never
  stack, and a type is taken only when strictly taller. `make_vert_delim_box`'s
  centred stack sits on `axisHeight * sizeMultiplier`. Script-size
  delimiters were 0.16 em short (`x_{\left( \sum_i a_i \right)}`). Unit
  tests in `custom_sized_delimiter_tests`. U05p.
- `engine.rs` `layout_xarrow` (KaTeX `xArrow`): the upper label's baseline
  sits 2mu above the arrow, its descender in the gap, lifted by its depth
  only past 0.25 em (or for `\xleftequilibrium`); `\xrightarrow{f}` sat
  0.136 em high. U05q.
- `engine.rs` `make_sqrt_image` (KaTeX `makeSqrtImage`): the surd is
  picked by `traverseSequence` at the style's size without sizing commands
  (`havingBaseSizing`); the small surd is drawn at the text size below 1
  em, at the script size below 1.4 em, else at the style's, and the
  vinculum (`ruleWidth`) is `sqrtRuleThickness * sizeMultiplier`, not the
  script style's 0.049 em `defaultRuleThickness`. `to_display.rs` draws the
  surd glyph at `1 / sizeMultiplier` (read back from `rule_thickness`, so
  `BoxContent::Radical` keeps its fields), its bar as thick as the glyph's.
  A `\sqrt` in an inline `\frac` sat 0.006-0.009 em high,
  `x^{\sqrt{\frac{a}{b}}}` 0.145 em low. U05z3.
- `engine.rs` `measurement_to_em` (KaTeX `calculateSize`): `em` / `ex` in a
  script style are the text style's (`x^{\rule{1em}{1em}}` was 0.3 em
  short), absolute units are divided by `sizeMultiplier`, `px` is a unit.
  U05z2.
- `layout_options.rs` (KaTeX `Options`: `sizeStyleMap` / `sizeAtStyle`,
  `getGlobalMetrics(size)`, `sizeMultiplier`): under `\tiny` ... `\Huge` a
  style is set at the size table's size, so script under `\large` is 0.8,
  not 0.7 x 1.2, and takes that size's sigma table (`\tiny` text the
  scriptscript one). `LayoutOptions::size_multiplier()` is KaTeX's
  `options.sizeMultiplier` (sizing commands included; new `size_at`,
  `metrics_at`, `size_multiplier_at`), and every child-style ratio in
  `engine.rs` goes through it. With it the `\left` / `\right` / `\binom`
  delimiters (`styleWrap`, `havingBaseStyle`) are drawn at the base size
  whatever sizing command is in force. U05z.
- `engine.rs` `layout_delim_sizing` (KaTeX `makeSizedDelim`): `\big` ...
  `\Bigg` are built at the base text size and `styleWrap`ped into the
  current style and size (`x^{\big(}` was 0.35 em short), and a stacked
  `\big|` is the stack's own box (RaTeX 0.1.16 scaled it by 1.2, the
  `.katex` wrapper's font size its DOM references were measured through;
  upstream's `stacked_vertical_delimiters_use_exact_katex_repeat_counts`
  changes with it). U05z4.
- `stacked_delim.rs` `make_end_stack` (KaTeX `makeStackedDelim`): fixed
  and stretchy arrows, groups and moustaches use Size1 arrow or Size4 brace
  ends with overlapping SVG strips. The shaft glyph's negative depth counts
  toward repeat sizing, then `makeGlyphSpan` clamps it to zero. This adds
  0.00099 em to a one-way arrow's ascent. U05z5.
- `engine.rs` `RuleGeometry::underline` (KaTeX `underline.js`): under the
  body a 3r kern, the r-thick line and an r kern, so the box is the body's
  depth plus 5r and the line is centred 3.5r down, as `\overline` mirrors
  it (RaTeX 0.1.16 centred it 4r down and ended the box at the line, 4.5r:
  `\underline{x}` 0.02 em short). U05z6.
- `engine.rs` `layout_multidot_accent` (KaTeX's `\dddot` / `\ddddot`
  macros, `macros.ts`): `{\overset{\raisebox{-0.1ex}{\normalsize ...}}{#1}}`,
  laid out from that expansion (the parser makes them accents), so the mark
  is three or four `.` glyphs at the normal size set as `\overset`'s limit.
  RaTeX 0.1.16 drew 0.14 em disks 3r above the body (`\dddot{x}` 0.102 em
  short, under `\Large` 0.163); upstream's four multidot tests now check
  the periods' size and count (the style-and-sizing one merged into
  the explicit-sizing one). U05z6.
- `engine.rs` `layout_op` / `layout_op_with_limits` (KaTeX `op.js`
  `baseShift`): a `\mathop` base is centred on the axis only when KaTeX
  builds its body as one `SymbolNode` (`op_body_is_symbol`: one symbol
  through `\mathrm`, `\color`, style or size commands), measured on the
  symbol's own height and depth (`op_symbol_extent`: an hbox clamped `=`'s
  negative depth). With limits the stack moves (`\mathop{x}\limits_a^b`
  was 0.035 em low, `\mathop{1}\limits_a^b` 0.072 high); without, the glyph
  moves and the box keeps the body's height and depth (CSS `top`), and a
  longer body is not moved at all (`\mathop{\rm rank}` sat 0.097 em low).
  U05z6.
- `stacked_delim.rs` `make_tall_svg_delim` / `clip_path_y` (KaTeX's
  `<svg>` viewport): a tall `( ) [ ] \lfloor ...` path is cut at the bottom
  of the stack's box, as an inline svg clips to its viewport
  (`svg:not(:root) { overflow: hidden }`): the paren's tip, 0.018 em past
  `tallDelim`'s viewBox, no longer grows the formula's depth (nor the
  bracket's 0.002). No path crosses the top of its viewBox. U05z6.
- `to_display.rs` `to_display_list_with_shift` (`lib.rs` re-export): returns
  `(DisplayList, shift_x)` alongside `to_display_list`, exposing how far
  items were shifted right (in em) to keep a zero-width root's
  left-overhanging ink (`\mathllap`, `\mathclap`) inside the raster so
  callers can size the formula to `LayoutBox::width` and draw the raster at
  `left = -shift_x`. Unit tests `standalone_laps_report_horizontal_overhang_shift`
  and `ordinary_and_empty_formulas_have_zero_shift`. U05z7a.
- `engine.rs` `build_op_base` / `layout_op_with_limits` (KaTeX `op.ts:126-129`,
  `slant = base.italic`): a one-symbol `\mathop` body with limits
  (`op_body_is_symbol`, when `suppress_base_shift` is false) takes its limits
  `slant` from the symbol's italic correction (`op_symbol_italic`, unwrapping
  single-child `HBox` and `Scaled` wrappers without scaling `italic`, as
  KaTeX's `sizingGroup` does), offsetting the upper limit by `+slant/2` and the
  lower limit by `-slant/2` in `OpLimits` without changing box height/depth.
  Non-symbol / multi-symbol bodies and `\overset`/`\underset` keep `slant = 0`.
  Unit tests `single_symbol_mathop_limits_take_slant_from_symbol_italic` and
  `non_symbol_or_zero_italic_mathop_limits_keep_zero_slant`. U05z8.
- `tests/layout_vs_katex.rs`: the 13 expectations these rules change, set to
  KaTeX's `.strut` box (KaTeX 0.16.47 and 0.19.0 agree; U05p, U05q, U05z,
  U05z6, U05z7a and U05z8 change none of upstream's). The crate's own tests
  pass, 188: upstream's 160 less the merged multidot test, and the patch's
  twenty-nine (run them from a copy outside `rust/app`, with an empty
  `[workspace]` table appended to its `Cargo.toml`: inside, cargo takes it for
  a stray member of the app workspace). The app gate doesn't build them. The
  patched files are `rustfmt`-clean (edition 2021), as upstream's are.

Upstream measures its references from KaTeX's DOM in a browser
(`tools/layout_compare/katex_layout.mjs`, KaTeX 0.16.38), where these extras
come from, so a PR has to argue for the `.strut` box: it is what sets the
browser's line box, and what `math_golden.rs` checks.

### Files

- `ratex-layout-0.1.16/`: the published crate (`ratex-layout-0.1.16.crate`
  from crates.io, unpacked) with the patch applied, plus `LICENSE`.
- `ratex-layout-0.1.16.patch`: the patch, pristine to vendored, with paths
  from the RaTeX repository root (`git apply` there, or
  `patch -p3 -d ratex-layout-0.1.16 < ratex-layout-0.1.16.patch` on a fresh
  copy of the published crate).

### Updating or dropping it

- Upstream fixes it: remove the `[patch.crates-io]` entry from
  `rust/app/Cargo.toml`, bump every `ratex-*` pin in
  `crates/claudius-chat/Cargo.toml` to the fixed version, delete this
  directory, and run `cargo test -p claudius-chat --test math_golden` (every
  box within `TOLERANCE_EM` but the `NON_LAYOUT_GAPS` rows, `BOX_GAPS`
  empty).
- A newer RaTeX without the fix: unpack the new `.crate` here, apply the
  patch (fix the hunks by hand if they don't apply), regenerate the `.patch`
  with `diff -ruN` against the pristine crate, and rename both and the
  `[patch]` path to the new version.

## `gpui-pre-0.3.12/`

GF81 adds `is_held` to `KeystrokeEvent`, filled for keystroke interceptors
from the `KeyDownEvent`: the composer's interceptor runs before any key-down
listener and could not tell a held Enter's repeats from a press.

U05v keeps weak references to shaped lines that outlive the two frame
caches. A retained Markdown layout can skip measurement for several frames
and reuse those glyphs when the width changes. Wraps are computed afresh.
Font changes clear the index along with the frame caches.

U21p11i adds opt-in fractional line heights. Text measurement and Taffy
retain the height until GPUI snaps the final edges to device pixels. The
card header labels opt in to match the inherited CSS line height. T07b2d3
tracks forward and backward Tab traversal through focus notification so
single-line fields can distinguish it from a direct focus request.

U13f8 patches the single shared GPUI text layout used by native screens.
When a word fits but its following spaces exceed the wrap width, the spaces
stay on that line. The next glyph still sees the full advance of the spaces.
Leading indentation, tabs, nonbreaking spaces and shaped clusters retain
GPUI's rules. The plain `StyledText` checks in
`crates/claudius-gpui-theme/tests/clamp_view.rs` compare both a soft break
and trailing spaces at the end of the paragraph with Chromium.

U13f9 rounds ascent and descent to logical pixels before centering the
line, matching Chromium. Glyphs, underlines and the baseline query use
the same calculation. The CoreText regression in
`crates/claudius-gpui-theme/tests/fonts.rs` checks Geist at 12 px with
both even and odd leading.

U36c2r sets each tab at Chromium's `tab-size: 8` stop, not the platform's
(CoreText stops every 28 px): `apply_tab_stops` in `line_layout.rs`, run on
every line the layout cache shapes. Stops come every 8 spaces of the tab's
run font from the line's start, and a stop nearer than half a space is
skipped (Blink's `Font::TabWidth`). The glyphs after a tab, and the width,
move by the change in its advance, so hit-testing, `x_for_index` and wrap
boundaries follow. A forced cell width (a terminal grid) and a line whose
glyphs are out of text order (bidi) keep the platform's placement.
`crates/claudius-gpui-theme/tests/gpui_tab_stops.rs` lays out every
`tabs` line of `clamp_text_golden.json` and matches Chromium's x for each
byte within 1/32 px. `crates/claudius-chat/tests/code_block_tab_pixels.rs`
checks a reply's code block, which is gpui-kit's `TextView`, in Metal
pixels.

U36c2k gives every GPUI wrap Chromium's break opportunities.
`LineWrapper::break_indices` (`src/text_system/line_wrapper.rs`), which the
line layout (`StyledText`, a `div`'s text), `wrap_line` (gpui-component's
`TextView` inline flow) and `truncate_wrapped_line` all read, broke by
ICU4X's UAX #14 alone: after a `/` before a letter, after a `|`, around a
`\r`, and not after the spaces before a `)`, so a path or a URL wrapped
after any `/`. It now breaks by Blink's rule (`LazyLineBreakIterator`'s
ASCII table between two printable ASCII characters, UAX #14 only next to
other non-ASCII, and still after a `\n`), shared with the clamp and tabbed text via
`LineWrapper::break_opportunities` and `LineWrapper::blink_ascii_break`
(U36c2k4). `crates/claudius-gpui-theme/tests/gpui_wrap.rs`
lays text out through both of GPUI's wraps and checks each break against
headless Chromium (`clamp_text_golden.json`: 53,016 ASCII pairs, 14
strings) and the clamp's rule (24 strings of the app's kinds). The patch
also moves one of the crate's own tests: in `test_wrap_line_break_opportunities`
"aaa foo/bar" now wraps at 4. GPUI still can't break inside a shaped
cluster (Geist's `->` ligature) where Chromium can (U36c2k1).

U36c2k1b lets the line layout break inside a shaped cluster. Geist Sans
shapes `->` and `-->` as one glyph; Chromium shapes each line apart and
breaks inside them, where GPUI's wrap skipped every opportunity no glyph
starts at. `wrap_boundaries` (`line_layout.rs`) now measures such an
opportunity with each side of the break shaped on its own from the
cluster's edges (Chromium reshapes a line's ends only back to the nearest
safe-to-break point, so the glyphs around the cluster keep their shaping)
and takes it when the line fits. The wrapped line's layout then holds the
two sides' glyphs (`split_clusters`) and the glyphs after them move by the
change in width, so paint, hit-testing, selection and `x_for_index` see
what the wrap measured. Each side is cached as a line of its own, and the
wrapped line's cache key gains the line clamp, which decides its wraps (so
a clamped wrap is no longer handed back to the same text unclamped:
`crates/claudius-chat/tests/gpui_line_clamp.rs`).
Only a line whose glyphs are in text order breaks inside a cluster; a line
with no such opportunity wraps as before and shapes nothing new.
`crates/claudius-gpui-theme/tests/gpui_wrap.rs` breaks the golden pairs and
the app strings inside the arrows where Chromium does, matches the eight
breaks `scripts/geist-arrows-golden.mjs` records in headless Chromium and
each glyph's x on both lines within 1/32 px, and checks the two sides'
widths, index and x across the break, the cache, and that ordinary wraps
shape nothing.

U22e2a1 adds a tab-stop anchor (`tab_stop.rs`, `window.rs`). GPUI orders
Tab stops by paint order, so an element drawn over others comes after them,
and a tab group sorts after every ungrouped stop beside it. The web orders
stops by the DOM, so a sticky element keeps its place.
`Window::tab_stop_anchor` takes the place of the next stop painted in the
frame. Stops painted inside `Window::with_tab_stop_anchor` sort just before
it and after every stop painted before it. Each node gets a rank (the
anchor's index, then 0 under an anchor or 1 otherwise, then its own
insertion index), and the sum tree seeks by it. A reused paint replays its
anchored stops with their anchor moved by as much as the paint moved.
`crates/claudius-a11y/tests/tab_order.rs` walks the order through the
public API, including a cached view whose paint moves one place.
`crates/claudius-chat/tests/sticky_once.rs` checks the transcript's sticky
prompt.

U22k2d1m9 adds `Window::has_tab_stop_since`. A keyboard scroller takes
an anchor before painting, then checks the registrations since that anchor
except for its own handle. This includes cached paint and bare controls.
The Chromium replay in `claudius-a11y/tests/scroller.rs` covers negative
Tab indices and changes to a child's Tab stop.

T07b2d6b keeps the place of a focus whose element goes (`window.rs`,
`tab_stop.rs`, `key_dispatch.rs`). Chromium blurs a removed focused node
to the body and keeps its sequential focus navigation starting point where
the node was, so Tab goes to the stop after that place and Shift-Tab to the
one before it. GPUI left the focus on a handle no frame draws (or, once
that handle was dropped, on nothing): `focus_next` started over at the
window's first stop, and keys dispatched from the root view, outside
gpui-kit `Root`'s key context, so the Tab key did nothing. Each draw now
records, for a focus the previous frame drew and the new one doesn't, the
nearest node before it in the previous frame's Tab order that the new frame
still draws (`FocusPlace`); `focus_next` / `focus_prev` go on from just
after it, and the place moves back the same way while its node goes. It is
kept while the focus stays on that handle, after GPUI blurs the dropped
handle, and when a focus-lost listener moves the focus to one of its
ancestors (the app shell's fallback, which plays Chromium's body); any other
focus drops it. Until then keys dispatch from the innermost focus handle or
view above where the focus was that is still drawn.
`crates/claudius-a11y/tests/disabled.rs` checks a removed control, a
replaced container and the shell's fallback against
`rust/scripts/removed-focus.test.mjs` (headless Chromium).

U22k2d1m11 lets a focusable element decline a mouse press's focus and
places the next Tab traversal after it. Chromium's keyboard-focusable
scrollers are no mouse focus targets: a click inside one focuses the body
(or the nearest focusable element around it), and its sequential focus
navigation starting point moves to the place clicked, so Tab goes to the
next stop after the box and Shift-Tab to the box. GPUI's `div` focused any
element that tracks a focus handle on a press. `focus_on_mouse_down(false)`
(`elements/div.rs`) drops that listener, so the press goes on to the
focusable element around it, and `Window::set_focus_start` (`window.rs`)
records a `FocusPlace` (T07b2d6b's) after the given handle, kept while the
focus stays where it is. `crates/claudius-a11y/tests/scroller.rs` replays
the click rows of `rust/scripts/keyboard-scrollers-golden.mjs`.

U22k2d1m10 collects the text laid out inside an element. Chromium names a
focused keyboard scroller from its contents; GPUI keeps no text in its
tree. `Window::collect_text` (`window.rs`) runs a layout and returns the
text every text element laid out within it, and `TextLayout::layout`
(`elements/text.rs`, so `StyledText`, strings and `InteractiveText`)
reports its text through `Window::record_laid_out_text`, which an app's own
text elements call too. The name rows of the same golden are checked in
`crates/claudius-a11y/tests/scroller.rs`.

U21c2w2 moves the window-control hit test (the loop the window hands
`on_hit_test_window_control`, which Windows' `WM_NCHITTEST` runs) into
`Window::window_control_area`, and the callback calls it. A test on any
platform then reads the control area under the pointer as Windows does:
`crates/claudius-app/tests/traffic_lights.rs` checks the title bar's
Minimize / Maximize / Close and drag areas through it.

U18a1 adds a window zoom, Chromium's page zoom (`window.rs`,
`platform.rs`, `app/test_context.rs`). gpui-pre had no production way to
scale a window: `set_scale_factor` is test-only and `set_rem_size` scales
only `rems()`, which the app doesn't use. `Window::set_zoom_factor` draws
each logical pixel that many times as large: `scale_factor` is the
display's times the zoom, `viewport_size` the content size over it, and
the whole tree lays out again, with glyphs, SVGs and images rastered at the
new scale. GPUI converts at the platform boundary. Pointer, touch and
file-drop positions, and pixel scroll deltas, are divided by the zoom
before dispatch (`unzoom_input`, in the window's `on_input` callback). The
text input's rectangles (`PlatformInputHandler::bounds_for_range`, the
selection and element bounds, which place the IME candidate window) are
multiplied on their way out, and `character_index_for_point`'s point
divided on its way in; so are the window menu's position, the client
inset, corner radii and input region. `mouse_position`, `insets` and
`visual_viewport_bounds` are logical. The window's place on screen
(`bounds`, `window_bounds`, `resize`, the displays) and the macOS traffic
lights stay in screen points, as in Chromium. Accessibility frames need
nothing: GPUI writes them in device pixels at the window's scale factor.
`VisualTestContext::platform_bounds_for_range`,
`platform_ime_candidate_bounds` and `platform_character_index_for_point`
read the focused input as the platform does.
`crates/claudius-app/tests/zoom.rs` checks the layout size, presses,
hover and pixel scrolls, the IME rectangles at 200 %, 125 % and 50 %, and in
the shell a control, the title bar's drag area, the strip's right-click
menu and the composer's caret; the app's View → Actual Size, Zoom In and
Zoom Out drive it.

U22n lets a headless test connect an assistive technology. The test
platform's window (`platform/test/window.rs`) had no accessibility adapter,
so GPUI never built a tree under `TestAppContext`. It now keeps the callbacks
`a11y_init` gives it and the tree updates GPUI sends, and
`TestAppContext::simulate_window_a11y_activation` (with `_deactivation` and
`_action`) and `VisualTestContext::simulate_a11y_activation`
(`app/test_context.rs`) call them as macOS does when VoiceOver connects.
`Window::debug_a11y_tree_update` (`window/a11y.rs`, from
`window/a11y/debug.rs`) returns the last full tree.
`crates/claudius-app/tests/a11y_tree.rs` keeps whole-window goldens of the
chat, Settings, an open select and the command palette, read through
`claudius_a11y::Tree`.

U22h3 honours an active descendant in a list the focused node controls.
GPUI kept `.aria_active_descendant()` only on a descendant of the focused
node, so a combobox whose field keeps the focus while it drives a sibling
list (ARIA 1.2's pattern, and the command palette's) lost it.
`.aria_controls(author_id)` (`elements/div.rs`) names the controlled
element by its `accessibility_id`. The builder (`window/a11y.rs`) turns that
into AccessKit's `controls` relation when the frame ends, and also accepts
a claim from inside an element the focused node controls. Without a
`controls` relation the rule is unchanged. The controlled element must be
prepainted after the focused one. `crates/claudius-app/tests/a11y_tree.rs`
checks the palette, and `window/a11y.rs`'s unit tests check the gate.

GF459 lets an SVG draw only the images it carries (`svg_renderer.rs`). usvg's
default resolver opens any path an `<image>` or `<feImage>` names, whatever
the file is, and every image the app shows from bytes (the chat's previews and
cards, the lightbox, Files, Assets, attached images) goes through this one
renderer. `embedded_images_only` refuses every address but a `data:` one, and
a `data:` image over 10 MB, over 40 million pixels, or compressed as SVGZ. An
SVG inside the SVG follows the same rule.
`crates/claudius-chat/tests/svg_images.rs` checks it through `Image`, as the
app's pictures are drawn. The question previews keep their stricter options
(`claudius-prompts/src/preview_svg.rs`: no image at all).

GF911 gives the app one decoder for every picture (`picture.rs`), used by
`Image`, `img()`'s loader and the app's own thumbnails. It goes by the
picture's content before its declared type, has a limit on bytes and pixels
(`PictureLimits`), and scales what is larger than a texture down
(`PictureFit`), so a very tall picture shows whole. SVGs are drawn within the
same size and are read uncompressed only. A tile larger than `MAX_TILE_SIDE`
isn't stored in the atlas. `crates/claudius-chat/tests/pictures.rs` checks it.

GF1124 sizes up an SVG before it is drawn (`svg_work.rs`): what its shapes,
layers, patterns and filters take at the size it is drawn at (`SvgLimits`). One
that takes more is drawn at a half, a quarter or an eighth of the size, and one
that still does shows its fallback. Large ones are drawn one at a time.

GF612 counts the scale an SVG is asked for at in its own one, so that one
drawn larger for a zoomed page keeps its size
(`crates/claudius-gpui-theme/tests/pictures.rs`).

GF902 plays GIF and WebP animations (`RenderImage::moving`, `assets.rs`;
`picture.rs`, `elements/img.rs`) on GF836's clock: the finished scene shows the
next frame's texture, without a new draw, for as often as the file says. A
frame's texture is made when it first shows, and all go with the picture. A
picture whose frames take more than half of `PictureLimits::bytes`, or a
sixteenth when it is kept for a small box, shows its first one, as does every picture under reduced motion. An APNG stays still.
`crates/claudius-gpui-theme/tests/pictures.rs` checks it.

GF906 tells a picture that its metadata turns on its side
(`picture_is_turned`), so that its box has the turned size.

GF923 makes a screen reader's press run the control's own click listener
(`elements/div.rs`, `window.rs`). `crates/claudius-select/tests/a11y.rs` and
`crates/claudius-prompts/tests/a11y.rs` check it.

GF836 lets parts of a painted window move without a new draw
(`Window::with_live`, `live.rs`, `scene.rs`, `window.rs`): a pulse or a spin
changes the finished scene's colors or transformations 30 times a second, all
of them on one clock, and the scene is presented again. Nothing moves under
reduced motion or in a window that can't be seen.
`crates/claudius-app/tests/nav_letter.rs` counts the draws.

GF920, GF925, GF926 and GF934 make the accessibility tree hold what a screen
reader walks through (`view.rs`, `window.rs`, `window/a11y.rs`,
`elements/list.rs`). While one is connected, a cached view is drawn with the
window, as its nodes aren't kept (GF920); a list that lays its rows out twice
leaves each node once (GF934); every node in a scroll area offers "scroll into
view", which scrolls each area around it by the least
(`Window::with_a11y_scroller`, GF925); and a list also draws the nearest row
with nodes above and below the shown ones, outside its clip
(`ListState::set_a11y_ghosts` names the rows to step over, GF926).
`crates/claudius-a11y/tests/screen_reader.rs` and
`crates/claudius-chat/tests/screen_reader_rows.rs` check them.

GP33 draws a cached view again when it, or a view drawn inside it, was notified
while the frame is being drawn (`view.rs`, `Window::changed_in_draw` in
`window.rs`), as an uncached one shows such a change in that frame.
`crates/claudius-chat/tests/cached_chat.rs` checks it.

GF614 draws a list's rows next to the shown ones without a screen reader as
well, for a list that asks (`ListState::draw_neighbors`, `elements/list.rs`):
Tab goes on past the rows on screen. `crates/claudius-a11y/tests/list_rows.rs`
checks it.

GF924 gives plain texts nodes (`elements/text.rs`, `elements/div.rs`,
`window.rs`, `window/a11y.rs`): in the part of a window marked with
`Window::with_a11y_texts`, each text drawn is a label a screen reader reads, in
the order drawn, unless the control it is in speaks for it. Tests read
`Window::a11y_unread_texts` for the ones nothing says.
`crates/claudius-prompts/tests/a11y.rs` and
`crates/claudius-app/tests/a11y_tree.rs` check the cards and Settings.

GF935 marks the nodes of an invisible element as hidden
(`Window::with_a11y_hidden`), and lets an element drawn over others be read
where it belongs (`Window::a11y_place`, `Window::with_a11y_place`), as
`with_tab_stop_anchor` orders Tab stops.
`crates/claudius-a11y/tests/screen_reader.rs` and
`crates/claudius-chat/tests/screen_reader_rows.rs` check them.

GF929 keeps the copy of the accessibility tree that only inspectors read
(`window/a11y.rs`) out of the app: tests have it, and a window that asks
(`Window::keep_debug_a11y_tree`).

GF658 stops tests from drawing a hidden window by itself (`App::flush_effects`):
no platform does, so a fault that shows only while the window is hidden went
unseen. GF670 adds `Window::painted_scene`, in tests, which
`claudius_a11y::redraw` compares before and after a forced draw.

GF75 counts a file dragged in from another app as the pointer's input
(`Window::dispatch_event`): after a key it was over no element, and the drop
was lost. `crates/claudius-composer/tests/attach_view.rs` checks it.

Source is crates.io `gpui-pre` 0.3.12 (Zed snapshot `d2a4fb6`, Apache-2.0,
see `LICENSE-APACHE`), archive SHA-256
`29db89613527079737f53752eab27fb65c9a7dd94979256c65a0e590c9fd34d8`.
To refresh, copy the published library's `src/`, `resources/`, `build.rs`,
`README.md`, `LICENSE-APACHE` and normalized `Cargo.toml`, omitting the
manifest's example and test targets. Apply `gpui-pre-0.3.12.patch` with
`patch -p1` inside the copy. The copy also trims two blank doc lines in
`src/_accessibility.rs`. Remove the Cargo override once upstream
passes the same wrap, baseline and tab-stop tests, keeps a removed focus's
place, has a way to order a stop other than by paint, can zoom a
window, lets a test window connect an assistive technology, honours an
active descendant in a controlled list, has an SVG renderer that opens no
file the SVG names and scales pictures larger than a texture.

## `gpui-base-0.10.0/`

GF08 adds `TextViewStyle::with_prose_max_cols`: a cap on paragraphs,
headings, lists and quotes in advances of their own font's `0` (CSS `ch`).
Tables, code blocks and custom blocks keep the full width. GF06 adds
`TextView::code_block_frame`, which hands the host each code block to draw
inside its own header and footer.
`claudius-chat/tests/code_block_view.rs` covers both.

T07b2d3 selects single-line input text on Tab entry and converts each
pasted CRLF, CR or LF to one space. Direct focus preserves the selection.
The app workspace exercises both directions and Cmd-V in
`claudius-a11y/tests/tab.rs`.

GPUI Kit's `gpui-base` 0.10.0 from crates.io (upstream
[longbridge/gpui-kit](https://github.com/longbridge/gpui-kit) commit
`f697c3133d55c64fa8a5b67926147fb3dadd276d`, `crates/base`), Apache-2.0
(`LICENSE-APACHE`), archive SHA-256
`4f4e5aff50636223b268a687ad5788ec54fa77c8e57ca9e53d158f19e0425d95`.
`gpui-kit` and `gpui-component` (both `=0.10.0`) take it through the
`[patch.crates-io]` entry in `rust/app/Cargo.toml`; `cargo tree` shows the
one copy.

GF914 lets a spell check answer later (`input/base/spelling.rs`):
`SpellChecker::check` returns a receiver, one check is out at a time, the marks
follow the edits meanwhile, and an answer for a text that has changed since is
dropped. `crates/claudius-context-menu/tests/field_menu.rs` checks it.

GF922 joins deletes one after another into one change
(`input/base/undo_manager.rs`), so undoing 300 of them is one edit, one event
and one parse. GF929 keeps what a field tells a screen reader
(`input/base/a11y_text.rs`) until its text, selection, scale or line moves: it
was built for every draw. `crates/claudius-files/tests/editor_colors.rs` checks
both.

GF134 follows `dir="auto"`: `layout_direction::is_rtl_text` reads the first
strong character, and a paragraph, heading, tight list or unaligned table cell
that starts right to left sits at the right edge, a list's markers too
(`text/node.rs`). `set_text_align` also works on a text area, where each
wrapped row is placed by its own width. GPUI still wraps a laid-out paragraph
in visual order, so a right-to-left reply over one row shows its rows in the
wrong order, and the caret in right-to-left text is where GPUI puts it.
`claudius-chat/tests/rtl_text.rs` and `claudius-composer/tests/rtl_field.rs`
check it.

GF272 makes `TextSelectionHandle::set_hit_test_runs` public, for a text that
works out what is selected of it by itself (`claudius_gpui_theme::pre_lines`).
`crates/claudius-gpui-theme/tests/pre_lines.rs` checks it.

### Why

U36c2y1: in the Git console's output (GitConsole.tsx:378, `whitespace-pre-wrap
break-words`) a triple click on a soft-wrapped line has to select the whole
hard line, as Chromium selects a paragraph. `claudius-git`'s
`SelectableTabText` gives the window selection one run per visual line, so
each line keeps `TabText`'s Blink breaks (U36c2y), and gpui-base 0.10 makes a
run's triple-click unit its own text: `TextSelectionRun::with_paragraph`
(`TripleClickSelection::Paragraph` / `Row`) is crate-private, and there is no
public way to set a selection range.

The patch (`src/text_selection.rs`, +16 lines) adds one public builder,
`TextSelectionRun::with_triple_click_edges(start, end)`: the caret line boxes
(window coordinates, as `TextSelectionRegistration::with_selection_edges`
takes) a triple click in that run selects between, a new
`TripleClickSelection::Edges` that `unit_carets` returns as they are. The
selection is still the band between the two carets, so it spans every run in
between, and a triple-click drag extends by the unit of the run under the
pointer as before. `SelectableTabText` gives each visual line of a non-empty
hard line the carets at that hard line's start and end;
`crates/claudius-git/tests/tab_text_selection.rs` checks it (a wrapped line
from either visual line, past its end, `break-words`, and triple-click drags
across hard lines).

U36c2y3a: a double click on a word that the console's `break-words` split
across visual lines selects the whole word from either part, as Chromium
does (`rust/scripts/git-console-selection.test.mjs`); the kit's word unit
was the run's own part of it. The patch (`src/text_selection.rs`) adds a
second public builder, `TextSelectionRun::with_soft_wrap_before()`: the run
goes on from the run before it, a soft wrap apart with no character
between. A double click, and a double-click drag's word under the pointer,
then look the word up in the joined text of the runs it can reach
(`joined_unit_carets`, as far as `word_range_at`'s 128 characters) and take
its carets from the runs holding its ends; any other run, and every other
click count, is unchanged. `SelectableTabText` marks each visual line that
continues its hard line; `tab_text_selection.rs` checks it (each part, a
double-click drag onto and from the word, and that a wrap at a space, a
tab or a blank keeps its words apart).

GF269: the native pages' read-only texts (raw views, configurations, rules,
the cards' `<pre>`s) are in the window's selection, in reading order with the
Markdown around them. The patch makes
`TextSelectionRegistration::in_paint_order` public and adds
`SelectableText::in_paint_order()` (`src/selectable_text.rs`, +17 lines): the
text takes its place by where it is painted, as the kit's text views do.
`claudius_gpui_theme::selectable` uses both; its tests check the order.

I45: markdown-rs 1.0.0 (the latest release) panics on some short texts a
reply writes: a list item that opens a code fence or `$$`, then a line of the
other kind of list item (`` 1. ```\n- ``, a numbered step whose diff lines aren't
indented: "mismatched (non-jsx): ListOrdered / ListUnordered"; upstream
wooorm/markdown-rs#299, fix in the open PR #267), and on rarer ones
("Cannot push to non-parent", "mismatched (non-jsx): document / Paragraph").
`TextViewState` parses a small text on the UI thread and a large or streamed
one on its background parser, so such a text took the app down. The patch
(`src/text/format/markdown.rs`, `src/text/state.rs`, about +45 lines, each
part marked `Claudius I45`) catches the panic in `format::markdown::parse`
(a failed parse, the new `PANICKED` error; `reparse_as_prose` keeps such a
literal) and makes `parse_content` show such a text as it is
(`unparsed_document`: one paragraph spanning it, line breaks and spaces
kept, so an append parses on with it and the background parser's document
stays whole), flagged on `ParsedContent::unparsed`, which the new public
`TextViewState::parse_failed` reads. `claudius-chat`'s transcript (and the
Sessions page) put `MarkdownErrorBoundary`'s note under such a block;
`crates/claudius-chat/tests/markdown_panic.rs` checks it (the state on the UI
thread, past 4 KB, and streamed; the transcript; generated texts), and
claudius-prompts' plan overlay puts the note under its preview too (I45b).
Since I45a the app's markdown-rs carries PR #267 (`markdown-1.0.0/` below),
so only the rarer link-definition texts still reach this fallback.
For I45c the background parser reparses the entire message on Markdown
appends containing a possible definition marker (`]:` anywhere in the
combined source). Even a definition in an earlier block can change the
parse result. This preserves selection compatibility while invalidating
all measured block heights. Other appends retain the last-block fast path.

CC 2.1.353: a link such as `http://localhost:3000` ends at its port when
Chinese, Japanese or Korean text follows it (`http://localhost:3000で動いています`:
CJK prose has no spaces, so GFM's autolink literal took the whole sentence
into the URL). The TS app splits such an autolink after remark-gfm
(`lib/shared/cjk-url-boundary.ts`'s `remarkCjkUrlBoundary`, in
`components/chat/Markdown.tsx`, the one Markdown renderer). The patch's new
`src/text/cjk_url_boundary.rs` ports it (`url_end_before_cjk_after_port`,
`split_cjk_port_autolinks`: a link whose one text child is its URL, cut at
the port into the link and a text node, each keeping its part of the source
position) and `format::markdown::parse` runs it on every parsed tree, after
the math flattening, so every markdown `TextView` ends such links as the TS
does; `src/text/mod.rs` exports the two (and `is_cjk_url_stop`; reached
as `gpui_kit::base::text`) for `claudius-chat`'s accessibility parse
(`markdown_a11y::parse`) and the community chat's `linkify_urls`.
`crates/claudius-chat/tests/markdown_panic.rs`'s `cc_2_1_353_*` tests check
the URL's end (the TS unit test's cases) and replay the TS pipeline's trees
(`markdown_structure_golden.json`'s `cjkUrls`), and `markdown_a11y_view.rs`'s
`cc_2_1_353_a_link_ends_at_the_port_cjk_text_follows` clicks the drawn link.
This part can go once gpui-kit lets an app transform the parsed tree (then
`claudius-chat` registers `split_cjk_port_autolinks` itself and keeps the
file); those `cc_2_1_353` tests must still pass.

U21p11c1: inline Markdown plugins can read range highlights over their own
text via `MarkdownNode::range_backgrounds`. The paint pass includes inline
objects while reveal still targets surrounding text (`range_highlight.rs`).
The render copy of each custom node receives the clipped UTF-8 byte ranges
(`node.rs`, `markdown_ext.rs`). The inline file link paints them on its
styled label. Other plugins can continue to ignore them. Covered by
`claudius-chat/tests/inline_code_link_pixels.rs`.

U21p11c2 lets a plugin supply its shaped line and left inset through
`InlineElement::with_selection_line`. Drag selection and copy share the
same glyph midpoints and UTF-8 byte ranges. A partial selection copies
plain text and a full selection keeps the original Markdown behavior.
Other objects, including formulas, retain atomic selection. The inline
file link test in `claudius-chat/tests/cards.rs` drags in both directions.

T07b2d6f: a disabled input leaves the Tab order, as a disabled `<input>`
does. gpui-base built every input's focus handle `tab_stop(true)`, and
gpui-component's `Input` only sets the state's `disabled` flag, so Tab and
Shift-Tab still landed on a disabled field. `InputBaseState::set_disabled`
(and the `disabled` builder) now make the handle no Tab stop while the input
is disabled and give it back its own flag once enabled
(`src/input/base/state.rs`, `sync_tab_stop`). The editor element still
tracks the handle, so a focus it held when it went disabled keeps its place,
and Tab goes on from there as from Chromium's starting point. Tested in
`claudius-a11y/tests/disabled.rs` and with Tab in the four places the TS
disables a field while it sends: the add-todo rows (`claudius-panels`), the
feedback comment (`claudius-app`), the picker's new-folder name
(`claudius-workspaces-ui`) and the sudo password (`claudius-composer`).

U21d1b: the editor's AccessKit node is marked disabled while the input is
(`.a11y_disabled(self.disabled)` on the element `Render for
InputBaseState` draws, inside its `.test_support()` observation), so a
disabled field reads as one to assistive technology and test support
reports `ElementSnapshot::disabled()`. `claudius-ui-driver`'s `Drive::fill`
uses that to tell a disabled field from a covered one
(`claudius-ui-driver/tests/fill.rs`).

U43a2: an input's placeholder colour can follow the web. gpui-base painted
every placeholder in the editor style's `muted_foreground`, which
gpui-component sets from its theme on every draw; Tailwind v4's preflight
paints every `::placeholder` in `color-mix(in oklab, currentcolor 50%,
transparent)`, the input's text colour at half its alpha, unless a
`placeholder:` class overrides it. The new `PlaceholderColor`
(`Muted(alpha)`, gpui-kit's own default at 1, or `Text(alpha)`) is set
app-wide with `set_default_placeholder_color` and per input with the
`placeholder_color` builder or `set_placeholder_color`
(`src/input/base/state.rs`); `TextElement` paints the resolved colour
(`src/input/base/element.rs`), dimmed as before when disabled.
`claudius_gpui_theme::init` makes `Text(0.5)` the default, and the inputs
whose TS class overrides it take `Muted(..)`. Covered by
`claudius-prompts/tests/feedback_fields.rs` (Metal pixels) and
`claudius-gpui-theme/tests/placeholder.rs`.

U21c2t gives a multi-line input a caller padding,
`InputBaseState::padding(Edges)` (`src/input/base/state.rs`,
`src/input/base/element.rs`), for a box drawn as a CSS textarea. The input
pads its text by it in place of the padding its frame sets
(gpui-component's by `Size`, which `set_editor_paddings` now ignores), so
the text scrolls through the padding to the input's edges, where the input
clips it; the rows in the padding are laid out (`calculate_visible_range`
widens its window by it); the scrollbar runs down the right edge; and the
wrap width is the input less its padding, with no `RIGHT_MARGIN` (the
padding gives the caret its room). Inputs without one keep every number.
The plan editor and the feedback boxes use it, with gpui-pre's fractional
line height (U21p11i) on the editor's 19.5 px rows;
`claudius-prompts/tests/textarea_edges.rs` checks rows, wrap, scroll range
and Metal pixels against headless Chromium.

U22g1: an input can report its IME preedit as it is composed. gpui-base
emitted no `InputEvent::Change` while text was marked, so a subscriber heard
of a composition only at its commit (or at an unmark that changed the text),
where Chromium fires `input` for every `insertCompositionText` and React
runs `onChange` for each: the chat composer's draft, character count, Send
button, draft save and pickers follow the preedit (a lone `/` preedit opens
the commands). The opt-in builder `InputBaseState::report_preedit(true)`
emits `Change`, with an `InputEditsEvent` holding the preedit's own edit, for
every preedit edit that changes the text, a cancel included; the unmark that
ends such a composition emits nothing, as Chromium fires no `input` there.
`change_is_composing()` tells whether the latest `Change` came from a
composition (a preedit edit, its cancel, its commit or its unmark), as an
`input` event's `isComposing` does: Chromium fires a commit's `input` before
`compositionend`. Other inputs keep upstream's behaviour
(`src/input/base/state.rs`). The composer opts in. Covered by
`claudius-gpui-theme/tests/input_preedit.rs` and
`claudius-composer/tests/ime_view.rs`, whose event order was read from
React 19 in headless Chromium driven through CDP's
`Input.imeSetComposition` and `Input.insertText`.

U18c1b: the inputs spellcheck, as Chromium's checker in an Electron
`<input>` or `<textarea>`. gpui-base had no spelling at all. The new
`src/input/base/spelling.rs` (all of it Claudius U18c1b) holds an app-wide
`SpellChecker` (the trait: misspelt ranges of a text, corrections for a
word, learn a word; `set_spell_checker`, `spelling_changed`), each input's
`spellcheck` attribute (on by default; the `spellcheck` builder and
`set_spellcheck`, which drops the marks at once; never in a masked input, a
code editor or one the user can't edit) and its marks: the focused input's
misspelt words, checked when it gains the focus, after an edit once 200 ms
pass without another (the marks meanwhile move with the text, and one the
edit touches or a letter runs into goes), and again when the dictionary
changes; not the word a keystroke is still typing until the caret leaves it
or a second passes (Blink's hot and cold modes); a single-line input drops
them on blur, a textarea keeps them; none touching the IME's marked text.
`TextElement` paints them under the glyphs (`src/input/base/element.rs`)
as Blink's macOS spelling underline (`mac_marks`: 2 px times the scale
thick, 1 px under the baseline at 1x, butt dashes as long as they are thick
up to 3 device pixels, round dots past that, in rgba(255, 59, 48, 191)),
reading each row's ascent from `InlineLine::ascent_descent`
(`src/input/editor/display_map/inline_line.rs`). A right click selects as
Blink's `UpdateSelectionForContextMenuEvent` (a marked word whole; on macOS
the word under the pointer unless the press is on the caret) and the marked
word under the selection (`select_misspelling`,
`src/input/base/state.rs`'s `handle_right_click_menu`), and the input
handles `ReplaceMisspelling` (one undo step) and `AddToDictionary`.
`src/input/mod.rs` declares the module and exports its API. Tested in
`claudius-context-menu/tests/field_menu.rs` with a fake dictionary.

U36c2k2: the inputs soft-wrap a line where Chromium's `<textarea>` does.
gpui-base's wrapper took its break opportunities from `unicode_linebreak`
(UAX #14 alone), which allows a break after a `/` before a letter, so the
chat composer and every multi-line field wrapped a path or a URL after any
`/` ("Please read src/" | "view.rs") where Chromium moves it to the next
line whole ("Please read " | "src/view.rs"). `measured_wrap` now asks the
vendored gpui-pre's `LineWrapper::break_opportunities` (Blink's rule,
U36c2k, which the clamp and the other wrapped text share), still filtered to
whole graphemes; the soft-wrap widths, the oversized-word fallback, the
indent, the row cache and the cursor mapping are as before, and an input
with inline elements already wrapped through `LineWrapper::wrap_line`. Its
test-only oracle, `measured_wrap_boundaries`, takes the same opportunities,
so the differential tests compare the two algorithms over one rule
(`src/input/editor/display_map/text_wrapper.rs`; `unicode-linebreak` stays
in the manifest, unused). `claudius-composer/tests/wrap_view.rs` lays out
`rust/scripts/composer-wrap-golden.mjs`'s headless-Chromium text areas (a
path, a URL, a bash-mode path, a long path, a hyphen and a space) in the
composer at Chromium's widths. This part can go once gpui-kit's input breaks
lines as Blink does; that test must still pass.

GP34: a key in a long line costs what is near it, not the whole line.
`measured_wrap` measures from one row before the edit until a break falls
where the line already broke, and keeps the rows around
(`src/input/editor/display_map/text_wrapper.rs`, `Edited`); a line with inline
elements, or whose indent changed, is wrapped whole as before. `layout_lines`
(`src/input/base/element.rs`) shapes the rows in view, a few around them, and
a page around each caret; the others only hold their text's place (`InputLine::unshaped`). Tested in
`claudius-composer/tests/long_line.rs`, which counts the lines CoreText lays
out and compares random edits with a full wrap. It can go once gpui-kit does
the same; that test must still pass.

U22a, U22f3: a markdown `TextView`'s laid-out text for an accessibility
tree. gpui-base kept no layout an app could read, so the transcript's
accessibility nodes had only their text block's bounds and no text runs for
word and character navigation. The new `src/text/a11y_geometry.rs` (all of
it Claudius U22a / U22f3) adds `collect_text_geometry`: it runs a prepaint
and returns, for each `TextView` prepainted in it, each top-level block's
bounds and the text its `Inline`s laid out, with the rows. Outside a
collection nothing is recorded. `BlockGeometry::text_runs` makes AccessKit
`TextRun` nodes for a byte range of a block's text, one per drawn row and
at most 255 characters each (grapheme clusters as characters, each one's
position and width, a word starting after whitespace as in
`src/input/base/a11y_text.rs`, the row's bounds). Hooks: `TextView`'s
prepaint opens a view scope (`src/text/text_view.rs`); `render_root` wraps
each top-level block, only while an assistive technology is connected, in a
layout-transparent element that records its bounds
(`src/text/document.rs`); `Inline`'s prepaint reports its laid-out text
(`src/text/inline.rs`, whose `GlyphBox` and `glyph_boxes` are `pub(super)`
for it); `src/text/mod.rs` declares the module and exports its API.
`src/text/state.rs` is untouched. `claudius-a11y`'s `BlockA11y` gives each
markdown node its own runs and bounds; tested in
`crates/claudius-chat/tests/markdown_a11y_runs.rs` and the module's unit
tests.

U22h3: an input names the list it drives. `InputAccessibility::with_controls`
(`src/input/base/state.rs`) puts gpui-pre's `.aria_controls` on the
editor's node, so the command palette's search field keeps the focus while
the results' highlighted row is its active descendant.

GF132: a masked input keeps its text from the system. `text_for_range`
(`src/input/base/state.rs`), which macOS's text services call, gives a mask
for each UTF-16 unit, and the new `src/input/base/secure_entry.rs` (all of it
Claudius GF132) tells the app when a secret starts and stops being typed
(`set_secure_entry`), for macOS's secure keyboard entry: held by the focused
masked input of the active window, and let go with the focus, the mask, the
window's activation or the input. Tested in
`claudius-composer/tests/masked_fields.rs`.

GF754: when the app sets a field's text in the middle of an input method's
composition, `set_value` tells the app (`set_end_composition`, the new
`src/input/base/end_composition.rs`, all of it Claudius GF754), which has macOS
drop its marked text. Tested in `claudius-composer/tests/ime_view.rs`.

GF616: a code block's long lines scroll sideways, as the web's `<pre>` does.
`CodeBlock::render` (`src/text/node.rs`) lays its text out unwrapped in the
tables' `horizontal_scroll_area` when its style's `overflow.x` is `Scroll`;
any other style wraps as before. `reveal_sideways` scrolls these areas to what a
`reveal_range` asks for inside them. Tested in
`claudius-chat/tests/code_block_view.rs` and `find_boxes.rs`.

### Files

- `gpui-base-0.10.0/`: the published crate's `src/`, `README.md`,
  `LICENSE-APACHE` and normalized `Cargo.toml`, with the manifest's test and
  bench targets omitted (their files aren't copied; dev-dependencies of a
  `[patch]` path crate are not resolved), and the patch applied. Upstream
  formatting (`rustfmt --edition 2024` clean); `cargo fmt --all` does not walk
  it.
- `gpui-base-0.10.0.patch`: the patch, pristine to vendored
  (`patch -p1 -d gpui-base-0.10.0 < gpui-base-0.10.0.patch` on a fresh copy of
  the published crate).

### Updating or dropping it

Drop the `[patch.crates-io]` entry and this directory once gpui-kit exposes a
public way to set a run's triple-click unit (this builder, a public
`with_paragraph` that can span runs, or a public selection range) and to
join a word across soft-wrapped runs (`with_soft_wrap_before`), and
`SelectableTabText` uses them; `tab_text_selection.rs` must still pass. The
I45 part can go once the markdown-rs the app resolves no longer panics on
`markdown_panic.rs`'s texts (its first test then fails) or gpui-kit catches
parser panics itself. The input parts (T07b2d6f, U21d1b, U43a2) can go once
gpui-kit takes a disabled input out of the Tab order, marks its editor's
node disabled and lets an input set its placeholder colour; the tests named
above must still pass. The spelling part (U18c1b) can go once gpui-kit's
inputs spellcheck through a service the app can supply, with Blink's
underline and context-click selection; `field_menu.rs` must still pass. The
accessibility parts (U22a, U22f3, U22h3) can go once gpui-kit exposes a
`TextView`'s per-block bounds and laid-out rows and lets an input set
`aria-controls`; `markdown_a11y_runs.rs` and `a11y_tree.rs` must still pass. On a
gpui-kit bump without it, copy the new published crate here as above, apply
the patch (fix the hunks by hand if they don't apply), regenerate the `.patch`
with `diff -u` against the pristine crate, and rename both and the `[patch]`
path to the new version.

## `gpui-component-0.10.0/`

GF08 and GF06 pass gpui-base's `prose_max_cols` and `code_block_frame`
through `TextViewStyle` and `TextView`.

GPUI Kit's `gpui-component` 0.10.0 from crates.io (upstream
[longbridge/gpui-kit](https://github.com/longbridge/gpui-kit) commit
`f697c3133d55c64fa8a5b67926147fb3dadd276d`, `crates/component`), Apache-2.0
(`LICENSE-APACHE`), archive SHA-256
`607c90f6985ac2b96e54102338994eaea143aff521375c6f9e7fc7ecb3ba3646`.
`gpui-kit` (`=0.10.0`) takes it through the `[patch.crates-io]` entry in
`rust/app/Cargo.toml`; `cargo tree -i gpui-component` shows the one copy.

GF867 runs a native menu outside the main queue (`native_menu/macos.rs`), so
the windows go on while it is open; it closes with its window, and a picked item
acts on the field the menu was opened on. It needs `block2` always and
`objc2-core-foundation`. `crates/claudius-context-menu/tests/field_menu.rs` and
the example `menu_run_loop` there check it.

### Why

U05u: every markdown `TextView`'s fenced code block is highlighted by the
syntect backend's `highlight_code` (the app builds gpui-kit with `syntect`,
not `tree-sitter`). gpui-base caches a block's styles on the block, but each
parse of a streaming reply makes a new block, so the whole fence was parsed
again on every delta: in `claudius-chat`'s `frames` bench (`BENCH_FENCE=10`,
a 400-line fence streaming at the end of a 10k-row transcript) syntect was
89% of the main thread's frame samples, and a code delta's frame p95 18-21
ms (39-41% of frames over 8.33 ms).

Syntect parses line by line, and the state a line starts in depends only on
the lines before it. The patch (`src/highlighter/syntect_backend.rs`, each
part marked `Claudius U05u`) keeps, per thread, the last 4 blocks it
highlighted: their code, highlight names and parser states (`ParseState` and
`ScopeStack`, with the highlight count and where the last highlight ended,
which the next line can extend) at line starts, at most 1,024 states a block
(past that every other one is dropped and the spacing doubles). A block is
matched with the kept block of its language that shares the most whole lines
with it and parsed from the last kept state at or before the first line that
differs (for a growing fence, its last line); the same code parses nothing.
The names don't depend on the theme (the resolver turns them into styles on
each call), so the theme isn't part of the key. The parse loop moved into a
`Parse` struct, so the whole-text parse (`capture_names`, the input
highlighter) runs the same code. `highlight_code` is public now, with
`#[doc(hidden)] highlighter::code_block_testing` (the uncached parse, the
lines parsed, what is kept, `clear`) for
`crates/claudius-chat/tests/incremental_highlight.rs`: the styles equal a
fresh parse's at every streamed prefix of real code in 8 languages (random
chunks, CRLF), after random edits with tokens that open or close strings and
comments, with 9 KB lines, with the language and theme changing and six
blocks streaming in turns; an append parses one line, an edit its line and
the ones after; at most 4 blocks and 1,024 states a block. In
`src/text/mod.rs` only the syntect highlighter's doc comment changes. With
it, the same bench: syntect 1.6% of frame samples, a code delta's frame p95
1.67 ms, none over 8.33 ms.

GF921: an editor under 64 KB was parsed whole at each key (1,460 ms of CPU
for one key in a 58 KB Rust file, in a debug build). `EditorParse` goes on
from the last kept state before the edit to the first one after it that comes
out the same (11 ms). `crates/claudius-files/tests/editor_colors.rs` compares
it with a whole parse over random edits, through the
`#[doc(hidden)] highlighter::editor_testing` hooks.

GF726: two themes that color code alike share one highlighter for the chat's
code blocks (`src/text/mod.rs`), which would else all be parsed again on a theme
switch. The app's defaults use it too
(`TextViewDefaults::with_shared_code_block_highlighter` in gpui-base).
`crates/claudius-chat/tests/cached_chat.rs` checks it.

U18c1b, U18c3: every text field's right-click menu is the app's. The
`Input` element popped up gpui-kit's built-in Cut / Copy / Paste / Select
All unless the field set its own `.context_menu(builder)`, so the TS
menu's spelling items and selection extras would have needed a builder at
each of ~50 fields. `set_input_menu` (`src/input/input.rs`, the parts
marked Claudius U18c1b) sets an app-wide `InputMenuBuilder`, called with the
field's state (`AnyInputState`), its menu capabilities and the click's
position; a field's own builder still wins, and `None` from the app's keeps
the built-in menu. `claudius-context-menu` builds the TS template there
(spelling corrections and "Add to Dictionary", Blink's edit flags, the
selection's extras). Tested in `claudius-context-menu/tests/field_menu.rs`
and `view.rs`.

U18a1: the native right-click menu (`src/native_menu/macos.rs`) handed the
click's logical position to `popUpMenuPositioningItem:atLocation:inView:`
as view points. Under gpui-pre's window zoom (`Window::set_zoom_factor`,
vendored) a view point is a logical pixel times the zoom, so the position
is multiplied by it first. The Win32 menu already scales by the window's
scale factor, which includes the zoom, and the in-window fallback is
logical. AppKit's menu can't be popped up headless: this one is checked at
the machine.

U22h3: `Input::aria_controls` (`src/input/input.rs`) passes the author id
of the list a field drives to gpui-base's `InputAccessibility`, so the
command palette's field can name its results (checked in
`crates/claudius-app/tests/a11y_tree.rs`).

GF609: the window frame it draws on Linux (`src/window_border.rs`) took the
window's size from `window_bounds()`, which the window zoom doesn't change,
so in a zoomed window the resize edges were away from the border. It asks
`viewport_size()` now, as the pointer's position is measured;
`window_resize_edge` is public for `crates/claudius-app/tests/zoom.rs`.

### Files

- `gpui-component-0.10.0/`: the published crate's `src/`, `locales/` (read
  by `rust-i18n` at build time), `build.rs`, `README.md`, `LICENSE-APACHE` and
  normalized `Cargo.toml`, with the manifest's test targets omitted (their
  files aren't copied; dev-dependencies of a `[patch]` path crate are not
  resolved), and the patch applied. Upstream formatting (`rustfmt --edition
  2024` clean); `cargo fmt --all` does not walk it.
- `gpui-component-0.10.0.patch`: the patch, pristine to vendored
  (`patch -p1 -d gpui-component-0.10.0 < gpui-component-0.10.0.patch` on a
  fresh copy of the published crate).

### Updating or dropping it

Drop the `[patch.crates-io]` entry and this directory once gpui-kit's
syntect backend resumes a changed block itself (an upstream PR is the user's
call); `incremental_highlight.rs` then needs another way to reach the
uncached parse and the lines parsed. The menu part (U18c1b) can go once
gpui-kit lets an app supply every input's menu; `field_menu.rs` must still
pass. The zoom part (U18a1) goes with gpui-pre's. The U22h3 part can go once
gpui-kit's `Input` sets `aria-controls`; `a11y_tree.rs` must still pass. On a
gpui-kit bump without it, copy the
new published crate here as above, apply the patch (fix the hunks by hand if
they don't apply), regenerate the `.patch` with `diff -u` against the
pristine crate, and rename both and the `[patch]` path to the new version.

## `markdown-1.0.0/`

[markdown-rs](https://github.com/wooorm/markdown-rs)' `markdown` 1.0.0 from
crates.io (upstream commit `1506572f9b406431402928f3a8b3df0b4ae2d8f5`, the
crate's `.cargo_vcs_info.json`), MIT (`license`), archive SHA-256
`a5cab8f2cadc416a82d2e783a1946388b31654d391d1c7d92cc1f03e295b1deb`.
gpui-base (every markdown `TextView`: the transcript, the Sessions page, the
plan overlay) and `claudius-chat` (`markdown_a11y`, the math golden) take it
through the `[patch.crates-io]` entry in `rust/app/Cargo.toml`, still
`=1.0.0` / `1.0.0`; `cargo tree -i markdown` shows the one copy.

### Why

I45a: 1.0.0, the latest release, panics on short texts a reply writes: a
list item that ends in an unclosed code fence or `$$`, then an item with the
other marker (`` 1. ```\n- ``, a numbered step whose diff lines aren't
indented: "mismatched (non-jsx): ListOrdered / ListUnordered", upstream
issue wooorm/markdown-rs#299), and with the same marker it nests the second
item's list in the first item. I45 made such a panic a failed parse, shown as
plain text with `MarkdownErrorBoundary`'s note; the TS's micromark formats
these texts. The patch is upstream's open PR wooorm/markdown-rs#267 (head
`ccc6ed01ea1ca7b21a610cd6b6c92e3135ded15e`), its `src/construct/list_item.rs`
hunk as is (its `tests/list.rs` isn't in the published crate) under one
`Claudius I45a` comment line: the list item resolver finds an item's exit by
balancing the item's own events instead of `skip::opt`, which also skipped a
next item starting right at that exit (unclosed code keeps the line ending
inside it, so the two touch).

With it the five realistic texts of
`crates/claudius-chat/tests/markdown_panic.rs` parse into micromark's tree
and format. Over 100,000 of that test's generated texts, none panic (1.0.0:
804), 1,625 more trees are micromark's (857 that 1.0.0 nested in the item
before, 768 it panicked on), and none that were micromark's change.
`markdown_panic.rs`'s `native_trees_are_the_ts_pipeline_s` compares the
trees with the TS pipeline's (`tests/fixtures/markdown_structure_golden.json`,
recorded by `rust/scripts/markdown-structure-golden.mjs`: the five texts and
2,000 generated ones), markdown-rs's other differences pinned. Fuzzing's
link-definition texts (`[a]: b\n- \na\n=`: "Cannot push to non-parent",
"mismatched (non-jsx): document / Paragraph"; about 5 in 1M generated texts)
still panic, so I45's fallback stays.

U22f2e: `src/construct/gfm_table.rs` `head_delimiter_start` refused a lazy
or container-opening line after a head row (`lazy || pierce`) resetting the
cell count but not `seen`, unlike the file's other refusals; a head row
ending in `|` left it set, and the next head row starting with `|` counted
a cell more and was no table (`> x |\n\n| a |\n|-` was a quote and a
paragraph; micromark makes a table). The patch resets `seen` (and `size_b`)
there, under a `Claudius U22f2e` comment. Upstream issue
wooorm/markdown-rs#298 describes it (and the same leak ending an HTML
`<script>` block at a blank line, `html_flow.rs` reading `seen`; raw HTML
is off in the transcript); its reporter closed it on 2026-12-15 without a
fix, and `main` (1506572, the 1.0.0 release) is unchanged.
`markdown_panic.rs`'s `tables_after_a_row_ending_in_a_pipe_are_the_ts_pipeline_s`
compares 13 handwritten texts and 2,000 generated ones of table and
container pieces with the TS pipeline (the fixture's `tables`): the
handwritten ones exactly (1.0.0 alone makes none of their tables), the
generated ones but for markdown-rs's pinned differences elsewhere (1.0.0
alone: 5 more, tables read as paragraphs); and
`tables_after_a_row_ending_in_a_pipe_draw_and_read_as_tables` checks the
transcript draws and reads them as tables. With it `claudius-chat`'s
accessibility split no longer parses such a text whole (U22f2b's
`Path::stale` is gone).

### Files

- `markdown-1.0.0/`: the published crate's `src/`, `README.md`, `license` and
  normalized `Cargo.toml` (as published: the crate ships no test or bench
  targets, and dev-dependencies of a `[patch]` path crate are not resolved),
  with the patch applied. Upstream formatting (edition 2018); it isn't a
  workspace member, so `cargo fmt --all` and the gate's clippy don't walk it,
  and it builds without warnings.
- `markdown-1.0.0.patch`: the patch, pristine to vendored
  (`patch -p1 -d markdown-1.0.0 < markdown-1.0.0.patch` on a fresh copy of the
  published crate): `src/construct/gfm_table.rs` (U22f2e) and
  `src/construct/list_item.rs` (I45a).

### Updating or dropping it

Drop the `[patch.crates-io]` entry and this directory once a markdown-rs
release has PR #267 (or another fix for #299) and resets `seen` (#298;
`tables_after_a_row_ending_in_a_pipe_are_the_ts_pipeline_s` fails without
it, and so does `markdown_a11y.rs`'s split): pin `crates/claudius-chat`'s
`markdown` to it (gpui-base asks for `1.0.0`, a caret requirement; check
`cargo tree -i markdown` shows one copy) and run `cargo test -p
claudius-chat --test markdown_panic` (the fixture is the TS's and stays;
`TREE_DIFFERENCES` and `SPREAD_DIFFERENCES` shrink if the release fixes more;
`markdown_rs_panics_on_each_text` fails once the definition texts parse, and
I45's fallback can go with gpui-base's part).

## `syntect-5.3.0/`

[syntect](https://github.com/trishume/syntect) 5.3.0 from crates.io (upstream
commit `e4670846ecf16d8832db6c43d531bec466214e27`), MIT (`LICENSE.txt`),
archive SHA-256
`656b45c05d95a5704399aeef6bd0ddec7b2b3531b7c9e900abbf7c4d2190c925`.
gpui-component (code blocks, the Files and Git editors) and two-face take it
through the `[patch.crates-io]` entry in `rust/app/Cargo.toml`;
`cargo tree -i syntect` shows the one copy.

### Why

GF921: a limit on the steps at one place in the code coloring
(`src/parsing/parser.rs`, `Claudius GF921`): from a state a match that takes no
text was already taken from, the parser moves on by a character. It is
upstream's merged [#706](https://github.com/trishume/syntect/pull/706), which
has it for `set` only, for each such match (their open #656).
`crates/claudius-files/tests/editor_colors.rs`'s
`random_edits_color_as_a_whole_parse` needs it.

### Files

- `syntect-5.3.0/`: the published crate's `src/`, `LICENSE.txt`, `Readme.md`
  and `Cargo.toml` without its example, test and bench targets, with the patch
  applied. The default syntaxes and themes (`assets/`) aren't here: the app's
  are two-face's, and gpui-component's `Cargo.toml` no longer asks for
  `default-syntaxes`. Upstream formatting; not a workspace member.
- `syntect-5.3.0.patch`: the patch, pristine to vendored
  (`patch -p1 -d syntect-5.3.0 < syntect-5.3.0.patch` on a copy of those files).

Drop it, with the `[patch.crates-io]` entry, once a release has #706 and the
test passes with it.

## `gpui-pre-scheduler-0.3.12/`

gpui's scheduler, `gpui-pre-scheduler` 0.3.12 from crates.io (Apache-2.0,
`LICENSE-APACHE`), swapped in with `[patch.crates-io]` like `gpui-pre`.

### Why

GF1126: the tests' scheduler (`src/test_scheduler.rs`, `block_until`) took the
random generator and then the state, and every other place takes the state
first, so a test whose background threads schedule work during a blocking wait
could stop for good. It now reads the state before it takes the generator. The
app itself doesn't use this scheduler.
`crates/claudius-gpui-theme/tests/scheduler.rs` checks it.

### Files

- `gpui-pre-scheduler-0.3.12/`: the published crate with the patch applied;
  only `src/`, `Cargo.toml` and the license are kept.
- `gpui-pre-scheduler-0.3.12.patch`: the change against the published crate.

### Updating or dropping it

It goes with `gpui-pre`: when that moves to another version, drop this one if
the release takes the locks in one order, else apply the patch to it.
