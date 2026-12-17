//! Flow batch 4, the Settings page (U21i): Playwright specs as native flow
//! tests on the headless driver (`claudius-ui-driver`) over the engine in
//! this process (a temporary HOME and config dir, the fake CLI, the updater
//! off): the page's reads and saves go through the engine's settings routes
//! to the temp HOME's user `settings.json`, never the real one. Each test
//! runs in a process of its own (`world_extra::own_process`), with the
//! spec's steps and assertions in its order and its lines cited. The
//! conventions are `flow_permissions.rs`'s (U21g), whose `/settings` helpers
//! are copied here (that file is another task's at the moment).
//!
//! Three tests are one spec each, named after it. The fourth,
//! `settings_catalog_keys`, is table-driven: one case per settings-catalog
//! spec (thirteen specs, seventeen keys), each with its spec's steps. Three
//! of them are switches (U21k): hand-written rows of the Chat and Plugins
//! cards (`flag-<key>`), on unless the file says `false`.
//!
//! What differs from the specs everywhere:
//! - A text field applies on Enter natively (catalog_view.rs's module
//!   docs); the React field applies on every change. `fill` is the text
//!   typed and Enter pressed.
//! - GPUI has no text query. A `<select>`'s value and options are read from
//!   the select's AccessKit nodes (`claudius_a11y::probe`: the trigger's
//!   value, each option's name). A text field's value is read from the
//!   page's draft; copy is compared on the function or table the view draws
//!   it from, with the element checked as drawn by its selector. A
//!   switch's state is its AccessKit node's (the row `flag-<key>`, a
//!   Switch), checked against the drawn `flag-<key>-on` / `-off` (U21k1).
//! - A reload is the window closed and a new one on the same store.
//!
//! macOS (the CoreText text system).

#![cfg(target_os = "macos")]

#[path = "support/canned.rs"]
mod canned;
#[path = "support/flow.rs"]
mod flow;
#[path = "../../../../crates/claudius-agent/tests/support/test_bins.rs"]
mod test_bins;
#[path = "support/world.rs"]
mod world;
#[path = "support/world_extra.rs"]
mod world_extra;

use std::sync::Arc;

use claudius_a11y::probe;
use claudius_app::data::ShellData;
use claudius_app::route::Route;
use claudius_app::settings::SettingsScreen;
use claudius_app::shell::Shell;
use claudius_settings::auto_compact::{self, Warning};
use claudius_settings::catalog::{self, CatalogType, SDK_SETTINGS_CATALOG, SettingMeta};
use claudius_settings::{Scope as SettingsScope, SettingsData, TransportSettingsData};
use claudius_transport::{CookieJar, Request};
use claudius_ui_driver::{Drive as _, app};
use flow::{LIMIT, VIEWPORT, close, page};
use gpui::{
    Entity, Modifiers, ScrollDelta, ScrollEvent, ScrollSource, TestAppContext, TouchPhase,
    VisualTestContext, point, px, size,
};
use serde_json::{Value, json};
use world::World;
use world_extra::{own_process, world_env};

// ---- the engine and the settings page (flow_permissions.rs's) -----------------

/// A request on the engine, as `page.request` sends it from workspace
/// `ws`'s page.
fn api(w: &World, ws: &str, req: Request) -> (u16, Value) {
    let t = w.data.page(ws);
    let res = w
        .backend
        .handle()
        .block_on(async move { t.fetch(req).await })
        .unwrap();
    (
        res.status,
        serde_json::from_slice(&res.body).unwrap_or(Value::Null),
    )
}

/// `readUserSettings(page)`: `GET /api/settings?scope=user`'s `settings`.
fn user_settings(w: &World) -> Value {
    let ws = w.workspaces[0].id.clone();
    let (status, body) = api(w, &ws, Request::get("/api/settings?scope=user"));
    assert_eq!(status, 200, "{body}");
    body["settings"].clone()
}

/// The user settings file, as it is on disk (`{}` before the first save).
fn user_settings_file() -> Value {
    let path = claudius_core::settings::path_for(claudius_core::settings::Scope::User, "");
    match std::fs::read_to_string(path) {
        Ok(text) => serde_json::from_str(&text).unwrap(),
        Err(_) => json!({}),
    }
}

/// The specs' `clear…(page)` (their `beforeEach`): the user settings
/// without `keys`, written with `PUT /api/settings/full`.
fn clear_keys(w: &World, keys: &[&str]) {
    let mut rest = user_settings(w);
    for key in keys {
        rest.as_object_mut()
            .expect("the settings object")
            .shift_remove(*key);
    }
    let ws = w.workspaces[0].id.clone();
    let body = json!({"scope": "user", "settings": rest}).to_string();
    let (status, v) = api(w, &ws, Request::new("PUT", "/api/settings/full").json(body));
    assert_eq!(status, 200, "{v}");
    let now = user_settings(w);
    for key in keys {
        assert_eq!(now.get(*key), None, "{key} cleared");
    }
}

/// Playwright scrolls an element into view before it acts on it: wheels the
/// page until `selector`'s middle is inside the viewport; where the wheel
/// doesn't move the page, the window grows to hold the element instead
/// (flow_permissions.rs's, which may also shrink the window; this one
/// never does).
fn reveal(cx: &mut VisualTestContext, selector: &str) {
    let height = |cx: &mut VisualTestContext| {
        f32::from(cx.update(|window, _| window.viewport_size().height))
    };
    let mut last = f32::NAN;
    for _ in 0..20 {
        let y = f32::from(cx.bounds(selector).center().y);
        let (lo, hi) = (90., height(cx) - 50.);
        if y >= lo && y <= hi {
            return;
        }
        if y == last {
            // Never smaller: an element above the fold line stays put.
            let tall = height(cx).max(y + 400.);
            cx.simulate_resize(size(px(VIEWPORT.0), px(tall)));
            cx.settle();
            return;
        }
        last = y;
        cx.simulate_event(ScrollEvent {
            position: point(px(VIEWPORT.0 / 2.), px(VIEWPORT.1 / 2.)),
            delta: ScrollDelta::Pixels(point(px(0.), px(VIEWPORT.1 / 2. - y))),
            modifiers: Modifiers::default(),
            touch_phase: TouchPhase::Moved,
            source: ScrollSource::Pointer,
        });
        cx.settle();
    }
    panic!("{selector} never scrolled into view");
}

/// A click on `selector`, scrolled into view first.
fn click_at(cx: &mut VisualTestContext, selector: &str) {
    reveal(cx, selector);
    cx.click(selector);
}

/// The text typed over the field drawn as `selector` (not applied yet).
fn type_over(cx: &mut VisualTestContext, selector: &str, text: &str) {
    click_at(cx, selector);
    cx.press("cmd-a backspace");
    if !text.is_empty() {
        cx.simulate_input(text);
    }
    cx.settle();
}

