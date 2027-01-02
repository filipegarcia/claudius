//! [`UpdaterBanner`]: the strip under the title bar (`UpdaterBanner` in
//! app/layout.tsx, its packaged-app branch `ElectronUpdaterBanner`,
//! components/updater/UpdaterBanner.tsx L405-698) over the app's one
//! [`Updater`] (U30), drawn from [`crate::banner`]'s model.
//!
//! - It follows the updater's status, remembering the last version one
//!   named ([`Memory`]), so `downloading` keeps "Claudius 0.3.x".
//! - "View update" / "View progress" / "Details" open the update modal
//!   ([`UpdateModal`]), which the host draws in its `z-50` layer while the
//!   status is the strip's; "Restart now", "Download update", "Retry" and
//!   "Open Privacy & Security" call the updater.
//! - Its close buttons hide an error message for this launch, or the
//!   `manual-download` version for good: [`BannerEvent::DismissVersion`]
//!   asks the host to store it under [`crate::banner::UPDATE_DISMISS_KEY`],
//!   and the banner made on the next launch is given it back.
//! - The modal's "What's new" list is fetched here, once per offered
//!   version ([`ChangelogData`]), and kept for the app's life (the TS's
//!   module-level cache); a failure is asked again the next time the modal
//!   mounts.
//!
//! Where GPUI draws differently from the browser: a `title` is a tooltip.

use std::collections::HashMap;
use std::sync::Arc;

use claudius_a11y::{A11yExt as _, PaneExt as _, Pressable as _, Role};
use claudius_gpui_theme::ThemeName;
use claudius_self_update::UpdaterStatus;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render,
    StatefulInteractiveElement as _, Styled as _, Subscription, Task, Window, div, px, relative,
};

use crate::banner::{
    self, Banner, BannerAction, BannerButton, DismissButton, Dismissal, Layout, Memory, is_strip,
};
use crate::changelog::{self, ChangelogData, ChangelogState};
use crate::draw::{Colors, h, icon, spinning_icon, step, tooltip};
use crate::modal::ModalAction;
use crate::modal_view::UpdateModal;
use crate::updater::Updater;

/// What the banner asks of its host.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BannerEvent {
    /// `writeDismissedUpdateVersion(version)`: store it under
    /// [`crate::banner::UPDATE_DISMISS_KEY`].
    DismissVersion(String),
    /// A link to open in the browser (the modal's GitHub links).
    External(String),
}

/// The banner: see the [module docs](self).
pub struct UpdaterBanner {
    updater: Entity<Updater>,
    _observe: Subscription,
    theme: ThemeName,
    /// `CLAUDIUS_VERSION`: the running build's version (`0.3.352.0`).
    current: String,
    memory: Memory,
    /// `modalOpen`.
    modal_open: bool,
    /// The modal, while open.
    modal: Option<Entity<UpdateModal>>,
    /// What had the focus when the modal opened.
    restore: Option<FocusHandle>,
    data: Option<Arc<dyn ChangelogData>>,
    /// `changelogCache`, by target version.
    changelogs: HashMap<String, ChangelogState>,
    /// The modal's mount: `None` while it isn't drawn, else the target it
    /// was drawn for (the hook's `[target]` effect).
    mounted: Option<Option<String>>,
    fetches: HashMap<String, Task<()>>,
}

impl EventEmitter<BannerEvent> for UpdaterBanner {}

impl UpdaterBanner {
    /// A banner over `updater` for the running build `current`, with the
    /// stored dismissed version (`readDismissedUpdateVersion()`).
    pub fn new(
        updater: Entity<Updater>,
        current: impl Into<String>,
        dismissed_version: Option<String>,
        theme: ThemeName,
        cx: &mut Context<Self>,
    ) -> UpdaterBanner {
        let observe = cx.observe(&updater, |this: &mut Self, _, cx| this.status_changed(cx));
        let mut memory = Memory::new(dismissed_version);
        memory.observe(updater.read(cx).status());
        UpdaterBanner {
            updater,
            _observe: observe,
            theme,
            current: current.into(),
            memory,
            modal_open: false,
            modal: None,
            restore: None,
            data: None,
            changelogs: HashMap::new(),
            mounted: None,
            fetches: HashMap::new(),
        }
    }

