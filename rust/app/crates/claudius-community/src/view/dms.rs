//! The direct messages on screen (U16b): the rail's "Direct messages"
//! list and its "+" (CommunityChat.tsx:254-327), `DMThread` in place of the
//! room's column, and `NewDMModal`.

use claudius_a11y::{A11yExt as _, A11yExtra, FocusScroll as _, Pressable as _, Role, tab_leaves};
use gpui_kit::component::input::{Input, Textarea};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, Context, Div, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    Stateful, StatefulInteractiveElement as _, Styled, div, px, relative,
};

use super::{
    Colors, CommunityScreen, Control, Finish as _, Ringed, field_ring, h, hit, icon, message_body,
    older_label, tag, tip,
};
use crate::dms::{Dm, NewDm};
use crate::page::{Chat, CommunityPage};
use claudius_gpui_theme::fonts;
use claudius_gpui_theme::tracking::{TRACKING_WIDER, tracked};

impl CommunityScreen {
    /// The "+" (`community-dm-new`): disabled (`opacity-40`) unless
    /// configured.
    pub(super) fn new_dm_button(
        &self,
        p: &CommunityPage,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Control {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let panel_2 = h(c.panel_2);
        let on = p.dms_configured();
        div()
            .id("community-dm-new")
            .debug_selector(|| "community-dm-new".into())
            .group("community-dm-new")
            .rounded(px(4.))
            .p(px(2.))
            .when(!on, |d| d.opacity(0.4))
            // CommunityChat.tsx:266: `title="New direct message"` (it is only
            // disabled under the nickname picker, which covers it).
            .tooltip(tip("New direct message"))
            // CommunityChat.tsx:262-271: named by its `title`.
            .pressable(Role::Button, "New direct message", c.accent)
            .when(on, |d| {
                d.cursor_pointer()
                    .hover(move |s| s.bg(panel_2))
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.act(
                            |p| {
                                p.open_new_dm();
                                Vec::new()
                            },
                            cx,
                        )
                    }))
            })
            .child(
                div()
                    .when(on, |d| {
                        d.group_hover("community-dm-new", move |s| s.text_color(fg))
                    })
                    .child(icon("MessageSquarePlus", 14., muted)),
            )
            .control(!on)
    }

    /// The conversation list (`community-dm-list`): the empty line, or a
    /// row per peer (`@peer`, U16c's unread badge, the last message).
    pub(super) fn dm_list(&self, chat: &Chat, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let panel_2 = h(c.panel_2);
        let d = &chat.dms;
        let mut list = tag(div().px(px(8.)).pb(px(8.)), "community-dm-list");
        if d.conversations.is_empty() {
            list = list.child(tag(
                div()
                    .px(px(8.))
                    .py(px(4.))
                    .text_size(px(10.))
                    .text_color(muted)
                    .child("No DMs yet. Start one with the \u{201c}+\u{201d} above."),
                "community-dm-none",
            ));
        }
        for conv in &d.conversations {
            let current = d.is_current(&conv.peer_nick);
            let unread = d.unread(&conv.peer_nick);
            let peer = conv.peer_nick.clone();
            // The button's text (CommunityChat.tsx:292-317): `@peer`, the
            // unread count, the preview.
            let mut name = format!("@{}", conv.peer_nick);
            if unread > 0 {
                name.push_str(&format!(" {unread}"));
            }
            let preview = conv.preview();
            if !preview.trim().is_empty() {
                name.push(' ');
                name.push_str(&preview);
            }
            let badge = (unread > 0).then(|| {
                tag(
                    div()
                        .flex_none()
                        .rounded_full()
                        .bg(h(c.accent))
                        .px(px(6.))
                        .text_size(px(10.))
                        .line_height(px(16.))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(gpui_kit::white())
                        .child(unread.to_string()),
                    format!("community-dm-unread-{}", conv.peer_nick),
                )
            });
            let row = hit(format!("community-dm-conv-{}", conv.peer_nick))
                .w_full()
                .rounded(px(4.))
                .px(px(8.))
                .py(px(4.))
                .text_size(px(12.))
                .cursor_pointer()
                .map(|r| {
                    if current {
                        r.bg(panel_2).text_color(fg)
                    } else {
                        r.text_color(muted)
                            .hover(move |s| s.bg(panel_2).text_color(fg))
                    }
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(8.))
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .font_family(fonts::MONO)
                                .child(format!("@{}", conv.peer_nick)),
                        )
                        .children(badge),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(10.))
                        .text_color(muted)
                        .child(conv.preview()),
                )
                .pressable(Role::Button, name, c.accent)
                .on_click(cx.listener(move |this, _, _, cx| {
                    let p = peer.clone();
                    this.act(|page| page.open_dm(Some(p)), cx)
                }))
                .control(false);
            list = list.child(row);
        }
        list
    }

    /// `DMThread` (`community-dm-thread`): the header (back, `@peer`,
    /// "direct message", the nick), the messages and the composer.
    pub(super) fn dm_thread(
        &mut self,
        p: &CommunityPage,
        chat: &Chat,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let panel_2 = h(c.panel_2);
        let d = &chat.dms;
        let peer = d.current_peer.clone().unwrap_or_default();
        let nick_label = match p.nick() {
            Some(n) => format!("you: {n}"),
            None => "no nickname".to_owned(),
        };
        let header = div()
            .flex()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(h(c.border))
            .px(px(16.))
            .py(px(8.))
            .child(
                div()
                    .flex()
                    .min_w_0()
                    .items_center()
                    .gap(px(8.))
                    .child(
                        hit("community-dm-back")
                            .rounded(px(4.))
                            .p(px(4.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(panel_2))
                            .child(icon("ArrowLeft", 16., muted))
                            // DMThread.tsx:85: `title="Back to channels"`.
                            .tooltip(tip("Back to channels"))
                            // DMThread.tsx:82-90: named by its `title`.
                            .pressable(Role::Button, "Back to channels", c.accent)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.act(|p| p.open_dm(None), cx)),
                            )
                            .control(false),
                    )
                    .child(tag(
                        div()
                            .font_family(fonts::MONO)
                            .text_size(px(14.))
                            .text_color(fg)
                            .child(format!("@{peer}")),
                        "community-dm-peer",
                    ))
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(muted)
                            .child("direct message"),
                    ),
            )
            .child(tag(
                div()
                    .font_family(fonts::MONO)
                    .text_size(px(12.))
                    .text_color(muted)
                    .child(nick_label),
                "community-dm-nick-label",
            ));
        let list = self.dm_messages(p, chat, &peer, c, cx);
        let composer = self.dm_composer(p, chat, c, cx);
        hit("community-dm-thread")
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(header)
            .child(list)
            .child(composer)
    }

    fn dm_messages(
        &mut self,
        p: &CommunityPage,
        chat: &Chat,
        peer: &str,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> super::stick::List {
        // DMThread.tsx:39-62, as the channel's list (U16a1): a thread that
        // opens follows its bottom; another peer keeps the mounted thread.
        if !self.drawn.dm {
            self.dm_stick.reset();
        }
        self.drawing.dm = true;
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let panel_2 = h(c.panel_2);
        let d = &chat.dms;
        let mut content = div().flex().flex_col();
        if d.has_more {
            let loading = d.loading_older;
            content = content.child(
                div().mb(px(12.)).flex().justify_center().child(
                    hit("community-dm-load-older")
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel))
                        .px(px(12.))
                        .py(px(4.))
                        .text_size(px(12.))
                        .text_color(muted)
                        .when(loading, |b| b.opacity(0.5))
                        .child(older_label(loading))
                        // DMThread.tsx:111-119
                        .pressable(Role::Button, older_label(loading), c.accent)
                        .when(!loading, |b| {
                            b.cursor_pointer()
                                .hover(move |s| s.bg(panel_2).text_color(fg))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.act(CommunityPage::load_older_dms, cx)
                                }))
                        })
                        .control(loading),
                ),
            );
        }
        if d.messages.is_empty() {
            content = content.child(tag(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .py(px(24.))
                    .text_size(px(14.))
                    .text_color(muted)
                    .child(format!("No messages yet. Say hi to @{peer}.")),
                "community-dm-empty",
            ));
        } else {
            let now = (self.clock)();
            let mut rows = div().flex().flex_col().gap(px(8.));
            for m in &d.messages {
                // `!!dms.nick && m.fromNick === dms.nick` (case-sensitive).
                let own = p.nick().is_some_and(|n| m.from_nick == n);
                rows = rows.child(self.dm_row(m, own, now, c, cx));
            }
            content = content.child(rows);
        }
        let list = hit("community-dm-messages")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(16.))
            .py(px(12.))
            // As the channel's list (U22k2, U22k2a): a control Tab focuses
            // is scrolled into view, a `scroll` event the stick reads too.
            .scroll_focus_into_view(&self.dm_scroll)
            .child(self.dm_stick.content(content))
            .keyboard_scroll(self.theme);
        self.dm_stick.list(&self.dm_scroll, list)
    }

    /// `DMRow`: own DMs to the right, a deleted one dashed with "deleted".
    fn dm_row(
        &self,
        m: &Dm,
        own: bool,
        now: f64,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let muted = h(c.muted);
        let deleted = m.is_deleted();
        let time = match &self.tz {
            Some(tz) => crate::types::format_time(now, m.created_at, tz),
            None => crate::types::format_time(now, m.created_at, &chrono::Local),
        };
        let header = div()
            .mb(px(2.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.))
            .text_color(muted)
            .child(
                div()
                    .font_family(fonts::MONO)
                    .font_weight(FontWeight::MEDIUM)
                    .map(|n| {
                        if deleted {
                            n.text_color(muted).line_through()
                        } else {
                            n.text_color(h(c.foreground))
                        }
                    })
                    .child(m.from_nick.clone()),
            )
            .child(div().font_family(fonts::MONO).child(time));
        let body: AnyElement = if deleted {
            tag(
                div()
                    .text_size(px(14.))
                    .italic()
                    .text_color(muted)
                    .child("deleted"),
                format!("community-dm-deleted-{}", m.id),
            )
            .into_any_element()
        } else {
            message_body(&m.id, &m.body, c, cx)
        };
        let bubble = tag(div(), format!("community-dm-bubble-{}", m.id))
            .max_w(relative(0.78))
            .rounded(px(16.))
            .border_1()
            .border_color(h(c.border))
            .px(px(12.))
            .py(px(8.))
            .map(|b| {
                if deleted {
                    b.border_dashed()
                } else if own {
                    b.bg(h(c.panel_2))
                } else {
                    b.bg(h(c.panel))
                }
            })
            .child(header)
            .child(body);
        hit(format!("community-dm-{}", m.id))
            .flex()
            .w_full()
            .map(|r| {
                if own && !deleted {
                    r.justify_end()
                } else {
                    r.justify_start()
                }
            })
            .child(bubble)
    }

    fn dm_composer(
        &self,
        p: &CommunityPage,
        chat: &Chat,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let send_off = p.dm_send_disabled();
        let enabled = p.dms_configured();
        let field: AnyElement = match &self.inputs {
            Some(i) => tag(
                div()
                    .flex_1()
                    .min_w_0()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel_2))
                    // (the box pads its text itself: `px-2 py-1` there)
                    .when(!enabled, |d| d.opacity(0.5))
                    // DMThread.tsx:152 (U22k5c1).
                    .map(|d| field_ring(d, self.ringed == Some(Ringed::Dm), c)),
                "community-dm-composer",
            )
            .map(tab_leaves)
            .child(
                Textarea::new(&i.dm)
                    .appearance(false)
                    .disabled(!enabled)
                    .text_size(px(14.)),
            )
            .into_any_element(),
            None => div().flex_1().into_any_element(),
        };
        let err = chat
            .dms
            .thread
            .as_ref()
            .and_then(|t| t.send_err.clone())
            .map(|e| {
                tag(
                    div()
                        .mt(px(4.))
                        .text_size(px(10.))
                        .text_color(h(c.accent))
                        .child(e),
                    "community-dm-error",
                )
            });
        div()
            .border_t_1()
            .border_color(h(c.border))
            .px(px(12.))
            .py(px(8.))
            .child(
                div().flex().items_end().gap(px(8.)).child(field).child(
                    hit("community-dm-send")
                        .flex_none()
                        .rounded(px(6.))
                        .bg(h(c.accent))
                        .p(px(6.))
                        .when(send_off, |d| d.opacity(0.4))
                        .child(icon("Send", 16., h(c.background)))
                        // DMThread.tsx:155-162: an icon with no `title` and
                        // no `aria-label`, so it has no name there either.
                        .pressable(Role::Button, "", c.accent)
                        .when(!send_off, |d| {
                            d.cursor_pointer().on_click(
                                cx.listener(|this, _, _, cx| this.act(CommunityPage::send_dm, cx)),
                            )
                        })
                        .control(send_off),
                ),
            )
            .children(err)
    }

    /// `NewDMModal` (`community-new-dm-modal`): a click on the backdrop
    /// closes it, one on the card doesn't.
    pub(super) fn new_dm_modal(
        &self,
        m: &NewDm,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> A11yExtra<Stateful<Div>> {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let panel_2 = h(c.panel_2);
        let inputs = self.inputs.as_ref().and_then(|i| i.new_dm.as_ref());
        // NewDMModal.tsx:91, :108: each with its focus ring (U22k5c1).
        let field = |d: Div, selector: &str, ring: Ringed| {
            tag(
                field_ring(
                    d.mt(px(4.))
                        .w_full()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel_2)),
                    self.ringed == Some(ring),
                    c,
                ),
                selector,
            )
        };
        // `block text-[11px] uppercase tracking-wider text-muted`
        // (NewDMModal.tsx:83, :94), the letters `0.05em` apart (U16d4). The
        // text is tagged `selector` in a row of its own, so its box is the
        // text's, not the card's width.
        let label = |selector: &str, text: &str| {
            div().flex().text_size(px(11.)).text_color(muted).child(tag(
                div().child(tracked(text.to_uppercase(), TRACKING_WIDER)),
                selector,
            ))
        };
        let peer: AnyElement = match inputs {
            Some(n) => field(
                div().font_family(fonts::MONO),
                "community-new-dm-peer",
                Ringed::NewDmPeer,
            )
            .child(Input::new(&n.peer).appearance(false).text_size(px(14.)))
            .into_any_element(),
            None => div().into_any_element(),
        };
        let body: AnyElement = match inputs {
            Some(n) => tab_leaves(field(div(), "community-new-dm-body", Ringed::NewDmBody))
                .child(Textarea::new(&n.body).appearance(false).text_size(px(14.)))
                .into_any_element(),
            None => div().into_any_element(),
        };
        let err = m.err.clone().map(|e| {
            tag(
                div()
                    .mt(px(4.))
                    .text_size(px(10.))
                    .text_color(h(c.accent))
                    .child(e),
                "community-new-dm-error",
            )
        });
        let send_off = m.send_disabled();
        let send_label = if m.busy { "Sending\u{2026}" } else { "Send" };
        let card = hit("community-new-dm-card")
            .w(px(448.))
            .max_w(relative(1.))
            .rounded(px(16.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .p(px(20.))
            // `e.stopPropagation()`: the backdrop's close doesn't fire (the
            // card hides the backdrop from the pointer).
            .occlude()
            .child(
                div()
                    .mb(px(12.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .text_size(px(14.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(fg)
                            .child(icon("MessageSquarePlus", 16., h(c.accent)))
                            .child("New direct message"),
                    )
                    .child(
                        hit("community-new-dm-close")
                            .rounded(px(4.))
                            .p(px(4.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(panel_2))
                            .child(icon("X", 16., muted))
                            // NewDMModal.tsx:78: `title="Close"`.
                            .tooltip(tip("Close"))
                            // NewDMModal.tsx:74-81: named by its `title`.
                            .pressable(Role::Button, "Close", c.accent)
                            .when_some(inputs, |d, n| d.track_focus(&n.close))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.act(
                                    |p| {
                                        p.close_new_dm();
                                        Vec::new()
                                    },
                                    cx,
                                )
                            }))
                            .control(false),
                    ),
            )
            .child(label("community-new-dm-peer-label", "To"))
            .child(peer)
            .child(label("community-new-dm-body-label", "Message").mt(px(12.)))
            .child(body)
            .children(err)
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        hit("community-new-dm-cancel")
                            .rounded(px(6.))
                            .border_1()
                            .border_color(h(c.border))
                            .px(px(12.))
                            .py(px(4.))
                            .text_size(px(12.))
                            .text_color(fg)
                            .cursor_pointer()
                            .hover(move |s| s.bg(panel_2))
                            .child("Cancel")
                            // NewDMModal.tsx:113-119
                            .pressable(Role::Button, "Cancel", c.accent)
                            .when_some(inputs, |d, n| d.track_focus(&n.cancel))
                            .on_click(cx.listener(|this, _, _, cx| {
                                cx.stop_propagation();
                                this.act(
                                    |p| {
                                        p.close_new_dm();
                                        Vec::new()
                                    },
                                    cx,
                                )
                            }))
                            .control(false),
                    )
                    .child(
                        hit("community-new-dm-send")
                            .rounded(px(6.))
                            .bg(h(c.accent))
                            .px(px(12.))
                            .py(px(4.))
                            .text_size(px(12.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(h(c.background))
                            .when(send_off, |d| d.opacity(0.4))
                            .child(send_label)
                            // NewDMModal.tsx:120-128
                            .pressable(Role::Button, send_label, c.accent)
                            .when_some(inputs, |d, n| {
                                d.track_focus(&n.send.clone().tab_stop(!send_off))
                            })
                            .when(!send_off, |d| {
                                d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.act(CommunityPage::submit_new_dm, cx)
                                }))
                            })
                            .control(send_off),
                    ),
            );
        div()
            .id("community-new-dm-modal")
            .debug_selector(|| "community-new-dm-modal".into())
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui_kit::black().opacity(0.5))
            .p(px(16.))
            .occlude()
            // `role="dialog" aria-modal="true"` on the backdrop, with no
            // name (NewDMModal.tsx:58-63). Its click-to-close is not a
            // control.
            .role(Role::Dialog)
            .on_click(cx.listener(|this, _, _, cx| {
                this.act(
                    |p| {
                        p.close_new_dm();
                        Vec::new()
                    },
                    cx,
                )
            }))
            .child(card)
            .a11y_modal(true)
    }
}