/// `locator.fill(text)` on a settings text field: typed over, then Enter,
/// which is when the native field applies (see the module docs).
fn fill_field(cx: &mut VisualTestContext, selector: &str, text: &str) {
    type_over(cx, selector, text);
    cx.press("enter");
}

/// `page.goto("/settings")`: a page over the store file `store` (the same
/// name again is a reload) with the Settings page over the engine, as
/// main.rs wires it.
fn settings_page<'a>(
    app: &'a mut TestAppContext,
    w: &World,
    store: &str,
) -> (
    Entity<Shell>,
    &'a mut VisualTestContext,
    Entity<SettingsScreen>,
) {
    let data: Arc<dyn ShellData> = w.data.clone();
    let (shell, cx) = page(app, w, data, store);
    let data: Arc<dyn SettingsData> = Arc::new(TransportSettingsData::new(
        w.backend.transport(Arc::new(CookieJar::new())),
        w.backend.handle(),
    ));
    let launch = w.root.path().display().to_string();
    shell.update(cx, |s, cx| s.set_settings_data(data, launch, cx));
    cx.wait_until_real("the workspace", LIMIT, |cx| {
        cx.read(|cx| shell.read(cx).state().active_workspace().is_some())
    });
    shell.update(cx, |s, cx| s.navigate(Route::Settings, cx));
    let screen = cx.read(|cx| shell.read(cx).settings_screen().cloned().unwrap());
    // The page's default scope is the user's file; it has read it.
    cx.wait_until_real("the user settings", LIMIT, |cx| {
        cx.read(|cx| {
            let s = screen.read(cx);
            s.active_scope() == SettingsScope::User && s.saved(SettingsScope::User).is_some()
        })
    });
    (shell, cx, screen)
}

/// `getByLabel("Search settings").fill(text)`, then
/// `expect(getByTestId("catalog-field-<key>")).toBeVisible()`.
fn search_for(screen: &Entity<SettingsScreen>, cx: &mut VisualTestContext, text: &str, key: &str) {
    click_at(cx, "settings-search");
    cx.press("cmd-a backspace");
    cx.simulate_input(text);
    cx.settle();
    assert_eq!(cx.read(|cx| screen.read(cx).query().to_owned()), text);
    let field = format!("catalog-field-{key}");
    cx.wait_until_real("the catalog field", LIMIT, |cx| cx.drawn(&field));
}

/// The user scope's draft on the Settings page (what its controls show):
/// the edited copy, or the file as read.
fn user_draft(screen: &Entity<SettingsScreen>, cx: &mut VisualTestContext) -> Value {
    cx.read(|cx| {
        let s = screen.read(cx);
        s.draft(SettingsScope::User)
            .or(s.saved(SettingsScope::User))
            .cloned()
            .unwrap_or(Value::Null)
    })
}

/// `getByRole("button", {name: /^Save$/}).click()`, enabled first.
fn save_settings(screen: &Entity<SettingsScreen>, cx: &mut VisualTestContext) {
    assert!(cx.read(|cx| screen.read(cx).can_save()), "Save is enabled");
    click_at(cx, "save-draft");
}

/// `expect.poll(() => readUserSettings(page)).toMatchObject({key: want})`
/// for each pair (`None`: the key is absent), through the API, then the
/// same in the file on disk and in the page's own reading of it.
fn wait_saved(
    screen: &Entity<SettingsScreen>,
    cx: &mut VisualTestContext,
    w: &World,
    want: &[(&str, Option<Value>)],
) {
    let matches = |v: &Value| want.iter().all(|(k, x)| v.get(*k) == x.as_ref());
    cx.wait_until_real("the saved settings", LIMIT, |_| matches(&user_settings(w)));
    let file = user_settings_file();
    assert!(matches(&file), "{file} on disk, wanted {want:?}");
    cx.wait_until_real("the page's reading of the file", LIMIT, |cx| {
        cx.read(|cx| {
            let s = screen.read(cx);
            !s.is_dirty(SettingsScope::User) && s.saved(SettingsScope::User).is_some_and(matches)
        })
    });
}

// ---- a catalog `<select>` ------------------------------------------------------

/// A catalog select's shown text (`<select>`'s selected option): the
/// trigger's AccessKit value.
fn select_shows(cx: &mut VisualTestContext, id: &str) -> Option<String> {
    cx.settle();
    cx.update(|window, _| probe::find(window, id))
        .and_then(|n| n.value().map(str::to_owned))
}

/// `locator("select option")`'s texts: the select opened, its options'
/// names in order (`<id>-0`, `<id>-1`, …), then closed again.
fn select_options(cx: &mut VisualTestContext, id: &str) -> Vec<String> {
    click_at(cx, id);
    let first = format!("{id}-0");
    cx.wait_until_real("the select's options", LIMIT, |cx| cx.drawn(&first));
    let mut out = Vec::new();
    for i in 0.. {
        let option = format!("{id}-{i}");
        if cx.hidden(&option) {
            break;
        }
        let name = cx
            .update(|window, _| probe::find(window, &option))
            .and_then(|n| n.name().map(str::to_owned))
            .unwrap_or_else(|| panic!("{option} has no name"));
        out.push(name);
    }
    cx.press("escape");
    cx.wait_until_real("the select to close on Escape", LIMIT, |cx| {
        cx.hidden(&first)
    });
    out
}

/// `locator("select").selectOption(..)`: the option named `label`.
fn select_option(cx: &mut VisualTestContext, id: &str, label: &str) {
    click_at(cx, id);
    let first = format!("{id}-0");
    cx.wait_until_real("the select's options", LIMIT, |cx| cx.drawn(&first));
    let mut i = 0;
    loop {
        let option = format!("{id}-{i}");
        assert!(cx.drawn(&option), "{id} has no option {label:?}");
        let name = cx
            .update(|window, _| probe::find(window, &option))
            .and_then(|n| n.name().map(str::to_owned));
        if name.as_deref() == Some(label) {
            // The list may reach below the window: grown to hold the option.
            click_at(cx, &option);
            break;
        }
        i += 1;
    }
    cx.wait_until_real("the select to close on a pick", LIMIT, |cx| {
        cx.hidden(&first)
    });
    assert_eq!(select_shows(cx, id).as_deref(), Some(label));
}

// ---- cc-parity-2.1.245-model-picker-setting -------------------------------------

#[test]
fn cc_parity_2_1_245_model_picker_setting() {
    own_process(
        "cc_parity_2_1_245_model_picker_setting",
        model_picker_setting_flow,
    );
}

/// `field.getByTestId("model-picker-entry-id")`'s count: the entry rows'
/// id inputs drawn (`catalog-input-mp:id:<i>` natively).
fn picker_entries(cx: &mut VisualTestContext) -> usize {
    (0..)
        .take_while(|i| cx.drawn(&format!("catalog-input-mp:id:{i}")))
        .count()
}

