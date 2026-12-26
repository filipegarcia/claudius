//! Cross-session peer message header (`components/chat/PeerMessageHeader.tsx`,
//! U21p5): the collapsed one-line preview + expand toggle, the `↗` open-sender
//! link, and the hover tooltip explaining what a peer message is and showing
//! the lazily-resolved sender metadata.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use claudius_a11y::{A11yExt as _, Pressable as _, Ring, Role as AxRole};
use claudius_client::effect::FetchOutcome;
use claudius_gpui_theme::fonts;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, ClickEvent, Context, ElementId, FontWeight,
    InteractiveElement as _, IntoElement, ParentElement as _, Render, SharedString,
    StatefulInteractiveElement as _, Styled as _, Subscription, WeakEntity, Window, div, px,
};

use super::{Colors, RowAction, TranscriptView, h, icon, spinning_icon};
use crate::peer_source::{
    self, PeerLookup, PeerLookupState, PeerSourceInfo, PeerSourceTarget, PeerTooltipContent,
    SOURCE_TTL_MS,
};
use crate::rows::{PeerRow, Row, Toggle, UserRow};
use crate::source::NO_TRANSPORT;

type Press = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

struct PeerCacheEntry {
    state: PeerLookupState,
    fetched_at: Option<Instant>,
    /// A click on `↗` arrived while this lookup was in flight.
    pending_open: bool,
    /// uuids waiting for this lookup to finish before opening.
    opening_uuids: Vec<String>,
}

/// Per-view state for peer-source lookups and the `↗` open-sender link.
#[derive(Default)]
pub(super) struct Peers {
    pub(super) workspace_id: Option<String>,
    lookups: HashMap<String, PeerCacheEntry>,
    opening: HashSet<String>,
}

impl PeerCacheEntry {
    fn is_fresh(&self) -> bool {
        self.fetched_at
            .is_some_and(|at| at.elapsed() < Duration::from_millis(SOURCE_TTL_MS))
    }
}

fn peer_lookup(peer: &PeerRow, created_at: Option<f64>) -> PeerLookup {
    PeerLookup {
        from: peer.from.clone(),
        pid: peer.pid,
        msg_id: peer.msg_id.clone(),
        body: peer.body.clone(),
        at: created_at,
    }
}

impl TranscriptView {
    /// Sets the active workspace id so `peerSourceTarget` can build transcript
    /// URLs and detect same-workspace vs cross-workspace chat jumps.
    pub fn set_workspace_id(&mut self, workspace_id: Option<String>, cx: &mut Context<Self>) {
        if self.peers.workspace_id != workspace_id {
            self.peers.workspace_id = workspace_id;
            cx.notify();
        }
    }

    /// Current lookup state for a peer query string (used by the tooltip and tests).
    pub fn peer_lookup_state(&self, qs: &str) -> &PeerLookupState {
        self.peers
            .lookups
            .get(qs)
            .map(|e| &e.state)
            .unwrap_or(&PeerLookupState::Idle)
    }

    /// The structured tooltip content for a peer message row `uuid`, if present.
    pub fn peer_tooltip_content(&self, uuid: &str) -> Option<PeerTooltipContent> {
        let u = self.transcript.rows.iter().find_map(|r| match r {
            Row::User(u) if u.uuid == uuid => Some(u),
            _ => None,
        })?;
        let peer = u.peer.as_ref()?;
        let lookup = peer_lookup(peer, u.created_at);
        let linkable = peer_source::can_look_up_peer(&lookup);
        let qs = peer_source::peer_source_query(&lookup);
        let state = self.peer_lookup_state(&qs);
        Some(peer_source::tooltip_content(
            &peer.label,
            peer.open,
            linkable,
            state,
            self.peers.workspace_id.as_deref(),
        ))
    }

    /// Lazily resolves `/api/sessions/peer-source` for `lookup` (on first hover
    /// or click), caching hits/misses for [`SOURCE_TTL_MS`] and evicting errors.
    pub fn resolve_peer(&mut self, lookup: PeerLookup, cx: &mut Context<Self>) {
        if !peer_source::can_look_up_peer(&lookup) {
            return;
        }
        self.start_peer_lookup(lookup, None, cx);
    }