    /// Where the modal's "What's new" list comes from.
    pub fn set_changelog_data(&mut self, data: Arc<dyn ChangelogData>, cx: &mut Context<Self>) {
        self.data = Some(data);
        self.sync_mount(cx);
    }

    pub fn set_theme(&mut self, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
    }

    pub fn theme(&self) -> ThemeName {
        self.theme
    }

    /// The updater it shows.
    pub fn updater(&self) -> &Entity<Updater> {
        &self.updater
    }

    /// The running build's version.
    pub fn current(&self) -> &str {
        &self.current
    }

    /// What the banner remembers.
    pub fn memory(&self) -> &Memory {
        &self.memory
    }

    /// The updater's status.
    pub fn status(&self, cx: &App) -> UpdaterStatus {
        self.updater.read(cx).status().clone()
    }

    /// What it draws for the status now (`None`: nothing).
    pub fn model(&self, cx: &App) -> Option<Banner> {
        banner::banner(self.updater.read(cx).status(), &self.memory)
    }

    /// `modalOpen`.
    pub fn modal_open(&self) -> bool {
        self.modal_open
    }

    /// The modal, while it is drawn: open, over a strip status.
    pub fn modal(&self, cx: &App) -> Option<Entity<UpdateModal>> {
        self.modal
            .clone()
            .filter(|_| self.modal_open && is_strip(self.updater.read(cx).status()))
    }

    /// The changelog the modal shows (`None`: no target, no list).
    pub fn changelog(&self) -> Option<ChangelogState> {
        let target = changelog::target(self.memory.version.as_deref(), &self.current)?;
        Some(
            self.changelogs
                .get(target)
                .cloned()
                .unwrap_or(ChangelogState::Loading),
        )
    }

    fn status_changed(&mut self, cx: &mut Context<Self>) {
        let status = self.updater.read(cx).status().clone();
        self.memory.observe(&status);
        self.sync_mount(cx);
        cx.notify();
    }

    /// The hook's effect: each time the modal mounts, or its target
    /// changes while it is mounted, the target's changelog is fetched
    /// unless it is cached (a cached failure is fetched again).
    fn sync_mount(&mut self, cx: &mut Context<Self>) {
        let shown = self.modal_open && is_strip(self.updater.read(cx).status());
        let next = shown.then(|| {
            changelog::target(self.memory.version.as_deref(), &self.current).map(str::to_owned)
        });
        if next == self.mounted {
            return;
        }
        self.mounted = next.clone();
        if let Some(Some(target)) = next {
            self.fetch(target, cx);
        }
    }

    fn fetch(&mut self, target: String, cx: &mut Context<Self>) {
        if matches!(
            self.changelogs.get(&target),
            Some(ChangelogState::Loading | ChangelogState::Ready(_))
        ) {
            return;
        }
        let Some(data) = self.data.clone() else {
            self.changelogs.insert(target, ChangelogState::Unavailable);
            return;
        };
        self.changelogs
            .insert(target.clone(), ChangelogState::Loading);
        let answer = data.changelog(&self.current, &target);
        let key = target.clone();
        let task = cx.spawn(async move |this, cx| {
            let result = answer.await;
            this.update(cx, |b, cx| {
                let state = match result {
                    Ok(c) => ChangelogState::Ready(c),
                    Err(_) => ChangelogState::Unavailable,
                };
                b.changelogs.insert(key.clone(), state);
                b.fetches.remove(&key);
                cx.notify();
            })
            .ok();
        });
        self.fetches.insert(target, task);
    }

    /// `setModalOpen(true)`: the modal takes the focus (so Escape reaches
    /// it), and gives it back when it closes.
    pub fn open_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.modal_open {
            self.modal_open = true;
            self.restore = window.focused(cx);
        }
        let modal = match &self.modal {
            Some(m) => m.clone(),
            None => {
                let banner = cx.entity();
                let updater = self.updater.clone();
                let m = cx.new(|cx| UpdateModal::new(&banner, updater, cx));
                self.modal = Some(m.clone());
                m
            }
        };
        self.sync_mount(cx);
        if self.modal(cx).is_some() {
            let focus = modal.read(cx).focus();
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    /// `setModalOpen(false)`.
    pub fn close_modal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.modal_open {
            return;
        }
        self.modal_open = false;
        self.modal = None;
        self.sync_mount(cx);
        if let Some(restore) = self.restore.take() {
            window.focus(&restore, cx);
        }
        cx.notify();
    }