fn model_picker_setting_flow() {
    // `activateClaudiusWorkspace` (:46): the world's workspace.
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let ws = w.workspaces[0].id.clone();
    let mut app = app();
    probe::enable();

    // ── "curated entries round-trip through settings and reach /api/models"
    // (:56-115)
    // `clearModelPicker` (:47).
    clear_keys(&w, &["modelPicker"]);
    // :57-58
    let (_shell, cx, screen) = settings_page(&mut app, &w, "store-1.json");
    search_for(&screen, cx, "modelPicker", "modelPicker");
    // :60-63: starts unset, "default" (no curation applied).
    assert_eq!(user_draft(&screen, cx).get("modelPicker"), None);
    assert_eq!(picker_entries(cx), 0);
    // :65-67
    click_at(cx, "model-picker-add-entry");
    fill_field(
        cx,
        "catalog-input-mp:id:0",
        "bedrock:anthropic.claude-opus-4-8",
    );
    fill_field(cx, "catalog-input-mp:label:0", "Org Opus (Bedrock)");
    // :69-73
    click_at(cx, "model-picker-add-entry");
    fill_field(cx, "catalog-input-mp:id:1", "vertex:claude-haiku-4-5");
    fill_field(cx, "catalog-input-mp:label:1", "House Haiku (Vertex)");
    // :75
    save_settings(&screen, cx);
    // :77-89: `mode` was never touched, so it stays absent.
    let entries = json!({
        "entries": [
            {"id": "bedrock:anthropic.claude-opus-4-8", "label": "Org Opus (Bedrock)"},
            {"id": "vertex:claude-haiku-4-5", "label": "House Haiku (Vertex)"},
        ],
    });
    wait_saved(&screen, cx, &w, &[("modelPicker", Some(entries.clone()))]);
    // :94-102: the setting reaches the model list, not just the store.
    let (status, models) = api(&w, &ws, Request::get("/api/models"));
    assert_eq!(status, 200, "{models}");
    let listed = models["models"].as_array().expect("models");
    assert!(
        listed.iter().any(|m| {
            m["value"] == json!("bedrock:anthropic.claude-opus-4-8")
                && m["displayName"] == json!("Org Opus (Bedrock)")
        }),
        "{models}"
    );
    // :107-109: the filter again; the two curated rows show.
    search_for(&screen, cx, "modelPicker", "modelPicker");
    assert_eq!(picker_entries(cx), 2);
    close(cx);
    // A reload: the new page reads the same two entries from the file.
    let (_shell, cx, screen) = settings_page(&mut app, &w, "store-1.json");
    search_for(&screen, cx, "modelPicker", "modelPicker");
    assert_eq!(user_draft(&screen, cx)["modelPicker"], entries);
    assert_eq!(picker_entries(cx), 2);
    close(cx);

    // ── "replace mode is persisted distinctly from append" (:117-131)
    // `clearModelPicker` (:47, and the first test's `afterEach`).
    clear_keys(&w, &["modelPicker"]);
    // :118-121
    let (_shell, cx, screen) = settings_page(&mut app, &w, "store-2.json");
    search_for(&screen, cx, "modelPicker", "modelPicker");
    // :123: `selectOption("replace")` is the option "Replace built-in
    // lineup" (page.tsx:1907).
    assert_eq!(
        select_options(cx, "model-picker-mode"),
        ["Append after built-in lineup", "Replace built-in lineup"]
    );
    select_option(cx, "model-picker-mode", "Replace built-in lineup");
    // :124-126
    click_at(cx, "model-picker-add-entry");
    fill_field(cx, "catalog-input-mp:id:0", "claude-opus-4-8");
    save_settings(&screen, cx);
    // :128-130
    wait_saved(
        &screen,
        cx,
        &w,
        &[(
            "modelPicker",
            Some(json!({"mode": "replace", "entries": [{"id": "claude-opus-4-8"}]})),
        )],
    );
    close(cx);
    // `afterEach` (:51-53).
    clear_keys(&w, &["modelPicker"]);
    w.shutdown();
}

// ---- cc-parity-2.1.271-model-pricing-multiplier ----------------------------------

#[test]
fn cc_parity_2_1_271_model_pricing_multiplier() {
    own_process(
        "cc_parity_2_1_271_model_pricing_multiplier",
        model_pricing_multiplier_flow,
    );
}

/// `model-pricing-discount`, the multiplier's input, natively.
const MULTIPLIER: &str = "catalog-input-pr:discount";

/// The multiplier in the page's draft (`expect(multiplier).toHaveValue(..)`:
/// the input's text is not readable, the draft it writes is).
fn multiplier(screen: &Entity<SettingsScreen>, cx: &mut VisualTestContext) -> Value {
    user_draft(screen, cx)["modelPricing"]["discountMultiplier"].clone()
}

/// `model-pricing-discount-warning`'s text, while it is drawn: what the
/// view draws for the draft's multiplier.
fn multiplier_warning(
    screen: &Entity<SettingsScreen>,
    cx: &mut VisualTestContext,
) -> Option<String> {
    if !cx.drawn("model-pricing-discount-warning") {
        return None;
    }
    let m = multiplier(screen, cx);
    Some(catalog::pricing_multiplier_warning(Some(&m)).expect("a warning for the draft's value"))
}

fn model_pricing_multiplier_flow() {
    // `activateClaudiusWorkspace` (:56): the world's workspace.
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // ── "a markup multiplier above 10x round-trips raw and surfaces an
    // 'Effective' warning" (:65-105)
    // `clearModelPricing` (:57).
    clear_keys(&w, &["modelPricing"]);
    // :68-72. :73-74, the field's "Pricing multiplier" and "marked-up
    // internal chargeback rate" copy, are literals of the view
    // (catalog_view.rs `model_pricing_field`) no test can read: not
    // asserted (see the report).
    let (_shell, cx, screen) = settings_page(&mut app, &w, "store-1.json");
    search_for(&screen, cx, "modelPricing", "modelPricing");
    assert!(cx.drawn(MULTIPLIER));
    // :76-80: committed raw, not silently rewritten.
    fill_field(cx, MULTIPLIER, "25");
    assert_eq!(multiplier(&screen, cx), json!(25));
    // :82-84
    let warning = multiplier_warning(&screen, cx).expect("the warning");
    assert!(warning.contains("Effective: 10x"), "{warning}");
    // :86
    save_settings(&screen, cx);
    // :91-93: the raw, above-ceiling value round-trips.
    wait_saved(
        &screen,
        cx,
        &w,
        &[("modelPricing", Some(json!({"discountMultiplier": 25})))],
    );
    // :98-100: the filter again; the field and its warning show.
    search_for(&screen, cx, "modelPricing", "modelPricing");
    assert!(multiplier_warning(&screen, cx).is_some());
    close(cx);
    // A reload: the new page shows the saved multiplier and its warning.
    let (_shell, cx, screen) = settings_page(&mut app, &w, "store-1.json");
    search_for(&screen, cx, "modelPricing", "modelPricing");
    assert_eq!(multiplier(&screen, cx), json!(25));
    let warning = multiplier_warning(&screen, cx).expect("the warning");
    assert!(warning.contains("Effective: 10x"), "{warning}");
    close(cx);

    // ── "an ordinary sub-1 discount still round-trips unchanged, no
    // warning" (:107-124)
    clear_keys(&w, &["modelPricing"]);
    // :108-112
    let (_shell, cx, screen) = settings_page(&mut app, &w, "store-2.json");
    search_for(&screen, cx, "modelPricing", "modelPricing");
    // :114-117
    fill_field(cx, MULTIPLIER, "0.85");
    assert_eq!(multiplier(&screen, cx), json!(0.85));
    assert!(cx.hidden("model-pricing-discount-warning"));
    // :119-123
    save_settings(&screen, cx);
    wait_saved(
        &screen,
        cx,
        &w,
        &[("modelPricing", Some(json!({"discountMultiplier": 0.85})))],
    );
    close(cx);

    // ── "zero or negative surfaces the 'ignored' warning" (:126-140)
    clear_keys(&w, &["modelPricing"]);
    // :127-131
    let (_shell, cx, screen) = settings_page(&mut app, &w, "store-3.json");
    search_for(&screen, cx, "modelPricing", "modelPricing");
    // :133-134
    fill_field(cx, MULTIPLIER, "-2");
    assert_eq!(multiplier(&screen, cx), json!(-2));
    // :136-138
    let warning = multiplier_warning(&screen, cx).expect("the warning");
    assert!(warning.contains("ignored"), "{warning}");
    close(cx);
    // `afterEach` (:60-62).
    clear_keys(&w, &["modelPricing"]);
    w.shutdown();
}

