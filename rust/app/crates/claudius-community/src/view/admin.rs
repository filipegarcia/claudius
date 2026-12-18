//! The AdminPanel on screen (U16d): `AdminPanel.tsx`'s 360 px aside right
//! of the members list: the header (shield, "Admin", the X), then the
//! sections in its order: "Community state" (the kill switch), "Post as
//! admin", "Open channel", "Room ops", "Members", "Bans", "Banned words".
//!
//! The boxes are the TS's, as Chromium draws them (U16d1, U16d2): the
//! fields 26 px, the buttons 24 px (26 with a border), the selects 28 px,
//! the list rows 26 px. So is the text between them (U16d3), on the TS's
//! lines rather than GPUI's 1.618 times the text: the header's "Admin" on
//! `text-sm`'s 20 px, the section headings on `text-xs`'s 16 px, the notes,
//! errors and empty lines (`text-[10px]`) on the page's `line-height: 1.5`,
//! 15 px. The announcement's `<textarea>` keeps the 7 px its section's line
//! hangs under it, and the bans' empty `<ul>` (still loading) drops its
//! `mt-3`, which CSS collapses into the gap below the section. The section
//! headings and a ban's kind are `uppercase tracking-wider`: their letters
//! are `0.05em` apart, through `claudius_gpui_theme::tracking` (U16d4).
//! The two room notes are muted but name the room in the foreground
//! (U16d5).
//!
//! Where GPUI draws differently from the browser: the two `<select>`s are
//! `claudius-select`'s drop-down (its trigger's height set to Chromium's
//! 28 px; its text keeps GPUI's line, centered); the number field is a
//! text field whose value follows the TS's clamp (`Number(v) || 0` into
//! 0..10000) after each change, as the controlled input does; the
//! announcement box is three rows tall (its `resize-y` handle isn't
//! drawn); a field's focus ring is an outer shadow (U22k5c1).

use claudius_a11y::{FocusScroll as _, Pressable as _, Role, scroll, tab_leaves};
use claudius_gpui_theme::fonts;
use claudius_gpui_theme::tracking::{TRACKING_WIDER, tracked};
use claudius_select::{self as select, Answer, PageSelect};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AppContext as _, Context, Div, Entity, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, ScrollHandle, SharedString, Stateful,
    StatefulInteractiveElement as _, Styled, Subscription, Window, div, px,
};

use super::{
    Colors, CommunityScreen, Finish as _, Ringed, a, compact, field_ring, h, hit, icon, tag, tip,
};
use crate::admin::{
    AdminPanel, BanKind, Field, RoomOp, disabled_note, room_name, stats_label, stats_title,
};
use crate::page::{Chat, CommunityPage};

/// A `<select>`'s height in the panel (U16d2): see `sync_admin_inputs`.
const SELECT_HEIGHT: f32 = 28.;

/// `text-[10px]`'s line (U16d3): the class sets no line, so the page's
/// `line-height: 1.5` (Tailwind's preflight) makes it 15 px.
const LINE_10: f32 = 15.;

/// What a `<textarea>` adds under itself (U16d3): it is an inline-block
/// whose baseline is its bottom edge, so its section's line (the page's
/// 16 px Geist on its 24 px line) hangs 7 px below it, measured in Chromium
/// (the announcement, AdminPanel.tsx:445-451: Send is 15 px under it, not
/// `mt-2`'s 8).
const TEXTAREA_STRUT: f32 = 7.;

/// One of the panel's text fields.
enum FieldInput {
    Line(Entity<InputState>),
    Area(Entity<TextareaState>),
}

/// The panel's two selects.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AdminSelect {
    /// "Post as admin"'s room.
    Room,
    /// The ban's kind.
    Kind,
}

/// The panel's fields and selects, made when it mounts.
pub(super) struct AdminInputs {
    instance: u64,
    fields: Vec<(Field, FieldInput)>,
    kind: BanKind,
    room_select: Option<PageSelect>,
    kind_select: Option<PageSelect>,
    open: Option<AdminSelect>,
    _subs: Vec<Subscription>,
}

impl AdminInputs {
    fn field(&self, f: Field) -> Option<&FieldInput> {
        self.fields.iter().find(|(g, _)| *g == f).map(|(_, i)| i)
    }
}

impl CommunityScreen {
    /// Types into a panel field (tests, the screenshots), as the user would.
    pub fn type_admin(
        &mut self,
        f: Field,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_inputs(window, cx);
        if let Some(i) = self
            .inputs
            .as_ref()
            .and_then(|i| i.admin.as_ref())
            .and_then(|a| a.field(f))
        {
            let t = text.to_owned();
            match i {
                FieldInput::Line(e) => e.update(cx, |s, cx| s.set_value(t, window, cx)),
                FieldInput::Area(e) => e.update(cx, |s, cx| s.set_value(t, window, cx)),
            }
        }
        let t = text.to_owned();
        self.act(
            |p| {
                p.panel_type(f, &t);
                Vec::new()
            },
            cx,
        );
    }

