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
  stack, and a type is taken only when strictly taller; where RaTeX builds
  no stack (arrows, moustaches) it keeps its own pick, the first glyph
  tall enough or else the largest, as before. `make_vert_delim_box`'s
  centred stack sits on `axisHeight * sizeMultiplier`. Script-size
  delimiters were 0.16 em short (`x_{\left( \sum_i a_i \right)}`). Unit
  tests in `custom_sized_delimiter_tests`. U05p.
- `engine.rs` `layout_xarrow` (KaTeX `xArrow`): the upper label's baseline
  sits 2mu above the arrow, its descender in the gap, lifted by its depth
  only past 0.25 em (or for `\xleftequilibrium`); `\xrightarrow{f}` sat
  0.136 em high. U05q.
- `tests/layout_vs_katex.rs`: the 13 expectations these rules change, set to
  KaTeX's `.strut` box (KaTeX 0.16.47 and 0.19.0 agree; U05p and U05q
  change none of upstream's). The crate's own tests pass, 170 with the
  patch's ten (run them from a copy outside `rust/app`, with an empty
  `[workspace]` table appended to its `Cargo.toml`: inside, cargo takes it
  for a stray member of the app workspace). The app gate doesn't build them.
  The patched files are `rustfmt`-clean (edition 2021), as upstream's are.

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