// ---- cc-parity-2.1.304-auto-compact-suffix ---------------------------------------

#[test]
fn cc_parity_2_1_304_auto_compact_suffix() {
    own_process(
        "cc_parity_2_1_304_auto_compact_suffix",
        auto_compact_suffix_flow,
    );
}

/// `MODEL` (cc-parity-2.1.304-auto-compact-suffix.spec.ts:26).
const ACW_MODEL: &str = "claude-e2e-compact-suffix";

/// The field's inputs, natively: `auto-compact-window-top`,
/// `-new-model`, `-new-window`, and the model row's `-model-input`.
const ACW_TOP: &str = "catalog-input-acw:top";
const ACW_NEW_MODEL: &str = "catalog-input-acw:new-model";
const ACW_NEW_WINDOW: &str = "catalog-input-acw:new-window";
const ACW_ROW: &str = "catalog-input-acw:model:claude-e2e-compact-suffix";

/// The model row's window in the page's draft.
fn row_window(screen: &Entity<SettingsScreen>, cx: &mut VisualTestContext) -> Value {
    user_draft(screen, cx)["modelSettings"][ACW_MODEL]["autoCompactWindow"].clone()
}

fn auto_compact_suffix_flow() {
    // `activateClaudiusWorkspace` (:48): the world's workspace.
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();

    // ── "200k / 300k save as token counts; bad values warn instead of
    // vanishing" (:63-143)
    // `beforeEach` (:49-54): no top-level window, so the field starts empty.
    clear_keys(&w, &["autoCompactWindow"]);
    assert_eq!(user_settings(&w).get("modelSettings"), None);
    // :64-69
    let (_shell, cx, screen) = settings_page(&mut app, &w, "store-1.json");
    search_for(&screen, cx, "autoCompactWindow", "autoCompactWindow");
    assert!(
        auto_compact::description().contains("k and M suffixes work"),
        "{}",
        auto_compact::description()
    );
    // :72-73: `200k` is accepted.
    fill_field(cx, ACW_TOP, "200k");
    assert_eq!(user_draft(&screen, cx)["autoCompactWindow"], json!(200_000));
    assert!(cx.hidden("auto-compact-window-top-warning"));
    // :76-79: `300k` on the add row; the add button takes it.
    type_over(cx, ACW_NEW_MODEL, ACW_MODEL);
    type_over(cx, ACW_NEW_WINDOW, "300k");
    assert!(cx.hidden("auto-compact-window-new-warning"));
    click_at(cx, "auto-compact-window-add");
    assert_eq!(row_window(&screen, cx), json!(300_000));
    assert!(cx.drawn(ACW_ROW));
    // :81-87
    save_settings(&screen, cx);
    wait_saved(
        &screen,
        cx,
        &w,
        &[
            ("autoCompactWindow", Some(json!(200_000))),
            (
                "modelSettings",
                Some(json!({ACW_MODEL: {"autoCompactWindow": 300_000}})),
            ),
        ],
    );
    // :90-92: the filter again; the top input holds 200000.
    search_for(&screen, cx, "autoCompactWindow", "autoCompactWindow");
    let top = user_draft(&screen, cx)["autoCompactWindow"].clone();
    assert_eq!(catalog::number_text(Some(&top)), "200000");
    // :96-98: a value that doesn't parse never reaches the draft, so the
    // form isn't dirty and Save stays disabled.
    fill_field(cx, ACW_TOP, "200g");
    assert!(!cx.read(|cx| screen.read(cx).can_save()));
    assert!(!cx.read(|cx| screen.read(cx).is_dirty(SettingsScope::User)));
    assert_eq!(user_settings(&w)["autoCompactWindow"], json!(200_000));
    // :100-101
    search_for(&screen, cx, "autoCompactWindow", "autoCompactWindow");
    // :104-109: the "ignored" warning names the value the form still holds.
    fill_field(cx, ACW_TOP, "200g");
    assert!(cx.drawn("auto-compact-window-top-warning"));
    assert_eq!(
        auto_compact::input_warning("200g", false, false),
        Some(Warning::Ignored)
    );
    let top = user_draft(&screen, cx)["autoCompactWindow"].clone();
    let text = auto_compact::warning_text(Warning::Ignored, Some(&top), false);
    assert!(
        text.contains("ignored — the window stays 200,000"),
        "{text}"
    );
    // :113-121: typed key by key, each prefix that parses is committed (9,
    // then 90) before the bad `x`. Natively a row applies on Enter: `90`
    // and Enter, then the `x`. The warning says the form holds 90, and
    // flags it as out of range.
    assert_eq!(row_window(&screen, cx), json!(300_000));
    type_over(cx, ACW_ROW, "90");
    cx.press("enter");
    assert_eq!(row_window(&screen, cx), json!(90));
    cx.simulate_input("x");
    cx.settle();
    assert!(cx.drawn("auto-compact-window-model-warning"));
    assert_eq!(row_window(&screen, cx), json!(90));
    assert_eq!(
        auto_compact::input_warning("90x", true, true),
        Some(Warning::Ignored)
    );
    let text = auto_compact::warning_text(Warning::Ignored, Some(&json!(90)), true);
    assert!(text.contains("the window stays 90."), "{text}");
    assert!(text.contains("below 100,000"), "{text}");
    // :125-128: a suffixed value below 100k on the row: "out of range".
    fill_field(cx, ACW_ROW, "50k");
    assert_eq!(row_window(&screen, cx), json!(50_000));
    assert!(cx.drawn("auto-compact-window-model-warning"));
    assert_eq!(
        auto_compact::input_warning("50k", true, true),
        Some(Warning::OutOfRange)
    );
    let text = auto_compact::warning_text(Warning::OutOfRange, None, true);
    assert!(text.contains("Below 100,000"), "{text}");
    // :131-134: above 1M is fine on a per-model row: no warning.
    fill_field(cx, ACW_ROW, "2M");
    assert_eq!(row_window(&screen, cx), json!(2_000_000));
    assert!(cx.hidden("auto-compact-window-model-warning"));
    fill_field(cx, ACW_ROW, "50k");
    assert!(cx.drawn("auto-compact-window-model-warning"));
    close(cx);
    // A reload: the new page reads the saved windows from the file (the
    // unsaved row edits are gone).
    let (_shell, cx, screen) = settings_page(&mut app, &w, "store-1.json");
    search_for(&screen, cx, "autoCompactWindow", "autoCompactWindow");
    assert_eq!(user_draft(&screen, cx)["autoCompactWindow"], json!(200_000));
    assert_eq!(row_window(&screen, cx), json!(300_000));
    assert!(cx.drawn(ACW_ROW));
    assert!(cx.hidden("auto-compact-window-model-warning"));
    close(cx);
    // `afterEach` (:57-59): `restore`.
    clear_keys(&w, &["autoCompactWindow", "modelSettings"]);
    w.shutdown();
}