    /// Click handler for the `↗` open-sender link (`PeerMessageHeader.tsx:66-94`).
    pub fn open_peer_sender(&mut self, uuid: String, lookup: PeerLookup, cx: &mut Context<Self>) {
        if !peer_source::can_look_up_peer(&lookup) || self.peers.opening.contains(&uuid) {
            return;
        }
        let qs = peer_source::peer_source_query(&lookup);
        if let Some(entry) = self.peers.lookups.get(&qs) {
            if entry.is_fresh() {
                match &entry.state {
                    PeerLookupState::Found(src) => {
                        let src = src.clone();
                        self.navigate_to_peer_source(&src, cx);
                        return;
                    }
                    PeerLookupState::Missing => return,
                    _ => {}
                }
            }
            if matches!(entry.state, PeerLookupState::Loading) {
                self.peers.opening.insert(uuid.clone());
                if let Some(entry) = self.peers.lookups.get_mut(&qs) {
                    entry.pending_open = true;
                    entry.opening_uuids.push(uuid);
                }
                cx.notify();
                return;
            }
        }
        self.peers.opening.insert(uuid.clone());
        self.start_peer_lookup(lookup, Some(uuid), cx);
    }

    fn start_peer_lookup(
        &mut self,
        lookup: PeerLookup,
        open_uuid: Option<String>,
        cx: &mut Context<Self>,
    ) {
        let qs = peer_source::peer_source_query(&lookup);
        if let Some(entry) = self.peers.lookups.get(&qs)
            && (matches!(entry.state, PeerLookupState::Loading)
                || (entry.is_fresh()
                    && matches!(
                        entry.state,
                        PeerLookupState::Found(_) | PeerLookupState::Missing
                    )))
        {
            return;
        }
        let pending_open = open_uuid.is_some();
        let opening_uuids = open_uuid.into_iter().collect();
        self.peers.lookups.insert(
            qs.clone(),
            PeerCacheEntry {
                state: PeerLookupState::Loading,
                fetched_at: None,
                pending_open,
                opening_uuids,
            },
        );
        cx.notify();
        let req = peer_source::peer_source_request(&lookup);
        let rx = self.source.fetch(req);
        cx.spawn(async move |this, cx| {
            let outcome = match rx {
                Some(rx) => rx
                    .await
                    .unwrap_or_else(|_| FetchOutcome::Failed(NO_TRANSPORT.into())),
                None => FetchOutcome::Failed(NO_TRANSPORT.into()),
            };
            let _ = this.update(cx, |v, cx| v.peer_lookup_settled(&qs, &outcome, cx));
        })
        .detach();
    }

    fn peer_lookup_settled(&mut self, qs: &str, outcome: &FetchOutcome, cx: &mut Context<Self>) {
        let (pending_open, opening_uuids) = self
            .peers
            .lookups
            .get_mut(qs)
            .map(|e| {
                let open = std::mem::take(&mut e.pending_open);
                let uuids = std::mem::take(&mut e.opening_uuids);
                (open, uuids)
            })
            .unwrap_or((false, Vec::new()));
        for u in opening_uuids {
            self.peers.opening.remove(&u);
        }
        let found_to_open = match peer_source::peer_source_reply(outcome) {
            Ok(Some(src)) => {
                let open_src = pending_open.then(|| src.clone());
                self.peers.lookups.insert(
                    qs.to_owned(),
                    PeerCacheEntry {
                        state: PeerLookupState::Found(src),
                        fetched_at: Some(Instant::now()),
                        pending_open: false,
                        opening_uuids: Vec::new(),
                    },
                );
                open_src
            }
            Ok(None) => {
                self.peers.lookups.insert(
                    qs.to_owned(),
                    PeerCacheEntry {
                        state: PeerLookupState::Missing,
                        fetched_at: Some(Instant::now()),
                        pending_open: false,
                        opening_uuids: Vec::new(),
                    },
                );
                None
            }
            Err(_) => {
                self.peers.lookups.insert(
                    qs.to_owned(),
                    PeerCacheEntry {
                        state: PeerLookupState::Error,
                        fetched_at: None,
                        pending_open: false,
                        opening_uuids: Vec::new(),
                    },
                );
                None
            }
        };
        if let Some(src) = found_to_open {
            self.navigate_to_peer_source(&src, cx);
        }
        cx.notify();
    }