    /// A panel field's text as shown (tests).
    pub fn admin_text(&self, f: Field, cx: &gpui_kit::App) -> Option<String> {
        let i = self.inputs.as_ref()?.admin.as_ref()?.field(f)?;
        Some(match i {
            FieldInput::Line(e) => e.read(cx).value().to_string(),
            FieldInput::Area(e) => e.read(cx).value().to_string(),
        })
    }

    /// A panel field's editor as last laid out (tests, U16d1): its line
    /// height and where its whole text was drawn.
    #[doc(hidden)]
    pub fn admin_text_layout(
        &self,
        f: Field,
        cx: &gpui_kit::App,
    ) -> Option<(gpui_kit::Pixels, gpui_kit::Bounds<gpui_kit::Pixels>)> {
        let i = self.inputs.as_ref()?.admin.as_ref()?.field(f)?;
        match i {
            FieldInput::Line(e) => {
                let s = e.read(cx);
                Some((s.line_height()?, s.range_to_bounds(&(0..s.value().len()))?))
            }
            FieldInput::Area(e) => {
                let s = e.read(cx);
                Some((s.line_height()?, s.range_to_bounds(&(0..s.value().len()))?))
            }
        }
    }

    /// The panel field with the focus, if one has it (U22k5c1).
    pub(super) fn focused_admin_field(&self, window: &Window, cx: &gpui_kit::App) -> Option<Field> {
        let ai = self.inputs.as_ref()?.admin.as_ref()?;
        ai.fields.iter().find_map(|(f, i)| {
            let handle = match i {
                FieldInput::Line(e) => gpui_kit::Focusable::focus_handle(e.read(cx), cx),
                FieldInput::Area(e) => gpui_kit::Focusable::focus_handle(e.read(cx), cx),
            };
            handle.is_focused(window).then_some(*f)
        })
    }

    /// A panel select's answer: its list opened or closed, an option picked.
    pub fn admin_select_answer(
        &mut self,
        which: AdminSelect,
        answer: Answer,
        cx: &mut Context<Self>,
    ) {
        let Some(ai) = self.inputs.as_mut().and_then(|i| i.admin.as_mut()) else {
            return;
        };
        match answer {
            Answer::Open => ai.open = Some(which),
            Answer::Close | Answer::Submit => {
                if ai.open == Some(which) {
                    ai.open = None;
                }
            }
            Answer::Pick(i) => {
                if ai.open == Some(which) {
                    ai.open = None;
                }
                match which {
                    AdminSelect::Room => {
                        let slug = self
                            .page()
                            .and_then(|p| p.chat.as_ref())
                            .and_then(|c| c.rooms.get(i))
                            .map(|r| r.slug.clone());
                        if let Some(slug) = slug {
                            self.act(|p| p.panel_pick_room(&slug), cx);
                        }
                    }
                    AdminSelect::Kind => {
                        if let Some(k) = BanKind::ALL.get(i).copied() {
                            self.act(
                                |p| {
                                    p.panel_ban_kind(k);
                                    Vec::new()
                                },
                                cx,
                            );
                        }
                    }
                }
            }
        }
        cx.notify();
    }