// ---- the settings-catalog specs, one table ----------------------------------------

/// A catalog row's control.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Control {
    /// A `<select>` with these options ("Default" first).
    Select(&'static [&'static str]),
    /// A number or string-list `<input>`.
    Text,
    /// A default-on checkbox (page.tsx's `Toggle`): unchecking it writes
    /// `false`, checking it removes the key. Its labels here are "On" and
    /// "Off".
    Switch,
}

/// One key of a settings-catalog spec.
struct Key {
    key: &'static str,
    /// What the spec types into "Search settings" to reach the row.
    search: &'static str,
    /// The catalog fields that search keeps, in page order (for a switch:
    /// the switch rows the spec expects on screen under that search).
    shown: &'static [&'static str],
    /// The section the row sits in (the spec's title, or page.tsx's table).
    section: &'static str,
    control: Control,
    /// A phrase of the row's description the spec expects.
    says: Option<&'static str>,
    /// What the spec picks or types, and what that saves.
    set: (&'static str, Value),
    /// The spec's second test: another value, saved the same way.
    again: Option<(&'static str, Value)>,
    /// The spec then clears the row (`selectOption("")` / `fill("")`) and
    /// expects the key gone.
    clears: bool,
}

/// One settings-catalog spec.
struct Case {
    spec: &'static str,
    keys: Vec<Key>,
    /// The spec sets every key, then saves once.
    one_save: bool,
    /// Another search the spec types, and the switch rows it expects then.
    also: Option<(&'static str, &'static [&'static str])>,
}

const BOOLEAN: &[&str] = &["Default", "On (true)", "Off (false)"];

/// The thirteen settings-catalog specs: ten catalog rows, then the three
/// switches.
fn cases() -> Vec<Case> {
    vec![
        // cc-parity-2.1.238-keybinding-flavor.spec.ts:61-102: an enum row in
        // the Shell section; `readline` saved, then cleared.
        Case {
            spec: "cc-parity-2.1.238-keybinding-flavor",
            one_save: false,
            also: None,
            keys: vec![Key {
                key: "keybindingFlavor",
                search: "keybindingFlavor",
                shown: &["keybindingFlavor"],
                section: "Shell",
                // :73
                control: Control::Select(&["Default", "classic", "readline"]),
                says: None,
                // :83-88
                set: ("readline", json!("readline")),
                again: None,
                // :94-101
                clears: true,
            }],
        },
        // cc-parity-2.1.247-feedback-drafts-setting.spec.ts:59-100: an enum
        // row in Storage & sessions; `off` saved, then cleared.
        Case {
            spec: "cc-parity-2.1.247-feedback-drafts-setting",
            one_save: false,
            also: None,
            keys: vec![Key {
                key: "feedbackDrafts",
                search: "feedbackDrafts",
                shown: &["feedbackDrafts"],
                section: "Storage & sessions",
                // :71
                control: Control::Select(&["Default", "notify", "quiet", "off"]),
                says: None,
                // :81-86
                set: ("off", json!("off")),
                again: None,
                // :92-99
                clears: true,
            }],
        },
        // sdk-update-0.3.219-workflow-size-guideline.spec.ts:64-110: the
        // Model & behavior row says "Dynamic Workflows"; `large` saved and
        // shown again.
        Case {
            spec: "sdk-update-0.3.219-workflow-size-guideline",
            one_save: false,
            also: None,
            keys: vec![Key {
                key: "workflowSizeGuideline",
                search: "workflowSizeGuideline",
                shown: &["workflowSizeGuideline"],
                section: "Model & behavior",
                control: Control::Select(&["Default", "unrestricted", "small", "medium", "large"]),
                // :72
                says: Some("Dynamic Workflows"),
                // :74-96, :103
                set: ("large", json!("large")),
                again: None,
                clears: false,
            }],
        },
        // sdk-update-0.3.245-prompt-cache-ttl.spec.ts:62-139: both TTL rows
        // under one search, `1h` and `5m` under one Save (:89-95); then
        // (:113-138) the main row set to `5m` and cleared.
        Case {
            spec: "sdk-update-0.3.245-prompt-cache-ttl",
            one_save: true,
            also: None,
            keys: vec![
                Key {
                    key: "promptCacheTtl",
                    search: "promptCacheTtl",
                    shown: &["promptCacheTtl", "subagentPromptCacheTtl"],
                    section: "Context & compaction",
                    // :84
                    control: Control::Select(&["Default", "5m", "1h"]),
                    says: None,
                    // :89, :103
                    set: ("1h", json!("1h")),
                    // :123-127
                    again: Some(("5m", json!("5m"))),
                    // :131-138
                    clears: true,
                },
                Key {
                    key: "subagentPromptCacheTtl",
                    search: "promptCacheTtl",
                    shown: &["promptCacheTtl", "subagentPromptCacheTtl"],
                    section: "Context & compaction",
                    // :85
                    control: Control::Select(&["Default", "5m", "1h"]),
                    says: None,
                    // :90, :104
                    set: ("5m", json!("5m")),
                    again: None,
                    clears: false,
                },
            ],
        },
        // sdk-update-0.3.248-desktop-cleanup-days.spec.ts:64-131: a number
        // row in Storage & sessions; 14 saved and shown as overridden; then
        // (:103-130) 30 saved, and cleared rather than written as 0.
        Case {
            spec: "sdk-update-0.3.248-desktop-cleanup-days",
            one_save: false,
            also: None,
            keys: vec![Key {
                key: "desktopSessionCleanupPeriodDays",
                search: "desktopSessionCleanupPeriodDays",
                shown: &["desktopSessionCleanupPeriodDays"],
                section: "Storage & sessions",
                control: Control::Text,
                says: None,
                // :78-85, :93
                set: ("14", json!(14)),
                // :113-119
                again: Some(("30", json!(30))),
                // :123-130
                clears: true,
            }],
        },
        // sdk-update-0.3.267-max-effort-level.spec.ts:66-135: an enum row;
        // `high` saved and shown again; then (:109-134) `low`, and cleared.
        Case {
            spec: "sdk-update-0.3.267-max-effort-level",
            one_save: false,
            also: None,
            keys: vec![Key {
                key: "maxEffortLevel",
                search: "maxEffortLevel",
                shown: &["maxEffortLevel"],
                section: "Thinking & effort",
                // :78-85
                control: Control::Select(&["Default", "low", "medium", "high", "xhigh", "max"]),
                says: None,
                // :87-92, :100
                set: ("high", json!("high")),
                // :119-123
                again: Some(("low", json!("low"))),
                // :127-134
                clears: true,
            }],
        },
        // sdk-update-0.3.268-plugin-gateway-settings.spec.ts:57-94: three
        // string-list rows, each under its own search, one Save.
        Case {
            spec: "sdk-update-0.3.268-plugin-gateway-settings",
            one_save: true,
            also: None,
            keys: vec![
                Key {
                    key: "prependPlugins",
                    search: "prependPlugins",
                    shown: &["prependPlugins"],
                    section: "Plugins",
                    control: Control::Text,
                    says: None,
                    // :65, :90
                    set: ("acme@marketplace", json!(["acme@marketplace"])),
                    again: None,
                    clears: false,
                },
                Key {
                    key: "appendPlugins",
                    search: "appendPlugins",
                    shown: &["appendPlugins"],
                    section: "Plugins",
                    control: Control::Text,
                    says: None,
                    // :70, :91
                    set: (
                        "zeta@marketplace, omega@marketplace",
                        json!(["zeta@marketplace", "omega@marketplace"]),
                    ),
                    again: None,
                    clears: false,
                },
                Key {
                    key: "gatewayInternalNetworks",
                    search: "gatewayInternalNetworks",
                    shown: &["gatewayInternalNetworks"],
                    section: "Authentication",
                    control: Control::Text,
                    says: None,
                    // :75, :92
                    set: ("203.0.113.0/24", json!(["203.0.113.0/24"])),
                    again: None,
                    clears: false,
                },
            ],
        },
        // sdk-update-0.3.269-bash-edit-diff-settings.spec.ts:60-103: a
        // boolean row in the Shell section; `false` saved, then cleared.
        Case {
            spec: "sdk-update-0.3.269-bash-edit-diff-settings",
            one_save: false,
            also: None,
            keys: vec![Key {
                key: "bashEditDiffEnabled",
                search: "bashEditDiffEnabled",
                shown: &["bashEditDiffEnabled"],
                section: "Shell",
                // :73
                control: Control::Select(BOOLEAN),
                says: None,
                // :84-89: `selectOption("false")`.
                set: ("Off (false)", json!(false)),
                again: None,
                // :95-102
                clears: true,
            }],
        },
        // sdk-update-0.3.283-max-prose-width-settings.spec.ts:62-99: a
        // number row in the Display section; 100 saved, then cleared.
        Case {
            spec: "sdk-update-0.3.283-max-prose-width-settings",
            one_save: false,
            also: None,
            keys: vec![Key {
                key: "maxProseWidth",
                search: "maxProseWidth",
                shown: &["maxProseWidth"],
                section: "Display",
                control: Control::Text,
                says: None,
                // :82-87
                set: ("100", json!(100)),
                again: None,
                // :93-98
                clears: true,
            }],
        },
        // sdk-update-0.3.319-shell-reply-settings.spec.ts:44-71: two boolean
        // rows, each under its own search, each `true` under its own Save.
        Case {
            spec: "sdk-update-0.3.319-shell-reply-settings",
            one_save: false,
            also: None,
            keys: vec![
                Key {
                    key: "disableWindowsBashCommandSplit",
                    search: "disableWindowsBashCommandSplit",
                    shown: &["disableWindowsBashCommandSplit"],
                    section: "Shell",
                    // :50
                    control: Control::Select(BOOLEAN),
                    says: None,
                    // :56-60: `selectOption("true")`.
                    set: ("On (true)", json!(true)),
                    again: None,
                    clears: false,
                },
                Key {
                    key: "disableReplyCheck",
                    search: "disableReplyCheck",
                    shown: &["disableReplyCheck"],
                    section: "Dialogs & messaging",
                    control: Control::Select(BOOLEAN),
                    says: None,
                    // :66-70
                    set: ("On (true)", json!(true)),
                    again: None,
                    clears: false,
                },
            ],
        },
        // cc-parity-2.1.237-settings-spellcheck.spec.ts:92-123: the Chat
        // card's switch, unchecked and saved as `false`. The spec's composer
        // checks (:84-90, :125-131, the textarea's `spellcheck` attribute)
        // have no native counterpart: the GPUI composer doesn't spellcheck.
        Case {
            spec: "cc-parity-2.1.237-settings-spellcheck",
            one_save: false,
            also: None,
            keys: vec![Key {
                key: "spellcheckEnabled",
                // :96
                search: "spellcheckEnabled",
                shown: &["spellcheckEnabled"],
                section: "Chat",
                control: Control::Switch,
                says: None,
                // :108-123: `uncheck()`, Save, `false`.
                set: ("Off", json!(false)),
                again: None,
                clears: false,
            }],
        },
        // cc-parity-2.1.275-sync-claude-ai-skills.spec.ts:56-106: checked
        // while unset, beside syncClaudeAiPlugins under "sync claude.ai";
        // unchecked saves `false`, checked again removes the key.
        Case {
            spec: "cc-parity-2.1.275-sync-claude-ai-skills",
            one_save: false,
            // :69-71
            also: Some((
                "sync claude.ai",
                &["syncClaudeAiPlugins", "syncClaudeAiSkills"],
            )),
            keys: vec![Key {
                key: "syncClaudeAiSkills",
                // :60
                search: "syncClaudeAiSkills",
                shown: &["syncClaudeAiSkills"],
                section: "Plugins",
                control: Control::Switch,
                says: None,
                // :80-87
                set: ("Off", json!(false)),
                again: None,
                // :92-103
                clears: true,
            }],
        },
        // sdk-update-0.3.246-sync-claude-ai-plugins.spec.ts:60-102: the
        // same for the Plugins card's first switch.
        Case {
            spec: "sdk-update-0.3.246-sync-claude-ai-plugins",
            one_save: false,
            also: None,
            keys: vec![Key {
                key: "syncClaudeAiPlugins",
                // :64
                search: "syncClaudeAiPlugins",
                shown: &["syncClaudeAiPlugins"],
                section: "Plugins",
                control: Control::Switch,
                says: None,
                // :82-87
                set: ("Off", json!(false)),
                again: None,
                // :92-101
                clears: true,
            }],
        },
    ]
}

/// The catalog's entry for `key` (`SDK_SETTINGS_CATALOG`, page.tsx:1022).
fn meta(key: &str) -> &'static SettingMeta {
    SDK_SETTINGS_CATALOG
        .iter()
        .find(|m| m.key == key)
        .unwrap_or_else(|| panic!("{key} isn't in the catalog"))
}

/// The catalog fields the page shows for its query, by section.
fn shown_catalog(
    screen: &Entity<SettingsScreen>,
    cx: &mut VisualTestContext,
) -> Vec<(&'static str, Vec<&'static str>)> {
    cx.read(|cx| {
        screen
            .read(cx)
            .visibility()
            .catalog
            .iter()
            .map(|(section, metas)| (*section, metas.iter().map(|m| m.key).collect()))
            .collect()
    })
}

/// The row's control: `catalog-<key>` (a select's trigger),
/// `catalog-input-catalog:<key>` (a text input) or `flag-<key>` (a switch
/// row, which is its own control).
fn control_id(k: &Key) -> String {
    match k.control {
        Control::Select(_) => format!("catalog-{}", k.key),
        Control::Text => format!("catalog-input-catalog:{}", k.key),
        Control::Switch => format!("flag-{}", k.key),
    }
}

/// `getByLabel("Search settings").fill(text)`, then
/// `expect(locator("label", {hasText: <key>})).toBeVisible()` for each
/// switch row in `rows`.
fn search_switches(
    screen: &Entity<SettingsScreen>,
    cx: &mut VisualTestContext,
    text: &str,
    rows: &[&str],
) {
    click_at(cx, "settings-search");
    cx.press("cmd-a backspace");
    cx.simulate_input(text);
    cx.settle();
    assert_eq!(cx.read(|cx| screen.read(cx).query().to_owned()), text);
    for key in rows {
        let row = format!("flag-{key}");
        cx.wait_until_real("the switch row", LIMIT, |cx| cx.drawn(&row));
    }
}

/// A switch row's state, read from its AccessKit node (U21k1): the row
/// `flag-<key>` is a Switch, `Some(true)` when it is on. The drawn "On" /
/// "Off" text (`flag-<key>-on` / `flag-<key>-off`) must say the same.
fn switch_state(cx: &mut VisualTestContext, key: &str) -> Option<bool> {
    cx.settle();
    let node = cx.update(|window, _| probe::find(window, &format!("flag-{key}")))?;
    assert_eq!(node.role(), Some(claudius_a11y::Role::Switch), "{key}");
    let on = match node.toggled()? {
        claudius_a11y::Toggled::True => true,
        claudius_a11y::Toggled::False => false,
        claudius_a11y::Toggled::Mixed => return None,
    };
    let drawn = if on { "on" } else { "off" };
    let other = if on { "off" } else { "on" };
    assert!(
        cx.drawn(&format!("flag-{key}-{drawn}")),
        "{key}: {drawn} is drawn"
    );
    assert!(
        !cx.drawn(&format!("flag-{key}-{other}")),
        "{key}: {other} is not"
    );
    Some(on)
}

/// The search typed, and the row shown where the TS shows it: in its
/// section, under its key, with its control.
fn find_row(screen: &Entity<SettingsScreen>, cx: &mut VisualTestContext, k: &Key) {
    if k.control == Control::Switch {
        // A switch is a hand-written row of its card, not a catalog field:
        // the search keeps its card, and no catalog field has its key.
        search_switches(screen, cx, k.search, k.shown);
        assert!(SDK_SETTINGS_CATALOG.iter().all(|m| m.key != k.key));
        let shown = shown_catalog(screen, cx);
        assert!(
            shown.iter().all(|(_, keys)| !keys.contains(&k.key)),
            "{}: {shown:?}",
            k.key
        );
        assert!(switch_state(cx, k.key).is_some(), "{}", k.key);
        return;
    }
    search_for(screen, cx, k.search, k.key);
    let m = meta(k.key);
    assert_eq!(m.section, k.section, "{}", k.key);
    // The page keeps exactly this search's fields, in this section.
    let shown = shown_catalog(screen, cx);
    let in_section: Vec<&str> = shown
        .iter()
        .filter(|(s, _)| *s == k.section)
        .flat_map(|(_, keys)| keys.iter().copied())
        .collect();
    let all: Vec<&str> = shown
        .iter()
        .flat_map(|(_, keys)| keys.iter().copied())
        .collect();
    assert_eq!(all, k.shown, "{}: {shown:?}", k.key);
    assert!(in_section.contains(&k.key), "{}: {shown:?}", k.key);
    for other in k.shown {
        assert!(cx.drawn(&format!("catalog-field-{other}")), "{other}");
    }
    // The row's control is the kind the TS draws for the key's type.
    let select = matches!(m.ty, CatalogType::Boolean | CatalogType::Enum);
    assert_eq!(select, matches!(k.control, Control::Select(_)), "{}", k.key);
    assert!(cx.drawn(&control_id(k)), "{}", control_id(k));
    if let Some(phrase) = k.says {
        assert!(m.desc.contains(phrase), "{}: {}", k.key, m.desc);
    }
}

/// What the row shows for `value` (`None`: the key is absent): a select's
/// option, the badge ("default" / "overridden") and the draft.
fn row_shows(
    screen: &Entity<SettingsScreen>,
    cx: &mut VisualTestContext,
    k: &Key,
    label: &str,
    value: Option<&Value>,
) {
    let draft = user_draft(screen, cx);
    assert_eq!(draft.get(k.key), value, "{}", k.key);
    if k.control == Control::Switch {
        // `checked={draft.<key> !== false}`: on while the key is absent.
        assert_eq!(label, if value.is_none() { "On" } else { "Off" });
        assert_eq!(switch_state(cx, k.key), Some(value.is_none()), "{}", k.key);
        return;
    }
    assert_eq!(catalog::is_set(draft.get(k.key)), value.is_some());
    if let Control::Select(_) = k.control {
        assert_eq!(
            select_shows(cx, &control_id(k)).as_deref(),
            Some(label),
            "{}",
            k.key
        );
    }
}

/// The spec's pick or `fill` on the row.
fn set_row(
    screen: &Entity<SettingsScreen>,
    cx: &mut VisualTestContext,
    k: &Key,
    label: &str,
    value: Option<&Value>,
) {
    match k.control {
        Control::Select(_) => select_option(cx, &control_id(k), label),
        Control::Text => fill_field(cx, &control_id(k), label),
        // `check()` / `uncheck()`: a click on the row, which must not
        // already be in the wanted state.
        Control::Switch => {
            assert_eq!(switch_state(cx, k.key), Some(label != "On"), "{}", k.key);
            click_at(cx, &control_id(k));
        }
    }
    row_shows(screen, cx, k, label, value);
}

/// The label of a cleared row's control: a select's first option, an empty
/// input, a switch that is on.
fn unset_label(k: &Key) -> &'static str {
    match k.control {
        Control::Select(_) => "Default",
        Control::Text => "",
        Control::Switch => "On",
    }
}

/// Clears `k` on the open Settings page, saves, and verifies the key is gone
/// from the API, the file on disk, and the page's reading of it.
fn clear_row(screen: &Entity<SettingsScreen>, cx: &mut VisualTestContext, w: &World, k: &Key) {
    find_row(screen, cx, k);
    set_row(screen, cx, k, unset_label(k), None);
    save_settings(screen, cx);
    // The key is removed, not written empty (or as 0).
    wait_saved(screen, cx, w, &[(k.key, None)]);
    assert!(
        user_settings_file()
            .as_object()
            .is_some_and(|o| !o.contains_key(k.key)),
        "{}",
        k.key
    );
}

fn run_case(app: &mut TestAppContext, w: &World, n: usize, case: &Case) {
    let store = format!("store-{n}.json");
    let names: Vec<&str> = case.keys.iter().map(|k| k.key).collect();
    // The spec's `beforeEach`: its keys cleared.
    clear_keys(w, &names);

    // The spec's first test: each row found, unset, set; saved.
    let (_shell, cx, screen) = settings_page(app, w, &store);
    for k in &case.keys {
        find_row(&screen, cx, k);
        // The key is absent: the select is on "Default", the badge says
        // "default".
        row_shows(&screen, cx, k, unset_label(k), None);
        if let Control::Select(options) = k.control {
            assert_eq!(select_options(cx, &control_id(k)), options, "{}", k.key);
        }
        // The spec's other search, with every row it expects; then back.
        if let Some((text, rows)) = case.also {
            search_switches(&screen, cx, text, rows);
            for key in rows {
                assert!(switch_state(cx, key).is_some(), "{key}");
            }
            find_row(&screen, cx, k);
            row_shows(&screen, cx, k, unset_label(k), None);
        }
        set_row(&screen, cx, k, k.set.0, Some(&k.set.1));
        if !case.one_save {
            save_settings(&screen, cx);
            wait_saved(&screen, cx, w, &[(k.key, Some(k.set.1.clone()))]);
        }
    }
    let all: Vec<(&str, Option<Value>)> = case
        .keys
        .iter()
        .map(|k| (k.key, Some(k.set.1.clone())))
        .collect();
    if case.one_save {
        save_settings(&screen, cx);
    }
    wait_saved(&screen, cx, w, &all);
    // The filter again: each row shows what was saved ("overridden").
    for k in &case.keys {
        find_row(&screen, cx, k);
        row_shows(&screen, cx, k, k.set.0, Some(&k.set.1));
    }
    close(cx);

    // A reload: a new page reads the file, and each row shows the value.
    let (_shell, cx, screen) = settings_page(app, w, &store);
    for k in &case.keys {
        find_row(&screen, cx, k);
        row_shows(&screen, cx, k, k.set.0, Some(&k.set.1));
    }

    // The spec's second test (after its `beforeEach`), and its clearing.
    // When there is no `again` step (no `beforeEach` reset needed), clear
    // directly on the reloaded page instead of opening a third window on the
    // same settings file.
    let has_again = case.keys.iter().any(|k| k.again.is_some());
    let has_clears = case.keys.iter().any(|k| k.clears);
    if !has_again && has_clears {
        for k in &case.keys {
            if k.clears {
                clear_row(&screen, cx, w, k);
            }
        }
        close(cx);
    } else {
        close(cx);
        if has_again {
            clear_keys(w, &names);
            let (_shell, cx, screen) = settings_page(app, w, &format!("store-{n}b.json"));
            for k in &case.keys {
                if let Some((label, value)) = &k.again {
                    find_row(&screen, cx, k);
                    set_row(&screen, cx, k, label, Some(value));
                    save_settings(&screen, cx);
                    wait_saved(&screen, cx, w, &[(k.key, Some(value.clone()))]);
                }
                if k.clears {
                    clear_row(&screen, cx, w, k);
                }
            }
            close(cx);
        }
    }
    // The spec's `afterEach`.
    clear_keys(w, &names);
}

/// Number of parallel child processes used to shard `settings_catalog_keys`
/// (U21i4): each shard gets its own process, temp HOME, engine and GPUI app.
const CATALOG_SHARDS: usize = 7;

/// Env var telling a `settings_catalog_keys` child process which shard to run.
const CATALOG_SHARD_ENV: &str = "CLAUDIUS_SETTINGS_CATALOG_SHARD";

#[test]
fn settings_catalog_keys() {
    if let Ok(raw) = std::env::var(CATALOG_SHARD_ENV) {
        let shard: usize = raw.parse().expect("valid shard index");
        settings_catalog_keys_shard(shard);
        return;
    }

    let cases = cases();
    // Thirteen specs, seventeen keys, each key once.
    assert_eq!(cases.len(), 13);
    let keys: Vec<&str> = cases
        .iter()
        .flat_map(|c| c.keys.iter().map(|k| k.key))
        .collect();
    assert_eq!(keys.len(), 17);
    for (i, key) in keys.iter().enumerate() {
        assert!(!keys[..i].contains(key), "{key} twice");
    }

    let exe = std::env::current_exe().unwrap();
    let results: Vec<(usize, std::process::Output)> = std::thread::scope(|s| {
        let handles: Vec<_> = (0..CATALOG_SHARDS)
            .map(|shard| {
                let exe = &exe;
                s.spawn(move || {
                    let out = std::process::Command::new(exe)
                        .args([
                            "--exact",
                            "settings_catalog_keys",
                            "--nocapture",
                            "--test-threads=1",
                        ])
                        .env(CATALOG_SHARD_ENV, shard.to_string())
                        .output()
                        .unwrap();
                    (shard, out)
                })
            })
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });

    for (shard, out) in results {
        let stdout = String::from_utf8_lossy(&out.stdout);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(
            out.status.success(),
            "settings_catalog_keys shard {shard}/{CATALOG_SHARDS} failed:\n{stdout}\n{stderr}"
        );
        assert!(
            stdout.contains("1 passed"),
            "settings_catalog_keys shard {shard}/{CATALOG_SHARDS} didn't run:\n{stdout}\n{stderr}"
        );
    }
}

fn settings_catalog_keys_shard(shard: usize) {
    // `activateClaudiusWorkspace`: the world's workspace.
    let w = world_env(test_bins::fake_claude(), &["Claudius"], false, &[]);
    let mut app = app();
    probe::enable();
    let cases = cases();
    for (n, case) in cases.iter().enumerate() {
        if n % CATALOG_SHARDS != shard {
            continue;
        }
        eprintln!(
            "settings_catalog_keys[{shard}/{CATALOG_SHARDS}]: {}",
            case.spec
        );
        run_case(&mut app, &w, n, case);
    }
    w.shutdown();
}