    fn navigate_to_peer_source(&mut self, src: &PeerSourceInfo, cx: &mut Context<Self>) {
        let Some(target) = peer_source::peer_source_target(src, self.peers.workspace_id.as_deref())
        else {
            return;
        };
        match target {
            PeerSourceTarget::Transcript { href } => {
                self.row_action(RowAction::Navigate(href), None, cx);
            }
            PeerSourceTarget::Chat {
                session_id,
                workspace_id,
            } => {
                if self.peers.workspace_id.as_deref() == Some(workspace_id.as_str()) {
                    self.row_action(RowAction::JumpToSession(session_id), None, cx);
                } else {
                    self.row_action(
                        RowAction::Navigate(peer_source::chat_href(&workspace_id, &session_id)),
                        None,
                        cx,
                    );
                }
            }
        }
    }

    /// Renders `PeerMessageHeader`: the collapse toggle, the `↗` open-sender
    /// link (when `canLookUpPeer`), and the hover tooltip.
    pub(super) fn peer_header(
        &mut self,
        u: &UserRow,
        peer: &PeerRow,
        kind: &'static str,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = Toggle::Peer(u.uuid.clone()).key();
        let lookup = peer_lookup(peer, u.created_at);
        let linkable = peer_source::can_look_up_peer(&lookup);
        let qs = peer_source::peer_source_query(&lookup);
        let state = self.peer_lookup_state(&qs);
        let sender_name = state
            .source()
            .and_then(|s| s.name.as_deref())
            .filter(|s| !s.is_empty())
            .unwrap_or(&peer.label)
            .to_owned();
        let opening = self.peers.opening.contains(&u.uuid);
        let disabled = opening || matches!(state, PeerLookupState::Missing);
        let hover_lookup = lookup.clone();
        let tip_view = cx.entity().downgrade();
        let tip_uuid = u.uuid.clone();
        let tip_colors = *c;
        let toggle_focus = self.pin_focus_handle(format!("peer:{}", u.uuid), cx);
        // Disabled, the link keeps the pinned group's handle as no Tab stop,
        // so a focus on it keeps its place (T07b2d6a).
        let open_focus = linkable
            .then(|| self.pin_focus_handle(format!("peer-open:{}", u.uuid), cx))
            .flatten();

        let toggle = div()
            .id(SharedString::from(format!("peer-{}", u.uuid)))
            .debug_selector(|| "peer-header".into())
            // PeerMessageHeader.tsx:129-143: a button named by its preview,
            // `aria-expanded`.
            .pressable(AxRole::Button, peer.preview.clone(), c.accent)
            .when_some(toggle_focus, |d, f| d.track_focus(&f))
            .disclosure(peer.open)
            .on_click(cx.listener(move |this, _, _, cx| {
                // `stopPropagation`: not the bubble's jump.
                cx.stop_propagation();
                this.toggle(key.clone(), cx)
            }))
            .flex()
            .min_w_0()
            .items_center()
            .justify_end()
            .gap(px(4.))
            .text_size(px(12.))
            .text_color(h(c.muted))
            .hover(|s| s.text_color(h(c.foreground)))
            .child(div().min_w_0().child(peer.preview.clone()))
            .children(icon("Users", 12., h(c.accent)))
            .child(if peer.open { "▾" } else { "▸" })
            .a11y();

        let open_link = linkable.then(|| {
            let aria_label = peer_source::open_button_label(&sender_name);
            let ring = Ring::from(c.accent);
            let open_uuid = u.uuid.clone();
            let open_lookup = lookup.clone();
            let on: Option<Press> = (!disabled).then(|| {
                Box::new(cx.listener(move |this, _, _, cx| {
                    // `stopPropagation`: neither the collapse toggle nor the
                    // bubble's jump.
                    cx.stop_propagation();
                    this.open_peer_sender(open_uuid.clone(), open_lookup.clone(), cx);
                })) as Press
            });
            let lead = if opening {
                Some(spinning_icon(
                    "Loader2",
                    12.,
                    h(c.muted),
                    ElementId::Name(SharedString::from(format!("peer-open-spin-{}", u.uuid))),
                    "peer-open-spinner",
                    &self.frames,
                ))
            } else {
                icon("ArrowUpRight", 12., h(c.muted)).map(IntoElement::into_any_element)
            };
            div()
                .id(SharedString::from(format!("peer-open-{}", u.uuid)))
                .debug_selector(|| "user-message-peer-open".into())
                .flex()
                .flex_shrink_0()
                .items_center()
                .rounded(px(4.))
                .p(px(2.))
                .text_color(h(c.muted))
                .when(disabled, |d| d.opacity(0.4))
                .when(!disabled, |d| {
                    d.hover(|s| s.bg(h(c.panel)).text_color(h(c.accent)))
                })
                .children(lead)
                // A `<button>` named by its `aria-label`, `disabled={opening
                // || lookup.state === "missing"}` (PeerMessageHeader.tsx:
                // 145-153): no Tab stop meanwhile. No `cursor-pointer`: the
                // arrow, as the toggle beside it (U21p11k).
                .clickable_or_disabled(
                    disabled,
                    AxRole::Button,
                    aria_label,
                    ring,
                    move |e, w, cx| {
                        if let Some(on) = &on {
                            on(e, w, cx)
                        }
                    },
                )
                .when_some(open_focus, |d, f| d.track_focus(&f.tab_stop(!disabled)))
        });

        div()
            .id(SharedString::from(format!("peer-row-{kind}-{}", u.uuid)))
            .mb(px(4.))
            .flex()
            .items_center()
            .justify_end()
            .gap(px(4.))
            .on_hover(cx.listener(move |this, hovered: &bool, _, cx| {
                if *hovered && linkable {
                    this.resolve_peer(hover_lookup.clone(), cx);
                }
            }))
            .tooltip(move |_, cx| {
                let view = tip_view.clone();
                let uuid = tip_uuid.clone();
                cx.new(|cx| PeerTooltipView::new(view, uuid, tip_colors, cx))
                    .into()
            })
            .child(toggle)
            .children(open_link)
            .into_any_element()
    }
}