    /// A modal button: Download hands the flow back to the strip (the
    /// download runs behind it and the modal closes), Restart applies,
    /// the others close.
    pub fn modal_act(&mut self, action: ModalAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            ModalAction::Download => {
                self.updater.update(cx, |u, cx| u.download(cx));
                self.close_modal(window, cx);
            }
            ModalAction::Apply => self.updater.update(cx, |u, cx| u.apply(cx)),
            ModalAction::Close => self.close_modal(window, cx),
        }
    }

    /// A banner button.
    pub fn press(&mut self, action: BannerAction, window: &mut Window, cx: &mut Context<Self>) {
        match action {
            BannerAction::OpenModal => self.open_modal(window, cx),
            BannerAction::Apply => self.updater.update(cx, |u, cx| u.apply(cx)),
            BannerAction::Check => self.updater.update(cx, |u, cx| u.check(cx)),
            BannerAction::OpenAppManagementSettings => self
                .updater
                .update(cx, |u, cx| u.open_app_management_settings(cx)),
        }
    }

    /// A close button: the version is stored by the host.
    pub fn dismiss(&mut self, dismissal: Dismissal, cx: &mut Context<Self>) {
        self.memory.dismiss(&dismissal);
        if let Dismissal::Version(v) = dismissal {
            cx.emit(BannerEvent::DismissVersion(v));
        }
        cx.notify();
    }

    /// A link the modal opens in the browser.
    pub fn external(&mut self, url: String, cx: &mut Context<Self>) {
        cx.emit(BannerEvent::External(url));
    }
}

// ---- drawing --------------------------------------------------------------

/// `<tone>-<shade>` at `pct`.
fn tone(b: &Banner, shade: u32, pct: f64) -> gpui_kit::Hsla {
    step(&format!("{}-{shade}", b.tone.family()), pct)
}

/// A button: `flex items-center gap-1 rounded border border-<tone>-500/40
/// px-2 py-0.5 hover:bg-<tone>-500/25`, filled `bg-<tone>-500/15`, its
/// 12 px icon in the text's colour.
fn button(
    b: &Banner,
    btn: BannerButton,
    off: bool,
    first: bool,
    theme: ThemeName,
    cx: &mut Context<UpdaterBanner>,
) -> AnyElement {
    let hover = tone(b, 500, 25.);
    div()
        .id(btn.id)
        .debug_selector(move || btn.id.into())
        .pressable_or_disabled(off, Role::Button, btn.label, theme)
        .flex()
        .flex_none()
        .items_center()
        .gap(px(4.))
        .rounded(px(4.))
        .border_1()
        .border_color(tone(b, 500, 40.))
        .when(btn.filled, |d| d.bg(tone(b, 500, 15.)))
        .when(btn.medium, |d| d.font_weight(FontWeight::MEDIUM))
        .when(first && b.layout == Layout::Flat, |d| d.ml_auto())
        .when(off, |d| d.opacity(0.5))
        .px(px(8.))
        .py(px(2.))
        .when_some(btn.icon, |d, name| d.child(inherit_icon(name, 12.)))
        .child(btn.label)
        .when(!off, |d| {
            d.hover(move |s| s.bg(hover)).cursor_pointer().on_click(
                cx.listener(move |this, _, window, cx| this.press(btn.action, window, cx)),
            )
        })
        .into_any_element()
}

/// The `X`: `rounded p-0.5 text-muted hover:bg-<tone>-500/20
/// hover:text-foreground`, its title a tooltip.
fn dismiss_button(
    b: &Banner,
    d: DismissButton,
    c: &Colors,
    theme: ThemeName,
    cx: &mut Context<UpdaterBanner>,
) -> AnyElement {
    let hover = tone(b, 500, 20.);
    let fg = h(c.foreground);
    let title = d.title.to_owned();
    let dismissal = d.dismissal.clone();
    div()
        .id(d.id)
        .debug_selector(move || d.id.into())
        .pressable(Role::Button, d.label, theme)
        .flex_none()
        .rounded(px(4.))
        .p(px(2.))
        .text_color(h(c.muted))
        .hover(move |s| s.bg(hover).text_color(fg))
        .cursor_pointer()
        .child(inherit_icon("X", 14.))
        .tooltip(tooltip(title))
        .on_click(cx.listener(move |this, _, _, cx| this.dismiss(dismissal.clone(), cx)))
        .a11y()
        .into_any_element()
}