    /// The panel's fields follow it: made when it mounts (dropped when it
    /// goes), each set back to the model's value when that differs (the
    /// slug's lowercasing, the caps, the keep's clamp, a field cleared
    /// after its call), the selects synced.
    pub(super) fn sync_admin_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let panel = self
            .page()
            .and_then(|p| p.chat.as_ref())
            .and_then(|c| c.panel.as_ref().map(|p| (p.clone(), c.rooms.clone())));
        let Some(inputs) = self.inputs.as_mut() else {
            return;
        };
        let Some((panel, rooms)) = panel else {
            inputs.admin = None;
            return;
        };
        if inputs.admin.as_ref().map(|a| a.instance) != Some(panel.instance) {
            let mut fields = Vec::new();
            let mut subs = Vec::new();
            for f in Field::ALL {
                let placeholder = f.placeholder(panel.ban_kind);
                let on_change = move |this: &mut Self, text: String, cx: &mut Context<Self>| {
                    let differs = this
                        .page()
                        .and_then(|p| p.chat.as_ref())
                        .and_then(|c| c.panel.as_ref())
                        .is_some_and(|p| p.value(f) != text);
                    if differs {
                        this.act(
                            |p| {
                                p.panel_type(f, &text);
                                Vec::new()
                            },
                            cx,
                        );
                    }
                };
                if f == Field::AnnounceBody {
                    let e = cx.new(|cx| {
                        TextareaState::new(window, cx)
                            .rows(3)
                            .placeholder(placeholder)
                    });
                    subs.push(cx.subscribe_in(
                        &e,
                        window,
                        move |this: &mut Self, input, ev: &InputEvent, _, cx| {
                            if let InputEvent::Change = ev {
                                let text = input.read(cx).value().to_string();
                                on_change(this, text, cx);
                            }
                        },
                    ));
                    fields.push((f, FieldInput::Area(e)));
                } else {
                    let e = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
                    subs.push(cx.subscribe_in(
                        &e,
                        window,
                        move |this: &mut Self, input, ev: &InputEvent, _, cx| match ev {
                            InputEvent::Change => {
                                let text = input.read(cx).value().to_string();
                                on_change(this, text, cx);
                            }
                            // `onKeyDown` Enter (AdminPanel.tsx:770).
                            InputEvent::PressEnter { .. } if f == Field::Word => {
                                this.act(CommunityPage::panel_word_enter, cx)
                            }
                            _ => {}
                        },
                    ));
                    fields.push((f, FieldInput::Line(e)));
                }
            }
            inputs.admin = Some(AdminInputs {
                instance: panel.instance,
                fields,
                kind: panel.ban_kind,
                room_select: None,
                kind_select: None,
                open: None,
                _subs: subs,
            });
        }
        let Some(ai) = inputs.admin.as_mut() else {
            return;
        };
        let kind_changed = ai.kind != panel.ban_kind;
        ai.kind = panel.ban_kind;
        for (f, i) in &ai.fields {
            let value = panel.value(*f);
            match i {
                FieldInput::Line(e) => e.update(cx, |s, cx| {
                    if s.value().as_ref() != value {
                        s.set_value(value, window, cx);
                    }
                    if kind_changed && *f == Field::BanValue {
                        s.set_placeholder(panel.ban_kind.placeholder(), window, cx);
                    }
                }),
                FieldInput::Area(e) => e.update(cx, |s, cx| {
                    if s.value().as_ref() != value {
                        s.set_value(value, window, cx);
                    }
                }),
            }
        }
        // `border px-2 py-1 text-xs` (AdminPanel.tsx:437, :668): 28 px in
        // Chromium, which draws a select's line `normal` (Geist's 16 px at
        // 12 px) whatever its `line-height`, with 1 px of its own above and
        // below it (U16d2).
        let look = select::Look {
            pad_y: 4.,
            height: Some(SELECT_HEIGHT),
            list_min_width: 120.,
            priority: 2,
            ..select::Look::default()
        };
        let room_spec = select::Spec::new(
            select::Ids::new("community-admin-room"),
            rooms
                .iter()
                .map(|r| SharedString::from(r.name.clone().unwrap_or_default())),
            rooms.iter().position(|r| r.slug == panel.announce_room),
        )
        .open(ai.open == Some(AdminSelect::Room))
        .look(look);
        let kind_spec = select::Spec::new(
            select::Ids::new("community-admin-ban-kind"),
            BanKind::ALL.map(BanKind::as_str),
            BanKind::ALL.iter().position(|k| *k == panel.ban_kind),
        )
        .open(ai.open == Some(AdminSelect::Kind))
        // No `w-full` (AdminPanel.tsx:668): as wide as its widest option,
        // 58 px in Chromium as here (U16d2).
        .look(select::Look { fit: true, ..look });
        select::sync(&mut ai.room_select, Some(room_spec), cx);
        select::sync(&mut ai.kind_select, Some(kind_spec), cx);
    }

    fn admin_select(&self, which: AdminSelect, cx: &mut Context<Self>) -> AnyElement {
        let sel = self
            .inputs
            .as_ref()
            .and_then(|i| i.admin.as_ref())
            .and_then(|a| match which {
                AdminSelect::Room => a.room_select.as_ref(),
                AdminSelect::Kind => a.kind_select.as_ref(),
            });
        match sel {
            Some(s) => s.render(self.theme, cx, move |this: &mut Self, ans, _, cx| {
                this.admin_select_answer(which, ans, cx)
            }),
            None => div().into_any_element(),
        }
    }

    /// `rounded-md border bg-panel-2 px-2 py-1 text-xs` around a field
    /// (`compact`: 26 px tall, the announcement's three rows 58 px, U16d1;
    /// a one-line field centers its line when its row is taller, U16d2).
    /// Tab's focus scrolls the whole frame into the panel (U22k2c).
    fn admin_field(&self, f: Field, c: &Colors) -> scroll::FocusField {
        let input = self
            .inputs
            .as_ref()
            .and_then(|i| i.admin.as_ref())
            .and_then(|a| a.field(f));
        let line = matches!(input, Some(FieldInput::Line(_)));
        let el: AnyElement = match input {
            Some(FieldInput::Line(e)) => compact::line(Input::new(e))
                // The one field with an `aria-label` (AdminPanel.tsx:547);
                // the others are named by their placeholders.
                .when(f == Field::Keep, |i| {
                    i.aria_label("keep most-recent N messages")
                })
                .into_any_element(),
            // `rows={3}` (AdminPanel.tsx:446).
            Some(FieldInput::Area(e)) => compact::area(Textarea::new(e), 3).into_any_element(),
            None => div().into_any_element(),
        };
        let frame = if line {
            compact::line_frame(div())
        } else {
            compact::frame(div())
        };
        scroll::field(
            tag(
                frame
                    .w_full()
                    .rounded(px(6.))
                    .border_color(h(c.border))
                    .bg(h(c.panel_2))
                    .text_size(px(compact::TEXT))
                    .text_color(h(c.foreground))
                    .when(f.mono(), |d| d.font_family(fonts::MONO))
                    // `focus:ring-2 focus:ring-[var(--accent)]` (U22k5c1).
                    .map(|d| field_ring(d, self.ringed == Some(Ringed::Admin(f)), c)),
                f.id(),
            )
            .when(f == Field::AnnounceBody, tab_leaves)
            .child(el),
        )
    }

    /// The aside (AdminPanel.tsx:348).
    pub(super) fn admin_panel(
        &self,
        p: &CommunityPage,
        chat: &Chat,
        panel: &AdminPanel,
        scroll: &ScrollHandle,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let muted = h(c.muted);
        let panel_2 = h(c.panel_2);
        let fg = h(c.foreground);
        let close = hit("community-admin-close")
            .rounded(px(4.))
            .p(px(4.))
            .cursor_pointer()
            .hover(move |s| s.bg(panel_2).text_color(fg))
            .child(icon("X", 16., muted))
            .tooltip(tip("Close admin panel"))
            // AdminPanel.tsx:355-362: named by its `title`.
            .pressable(Role::Button, "Close admin panel", c.accent)
            .on_click(cx.listener(|this, _, _, cx| this.act(CommunityPage::panel_close, cx)))
            .control(false);
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(h(c.border))
            .px(px(16.))
            .py(px(12.))
            .child(tag(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    // `text-sm`: 14 px on a 20 px line (U16d3).
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(icon("ShieldCheck", 16., h(c.accent)))
                    .child("Admin"),
                "community-admin-title",
            ))
            .child(close);
        let body = div()
            .flex()
            .flex_col()
            .gap(px(24.))
            .px(px(16.))
            .py(px(16.))
            .child(self.kill_switch(chat, panel, c, cx))
            .child(self.announce(panel, c, cx))
            .child(self.open_channel(panel, c, cx))
            .child(self.room_ops(chat, panel, c, cx))
            .child(self.admin_members(p, chat, panel, c, cx))
            .child(self.bans(panel, c, cx))
            .child(self.banned_words(panel, c, cx));
        hit("community-admin-panel")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(360.))
            .h_full()
            .border_l_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .text_color(fg)
            .child(header)
            .child(
                div()
                    .id("community-admin-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .scroll_focus_into_view(scroll)
                    .child(body),
            )
    }

    /// The Community state section (AdminPanel.tsx:367).
    fn kill_switch(
        &self,
        chat: &Chat,
        panel: &AdminPanel,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let enabled = chat.community_state.enabled;
        let accent = h(c.accent);
        let busy = panel.kill_busy;
        let title = heading(
            "community-admin-kill-switch-heading",
            Some(if enabled { "Power" } else { "PowerOff" }),
            Some(accent),
            "Community state",
            c,
        );
        let disable_label = if busy {
            "Disabling\u{2026}"
        } else {
            "Kill switch \u{2014} disable community"
        };
        let enable_label = if busy {
            "Re-enabling\u{2026}"
        } else {
            "Re-enable community"
        };
        let mut s = hit("community-admin-kill-switch").child(title);
        if enabled {
            s = s
                .child(tag(
                    note(
                        "Live. Disabling shows every connected user an offline overlay until you re-enable. They stay connected so the flip-back is instant \u{2014} no reload needed.",
                        h(c.muted),
                    ),
                    "community-admin-kill-switch-note",
                ))
                .child(self.admin_field(Field::KillReason, c))
                .child(
                    button(
                        "community-admin-disable",
                        Some(("PowerOff", accent)),
                        disable_label,
                        busy,
                    )
                    .mt(px(8.))
                    .border_1()
                    .border_color(accent)
                    .bg(a(c.accent, 10.))
                    .text_color(accent)
                    // AdminPanel.tsx:391-399
                    .pressable(Role::Button, disable_label, c.accent)
                    .when(!busy, |d| {
                        let hover = a(c.accent, 20.);
                        d.hover(move |s| s.bg(hover))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(
                                    |p| {
                                        p.panel_ask_disable();
                                        Vec::new()
                                    },
                                    cx,
                                )
                            }))
                    })
                    .control(busy),
                );
        } else {
            s = s
                .child(tag(
                    note(&disabled_note(&chat.community_state), accent),
                    "community-admin-disabled-note",
                ))
                .child(
                    button(
                        "community-admin-enable",
                        Some(("Power", h(c.background))),
                        enable_label,
                        busy,
                    )
                    .bg(accent)
                    .text_color(h(c.background))
                    // AdminPanel.tsx:411-419
                    .pressable(Role::Button, enable_label, c.accent)
                    .when(!busy, |d| {
                        d.on_click(
                            cx.listener(|this, _, _, cx| this.act(CommunityPage::panel_enable, cx)),
                        )
                    })
                    .control(busy),
                );
        }
        s.children(error(&panel.kill_err, "community-admin-kill-error", c))
    }

    /// "Post as admin" (AdminPanel.tsx:432).
    fn announce(&self, panel: &AdminPanel, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let off = panel.announce_disabled();
        let label = if panel.announce_busy {
            "Sending\u{2026}"
        } else {
            "Send announcement"
        };
        hit("community-admin-announce")
            .child(heading(
                "community-admin-announce-heading",
                Some("Megaphone"),
                None,
                "Post as admin",
                c,
            ))
            .child(
                div()
                    .mb(px(8.))
                    .child(self.admin_select(AdminSelect::Room, cx)),
            )
            .child(
                div()
                    .pb(px(TEXTAREA_STRUT))
                    .child(self.admin_field(Field::AnnounceBody, c)),
            )
            .child(
                accent_wide("community-admin-announce-send", label, off, c)
                    // AdminPanel.tsx:452-459
                    .pressable(Role::Button, label, c.accent)
                    .when(!off, |d| {
                        d.on_click(
                            cx.listener(|this, _, _, cx| {
                                this.act(CommunityPage::panel_announce, cx)
                            }),
                        )
                    })
                    .control(off),
            )
            .children(error(
                &panel.announce_err,
                "community-admin-announce-error",
                c,
            ))
    }

    /// "Open channel" (AdminPanel.tsx:465).
    fn open_channel(
        &self,
        panel: &AdminPanel,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let off = panel.channel_disabled();
        let label = if panel.channel_busy {
            "Creating\u{2026}"
        } else {
            "Open channel"
        };
        let slug_err = panel
            .slug_error()
            .map(|e| tag(err_text(e, c), "community-admin-slug-error"));
        hit("community-admin-create-channel")
            .child(heading(
                "community-admin-create-channel-heading",
                Some("Hash"),
                None,
                "Open channel",
                c,
            ))
            .child(self.admin_field(Field::Slug, c))
            .children(slug_err)
            .child(div().mt(px(4.)).child(self.admin_field(Field::Name, c)))
            .child(div().mt(px(4.)).child(self.admin_field(Field::Desc, c)))
            .child(
                accent_wide("community-admin-channel-create", label, off, c)
                    // AdminPanel.tsx:496-508
                    .pressable(Role::Button, label, c.accent)
                    .when(!off, |d| {
                        d.on_click(cx.listener(|this, _, _, cx| {
                            this.act(CommunityPage::panel_create_channel, cx)
                        }))
                    })
                    .control(off),
            )
            .children(error(
                &panel.channel_err,
                "community-admin-channel-error",
                c,
            ))
    }

    /// "Room ops" (AdminPanel.tsx:523).
    fn room_ops(
        &self,
        chat: &Chat,
        panel: &AdminPanel,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let busy = panel.room_op_busy.is_some();
        let name = room_name(&chat.rooms, &panel.announce_room);
        let clear_label = if panel.room_op_busy == Some(RoomOp::Clear) {
            "Clearing\u{2026}"
        } else {
            "Clear all messages"
        };
        let compact_label = if panel.room_op_busy == Some(RoomOp::Compact) {
            "Compacting\u{2026}"
        } else {
            "Compact"
        };
        let clear = outline(
            "community-admin-clear",
            Some("Eraser"),
            clear_label,
            busy,
            c,
        )
        // AdminPanel.tsx:526-534
        .pressable(Role::Button, clear_label, c.accent)
        .when(!busy, |d| {
            d.on_click(cx.listener(|this, _, _, cx| {
                this.act(
                    |p| {
                        p.panel_ask_clear();
                        Vec::new()
                    },
                    cx,
                )
            }))
        })
        .control(busy);
        let compact = outline(
            "community-admin-compact",
            Some("Scissors"),
            compact_label,
            busy,
            c,
        )
        .flex_1()
        // AdminPanel.tsx:549-557
        .pressable(Role::Button, compact_label, c.accent)
        .when(!busy, |d| {
            d.on_click(cx.listener(|this, _, _, cx| {
                this.act(
                    |p| {
                        p.panel_ask_compact();
                        Vec::new()
                    },
                    cx,
                )
            }))
        })
        .control(busy);
        hit("community-admin-room-ops")
            .child(heading(
                "community-admin-room-ops-heading",
                None,
                None,
                "Room ops",
                c,
            ))
            .child(tag(
                room_note(
                    "Operates on ",
                    &name,
                    " (change the channel via the \u{201c}Post as admin\u{201d} selector above).",
                    c,
                ),
                "community-admin-room-ops-note",
            ))
            .child(clear)
            .child(
                div()
                    .mt(px(8.))
                    .flex()
                    .gap(px(4.))
                    .child(div().w(px(80.)).child(self.admin_field(Field::Keep, c)))
                    .child(compact),
            )
            .children(error(&panel.room_op_err, "community-admin-room-error", c))
    }

    /// "Members" (AdminPanel.tsx:577).
    fn admin_members(
        &self,
        p: &CommunityPage,
        chat: &Chat,
        panel: &AdminPanel,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let muted = h(c.muted);
        let panel_2 = h(c.panel_2);
        let fg = h(c.foreground);
        let busy = panel.members_busy;
        let refresh = hit("community-admin-members-refresh")
            .ml_auto()
            .rounded(px(4.))
            .p(px(2.))
            .when(busy, |d| d.opacity(0.4))
            // `animate-spin` while the members load (AdminPanel.tsx:579-583).
            .child(if busy {
                super::spinning_icon("RefreshCw", 12., muted, "community-admin-members-spin")
            } else {
                icon("RefreshCw", 12., muted)
            })
            .tooltip(tip("Refresh"))
            // AdminPanel.tsx:571-584: named by its `title`.
            .pressable(Role::Button, "Refresh", c.accent)
            .when(!busy, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(panel_2).text_color(fg))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.act(CommunityPage::panel_refresh_members, cx)
                    }))
            })
            .control(busy);
        let name = room_name(&chat.rooms, &panel.announce_room);
        let mut list = div().flex().flex_col().gap(px(4.));
        if panel.members.as_ref().is_some_and(Vec::is_empty) && !busy {
            list = list.child(tag(
                small("Nobody connected and no posters yet.", muted),
                "community-admin-members-empty",
            ));
        }
        if panel.members.is_none() && busy {
            list = list.child(tag(
                small("Loading\u{2026}", muted),
                "community-admin-members-loading",
            ));
        }
        let now = p.now();
        let tz = self.tz;
        for m in panel.members.iter().flatten() {
            let lurker = m.is_lurker();
            let label = stats_label(m, now);
            let title: SharedString = match tz {
                Some(z) => stats_title(m, &panel.announce_room, &z),
                None => stats_title(m, &panel.announce_room, &chrono::Local),
            }
            .into();
            let online = m.online;
            let dot = hit(format!("community-admin-member-dot-{}", m.nick))
                .size(px(6.))
                .flex_none()
                .rounded_full()
                .bg(if online { h(c.accent) } else { h(c.border) })
                .tooltip(tip(if online { "Online" } else { "Offline" }));
            let nick = div()
                .min_w_0()
                .truncate()
                .font_family(fonts::MONO)
                .when(lurker, |d| d.text_color(muted).italic())
                .child(m.nick.clone());
            let stats = hit(format!("community-admin-member-stats-{}", m.nick))
                .font_family(fonts::MONO)
                .text_size(px(10.))
                .text_color(muted)
                .child(label)
                .tooltip(tip(title));
            let peer = m.nick.clone();
            let dm_title: SharedString = format!("Direct message {}", m.nick).into();
            let accent = h(c.accent);
            let panel_bg = h(c.panel);
            let dm = hit(format!("community-admin-member-dm-{}", m.nick))
                .ml_auto()
                .rounded(px(4.))
                .p(px(2.))
                .cursor_pointer()
                .hover(move |s| s.bg(panel_bg).text_color(accent))
                .child(icon("MessageSquare", 12., muted))
                .tooltip(tip(dm_title.clone()))
                // AdminPanel.tsx:643-651: named by its `title`.
                .pressable(Role::Button, dm_title, c.accent)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(t) = this.page().and_then(|p| p.select_nick(&peer)) {
                        this.act(|p| p.open_dm(Some(t)), cx);
                    }
                }))
                .control(false);
            list = list.child(
                row(format!("community-admin-member-{}", m.nick), c)
                    .child(dot)
                    .child(nick)
                    .child(stats)
                    .child(dm),
            );
        }
        hit("community-admin-members")
            .child(tag(
                div()
                    .mb(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(icon("Users", 14., muted))
                    .child(tag(
                        label_text("Members", c),
                        "community-admin-members-heading-label",
                    ))
                    .child(refresh),
                "community-admin-members-heading",
            ))
            .child(tag(
                room_note(
                    "Connected users + posters in ",
                    &name,
                    ". Green dot = currently online; italic = lurking (connected but never posted). Change the room via the \u{201c}Post as admin\u{201d} selector above.",
                    c,
                ),
                "community-admin-members-note",
            ))
            .child(list)
    }

    /// "Bans" (AdminPanel.tsx:655).
    fn bans(&self, panel: &AdminPanel, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let muted = h(c.muted);
        let off = panel.ban_disabled();
        let purge = panel.ban_purge;
        let accent = h(c.accent);
        let check = div()
            .size(px(12.))
            .flex_none()
            .rounded(px(2.))
            .border_1()
            .border_color(if purge { accent } else { h(c.border) })
            .when(purge, |d| {
                d.bg(accent)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon("Check", 10., h(c.background)))
            });
        let purge_row = hit("community-admin-ban-purge")
            .mt(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .cursor_pointer()
            .text_size(px(11.))
            // `text-[11px]` sets no line: the page's `line-height: 1.5`
            // (Tailwind's preflight), 16.5 px (U16d2).
            .line_height(px(16.5))
            .text_color(muted)
            .child(check)
            .child("Also delete this user\u{2019}s previous messages")
            // The `<label>` around the checkbox (AdminPanel.tsx:686-695).
            .pressable(
                Role::CheckBox,
                "Also delete this user\u{2019}s previous messages",
                c.accent,
            )
            .on_click(cx.listener(|this, _, _, cx| {
                this.act(
                    |p| {
                        p.panel_toggle_purge();
                        Vec::new()
                    },
                    cx,
                )
            }))
            .toggle(purge)
            .control(false);
        let add_label = if panel.ban_busy {
            "Banning\u{2026}"
        } else {
            "Add ban"
        };
        let add = outline("community-admin-ban-add", None, add_label, off, c)
            .mt(px(8.))
            // AdminPanel.tsx:696-703
            .pressable(Role::Button, add_label, c.accent)
            .when(!off, |d| {
                d.on_click(cx.listener(|this, _, _, cx| this.act(CommunityPage::panel_add_ban, cx)))
            })
            .control(off);
        let note = panel
            .purged_note()
            .map(|n| tag(small(&n, muted).mt(px(4.)), "community-admin-ban-purged"));
        // `mt-3` (AdminPanel.tsx:715): while the bans load the `<ul>` is
        // empty, and CSS collapses its margin into the 24 px below the
        // section (`space-y-6`, :365), so it adds nothing (U16d3).
        let mut list = div()
            .when(panel.bans.is_some(), |d| d.mt(px(12.)))
            .flex()
            .flex_col()
            .gap(px(4.));
        if panel.bans.as_ref().is_some_and(Vec::is_empty) {
            list = list.child(tag(small("No bans.", muted), "community-admin-bans-empty"));
        }
        for b in panel.bans.iter().flatten() {
            let id = b.id.clone();
            list = list.child(
                row(format!("community-admin-ban-{}", b.id), c)
                    .child(
                        // `font-mono text-[10px] uppercase tracking-wider`
                        // (AdminPanel.tsx:724, U16d4).
                        tag(
                            div()
                                .font_family(fonts::MONO)
                                .text_size(px(10.))
                                .text_color(muted)
                                .child(tracked(b.kind.to_uppercase(), TRACKING_WIDER)),
                            format!("community-admin-ban-{}-kind", b.id),
                        ),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(fonts::MONO)
                            .child(b.value.clone()),
                    )
                    .children(b.reason.as_ref().map(|r| {
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(10.))
                            .text_color(muted)
                            .child(format!("\u{2014} {r}"))
                    }))
                    .child(
                        // AdminPanel.tsx:733-740: named by its `title`.
                        trash(format!("community-admin-ban-lift-{}", b.id), "Lift ban", c)
                            .pressable(Role::Button, "Lift ban", c.accent)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.act(|p| p.panel_lift_ban(&id), cx)
                            }))
                            .control(false),
                    ),
            );
        }
        hit("community-admin-bans")
            .child(heading(
                "community-admin-bans-heading",
                None,
                None,
                "Bans",
                c,
            ))
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(
                        div()
                            .flex_none()
                            .child(self.admin_select(AdminSelect::Kind, cx)),
                    )
                    // A flex row stretches the field to the select's 28 px
                    // (AdminPanel.tsx:664-678, U16d2).
                    .child(
                        div()
                            .flex_1()
                            .flex()
                            .child(self.admin_field(Field::BanValue, c)),
                    ),
            )
            .child(
                div()
                    .mt(px(4.))
                    .child(self.admin_field(Field::BanReason, c)),
            )
            .child(purge_row)
            .child(add)
            .children(error(&panel.ban_err, "community-admin-ban-error", c))
            .children(note)
            .child(list)
    }

    /// "Banned words" (AdminPanel.tsx:752).
    fn banned_words(
        &self,
        panel: &AdminPanel,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let muted = h(c.muted);
        let off = panel.word_disabled();
        let add = hit("community-admin-word-add")
            .flex()
            .items_center()
            .rounded(px(6.))
            .bg(h(c.accent))
            .px(px(8.))
            .py(px(4.))
            .child(icon("Plus", 14., h(c.background)))
            .tooltip(tip("Add"))
            .when(off, |d| d.opacity(0.4))
            // AdminPanel.tsx:766-776: named by its `title`.
            .pressable(Role::Button, "Add", c.accent)
            .when(!off, |d| {
                d.cursor_pointer().on_click(
                    cx.listener(|this, _, _, cx| this.act(CommunityPage::panel_add_word, cx)),
                )
            })
            .control(off);
        let mut list = div().mt(px(12.)).flex().flex_col().gap(px(4.));
        if panel.words.as_ref().is_some_and(Vec::is_empty) {
            list = list.child(tag(
                small("No words filtered.", muted),
                "community-admin-words-empty",
            ));
        }
        for w in panel.words.iter().flatten() {
            let word = w.word.clone();
            list = list.child(
                row(format!("community-admin-word-{}", w.word), c)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_family(fonts::MONO)
                            .child(w.word.clone()),
                    )
                    .child(
                        trash(
                            format!("community-admin-word-remove-{}", w.word),
                            "Remove",
                            c,
                        )
                        // AdminPanel.tsx:795-802: named by its `title`.
                        .pressable(Role::Button, "Remove", c.accent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.act(|p| p.panel_remove_word(&word), cx)
                        }))
                        .control(false),
                    ),
            );
        }
        hit("community-admin-banned-words")
            .child(heading(
                "community-admin-banned-words-heading",
                Some("Filter"),
                None,
                "Banned words",
                c,
            ))
            .child(tag(
                note(
                    "Case-insensitive substring match. Applies to channel posts only \u{2014} DMs aren\u{2019}t filtered.",
                    muted,
                ),
                "community-admin-banned-words-note",
            ))
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(div().flex_1().child(self.admin_field(Field::Word, c)))
                    .child(add),
            )
            .children(error(&panel.word_err, "community-admin-word-error", c))
            .child(list)
    }
}