/// Hover tooltip view for a peer message header (`PeerMessageHeader.tsx:159-194`).
/// Observes `TranscriptView` so it updates live when `/api/sessions/peer-source`
/// resolves while the tooltip is open.
struct PeerTooltipView {
    view: WeakEntity<TranscriptView>,
    uuid: String,
    colors: Colors,
    _sub: Option<Subscription>,
}

impl PeerTooltipView {
    fn new(
        view: WeakEntity<TranscriptView>,
        uuid: String,
        colors: Colors,
        cx: &mut Context<Self>,
    ) -> Self {
        let sub = view
            .upgrade()
            .map(|entity| cx.observe(&entity, |_, _, cx| cx.notify()));
        Self {
            view,
            uuid,
            colors,
            _sub: sub,
        }
    }
}

impl Render for PeerTooltipView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = self.colors;
        let Some(content) = self
            .view
            .upgrade()
            .and_then(|v| v.read(cx).peer_tooltip_content(&self.uuid))
        else {
            return div().into_any_element();
        };
        let mono = fonts::MONO;
        let meta_row = |label: &'static str, value: String| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().w(px(52.)).text_color(h(c.muted)).child(label))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .font_family(mono)
                        .truncate()
                        .child(value),
                )
        };
        let mut dl = div()
            .mt(px(8.))
            .flex()
            .flex_col()
            .gap(px(2.))
            .child(meta_row("Sender", content.sender));
        if let Some(project) = content.project {
            dl = dl.child(meta_row("Project", project));
        }
        if let Some(session_short) = content.session_short {
            dl = dl.child(meta_row("Session", session_short));
        }
        div()
            .debug_selector(|| "user-message-peer-tooltip".into())
            .w(px(320.))
            .rounded(px(6.))
            .border_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .px(px(12.))
            .py(px(8.))
            .shadow_lg()
            .text_size(px(12.))
            .line_height(px(16.))
            .text_color(h(c.foreground))
            .child(
                div()
                    .mb(px(4.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .font_weight(FontWeight::MEDIUM)
                    .children(icon("Users", 14., h(c.muted)))
                    .child(content.heading),
            )
            .child(
                div()
                    .whitespace_normal()
                    .text_color(h(c.muted))
                    .child(content.explainer),
            )
            .child(dl)
            .child(
                div()
                    .mt(px(8.))
                    .whitespace_normal()
                    .text_color(h(c.muted))
                    .child(content.status),
            )
            .child(
                div()
                    .mt(px(4.))
                    .text_size(px(10.))
                    .line_height(px(14.))
                    .text_color(h(c.muted))
                    .child(content.toggle_hint),
            )
            .into_any_element()
    }
}

/// Ensures `PeerTooltipView` returns `AnyView` cleanly where needed.
#[allow(dead_code)]
fn _assert_any_view(_: AnyView) {}