/// A lucide icon in the surrounding text's colour (`currentColor`).
fn inherit_icon(name: &str, size: f32) -> AnyElement {
    match claudius_gpui_theme::icons::icon(name) {
        Some(i) => gpui_kit::component::Icon::new(i)
            .size(px(size))
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

impl Render for UpdaterBanner {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let updater = self.updater.read(cx);
        let (status, restarting) = (updater.status().clone(), updater.restarting());
        // L428's adjust-during-render, should a status arrive unobserved.
        self.memory.observe(&status);
        let Some(b) = banner::banner(&status, &self.memory) else {
            return div().into_any_element();
        };
        let theme = self.theme;
        let c = Colors::of(theme);
        let glyph_color = tone(&b, 400, 100.);
        let glyph = div().flex_none().child(if b.spin {
            spinning_icon(b.icon, 14., glyph_color, "updater-banner-spin")
        } else {
            icon(b.icon, 14., glyph_color)
        });
        let label = div()
            .flex_none()
            .font_weight(FontWeight::MEDIUM)
            .child(b.label.clone());
        // `hidden sm:inline`.
        let sm = claudius_gpui_theme::density::is_sm(window.viewport_size().width);
        let detail = b.detail.clone().filter(|_| sm).map(|text| {
            let el = div()
                .id("updater-banner-detail")
                .debug_selector(|| "updater-banner-detail".into())
                .text_color(h(c.muted))
                .when(b.truncate, |d| d.min_w_0().truncate())
                .child(text);
            match b.detail_title.clone() {
                Some(t) => el.tooltip(tooltip(t)).into_any_element(),
                None => el.into_any_element(),
            }
        });
        let buttons: Vec<AnyElement> = b
            .buttons
            .iter()
            .enumerate()
            .map(|(i, btn)| {
                let off = restarting && btn.action == BannerAction::Apply;
                button(&b, *btn, off, i == 0, theme, cx)
            })
            .collect();
        let mut root = div()
            .id(b.pane)
            .debug_selector(move || b.pane.into())
            .relative()
            .flex()
            .flex_none()
            .items_center()
            .gap(px(8.))
            .overflow_hidden()
            .border_b_1()
            .border_color(tone(&b, 500, 40.))
            .bg(tone(&b, 500, 10.))
            .px(px(16.))
            .py(px(6.))
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(h(c.foreground));
        match b.layout {
            Layout::Strip => {
                if let Some(fill) = b.fill {
                    let bar = div()
                        .id("updater-banner-progress")
                        .debug_selector(|| "updater-banner-progress".into())
                        .role(Role::ProgressIndicator)
                        .aria_label("Update progress")
                        .aria_min_numeric_value(0.)
                        .aria_max_numeric_value(100.)
                        .aria_numeric_value(f64::from(fill.percent))
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .left_0()
                        .w(relative(fill.percent.min(100) as f32 / 100.))
                        .border_b_2()
                        .border_color(step("emerald-400", 100.))
                        .bg(step("emerald-500", 15.));
                    root = root.child(if fill.pulse {
                        claudius_gpui_theme::motion::pulse(bar, "updater-banner-pulse")
                            .into_any_element()
                    } else {
                        bar.into_any_element()
                    });
                }
                root = root
                    .child(
                        div()
                            // `data-update-state`, on the text's span (the
                            // strip's own selector is its pane name).
                            .when_some(b.state, |d, state| {
                                d.debug_selector(move || format!("updater-banner-state-{state}"))
                            })
                            .relative()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .min_w_0()
                            .child(glyph)
                            .child(label)
                            .children(detail),
                    )
                    .child(
                        div()
                            .relative()
                            .ml_auto()
                            .flex()
                            .flex_none()
                            .items_center()
                            .gap(px(6.))
                            .children(buttons),
                    );
            }
            Layout::Flat => {
                root = root
                    .child(glyph)
                    .child(label)
                    .children(detail)
                    .children(buttons);
                if let Some(d) = b.dismiss.clone() {
                    root = root.child(dismiss_button(&b, d, &c, theme, cx));
                }
            }
        }
        root.pane(b.pane).into_any_element()
    }
}