// ---- small pieces -------------------------------------------------------------------

/// `text-xs font-medium uppercase tracking-wider text-muted`, on `text-xs`'s
/// 16 px line (U16d3), its letters `0.05em` apart (U16d4).
fn label_text(text: &str, c: &Colors) -> Div {
    div()
        .text_size(px(12.))
        .line_height(px(compact::LINE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(h(c.muted))
        .child(tracked(text.to_uppercase(), TRACKING_WIDER))
}

/// A section's `h3`, tagged `selector`: an optional icon (muted unless
/// colored), the label (tagged `<selector>-label`).
fn heading(
    selector: &str,
    icon_name: Option<&str>,
    color: Option<gpui_kit::Hsla>,
    text: &str,
    c: &Colors,
) -> Div {
    let h3 = div()
        .mb(px(8.))
        .flex()
        .items_center()
        .gap(px(6.))
        .children(icon_name.map(|n| icon(n, 14., color.unwrap_or(h(c.muted)))))
        .child(tag(label_text(text, c), format!("{selector}-label")));
    tag(h3, selector)
}

/// `mb-2 text-[10px]`, on its 15 px line.
fn note(text: &str, color: gpui_kit::Hsla) -> Div {
    div()
        .mb(px(8.))
        .text_size(px(10.))
        .line_height(px(LINE_10))
        .text_color(color)
        .child(text.to_owned())
}

/// `text-[10px]` in `color`, on its 15 px line.
fn small(text: &str, color: gpui_kit::Hsla) -> Div {
    div()
        .text_size(px(10.))
        .line_height(px(LINE_10))
        .text_color(color)
        .child(text.to_owned())
}

/// `mt-1 text-[10px] text-accent`.
fn err_text(text: &str, c: &Colors) -> Div {
    small(text, h(c.accent)).mt(px(4.))
}

fn error(e: &Option<String>, selector: &str, c: &Colors) -> Option<Div> {
    e.as_ref().map(|e| tag(err_text(e, c), selector))
}

/// A muted note naming the room in mono, `font-mono text-foreground`
/// (AdminPanel.tsx:521, :588, U16d5), on the note's 15 px line (the mono
/// run's line is the same 15 px in Chromium).
fn room_note(before: &str, room: &str, after: &str, c: &Colors) -> Div {
    let muted = h(c.muted);
    div()
        .mb(px(8.))
        .text_size(px(10.))
        .line_height(px(LINE_10))
        .text_color(muted)
        .child(super::rich(
            &[(before, false), (room, true), (after, false)],
            muted,
            h(c.foreground),
        ))
}

/// A button's shape: `flex w-full items-center justify-center gap-1.5
/// rounded-md py-1 text-xs font-medium`, `opacity-40` when disabled: 24 px
/// tall on `text-xs`'s 16 px line, 26 px with a border (U16d2).
fn button(
    id: &str,
    icon_of: Option<(&str, gpui_kit::Hsla)>,
    label: &str,
    off: bool,
) -> Stateful<Div> {
    hit(id)
        .flex()
        .w_full()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(px(6.))
        .py(px(4.))
        .text_size(px(12.))
        .line_height(px(compact::LINE))
        .font_weight(FontWeight::MEDIUM)
        .when(off, |d| d.opacity(0.4))
        .when(!off, |d| d.cursor_pointer())
        .children(icon_of.map(|(n, color)| icon(n, 14., color)))
        .child(label.to_owned())
}

/// `bg-accent text-background` across the section.
fn accent_wide(id: &str, label: &str, off: bool, c: &Colors) -> Stateful<Div> {
    button(id, None, label, off)
        .mt(px(8.))
        .bg(h(c.accent))
        .text_color(h(c.background))
}

/// `border border-border hover:bg-panel-2`: 26 px tall (U16d2).
fn outline(id: &str, icon_name: Option<&str>, label: &str, off: bool, c: &Colors) -> Stateful<Div> {
    let hover = h(c.panel_2);
    let fg = h(c.foreground);
    let b = hit(id)
        .flex()
        .w_full()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .py(px(4.))
        .text_size(px(12.))
        .line_height(px(compact::LINE))
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .children(icon_name.map(|n| icon(n, 14., fg)))
        .child(label.to_owned());
    if off {
        b.opacity(0.4)
    } else {
        b.cursor_pointer().hover(move |s| s.bg(hover))
    }
}

/// A list row: `flex items-center gap-2 rounded-md border bg-panel-2 px-2
/// py-1 text-xs`, 26 px tall on its 16 px line (U16d2).
fn row(id: String, c: &Colors) -> Stateful<Div> {
    hit(id)
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel_2))
        .px(px(8.))
        .py(px(4.))
        .text_size(px(12.))
        .line_height(px(compact::LINE))
}

/// A row's trash button (`ml-auto ... hover:text-accent`).
fn trash(id: String, title: &'static str, c: &Colors) -> Stateful<Div> {
    let hover = h(c.panel);
    let accent = h(c.accent);
    hit(id)
        .ml_auto()
        .rounded(px(4.))
        .p(px(2.))
        .cursor_pointer()
        .hover(move |s| s.bg(hover).text_color(accent))
        .child(icon("Trash2", 12., h(c.muted)))
        .tooltip(tip(title))
}
