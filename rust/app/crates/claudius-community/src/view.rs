//! [`CommunityScreen`]: the Community page on screen over a
//! [`CommunityData`]. The host keeps one, tells it whenever the route shows
//! the page ([`CommunityScreen::sync`]: `false` unmounts it, as leaving
//! `/community` does: the stream closes; the per-room cache stays, as the
//! TS's module-level one does), and carries out its [`CommunityEvent`]s.
//! The rules are [`CommunityPage`]'s; this runs its [`Req`]s and draws:
//!
//! - opted out / not asked yet / hydrating (page.tsx's three screens), and
//!   "Community chat not configured" (an empty server URL);
//! - the chat: the Rooms rail (the connection glyph, the rooms, the rooms
//!   error, the Direct messages section, "Disconnect from community"), the
//!   header (room, description, the nick and "change", the admin's
//!   shield), the kill-switch banner, the pinned banner, the message list
//!   (Load older, the rows, "No messages yet. Say hi."), the composer, the
//!   admin's Members list, and the nickname picker over it all;
//! - the direct messages (U16b): the conversation list under "Direct
//!   messages" and its "+", the DM thread in place of the room's column
//!   (header, Load older, the rows, the composer) and the New DM modal;
//! - the community notifications' (U16c) side of the page: the bell in the
//!   header ([`CommunityEvent::ToggleNotifications`]), the rooms' and the
//!   DM rows' unread badges ([`CommunityScreen::set_badges`]), and the
//!   notifier's writes to the shared message cache
//!   ([`CommunityScreen::apply_cache`]).
//!
//! Where GPUI draws differently from the browser:
//! - the page has no SideNav of its own: the shell's rail is around it;
//! - `alert()` / `confirm()` are `claudius-dialog`'s dialog;
//! - the message list and the DM thread stick to their bottom as the TS's
//!   do (`stick`: the intent from each scroll's real offset, the pin on
//!   each change of the content's size), the pin landing in the frame that
//!   lays the new content out;
//! - hover-only controls (a message's moderation buttons) show on the
//!   row's hover as `group-hover` does;
//! - the DM thread's and the New DM modal's boxes are fixed at 1 and 3
//!   rows (the modal's `resize-y` handle isn't drawn);
//! - a `title` is a GPUI tooltip (`tip`), shown after GPUI's hover delay
//!   rather than the browser's;
//! - a text field's `focus:ring-2` is claudius-a11y's `Ring`, an unblurred
//!   2 px shadow round the box (`field_ring`).

use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use chrono::FixedOffset;
use claudius_a11y::{
    A11yExt as _, A11yExtra, FocusScroll as _, Live, Messages as _, Pressable as _, Ring, Role,
    scroll,
};
use claudius_dialog::{Ids, PageDialog, Spec};
use claudius_gpui_theme::tab_text::{TabTextLayout, tab_text};
use claudius_gpui_theme::tracking::{TRACKING_WIDER, tracked};
use claudius_gpui_theme::{ThemeName, fonts, hsla, icons};
use claudius_theme::{Rgba, Theme as Tokens, color};
use futures::StreamExt as _;
use gpui_kit::component::Icon;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    AnyElement, AnyView, App, AppContext as _, AvailableSpace, Bounds, Context, CursorStyle,
    DispatchPhase, Div, Element, ElementId, Entity, EventEmitter, FocusHandle, FontWeight,
    GlobalElementId, HighlightStyle, Hitbox, HitboxBehavior, Hsla, InspectorElementId,
    InteractiveElement as _, IntoElement, LayoutId, MouseButton, MouseUpEvent, ParentElement as _,
    Pixels, Render, ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _, Styled,
    StyledText, Subscription, Task, TextRun, Window, div, font, point, px, relative, size,
};

mod admin;
mod compact;
mod dms;
mod stick;

use stick::Stick;

/// Which of the page's two lists a render drew.
#[derive(Clone, Copy, Debug, Default)]
struct Lists {
    room: bool,
    dm: bool,
}

pub use admin::AdminSelect;

use crate::data::CommunityData;
use crate::notify::CacheOp;
use crate::page::{
    AdminAction, Chat, CommunityPage, Dialog, LS_MESSAGES, Local, PERSIST_DEBOUNCE_MS,
    PRESENCE_POLL_MS, Reply, Req,
};
use crate::types::{self, Consent, Message, Segment};

/// What the screen asks of its host.
#[derive(Clone, Debug, PartialEq)]
pub enum CommunityEvent {
    /// `localStorage.setItem` (`Some`) / `removeItem` (`None`).
    Store { key: String, value: Option<String> },
    /// A link in a message (a new browser tab in the TS).
    External(String),
    /// The header's bell (`toggleNotifications`): the notifier flips it.
    ToggleNotifications,
    /// An `alert()` for a moderation call that failed after the page was
    /// left (GF181).
    Alert(String),
}

/// What the community notifications give the page
/// (`useCommunityNotifications()`): the bell and the unread counts. Without
/// a notifier the page draws the provider's `EMPTY` (the bell off, no
/// badges).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Badges {
    /// `notifications.enabled`.
    pub enabled: bool,
    /// `unreadByRoom`.
    pub unread_by_room: HashMap<String, u32>,
    /// `unreadByPeer`, by lowercased nick.
    pub unread_by_peer: HashMap<String, u32>,
}

/// A count as the rooms' and the rail's badges print it (`99+` past 99).
pub fn badge_label(n: u32) -> String {
    if n > 99 { "99+".into() } else { n.to_string() }
}

struct Mounted {
    page: CommunityPage,
    generation: u64,
}

/// The composer's textarea and the picker's input, made on the first frame
/// of a mounted chat.
struct Inputs {
    composer: Entity<TextareaState>,
    /// The composer's placeholder as last set.
    placeholder: &'static str,
    /// Composer.tsx:54-57's effect: its `[nick, disabled]` as last seen
    /// while the composer was mounted (the room's column shown), `None`
    /// while it wasn't.
    composer_seen: Option<(Option<String>, bool)>,
    /// The composer's settled sends as last seen: `send()` focuses the
    /// textarea after each (Composer.tsx:76-79, U22k5a).
    settled_seen: u64,
    nick: Entity<InputState>,
    /// The picker's "Join" button's focus handle, so unmounting the picker
    /// blurs it too (U22k5c2).
    nick_join: FocusHandle,
    /// Whether the nickname picker was drawn at the last sync: its field's
    /// `autoFocus` (NicknameModal.tsx:47) runs when it mounts (U22k5c).
    nick_shown: bool,
    /// The DM thread's box and its placeholder as last set.
    dm: Entity<TextareaState>,
    dm_placeholder: String,
    /// The New DM modal's fields, while it's open.
    new_dm: Option<NewDmInputs>,
    dialog: Option<PageDialog>,
    /// The AdminPanel's fields and selects, while it's mounted.
    admin: Option<admin::AdminInputs>,
    _subs: Vec<Subscription>,
}

/// The New DM modal's "To" and "Message" fields and its buttons' focus
/// handles, made when it opens (U22k5c2).
struct NewDmInputs {
    /// The opening they belong to.
    instance: u64,
    peer: Entity<InputState>,
    body: Entity<TextareaState>,
    close: FocusHandle,
    cancel: FocusHandle,
    send: FocusHandle,
    _subs: Vec<Subscription>,
}

impl NewDmInputs {
    fn has_focus(&self, window: &Window, cx: &App) -> bool {
        gpui_kit::Focusable::focus_handle(self.peer.read(cx), cx).is_focused(window)
            || gpui_kit::Focusable::focus_handle(self.body.read(cx), cx).is_focused(window)
            || self.close.is_focused(window)
            || self.cancel.is_focused(window)
            || self.send.is_focused(window)
    }
}

/// See the module docs.
pub struct CommunityScreen {
    data: Arc<dyn CommunityData>,
    theme: ThemeName,
    /// The store's values between mounts (the cache outlives the page).
    local: Local,
    mounted: Option<Mounted>,
    generation: u64,
    /// The moderation calls of pages that were left: the page's generation,
    /// the ticket and what it does.
    left: Vec<(u64, u64, AdminAction)>,
    stream: Option<Task<()>>,
    presence: Option<Task<()>>,
    persist: Option<Task<()>>,
    /// The DM stream's task.
    dm_stream: Option<Task<()>>,
    inputs: Option<Inputs>,
    scroll: ScrollHandle,
    /// The message list's stick to the bottom (U16a1).
    stick: Stick,
    /// The DM thread's list: its scroll and stick to the bottom.
    dm_scroll: ScrollHandle,
    dm_stick: Stick,
    /// The lists the last render drew, and this one: a list drawn after a
    /// render without it mounts again (MessageList comes back when a DM
    /// thread closes; a thread opens).
    drawn: Lists,
    drawing: Lists,
    clock: fn() -> f64,
    /// The zone for the timestamps (`None`: the machine's).
    tz: Option<FixedOffset>,
    /// The community notifications' bell and counts, once a host set them.
    badges: Option<Badges>,
    /// The text field whose box draws its focus ring this frame (U22k5c1).
    ringed: Option<Ringed>,
}

/// A text field whose box draws `focus:ring-2` while it has the focus
/// (U22k5c1): see [`field_ring`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Ringed {
    /// The nickname picker's (NicknameModal.tsx:60).
    Nick,
    /// The New DM modal's "To" and "Message" (NewDMModal.tsx:91, :108).
    NewDmPeer,
    NewDmBody,
    /// The DM thread's box (DMThread.tsx:152).
    Dm,
    /// An AdminPanel field (AdminPanel.tsx:388, :450, :477, :488, :494,
    /// :546, :677, :684, :764).
    Admin(crate::admin::Field),
}

impl EventEmitter<CommunityEvent> for CommunityScreen {}

impl CommunityScreen {
    /// The screen over `data`, with the store's values; showing nothing
    /// until [`Self::sync`].
    pub fn new(data: Arc<dyn CommunityData>, local: Local, _cx: &mut Context<Self>) -> Self {
        CommunityScreen {
            data,
            theme: ThemeName::DEFAULT,
            local,
            mounted: None,
            generation: 0,
            left: Vec::new(),
            stream: None,
            presence: None,
            persist: None,
            dm_stream: None,
            inputs: None,
            scroll: ScrollHandle::new(),
            stick: Stick::default(),
            dm_scroll: ScrollHandle::new(),
            dm_stick: Stick::default(),
            drawn: Lists::default(),
            drawing: Lists::default(),
            clock: crate::page::now_ms,
            tz: None,
            badges: None,
            ringed: None,
        }
    }

    /// The bell and the unread counts (the host's notifier, each frame).
    pub fn set_badges(&mut self, badges: Badges, cx: &mut Context<Self>) {
        if self.badges.as_ref() != Some(&badges) {
            self.badges = Some(badges);
            cx.notify();
        }
    }

    /// The badges as last set.
    pub fn badges(&self) -> Option<&Badges> {
        self.badges.as_ref()
    }

    /// A write of the notifier's to the per-room message cache (the TS's
    /// module-level one, which the page and the provider share): applied
    /// to the cache the page reads, then persisted after the debounce.
    pub fn apply_cache(&mut self, op: &CacheOp, cx: &mut Context<Self>) {
        let cache = match self.mounted.as_mut() {
            Some(m) => &mut m.page.local.cache,
            None => &mut self.local.cache,
        };
        if op.apply(cache) {
            self.schedule_persist(cx);
        }
    }

    /// `schedulePersist()`: the cache under [`LS_MESSAGES`] after
    /// [`PERSIST_DEBOUNCE_MS`] of quiet.
    fn schedule_persist(&mut self, cx: &mut Context<Self>) {
        self.persist = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(PERSIST_DEBOUNCE_MS))
                .await;
            this.update(cx, |this, cx| {
                let json = crate::page::write_cache(&this.local().cache);
                cx.emit(CommunityEvent::Store {
                    key: LS_MESSAGES.to_owned(),
                    value: Some(json),
                });
            })
            .ok();
        }));
    }

    /// `Date.now()` and the time zone (tests, the screenshots).
    pub fn set_clock(&mut self, clock: fn() -> f64, tz: Option<FixedOffset>) {
        self.clock = clock;
        self.tz = tz;
        if let Some(m) = self.mounted.as_mut() {
            m.page.set_clock(clock);
        }
    }

    /// The page, when mounted.
    pub fn page(&self) -> Option<&CommunityPage> {
        self.mounted.as_ref().map(|m| &m.page)
    }

    /// The store's values as the screen holds them.
    pub fn local(&self) -> &Local {
        match &self.mounted {
            Some(m) => &m.page.local,
            None => &self.local,
        }
    }

    /// The route showed (`true`) or left (`false`) the page.
    pub fn sync(&mut self, shown: bool, theme: ThemeName, cx: &mut Context<Self>) {
        if self.theme != theme {
            self.theme = theme;
            cx.notify();
        }
        match (shown, self.mounted.is_some()) {
            (false, true) => {
                if let Some(mut m) = self.mounted.take() {
                    let calls = m.page.take_admin_calls();
                    let at = m.generation;
                    self.left.extend(calls.into_iter().map(|(t, a)| (at, t, a)));
                    let _ = m.page.unmount();
                    self.local = m.page.local;
                }
                self.stream = None;
                self.presence = None;
                self.dm_stream = None;
                self.inputs = None;
                // The pending cache write still lands (the TS's timer is
                // module-level).
                cx.notify();
            }
            (true, false) => {
                self.generation += 1;
                let (page, out) = CommunityPage::mount_with_clock(
                    &self.data.server_url(),
                    self.local.clone(),
                    self.clock,
                );
                self.mounted = Some(Mounted {
                    page,
                    generation: self.generation,
                });
                // A new page: its lists mount anew. The screen isn't drawn
                // off the route, so the last render's lists are forgotten.
                self.drawing = Lists::default();
                self.run(out, cx);
                cx.notify();
            }
            _ => {}
        }
    }

    /// Runs `f` on the mounted page, then its requests.
    pub fn act(&mut self, f: impl FnOnce(&mut CommunityPage) -> Vec<Req>, cx: &mut Context<Self>) {
        let Some(m) = self.mounted.as_mut() else {
            return;
        };
        let mut out = f(&mut m.page);
        // The AdminPanel's effects after every change (a re-render).
        out.extend(m.page.panel_effects());
        self.run(out, cx);
        cx.notify();
    }

    fn reply(&mut self, generation: u64, reply: Reply, cx: &mut Context<Self>) {
        if self.mounted.as_ref().map(|m| m.generation) == Some(generation) {
            self.act(|p| p.reply(reply), cx);
        } else if let Reply::Admin(ticket, r) = reply
            && let Some(i) = self
                .left
                .iter()
                .position(|(at, t, _)| (*at, *t) == (generation, ticket))
            && let Some(message) = self.left.remove(i).2.failed(&r)
        {
            cx.emit(CommunityEvent::Alert(message));
        }
    }

    fn spawn_reply(
        &mut self,
        generation: u64,
        fut: futures::future::BoxFuture<'static, Reply>,
        cx: &mut Context<Self>,
    ) {
        cx.spawn(async move |this, cx| {
            let reply = fut.await;
            this.update(cx, |this, cx| this.reply(generation, reply, cx))
                .ok();
        })
        .detach();
    }

    fn run(&mut self, out: Vec<Req>, cx: &mut Context<Self>) {
        use futures::FutureExt as _;
        let Some(generation) = self.mounted.as_ref().map(|m| m.generation) else {
            return;
        };
        for req in out {
            let data = self.data.clone();
            match req {
                Req::Store { key, value } => cx.emit(CommunityEvent::Store {
                    key: key.to_owned(),
                    value,
                }),
                Req::PersistCache => self.schedule_persist(cx),
                Req::ConsentPrefs => self.spawn_reply(
                    generation,
                    data.prefs().map(Reply::ConsentPrefs).boxed(),
                    cx,
                ),
                Req::NickPrefs => {
                    self.spawn_reply(generation, data.prefs().map(Reply::NickPrefs).boxed(), cx)
                }
                Req::PutPrefs(body) => cx
                    .spawn(async move |_, _| data.put_prefs(body).await)
                    .detach(),
                Req::AdminCheck => self.spawn_reply(
                    generation,
                    data.admin_check().map(Reply::AdminCheck).boxed(),
                    cx,
                ),
                Req::Rooms { ticket } => self.spawn_reply(
                    generation,
                    data.rooms().map(move |r| Reply::Rooms(ticket, r)).boxed(),
                    cx,
                ),
                Req::Older {
                    ticket,
                    room,
                    before,
                } => self.spawn_reply(
                    generation,
                    data.older(&room, before)
                        .map(move |r| Reply::Older(ticket, r))
                        .boxed(),
                    cx,
                ),
                Req::Send {
                    ticket,
                    room,
                    nick,
                    body,
                } => self.spawn_reply(
                    generation,
                    data.send(&room, &nick, &body)
                        .map(move |r| Reply::Sent(ticket, r))
                        .boxed(),
                    cx,
                ),
                Req::OpenStream { stream, room, nick } => {
                    // The old one closes as its task drops.
                    self.stream = None;
                    let mut s = data.stream(&room, nick.as_deref());
                    self.stream = Some(cx.spawn(async move |this, cx| {
                        while let Some(msg) = s.next().await {
                            let alive = this
                                .update(cx, |this, cx| {
                                    this.reply(generation, Reply::Stream(stream, msg), cx)
                                })
                                .is_ok();
                            if !alive {
                                break;
                            }
                        }
                    }));
                }
                Req::CloseStream => self.stream = None,
                Req::StartPresence { poll, room } => {
                    self.presence = Some(cx.spawn(async move |this, cx| {
                        loop {
                            let nicks = data.presence(&room).await;
                            let alive = this
                                .update(cx, |this, cx| {
                                    this.reply(generation, Reply::Presence(poll, nicks), cx)
                                })
                                .is_ok();
                            if !alive {
                                break;
                            }
                            cx.background_executor()
                                .timer(Duration::from_millis(PRESENCE_POLL_MS))
                                .await;
                        }
                    }));
                }
                Req::StopPresence => self.presence = None,
                Req::DmConversations { ticket, nick } => self.spawn_reply(
                    generation,
                    data.dm_conversations(&nick)
                        .map(move |l| Reply::DmConversations(ticket, l))
                        .boxed(),
                    cx,
                ),
                Req::DmOlder {
                    ticket,
                    nick,
                    peer,
                    before,
                } => self.spawn_reply(
                    generation,
                    data.dm_older(&nick, &peer, before)
                        .map(move |r| Reply::DmOlder(ticket, r))
                        .boxed(),
                    cx,
                ),
                Req::DmSend {
                    ticket,
                    from,
                    to,
                    body,
                } => self.spawn_reply(
                    generation,
                    data.dm_send(&from, &to, &body)
                        .map(move |r| Reply::DmSent(ticket, r))
                        .boxed(),
                    cx,
                ),
                Req::OpenDmStream { stream, nick } => {
                    // The old one closes as its task drops.
                    self.dm_stream = None;
                    let mut s = data.dm_stream(&nick);
                    self.dm_stream = Some(cx.spawn(async move |this, cx| {
                        while let Some(msg) = s.next().await {
                            let alive = this
                                .update(cx, |this, cx| {
                                    this.reply(generation, Reply::DmStream(stream, msg), cx)
                                })
                                .is_ok();
                            if !alive {
                                break;
                            }
                        }
                    }));
                }
                Req::CloseDmStream => self.dm_stream = None,
                Req::Admin {
                    ticket,
                    method,
                    path,
                    body,
                } => self.spawn_reply(
                    generation,
                    data.admin(method, &path, body)
                        .map(move |r| Reply::Admin(ticket, r))
                        .boxed(),
                    cx,
                ),
                Req::Panel {
                    ticket,
                    method,
                    path,
                    body,
                } => self.spawn_reply(
                    generation,
                    data.admin_data(method, &path, body)
                        .map(move |r| Reply::Panel(ticket, r))
                        .boxed(),
                    cx,
                ),
            }
        }
    }

    // ---- input (tests, the screenshots) ------------------------------------------

    /// Types into the composer (as the user would).
    pub fn type_message(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        if let Some(i) = &self.inputs {
            let t = text.to_owned();
            i.composer.update(cx, |s, cx| s.set_value(t, window, cx));
        }
        let t = text.to_owned();
        self.act(
            |p| {
                p.type_message(&t);
                Vec::new()
            },
            cx,
        );
    }

    /// Enter in the composer.
    pub fn press_enter(&mut self, cx: &mut Context<Self>) {
        self.act(CommunityPage::send, cx);
    }

    /// Types into the nickname picker.
    pub fn type_nick(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        let t = text.to_owned();
        self.act(
            |p| {
                p.type_nick(&t);
                Vec::new()
            },
            cx,
        );
        self.fill_nick_input(window, cx);
    }

    /// The picker's input shows the rewritten value (spaces to hyphens).
    fn fill_nick_input(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let want = self
            .page()
            .and_then(|p| p.chat.as_ref())
            .map(|c| c.nick_modal.value.clone());
        if let (Some(i), Some(want)) = (&self.inputs, want)
            && i.nick.read(cx).value().as_ref() != want
        {
            i.nick.update(cx, |s, cx| s.set_value(want, window, cx));
        }
    }

    /// Types into the DM thread's box.
    pub fn type_dm(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.ensure_inputs(window, cx);
        if let Some(i) = &self.inputs {
            let t = text.to_owned();
            i.dm.update(cx, |s, cx| s.set_value(t, window, cx));
        }
        let t = text.to_owned();
        self.act(
            |p| {
                p.type_dm(&t);
                Vec::new()
            },
            cx,
        );
    }

    /// Enter in the DM thread's box.
    pub fn press_dm_enter(&mut self, cx: &mut Context<Self>) {
        self.act(CommunityPage::send_dm, cx);
    }

    /// Fills the New DM modal's fields (it must be open).
    pub fn type_new_dm(
        &mut self,
        peer: &str,
        body: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.ensure_inputs(window, cx);
        if let Some(n) = self.inputs.as_ref().and_then(|i| i.new_dm.as_ref()) {
            let (pe, bo) = (peer.to_owned(), body.to_owned());
            n.peer.update(cx, |s, cx| s.set_value(pe, window, cx));
            n.body.update(cx, |s, cx| s.set_value(bo, window, cx));
        }
        let (pe, bo) = (peer.to_owned(), body.to_owned());
        self.act(
            |p| {
                p.type_new_dm_peer(&pe);
                p.type_new_dm_body(&bo);
                Vec::new()
            },
            cx,
        );
    }

    /// The DM thread's box as shown (tests).
    pub fn dm_text(&self, cx: &App) -> Option<String> {
        self.inputs
            .as_ref()
            .map(|i| i.dm.read(cx).value().to_string())
    }

    /// Whether the New DM modal's "To" field has the focus (tests).
    pub fn new_dm_peer_focused(&self, window: &Window, cx: &App) -> bool {
        self.inputs
            .as_ref()
            .and_then(|i| i.new_dm.as_ref())
            .is_some_and(|n| {
                gpui_kit::Focusable::focus_handle(n.peer.read(cx), cx).is_focused(window)
            })
    }

    /// Whether the message box has the focus (tests).
    pub fn composer_focused(&self, window: &Window, cx: &App) -> bool {
        self.inputs.as_ref().is_some_and(|i| {
            gpui_kit::Focusable::focus_handle(i.composer.read(cx), cx).is_focused(window)
        })
    }

    /// The composer's text as shown (tests).
    pub fn composer_text(&self, cx: &App) -> Option<String> {
        self.inputs
            .as_ref()
            .map(|i| i.composer.read(cx).value().to_string())
    }

    /// The text field with the focus, whose box draws its ring (U22k5c1).
    /// (The DM thread's box is disabled only without a nickname, and then
    /// the picker's field has the focus.)
    fn focused_field(&self, window: &Window, cx: &App) -> Option<Ringed> {
        let i = self.inputs.as_ref()?;
        let has = |h: gpui_kit::FocusHandle| h.is_focused(window);
        if has(gpui_kit::Focusable::focus_handle(i.nick.read(cx), cx)) {
            return Some(Ringed::Nick);
        }
        if let Some(n) = &i.new_dm {
            if has(gpui_kit::Focusable::focus_handle(n.peer.read(cx), cx)) {
                return Some(Ringed::NewDmPeer);
            }
            if has(gpui_kit::Focusable::focus_handle(n.body.read(cx), cx)) {
                return Some(Ringed::NewDmBody);
            }
        }
        if has(gpui_kit::Focusable::focus_handle(i.dm.read(cx), cx)) {
            return Some(Ringed::Dm);
        }
        self.focused_admin_field(window, cx).map(Ringed::Admin)
    }

    fn ensure_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.page().and_then(|p| p.chat.as_ref()) else {
            self.inputs = None;
            return;
        };
        let dialog = chat.dialog.as_ref().map(|d| match d {
            Dialog::Alert(_) => Spec::alert(d.message(), Ids::page("community", "alert")),
            // A message's ban, and the AdminPanel's three confirms.
            _ => Spec::confirm(d.message(), Ids::page("community", "confirm")),
        });
        if self.inputs.is_none() {
            // `placeholder:text-[var(--muted)]` (Composer.tsx:113, U43a2).
            let composer = cx.new(|cx| {
                TextareaState::new(window, cx)
                    .auto_grow(1, 6)
                    .submit_on_enter(true)
                    .placeholder_color(claudius_gpui_theme::placeholder_muted(100.))
            });
            let nick = cx.new(|cx| InputState::new(window, cx).placeholder("e.g. ada-lovelace"));
            let s1 = cx.subscribe_in(
                &composer,
                window,
                |this: &mut Self, input, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        let capped = types::utf16_prefix(&text, types::MAX_BODY_LEN).to_owned();
                        if capped != text {
                            input.update(cx, |s, cx| s.set_value(capped.clone(), window, cx));
                        }
                        if this
                            .page()
                            .and_then(|p| p.chat.as_ref())
                            .is_some_and(|c| c.composer.value != capped)
                        {
                            this.act(
                                |p| {
                                    p.type_message(&capped);
                                    Vec::new()
                                },
                                cx,
                            );
                        }
                    }
                    InputEvent::PressEnter { shift: false, .. } => {
                        this.act(CommunityPage::send, cx)
                    }
                    _ => {}
                },
            );
            let s2 = cx.subscribe_in(
                &nick,
                window,
                |this: &mut Self, input, ev: &InputEvent, window, cx| match ev {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        if this
                            .page()
                            .and_then(|p| p.chat.as_ref())
                            .is_some_and(|c| c.nick_modal.value != text)
                        {
                            this.act(
                                |p| {
                                    p.type_nick(&text);
                                    Vec::new()
                                },
                                cx,
                            );
                            this.fill_nick_input(window, cx);
                        }
                    }
                    InputEvent::PressEnter { .. } => this.act(CommunityPage::submit_nick, cx),
                    _ => {}
                },
            );
            let dm = cx.new(|cx| TextareaState::new(window, cx).rows(1).submit_on_enter(true));
            let s3 = cx.subscribe_in(
                &dm,
                window,
                |this: &mut Self, input, ev: &InputEvent, _, cx| match ev {
                    InputEvent::Change => {
                        let text = input.read(cx).value().to_string();
                        let differs = this
                            .page()
                            .and_then(|p| p.dms())
                            .and_then(|d| d.thread.as_ref())
                            .is_some_and(|t| t.draft != text);
                        if differs {
                            this.act(
                                |p| {
                                    p.type_dm(&text);
                                    Vec::new()
                                },
                                cx,
                            );
                        }
                    }
                    // Enter, not Shift+Enter (DMThread.tsx:144).
                    InputEvent::PressEnter { shift: false, .. } => {
                        this.act(CommunityPage::send_dm, cx)
                    }
                    _ => {}
                },
            );
            self.inputs = Some(Inputs {
                composer,
                placeholder: "",
                composer_seen: None,
                settled_seen: 0,
                nick,
                nick_join: cx.focus_handle().tab_stop(true),
                nick_shown: false,
                dm,
                dm_placeholder: String::new(),
                new_dm: None,
                dialog: None,
                admin: None,
                _subs: vec![s1, s2, s3],
            });
        }
        // The composer follows the page: cleared after a send, its
        // placeholder and `disabled`.
        let (value, placeholder, enabled, seen, settled, picker) = {
            let p = self.page().expect("mounted");
            let c = p.chat.as_ref().expect("chat");
            // CommunityChat.tsx:201-224: the chat is drawn once opted in
            // and configured.
            let chat = p.consent() == Some(Consent::Yes) && c.configured;
            // CommunityChat.tsx:342, :468: the `<Composer>` is mounted in
            // the room's column, which a DM thread replaces.
            let mounted = chat && c.dms.thread.is_none();
            (
                c.composer.value.clone(),
                p.composer_placeholder(),
                p.can_type(),
                mounted.then(|| (p.nick().map(str::to_owned), c.composer_disabled())),
                c.composer.settled,
                // CommunityChat.tsx:517-519: the picker while there is no
                // nickname, with the value it holds.
                (chat && p.nick().is_none()).then(|| c.nick_modal.value.clone()),
            )
        };
        let Some(inputs) = self.inputs.as_mut() else {
            return;
        };
        let placeholder_changed = inputs.placeholder != placeholder;
        inputs.placeholder = placeholder;
        inputs.composer.update(cx, |s, cx| {
            if s.value().as_ref() != value {
                s.set_value(value, window, cx);
            }
            if placeholder_changed {
                s.set_placeholder(placeholder, window, cx);
            }
            s.set_disabled(!enabled, cx);
        });
        // NicknameModal.tsx:47 (U22k5c): the picker's field has `autoFocus`,
        // so it takes the focus each time the picker mounts, before the
        // composer's effect below (which waits for a nickname). A mount is
        // a new `useState(initial)` (:20): the field shows the picker's
        // value, which `set_nick("")` emptied, not what was typed into the
        // last one. When the picker unmounts with the focus in its field,
        // the focus goes with it, as the message box's does below.
        if inputs.nick_shown != picker.is_some() {
            inputs.nick_shown = picker.is_some();
            if let Some(v) = picker {
                inputs.nick.update(cx, |s, cx| {
                    if s.value().as_ref() != v {
                        s.set_value(v, window, cx);
                    }
                    s.focus(window, cx);
                });
            } else if gpui_kit::Focusable::focus_handle(inputs.nick.read(cx), cx).is_focused(window)
                || inputs.nick_join.is_focused(window)
            {
                window.blur(cx);
            }
        }
        // Composer.tsx:54-57 (U22k5b): the message box takes the focus when
        // the composer mounts and whenever `nick` or `disabled` changes,
        // if there is a nick and it isn't disabled. A programmatic focus:
        // nothing is scrolled for it (claudius-a11y's `scroll`).
        if inputs.composer_seen != seen {
            let usable = matches!(&seen, Some((Some(_), false)));
            let unmounted = seen.is_none();
            inputs.composer_seen = seen;
            if usable {
                inputs.composer.update(cx, |s, cx| s.focus(window, cx));
            } else if unmounted
                && gpui_kit::Focusable::focus_handle(inputs.composer.read(cx), cx)
                    .is_focused(window)
            {
                // A browser drops the focus of an element that leaves the
                // document; kept on a box no longer drawn, Tab would not
                // move.
                window.blur(cx);
            }
        }
        // Composer.tsx:76-79 (U22k5a): a send that settles, either way,
        // pulls the focus back to the textarea, off the Send button a
        // press focused (U22j2) or wherever it went meanwhile. `focus()`
        // does nothing on a disabled or unmounted textarea.
        if inputs.settled_seen != settled {
            inputs.settled_seen = settled;
            if inputs.composer_seen.is_some() && enabled {
                inputs.composer.update(cx, |s, cx| s.focus(window, cx));
            }
        }
        claudius_dialog::sync(&mut inputs.dialog, dialog, window, cx);
        self.sync_dm_inputs(window, cx);
        self.sync_admin_inputs(window, cx);
    }

    /// The DM thread's box follows the page (cleared after a send, its
    /// placeholder, `disabled`); the New DM modal's fields come and go
    /// with it, the "To" field focused (`autoFocus`).
    fn sync_dm_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (draft, placeholder, enabled, modal) = {
            let Some(p) = self.page() else {
                return;
            };
            let Some(d) = p.dms() else {
                return;
            };
            (
                d.thread.as_ref().map(|t| t.draft.clone()),
                p.dm_placeholder(),
                p.dms_configured(),
                d.new_dm.as_ref().map(|m| m.instance),
            )
        };
        let Some(inputs) = self.inputs.as_mut() else {
            return;
        };
        let placeholder_changed = inputs.dm_placeholder != placeholder;
        if placeholder_changed {
            inputs.dm_placeholder = placeholder.clone();
        }
        inputs.dm.update(cx, |s, cx| {
            let value = draft.unwrap_or_default();
            if s.value().as_ref() != value {
                s.set_value(value, window, cx);
            }
            if placeholder_changed {
                s.set_placeholder(placeholder, window, cx);
            }
            s.set_disabled(!enabled, cx);
        });
        match modal {
            None => {
                if let Some(old) = inputs.new_dm.take()
                    && old.has_focus(window, cx)
                {
                    window.blur(cx);
                }
            }
            Some(instance) if inputs.new_dm.as_ref().map(|n| n.instance) != Some(instance) => {
                let peer = cx.new(|cx| InputState::new(window, cx).placeholder("nickname"));
                let body = cx.new(|cx| {
                    TextareaState::new(window, cx)
                        .rows(3)
                        .placeholder("Say hi\u{2026}")
                });
                let s1 = cx.subscribe_in(
                    &peer,
                    window,
                    |this: &mut Self, input, ev: &InputEvent, _, cx| {
                        if let InputEvent::Change = ev {
                            let text = input.read(cx).value().to_string();
                            this.act(
                                |p| {
                                    p.type_new_dm_peer(&text);
                                    Vec::new()
                                },
                                cx,
                            );
                        }
                    },
                );
                let s2 = cx.subscribe_in(
                    &body,
                    window,
                    |this: &mut Self, input, ev: &InputEvent, _, cx| match ev {
                        InputEvent::Change => {
                            let text = input.read(cx).value().to_string();
                            this.act(
                                |p| {
                                    p.type_new_dm_body(&text);
                                    Vec::new()
                                },
                                cx,
                            );
                        }
                        // Cmd/Ctrl+Enter (NewDMModal.tsx:101).
                        InputEvent::PressEnter {
                            secondary: true, ..
                        } => this.act(CommunityPage::submit_new_dm, cx),
                        _ => {}
                    },
                );
                peer.update(cx, |s, cx| s.focus(window, cx));
                inputs.new_dm = Some(NewDmInputs {
                    instance,
                    peer,
                    body,
                    close: cx.focus_handle().tab_stop(true),
                    cancel: cx.focus_handle().tab_stop(true),
                    send: cx.focus_handle().tab_stop(true),
                    _subs: vec![s1, s2],
                });
            }
            Some(_) => {}
        }
    }
}

// ---- colors and small pieces ------------------------------------------------------

#[derive(Clone, Copy)]
struct Colors {
    background: Rgba,
    foreground: Rgba,
    panel: Rgba,
    panel_2: Rgba,
    border: Rgba,
    muted: Rgba,
    accent: Rgba,
}

impl Colors {
    fn of(theme: ThemeName) -> Colors {
        let p = Tokens::of(theme).palette;
        Colors {
            background: p.background,
            foreground: p.foreground,
            panel: p.panel,
            panel_2: p.panel_2,
            border: p.border,
            muted: p.muted,
            accent: p.accent,
        }
    }
}

fn h(c: Rgba) -> Hsla {
    hsla(c)
}

/// Tailwind's `/N`.
fn a(c: Rgba, pct: f64) -> Hsla {
    hsla(color::with_opacity(c, pct))
}

fn icon(name: &str, size: f32, color: Hsla) -> AnyElement {
    match icons::icon(name) {
        Some(i) => Icon::new(i)
            .size(px(size))
            .text_color(color)
            .into_any_element(),
        None => div().size(px(size)).into_any_element(),
    }
}

/// [`icon`] turning as Tailwind's `animate-spin` (`spin 1s linear
/// infinite`), tagged `id`, at 30 frames a second at most (a timer, as
/// claudius-chat's `spinning_icon`); GPUI stills it under reduced motion,
/// as `globals.css` does (U16a1).
fn spinning_icon(name: &str, size: f32, color: Hsla, id: &'static str) -> AnyElement {
    let el = match icons::icon(name) {
        Some(i) => {
            claudius_gpui_theme::motion::spin(Icon::new(i).size(px(size)).text_color(color), id)
                .into_any_element()
        }
        None => div().size(px(size)).into_any_element(),
    };
    tag(div().flex_none().child(el), id).into_any_element()
}

/// A clickable element with a test selector.
fn hit(id: impl Into<String>) -> Stateful<Div> {
    let id: String = id.into();
    let sel = id.clone();
    div()
        .id(ElementId::Name(id.into()))
        .debug_selector(move || sel.clone())
}

/// A control VoiceOver and the keyboard reach (U22k): what a chain that
/// made itself `.pressable(role, name, ring)` ends with.
pub(super) type Control = A11yExtra<Stateful<Div>>;

/// The end of a control's chain (U22k).
pub(super) trait Finish: Sized {
    /// - A mouse press focuses it, as Chromium focuses a pressed `<button>`
    ///   (claudius-a11y's rule for every page, U22j2). The message box
    ///   takes the focus back after a send and once a room's stream opens,
    ///   as Composer.tsx:54-57 and :79 pull it there.
    /// - `off` is the TS's `<button disabled>`: named, disabled, and out of
    ///   the Tab order (its chain adds no click).
    /// - The node is recorded for claudius-a11y's probe.
    fn control(self, off: bool) -> Control;
}

impl Finish for Stateful<Div> {
    fn control(self, off: bool) -> Control {
        self.when(off, |d| d.tab_stop(false)).a11y_disabled(off)
    }
}

/// A test selector on a plain element.
fn tag(d: Div, selector: impl Into<String>) -> Div {
    let s: String = selector.into();
    d.debug_selector(move || s.clone())
}

/// `outline-none focus:ring-2 focus:ring-[var(--accent)]` on a text
/// field's box (U22k5c1): claudius-a11y's [`Ring`] in the accent, 2 px
/// outside the box's edge as Tailwind's `ring-2` (every such box is
/// opaque, `bg-panel-2`, so GPUI's outer shadow is a ring), while the field
/// has the focus. `:focus`, not `:focus-visible`: a click's focus draws it
/// too. A shadow, so the box keeps its size.
fn field_ring(mut d: Div, focused: bool, c: &Colors) -> Div {
    if focused {
        let style = std::mem::take(d.style());
        *d.style() = Ring::from(c.accent).outer().style(style);
    }
    d
}

/// A `title` tooltip (U16b1): gpui-component's `Tooltip` with the text, in
/// a view whose test selector is `tooltip: {text}` (as claudius-composer's
/// `tip` and claudius-overlays' `style::tooltip`), so a view test can see
/// which tooltip a hover opened. GPUI shows it after its own hover delay,
/// and on a disabled control too, as Chromium shows a disabled `<button>`'s
/// `title`. The text may be built (`Direct message ${nick}`, U16b1a).
pub(super) fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |window, cx| {
        let tip = Tooltip::new(text.clone()).build(window, cx);
        let text = text.clone();
        cx.new(|_| Tip { text, tip }).into()
    }
}

struct Tip {
    text: SharedString,
    tip: AnyView,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let sel = format!("tooltip: {}", self.text);
        div().debug_selector(move || sel).child(self.tip.clone())
    }
}

/// `text-xs font-medium uppercase tracking-wider text-muted`
/// (CommunityChat.tsx:231, :259; MembersList.tsx:51), its letters `0.05em`
/// apart (U16d4), tagged `selector`.
/// The members count's letter spacing, in its own 10 px: the header's
/// `tracking-wider` (MembersList.tsx:51), which CSS computes at the
/// header's 12 px (0.6 px) and the count inherits with its `font-medium`
/// (U16d4a).
const MEMBERS_COUNT_TRACKING: f32 = TRACKING_WIDER * 12. / 10.;

fn section_label(selector: &str, text: &str, c: &Colors) -> Div {
    tag(
        div()
            .text_size(px(12.))
            .font_weight(FontWeight::MEDIUM)
            .text_color(h(c.muted))
            .child(tracked(text.to_uppercase(), TRACKING_WIDER)),
        selector,
    )
}

/// A rounded card centered in the content (the opt-in screens').
fn center_card(id: &str, max_w: f32, c: &Colors) -> (Stateful<Div>, Div) {
    let outer = hit(id)
        .flex()
        .flex_1()
        .size_full()
        .items_center()
        .justify_center()
        .overflow_y_scroll()
        .p(px(32.));
    let card = div()
        .max_w(px(max_w))
        .rounded(px(16.))
        .border_1()
        .border_color(h(c.border))
        .bg(h(c.panel))
        .p(px(24.));
    (outer, card)
}

/// `rounded-md border px-3 py-1.5 text-sm font-medium hover:bg-panel-2`.
fn outline_button(id: &str, label: &str, c: &Colors) -> Stateful<Div> {
    let hover = h(c.panel_2);
    hit(id)
        .rounded(px(6.))
        .border_1()
        .border_color(h(c.border))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .child(label.to_owned())
}

/// `rounded-md bg-accent px-3 py-1.5 text-sm font-medium text-background`.
fn accent_button(id: &str, label: &str, c: &Colors) -> Stateful<Div> {
    hit(id)
        .rounded(px(6.))
        .bg(h(c.accent))
        .px(px(12.))
        .py(px(6.))
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .text_color(h(c.background))
        .cursor_pointer()
        .child(label.to_owned())
}

/// Text in runs (sans with mono `<code>` pieces), wrapping as one
/// paragraph: the sans runs in `color`, the mono ones in `mono_color` (the
/// AdminPanel's room name is `text-foreground` in a muted note, U16d5;
/// "not configured"'s `<code>` keeps the paragraph's muted).
fn rich(parts: &[(&str, bool)], color: Hsla, mono_color: Hsla) -> StyledText {
    let mut text = String::new();
    let mut runs = Vec::new();
    for (t, mono) in parts {
        text.push_str(t);
        runs.push(TextRun {
            len: t.len(),
            font: font(if *mono { fonts::MONO } else { fonts::SANS }),
            color: if *mono { mono_color } else { color },
            background_color: None,
            underline: None,
            strikethrough: None,
        });
    }
    StyledText::new(text).with_runs(runs)
}

// ---- the page -------------------------------------------------------------------------

impl Render for CommunityScreen {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.drawn = std::mem::take(&mut self.drawing);
        self.ensure_inputs(window, cx);
        self.ringed = self.focused_field(window, cx);
        let c = Colors::of(self.theme);
        let root = div()
            .id("community-screen")
            .debug_selector(|| "community-screen".into())
            .relative()
            .flex()
            .flex_1()
            .min_h_0()
            .size_full()
            .overflow_hidden()
            .bg(h(c.background))
            .text_color(h(c.foreground))
            .font_family(fonts::SANS);
        if let (Some(b), Some(chat)) = (
            &self.badges,
            self.mounted.as_mut().and_then(|m| m.page.chat.as_mut()),
        ) && chat.dms.unread_by_peer != b.unread_by_peer
        {
            chat.dms.unread_by_peer = b.unread_by_peer.clone();
        }
        let Some(m) = &self.mounted else {
            return root;
        };
        let page = m.page.clone();
        let p = &page;
        let body = match (p.consent(), p.chat.as_ref()) {
            (Some(Consent::Yes), Some(chat)) if !chat.configured => {
                not_configured(&c).into_any_element()
            }
            (Some(Consent::Yes), Some(chat)) => self.chat(p, chat, &c, window, cx),
            (Some(Consent::No), _) => self.opted_out(&c, cx).into_any_element(),
            _ if !p.hydrated => hydrating(&c).into_any_element(),
            _ => self.consent_prompt(&c, cx).into_any_element(),
        };
        root.child(body)
    }
}

/// page.tsx:47-55: `Loader2 h-5 w-5 animate-spin text-muted` (U16a1).
fn hydrating(c: &Colors) -> Stateful<Div> {
    hit("community-hydrating")
        .flex()
        .flex_1()
        .size_full()
        .items_center()
        .justify_center()
        .p(px(32.))
        .child(spinning_icon(
            "Loader2",
            20.,
            h(c.muted),
            "community-hydrating-spinner",
        ))
}

fn not_configured(c: &Colors) -> Stateful<Div> {
    let (outer, card) = center_card("community-empty-state", 448., c);
    let parts = [
        ("Community chat runs on a small standalone ", false),
        ("chat-server", true),
        (
            " \u{2014} institutions typically deploy their own and point Claudius at it. Set ",
            false,
        ),
        ("NEXT_PUBLIC_CLAUDIUS_CHAT_SERVER_URL", true),
        (" in your ", false),
        (".env.local", true),
        (
            " (or your deployment environment) to the server URL, then restart Claudius. See ",
            false,
        ),
        ("chat-server/README.md", true),
        (" for how to deploy one.", false),
    ];
    outer.child(
        card.child(
            div()
                .text_size(px(16.))
                .font_weight(FontWeight::SEMIBOLD)
                .child("Community chat not configured"),
        )
        .child(
            div()
                .mt(px(8.))
                .text_size(px(14.))
                .line_height(px(20.))
                // `<code className="font-mono">` in the muted `<p>`
                // (CommunityChat.tsx:208-217): muted too.
                .child(rich(&parts, h(c.muted), h(c.muted))),
        ),
    )
}

impl CommunityScreen {
    fn consent_prompt(&self, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let (outer, card) = center_card("community-consent-prompt", 512., c);
        let para = |t: &str| {
            div()
                .text_size(px(14.))
                .line_height(px(20.))
                .text_color(h(c.muted))
                .child(t.to_owned())
        };
        outer.child(
            card.child(
                div()
                    .mb(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("MessagesSquare", 20., h(c.accent)))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(h(c.foreground))
                            .child("Connect to the Claudius community?"),
                    ),
            )
            .child(para(
                "The community page is a real-time chat hosted at a small standalone server. Connecting will open a persistent SSE connection to that server, which lets it see your IP address and the rooms you\u{2019}re viewing.",
            ))
            .child(para(
                "Nothing is sent until you actually post a message, and you can disconnect any time from the sidebar. Your choice is remembered in your Claude user settings, so a fresh install or a switch between desktop and browser won\u{2019}t ask again.",
            ).mt(px(8.)))
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        // page.tsx:89
                        outline_button("community-consent-decline", "No thanks", c)
                            .pressable(Role::Button, "No thanks", c.accent)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.act(CommunityPage::decline, cx)
                            }))
                            .control(false),
                    )
                    .child(
                        // page.tsx:97
                        accent_button("community-consent-accept", "Connect", c)
                            .pressable(Role::Button, "Connect", c.accent)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.act(CommunityPage::accept, cx)),
                            )
                            .control(false),
                    ),
            ),
        )
    }

    fn opted_out(&self, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let (outer, card) = center_card("community-opted-out", 448., c);
        outer.child(
            card.child(
                div()
                    .mb(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(icon("ShieldOff", 20., h(c.muted)))
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(h(c.foreground))
                            .child("Community disconnected"),
                    ),
            )
            .child(
                div()
                    .text_size(px(14.))
                    .line_height(px(20.))
                    .text_color(h(c.muted))
                    .child("Claudius is not connecting to the community chat-server from this device. No requests are being sent."),
            )
            .child(
                div().mt(px(16.)).flex().child(
                    // page.tsx:128
                    outline_button("community-reconnect", "Change my mind", c)
                        .pressable(Role::Button, "Change my mind", c.accent)
                        .on_click(cx.listener(|this, _, _, cx| this.act(CommunityPage::reset, cx)))
                        .control(false),
                ),
            ),
        )
    }

    fn chat(
        &mut self,
        p: &CommunityPage,
        chat: &Chat,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rail = self.rail(p, chat, c, cx);
        // The DM thread replaces the room's column (CommunityChat.tsx:342).
        let thread = chat.dms.thread.is_some();
        let main = if thread {
            self.dm_thread(p, chat, c, cx).into_any_element()
        } else {
            self.main_column(p, chat, c, window, cx).into_any_element()
        };
        // The members list and the admin panel scroll through handles that
        // last while they are drawn, so Tab's focus is scrolled into view
        // in them (U22k2a) and each still opens at its start.
        let members = chat.is_admin.then(|| {
            let scroll = scroll::area_handle("community-members-scroll", window, cx);
            self.members(p, chat, &scroll, c, cx)
        });
        // `adminOpen && community.isAdmin` (CommunityChat.tsx:507).
        let admin = chat
            .panel
            .as_ref()
            .filter(|_| chat.admin_open && chat.is_admin)
            .map(|panel| {
                let scroll = scroll::area_handle("community-admin-scroll", window, cx);
                self.admin_panel(p, chat, panel, &scroll, c, cx)
            });
        let new_dm = chat
            .dms
            .new_dm
            .as_ref()
            .map(|m| self.new_dm_modal(m, c, cx));
        let modal = p.nick().is_none().then(|| self.nick_modal(chat, c, cx));
        let theme = self.theme;
        let dialog = self
            .inputs
            .as_ref()
            .and_then(|i| i.dialog.as_ref())
            .map(|d| {
                d.render(theme, cx, |this: &mut Self, answer, _, cx| {
                    let ok = answer.ok();
                    this.act(|p| p.answer_dialog(ok), cx)
                })
            });
        hit("community-page")
            .relative()
            .flex()
            .flex_1()
            .size_full()
            .min_h_0()
            .child(rail)
            .child(main)
            .children(members)
            .children(admin)
            .children(new_dm)
            .children(modal)
            .children(dialog)
            .into_any_element()
    }

    /// The left aside: Rooms, Direct messages, the opt-out.
    fn rail(&self, p: &CommunityPage, chat: &Chat, c: &Colors, cx: &mut Context<Self>) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let panel_2 = h(c.panel_2);
        let mut rooms = div().flex().flex_col().gap(px(2.)).p(px(8.));
        for r in &chat.rooms {
            // No room is current while a DM thread shows.
            let active = r.slug == chat.current_room && chat.dms.thread.is_none();
            let slug = r.slug.clone();
            // RoomList.tsx:45: `title={r.description ?? r.name}` (an empty
            // one shows nothing).
            let title = r
                .description
                .clone()
                .or_else(|| r.name.clone())
                .filter(|t| !t.is_empty());
            let row = hit(format!("community-room-{}", r.slug))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(6.))
                .px(px(8.))
                .py(px(6.))
                .text_size(px(14.))
                .cursor_pointer()
                .map(|d| {
                    if active {
                        d.bg(panel_2)
                            .text_color(fg)
                            .border_1()
                            .border_color(h(c.border))
                    } else {
                        d.text_color(muted)
                            .border_1()
                            .border_color(gpui_kit::transparent_black())
                            .hover(move |s| s.bg(panel_2).text_color(fg))
                    }
                })
                .child(icon("Hash", 16., if active { fg } else { muted }))
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .font_family(fonts::MONO)
                        .text_size(px(13.))
                        .child(r.slug.clone()),
                )
                .children(self.room_badge(&r.slug, c))
                .when_some(title, |d, t| d.tooltip(tip(t)))
                // RoomList.tsx:35-58: the slug, the badge's `aria-label`,
                // and the `title` as the description.
                .pressable(Role::Button, self.room_label(&r.slug), c.accent)
                // The list keeps its intent and offset (MessageList isn't
                // remounted for another room).
                .on_click(cx.listener(move |this, _, _, cx| {
                    let s = slug.clone();
                    this.act(|p| p.select_room(&s), cx)
                }))
                .when_some(r.description.clone().or_else(|| r.name.clone()), |d, t| {
                    d.aria_description(t)
                })
                .control(false);
            rooms = rooms.child(row);
        }
        let error = chat.rooms_error.as_ref().map(|e| {
            tag(
                div()
                    .px(px(12.))
                    .text_size(px(10.))
                    .text_color(h(c.accent))
                    .child(e.clone()),
                "community-rooms-error",
            )
        });
        let wifi = if chat.connected {
            tag(
                div().child(icon("Wifi", 14., h(c.accent))),
                "community-connected",
            )
        } else {
            tag(
                div().child(icon("WifiOff", 14., muted)),
                "community-disconnected",
            )
        };
        div()
            .flex()
            .flex_col()
            .flex_none()
            .w(px(208.))
            .h_full()
            .border_r_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(12.))
                    .pt(px(12.))
                    .pb(px(4.))
                    .child(section_label("community-rooms-label", "Rooms", c))
                    .child(wifi),
            )
            .child(rooms)
            .children(error)
            .child(
                div()
                    .mt(px(16.))
                    .flex()
                    .items_center()
                    .justify_between()
                    .px(px(12.))
                    .pb(px(4.))
                    .child(section_label("community-dms-label", "Direct messages", c))
                    .child(self.new_dm_button(p, c, cx)),
            )
            .child(self.dm_list(chat, c, cx))
            .child(
                div()
                    .mt_auto()
                    .border_t_1()
                    .border_color(h(c.border))
                    .px(px(12.))
                    .py(px(8.))
                    .child(
                        hit("community-opt-out")
                            .text_size(px(10.))
                            .text_color(muted)
                            .cursor_pointer()
                            .hover(move |s| s.text_color(fg).underline())
                            .child("Disconnect from community")
                            // CommunityChat.tsx:326
                            .pressable(Role::Button, "Disconnect from community", c.accent)
                            .on_click(
                                cx.listener(|this, _, _, cx| this.act(CommunityPage::decline, cx)),
                            )
                            .control(false),
                    ),
            )
    }

    fn main_column(
        &mut self,
        p: &CommunityPage,
        chat: &Chat,
        c: &Colors,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let panel_2 = h(c.panel_2);
        let nick_label = match p.nick() {
            Some(n) => format!("you: {n}"),
            None => "no nickname".to_owned(),
        };
        let change = p.nick().map(|_| {
            hit("community-nick-change")
                .rounded(px(4.))
                .p(px(4.))
                .text_size(px(10.))
                .text_color(muted)
                .cursor_pointer()
                .hover(move |s| s.bg(panel_2).text_color(fg).underline())
                .child("change")
                // CommunityChat.tsx:367: `title="Change nickname"`.
                .tooltip(tip("Change nickname"))
                // CommunityChat.tsx:364-371
                .pressable(Role::Button, "change", c.accent)
                .on_click(cx.listener(|this, _, _, cx| this.act(|p| p.set_nick(""), cx)))
                .aria_description("Change nickname")
                .control(false)
        });
        let admin = chat.is_admin.then(|| {
            let open = chat.admin_open;
            hit("community-admin-toggle")
                .rounded(px(4.))
                .p(px(4.))
                .cursor_pointer()
                .when(open, |d| d.bg(panel_2))
                .when(!open, |d| d.hover(move |s| s.bg(panel_2)))
                .child(icon(
                    "ShieldCheck",
                    16.,
                    if open { h(c.accent) } else { muted },
                ))
                // CommunityChat.tsx:400: `title="Admin"`.
                .tooltip(tip("Admin"))
                // CommunityChat.tsx:397-410 (no pressed / expanded state).
                .pressable(Role::Button, "Admin", c.accent)
                .on_click(cx.listener(|this, _, _, cx| {
                    this.act(
                        |p| {
                            p.toggle_admin();
                            Vec::new()
                        },
                        cx,
                    )
                }))
                .control(false)
        });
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
                    .child(tag(
                        div()
                            .font_family(fonts::MONO)
                            .text_size(px(14.))
                            .text_color(fg)
                            .child(chat.room_name()),
                        "community-room-name",
                    ))
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(px(12.))
                            .text_color(muted)
                            .child(chat.room_description()),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(tag(
                        div()
                            .font_family(fonts::MONO)
                            .text_size(px(12.))
                            .text_color(muted)
                            .child(nick_label),
                        "community-nick-label",
                    ))
                    .children(change)
                    .child(self.bell(c, cx))
                    .children(admin),
            );
        let offline = (!chat.community_state.enabled).then(|| {
            let mut text = match &chat.community_state.reason {
                Some(r) => format!("Reason: {r}."),
                None => "An admin has temporarily disabled posting.".to_owned(),
            };
            if chat.is_admin {
                text.push_str(" Re-enable from the admin panel (shield icon, top-right).");
            }
            // `role="alert"` (CommunityChat.tsx:421-425).
            hit("community-offline-banner")
                .a11y_message(
                    claudius_a11y::Message::Alert,
                    Live::Assertive,
                    format!("Community is currently offline. {text}"),
                )
                .map(|d| {
                    d.flex()
                        .items_start()
                        .gap(px(8.))
                        .border_b_1()
                        .border_color(a(c.accent, 40.))
                        .bg(a(c.accent, 10.))
                        .px(px(16.))
                        .py(px(8.))
                        .text_size(px(12.))
                        .text_color(h(c.accent))
                        .child(div().mt(px(2.)).child(icon("PowerOff", 14., h(c.accent))))
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .font_weight(FontWeight::MEDIUM)
                                        .child("Community is currently offline."),
                                )
                                .child(div().text_color(a(c.accent, 80.)).child(text)),
                        )
                })
        });
        let pinned = chat
            .pinned_message()
            .map(|m| self.pinned_banner(p, chat, m, c, cx));
        let list = self.message_list(p, chat, c, cx);
        let composer = self.composer(p, chat, c, window, cx);
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_w_0()
            .h_full()
            .child(header)
            .children(offline)
            .children(pinned)
            .child(list)
            .child(composer)
    }

    /// The header's bell (`community-notifications-toggle`): `Bell` on the
    /// panel in the accent when on, `BellOff` muted when off, titled as
    /// CommunityChat.tsx:376 titles it.
    fn bell(&self, c: &Colors, cx: &mut Context<Self>) -> Control {
        let on = self.badges.as_ref().is_some_and(|b| b.enabled);
        let (muted, fg, panel_2) = (h(c.muted), h(c.foreground), h(c.panel_2));
        let title = if on {
            "Notifications: on (click to mute \u{2014} silences badges and OS toasts)"
        } else {
            "Notifications: off (click to enable). Messages still appear in channels when you open them."
        };
        hit("community-notifications-toggle")
            .rounded(px(4.))
            .p(px(4.))
            .cursor_pointer()
            .when(on, |d| d.bg(panel_2))
            .when(!on, |d| d.hover(move |s| s.bg(panel_2).text_color(fg)))
            .child(if on {
                tag(
                    div().child(icon("Bell", 16., h(c.accent))),
                    "community-bell-on",
                )
            } else {
                tag(
                    div().child(icon("BellOff", 16., muted)),
                    "community-bell-off",
                )
            })
            .tooltip(tip(title))
            // CommunityChat.tsx:373-395: named by its `title`, `aria-pressed`.
            .pressable(Role::Button, title, c.accent)
            .on_click(cx.listener(|_, _, _, cx| cx.emit(CommunityEvent::ToggleNotifications)))
            .toggle(on)
            .control(false)
    }

    /// A room button's name: its slug, then the unread pill's `aria-label`
    /// (`${unread} unread`, RoomList.tsx:51) while it shows.
    fn room_label(&self, slug: &str) -> String {
        let n = self
            .badges
            .as_ref()
            .and_then(|b| b.unread_by_room.get(slug).copied())
            .unwrap_or(0);
        if n > 0 {
            format!("{slug} {n} unread")
        } else {
            slug.to_owned()
        }
    }

    /// A room's unread pill (`community-room-unread-<slug>`, RoomList.tsx:49):
    /// `ml-auto h-4 min-w-4 rounded-full bg-accent px-1 text-[10px]
    /// font-medium text-white`, `99+` past 99.
    fn room_badge(&self, slug: &str, c: &Colors) -> Option<Div> {
        let n = self
            .badges
            .as_ref()
            .and_then(|b| b.unread_by_room.get(slug).copied())
            .unwrap_or(0);
        (n > 0).then(|| {
            tag(
                div()
                    .ml_auto()
                    .flex()
                    .flex_none()
                    .items_center()
                    .justify_center()
                    .h(px(16.))
                    .min_w(px(16.))
                    .px(px(4.))
                    .rounded_full()
                    .bg(h(c.accent))
                    .text_size(px(10.))
                    .line_height(px(10.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(gpui_kit::white())
                    .child(badge_label(n)),
                format!("community-room-unread-{slug}"),
            )
        })
    }

    fn nick_button(
        &self,
        id: String,
        nick: &str,
        color: Hsla,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Control {
        let peer = nick.to_owned();
        hit(id)
            .rounded(px(4.))
            .font_family(fonts::MONO)
            .font_weight(FontWeight::MEDIUM)
            .text_color(color)
            .cursor_pointer()
            .hover(|s| s.underline())
            .child(nick.to_owned())
            // Message.tsx:82, PinnedBanner.tsx:31 (U16b1a).
            .tooltip(tip(format!("Direct message {nick}")))
            // Message.tsx:79-92, PinnedBanner.tsx:28-35
            .pressable(Role::Button, nick.to_owned(), c.accent)
            .on_click(cx.listener(move |this, _, _, cx| {
                if let Some(t) = this.page().and_then(|p| p.select_nick(&peer)) {
                    this.act(|p| p.open_dm(Some(t)), cx);
                }
            }))
            .aria_description(format!("Direct message {nick}"))
            .control(false)
    }

    fn pinned_banner(
        &self,
        p: &CommunityPage,
        chat: &Chat,
        m: &Message,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Div {
        let muted = h(c.muted);
        let own = p
            .nick()
            .is_some_and(|n| m.nick.to_lowercase() == n.to_lowercase());
        let nick: AnyElement = if own {
            div()
                .font_family(fonts::MONO)
                .text_color(muted)
                .child(m.nick.clone())
                .into_any_element()
        } else {
            self.nick_button("community-pinned-nick".into(), &m.nick, muted, c, cx)
                .font_weight(FontWeight::NORMAL)
                .into_any_element()
        };
        let panel = h(c.panel);
        let unpin = chat.is_admin.then(|| {
            hit("community-unpin")
                .ml_auto()
                .rounded(px(4.))
                .p(px(2.))
                .cursor_pointer()
                .hover(move |s| s.bg(panel))
                .child(icon("X", 14., muted))
                // PinnedBanner.tsx:44 (U16b1a).
                .tooltip(tip("Unpin"))
                // PinnedBanner.tsx:41-48
                .pressable(Role::Button, "Unpin", c.accent)
                .on_click(cx.listener(|this, _, _, cx| this.act(CommunityPage::unpin, cx)))
                .control(false)
        });
        tag(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .border_b_1()
                .border_color(h(c.border))
                .bg(h(c.panel_2))
                .px(px(16.))
                .py(px(8.))
                .text_size(px(12.))
                .child(icon("Pin", 14., h(c.accent)))
                .child(nick)
                .child(
                    div()
                        .min_w_0()
                        .truncate()
                        .text_color(h(c.foreground))
                        .child(m.body.replace('\n', " ")),
                )
                .children(unpin),
            "community-pinned-banner",
        )
    }

    fn message_list(
        &mut self,
        p: &CommunityPage,
        chat: &Chat,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> stick::List {
        // MessageList.tsx:66-110: a list that mounts follows its bottom.
        if !self.drawn.room {
            self.stick.reset();
        }
        self.drawing.room = true;
        let muted = h(c.muted);
        let fg = h(c.foreground);
        let panel_2 = h(c.panel_2);
        let mut content = div().flex().flex_col();
        if chat.has_more {
            let loading = chat.loading_older;
            content = content.child(
                div().mb(px(12.)).flex().justify_center().child(
                    hit("community-load-older")
                        .rounded(px(6.))
                        .border_1()
                        .border_color(h(c.border))
                        .bg(h(c.panel))
                        .px(px(12.))
                        .py(px(4.))
                        .text_size(px(12.))
                        .text_color(muted)
                        .when(loading, |d| d.opacity(0.5))
                        .child(older_label(loading))
                        // MessageList.tsx:134-142
                        .pressable(Role::Button, older_label(loading), c.accent)
                        .when(!loading, |d| {
                            d.cursor_pointer()
                                .hover(move |s| s.bg(panel_2).text_color(fg))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.act(CommunityPage::load_older, cx)
                                }))
                        })
                        .control(loading),
                ),
            );
        }
        if chat.messages.is_empty() {
            content = content.child(tag(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .py(px(24.))
                    .text_size(px(14.))
                    .text_color(muted)
                    .child("No messages yet. Say hi."),
                "community-no-messages",
            ));
        } else {
            let now = (self.clock)();
            let mut rows = div().flex().flex_col().gap(px(8.));
            for m in &chat.messages {
                rows = rows.child(self.message_row(p, chat, m, now, c, cx));
            }
            content = content.child(rows);
        }
        let list = hit("community-message-list")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(px(16.))
            .py(px(12.))
            // A control Tab focuses is scrolled into view (U22k2), as a
            // browser does. That scroll, a wheel's and GPUI's own are the
            // `scroll` events the stick reads at the next frame.
            .scroll_focus_into_view(&self.scroll)
            .child(self.stick.content(content));
        self.stick.list(&self.scroll, list)
    }

    fn message_row(
        &self,
        p: &CommunityPage,
        chat: &Chat,
        m: &Message,
        now: f64,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let muted = h(c.muted);
        let deleted = m.is_deleted();
        let own = p.nick().is_some_and(|n| m.nick == n);
        let pinned = chat.pinned_id.as_deref() == Some(m.id.as_str());
        let nick_color = if m.is_admin {
            h(c.accent)
        } else {
            h(c.foreground)
        };
        let nick: AnyElement = if !own && !deleted {
            self.nick_button(
                format!("community-message-nick-{}", m.nick),
                &m.nick,
                nick_color,
                c,
                cx,
            )
            .into_any_element()
        } else {
            div()
                .font_family(fonts::MONO)
                .font_weight(FontWeight::MEDIUM)
                .map(|d| {
                    if deleted {
                        d.text_color(muted).line_through()
                    } else {
                        d.text_color(nick_color)
                    }
                })
                .child(m.nick.clone())
                .into_any_element()
        };
        let time = match &self.tz {
            Some(tz) => types::format_time(now, m.created_at, tz),
            None => types::format_time(now, m.created_at, &chrono::Local),
        };
        let header = div()
            .mb(px(2.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(11.))
            .text_color(muted)
            .child(nick)
            // `font-mono text-[9px] uppercase tracking-wider` (Message.tsx:108,
            // :113), the letters `0.05em` apart (U16d4).
            .when(m.is_admin && !deleted, |d| {
                d.child(tag(
                    div()
                        .rounded(px(4.))
                        .bg(a(c.accent, 10.))
                        .px(px(4.))
                        .py(px(1.))
                        .font_family(fonts::MONO)
                        .text_size(px(9.))
                        .text_color(h(c.accent))
                        .child(tracked("ADMIN", TRACKING_WIDER)),
                    format!("community-message-admin-{}", m.id),
                ))
            })
            .when(pinned && !deleted, |d| {
                d.child(tag(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(2.))
                        .font_family(fonts::MONO)
                        .text_size(px(9.))
                        .child(icon("Pin", 10., muted))
                        .child(tracked("PINNED", TRACKING_WIDER)),
                    format!("community-message-pinned-{}", m.id),
                ))
            })
            .child(div().font_family(fonts::MONO).child(time));
        let body: AnyElement = if deleted {
            tag(
                div()
                    .text_size(px(14.))
                    .italic()
                    .text_color(muted)
                    .child("message deleted by admin"),
                "community-message-deleted",
            )
            .into_any_element()
        } else {
            message_body(&m.id, &m.body, c, cx)
        };
        let controls = (!deleted && chat.is_admin).then(|| {
            let group = format!("community-row-{}", m.id);
            let (id_pin, id_del, nick) = (m.id.clone(), m.id.clone(), m.nick.clone());
            let panel_2 = h(c.panel_2);
            let ban_label = format!("Ban {}", m.nick);
            // `opacity-0 group-hover:opacity-100` (Message.tsx:130), on each
            // button so that one the keyboard focuses shows by itself.
            let ring = Ring::from(c.accent);
            let hover_only = move |d: Stateful<Div>, shown: f32| {
                d.opacity(0.)
                    .group_hover(group.clone(), move |s| s.opacity(shown))
                    .focus_visible(move |s| ring.style(s).opacity(1.))
            };
            div()
                .mt(px(4.))
                .flex()
                .justify_end()
                .gap(px(4.))
                .child(
                    hit(format!("community-pin-{}", m.id))
                        .rounded(px(4.))
                        .p(px(2.))
                        .child(icon("Pin", 14., muted))
                        // Message.tsx:135 (U16b1a), shown disabled too.
                        .tooltip(tip(if pinned { "Already pinned" } else { "Pin" }))
                        // Message.tsx:132-140
                        .pressable(
                            Role::Button,
                            if pinned { "Already pinned" } else { "Pin" },
                            c.accent,
                        )
                        .when(!pinned, |d| {
                            d.cursor_pointer()
                                .hover(move |s| s.bg(panel_2))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let id = id_pin.clone();
                                    this.act(|p| p.pin_message(&id), cx)
                                }))
                        })
                        .map(|d| hover_only(d, if pinned { 0.3 } else { 1. }))
                        .control(pinned),
                )
                .when(!m.is_admin, |d| {
                    d.child(
                        hit(format!("community-ban-{}", m.id))
                            .rounded(px(4.))
                            .p(px(2.))
                            .cursor_pointer()
                            .hover(move |s| s.bg(panel_2))
                            .child(icon("ShieldAlert", 14., muted))
                            // Message.tsx:146 (U16b1a).
                            .tooltip(tip(ban_label.clone()))
                            // Message.tsx:143-150
                            .pressable(Role::Button, ban_label, c.accent)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let n = nick.clone();
                                this.act(
                                    |p| {
                                        p.ask_ban(&n);
                                        Vec::new()
                                    },
                                    cx,
                                )
                            }))
                            .map(|d| hover_only(d, 1.))
                            .control(false),
                    )
                })
                .child(
                    hit(format!("community-delete-{}", m.id))
                        .rounded(px(4.))
                        .p(px(2.))
                        .cursor_pointer()
                        .hover(move |s| s.bg(panel_2))
                        .child(icon("Trash2", 14., muted))
                        // Message.tsx:156 (U16b1a).
                        .tooltip(tip("Delete"))
                        // Message.tsx:153-160
                        .pressable(Role::Button, "Delete", c.accent)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let id = id_del.clone();
                            this.act(|p| p.delete_message(&id), cx)
                        }))
                        .map(|d| hover_only(d, 1.))
                        .control(false),
                )
        });
        let bubble = div()
            .max_w(relative(0.78))
            .rounded(px(16.))
            .border_1()
            .border_color(h(c.border))
            .px(px(12.))
            .py(px(8.))
            .map(|d| {
                if deleted {
                    d.border_dashed()
                } else if m.is_admin {
                    d.border_l_2().border_color(h(c.border)).bg(h(c.panel_2))
                } else if own {
                    d.bg(h(c.panel_2))
                } else {
                    d.bg(h(c.panel))
                }
            })
            .child(header)
            .child(body)
            .children(controls);
        // The admin row's left bar (`border-l-2 border-l-accent`).
        let bubble = if m.is_admin && !deleted {
            div()
                .max_w(relative(0.78))
                .flex()
                .child(div().w(px(2.)).rounded_l(px(16.)).bg(h(c.accent)))
                .child(bubble.max_w(relative(1.)).rounded_l(px(0.)).border_l_0())
        } else {
            bubble
        };
        hit(format!("community-message-{}", m.id))
            .group(format!("community-row-{}", m.id))
            .flex()
            .w_full()
            .map(|d| {
                if own && !deleted {
                    d.justify_end()
                } else {
                    d.justify_start()
                }
            })
            .child(bubble)
    }

    fn composer(
        &self,
        p: &CommunityPage,
        chat: &Chat,
        c: &Colors,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let send_off = p.send_disabled();
        let field: AnyElement = match &self.inputs {
            Some(i) => tag(div().flex_1().min_w_0(), "community-composer")
                .child(
                    Textarea::new(&i.composer)
                        .appearance(false)
                        .disabled(!p.can_type())
                        .text_size(px(14.)),
                )
                .into_any_element(),
            None => div().flex_1().into_any_element(),
        };
        let err = chat.composer.err.clone().unwrap_or_default();
        div()
            .border_t_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .p(px(12.))
            .child(
                div()
                    .flex()
                    .items_end()
                    .gap(px(8.))
                    .rounded(px(12.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel_2))
                    .p(px(8.))
                    .child(field)
                    .child(
                        hit("community-send")
                            .flex()
                            .flex_none()
                            .size(px(32.))
                            .items_center()
                            .justify_center()
                            .rounded(px(8.))
                            .bg(h(c.accent))
                            .when(send_off, |d| d.opacity(0.4))
                            .child(icon("Send", 16., h(c.background)))
                            // Composer.tsx:121 (U16b1a), shown disabled too.
                            .tooltip(tip("Send (Enter)"))
                            // Composer.tsx:116-124: named by its `title`.
                            .pressable(Role::Button, "Send (Enter)", c.accent)
                            .when(!send_off, |d| {
                                d.cursor_pointer().on_click(
                                    cx.listener(|this, _, _, cx| this.act(CommunityPage::send, cx)),
                                )
                            })
                            .control(send_off),
                    ),
            )
            .child(
                div()
                    .mt(px(4.))
                    .flex()
                    .justify_between()
                    .px(px(4.))
                    .text_size(px(10.))
                    .text_color(h(c.muted))
                    .child(tag(div().child(err), "community-composer-error"))
                    .child(tag(
                        div().child(p.composer_count()),
                        "community-composer-count",
                    )),
            )
    }

    fn members(
        &self,
        p: &CommunityPage,
        chat: &Chat,
        scroll: &ScrollHandle,
        c: &Colors,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let sorted = types::sort_members(&chat.members, p.nick());
        let my = p.nick().map(str::to_lowercase);
        let muted = h(c.muted);
        let panel_2 = h(c.panel_2);
        let mut list = div().flex().flex_col().px(px(4.)).py(px(4.));
        for nick in &sorted {
            let me = my.as_deref() == Some(nick.to_lowercase().as_str());
            let dot = div()
                .size(px(6.))
                .flex_none()
                .rounded_full()
                .bg(h(c.accent));
            let row = hit(format!("community-member-{nick}"))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(4.))
                .px(px(8.))
                .py(px(4.))
                .font_family(fonts::MONO)
                .text_size(px(12.))
                .text_color(if me { h(c.accent) } else { h(c.foreground) })
                .child(dot);
            let row: AnyElement = if me {
                // MembersList.tsx:94: `title={isSelf ? "You" : nick}` on the
                // row that isn't a button: only the own one here, since the
                // page always passes `onSelectNick` (CommunityChat.tsx:492).
                row.tooltip(tip("You"))
                    .child(
                        div().flex().min_w_0().truncate().child(nick.clone()).child(
                            div()
                                .ml(px(4.))
                                .text_size(px(10.))
                                .text_color(muted)
                                .child("(you)"),
                        ),
                    )
                    .into_any_element()
            } else {
                let peer = nick.clone();
                row.cursor_pointer()
                    .hover(move |s| s.bg(panel_2))
                    .child(div().min_w_0().truncate().child(nick.clone()))
                    // MembersList.tsx:78 (U16b1a).
                    .tooltip(tip(format!("Direct message {nick}")))
                    // MembersList.tsx:75-84
                    .pressable(Role::Button, nick.clone(), c.accent)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(t) = this.page().and_then(|p| p.select_nick(&peer)) {
                            this.act(|p| p.open_dm(Some(t)), cx);
                        }
                    }))
                    .aria_description(format!("Direct message {nick}"))
                    .control(false)
                    .into_any_element()
            };
            list = list.child(row);
        }
        let empty = sorted.is_empty().then(|| {
            div()
                .px(px(12.))
                .py(px(8.))
                .text_size(px(10.))
                .text_color(muted)
                .child("No one connected.")
        });
        hit("community-members-list")
            .flex()
            .flex_col()
            .flex_none()
            .w(px(192.))
            .h_full()
            .border_l_1()
            .border_color(h(c.border))
            .bg(h(c.panel))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(h(c.border))
                    .px(px(12.))
                    .py(px(8.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(icon("Users", 14., muted))
                            .child(section_label("community-members-label", "Members", c)),
                    )
                    .child(tag(
                        div()
                            .font_family(fonts::MONO)
                            .text_size(px(10.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(muted)
                            .child(tracked(sorted.len().to_string(), MEMBERS_COUNT_TRACKING)),
                        "community-members-count",
                    )),
            )
            .children(empty)
            .when(!sorted.is_empty(), |d| {
                d.child(
                    div()
                        .id("community-members-scroll")
                        .flex_1()
                        .overflow_y_scroll()
                        .scroll_focus_into_view(scroll)
                        .child(list),
                )
            })
    }

    fn nick_modal(&self, chat: &Chat, c: &Colors, cx: &mut Context<Self>) -> Stateful<Div> {
        let field: AnyElement = match &self.inputs {
            Some(i) => tag(
                div()
                    .mt(px(16.))
                    .w_full()
                    .rounded(px(8.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel_2))
                    .px(px(12.))
                    .py(px(4.))
                    .font_family(fonts::MONO)
                    // NicknameModal.tsx:60 (U22k5c1).
                    .map(|d| field_ring(d, self.ringed == Some(Ringed::Nick), c)),
                "community-nick-input",
            )
            .child(Input::new(&i.nick).appearance(false).text_size(px(14.)))
            .into_any_element(),
            None => div().into_any_element(),
        };
        let err = chat.nick_modal.err.clone().map(|e| {
            tag(
                div()
                    .mt(px(4.))
                    .text_size(px(12.))
                    .text_color(h(c.accent))
                    .child(e),
                "community-nick-error",
            )
        });
        hit("community-nick-modal")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui_kit::black().opacity(0.5))
            .occlude()
            .child(
                div()
                    .w(px(420.))
                    .max_w(relative(0.92))
                    .rounded(px(16.))
                    .border_1()
                    .border_color(h(c.border))
                    .bg(h(c.panel))
                    .p(px(20.))
                    .shadow_2xl()
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(h(c.foreground))
                            .child("Pick a nickname"),
                    )
                    .child(
                        div()
                            .mt(px(4.))
                            .text_size(px(14.))
                            .line_height(px(20.))
                            .text_color(h(c.muted))
                            .child("This is how you\u{2019}ll appear in the community chat. You can change it later from this page\u{2019}s settings."),
                    )
                    .child(field)
                    .children(err)
                    .child(
                        div().mt(px(16.)).flex().justify_end().child(
                            accent_button("community-nick-join", "Join", c)
                                .rounded(px(8.))
                                .px(px(16.))
                                // NicknameModal.tsx:74-79
                                .pressable(Role::Button, "Join", c.accent)
                                .when_some(self.inputs.as_ref(), |d, i| d.track_focus(&i.nick_join))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.act(CommunityPage::submit_nick, cx)
                                }))
                                .control(false),
                        ),
                    ),
            )
    }
}

/// "Load older messages", or "Loading…" while it does (MessageList.tsx:141,
/// DMThread.tsx:118).
pub(super) fn older_label(loading: bool) -> &'static str {
    if loading {
        "Loading\u{2026}"
    } else {
        "Load older messages"
    }
}

/// `MessageBody`: the text with its `http(s)://` URLs as links, whitespace
/// kept (`whitespace-pre-wrap break-words text-sm leading-6`; `TabText`
/// breaks it where Chromium does, a run too long for the line at its
/// edge, U36c2n, U36c2w). The whole body is laid out by one [`TabText`] so a
/// trailing `\n` makes no extra line and text after a URL flows inline
/// instead of wrapping as a flex item. Each URL is overlaid with a real
/// pressable `Role::Link` control with AccessKit's `url` property
/// (U22k1 / U22f5) rather than a synthetic `claudius_a11y::BlockA11y` node:
/// Community messages are plain text + URLs (not opaque `TextView` markdown),
/// so real controls give VoiceOver and Tab DOM-order stops with focus rings
/// and Enter/Space/click activation emitting [`CommunityEvent::External`].
fn message_body(id: &str, body: &str, c: &Colors, cx: &mut Context<CommunityScreen>) -> AnyElement {
    let segments = types::linkify_urls(body);
    let root = tag(
        div()
            .text_size(px(14.))
            .line_height(px(24.))
            .text_color(h(c.foreground)),
        format!("community-message-body-{id}"),
    );
    let mut url_ranges: Vec<(Range<usize>, String)> = Vec::new();
    let mut offset = 0usize;
    for seg in segments {
        match seg {
            Segment::Text(t) => offset += t.len(),
            Segment::Url(u) => {
                let end = offset + u.len();
                url_ranges.push((offset..end, u));
                offset = end;
            }
        }
    }
    if url_ranges.is_empty() {
        return root
            .when(!body.is_empty(), |d| {
                d.child(tab_text(body.to_owned()).break_words())
            })
            .into_any_element();
    }
    let accent = HighlightStyle {
        color: Some(h(c.accent)),
        ..Default::default()
    };
    let text = tab_text(body.to_owned())
        .break_words()
        .with_highlights(url_ranges.iter().map(|(r, _)| (r.clone(), accent)));
    let layout = text.layout().clone();
    let links = url_ranges
        .into_iter()
        .enumerate()
        .map(|(link_index, (range, u))| {
            let link_id = format!("community-message-link-{id}-{link_index}");
            let url = u.clone();
            let href = u.clone();
            let cont_url = u.clone();
            let weak = cx.entity().downgrade();
            let on_open: OpenLink = Rc::new(move |_, cx| {
                weak.update(cx, |_, cx| {
                    cx.emit(CommunityEvent::External(cont_url.clone()));
                })
                .ok();
            });
            let element = hit(link_id)
                .size_full()
                .rounded(px(3.))
                .cursor_pointer()
                .hover(|s| s.border_b_1().border_color(h(c.accent)))
                // MessageBody.tsx:26-38: `<a href={seg.href}>`, named by its URL.
                .pressable(Role::Link, u, c.accent)
                .on_click(cx.listener(move |_, _, _, cx| {
                    cx.emit(CommunityEvent::External(url.clone()));
                }))
                .control(false)
                .a11y_url(href)
                .into_any_element();
            InlineLink {
                range,
                element,
                on_open,
            }
        })
        .collect();
    root.child(LinkedTabText {
        text: text.into_any_element(),
        layout,
        links,
    })
    .into_any_element()
}

type OpenLink = Rc<dyn Fn(&mut Window, &mut App)>;

struct InlineLink {
    range: Range<usize>,
    element: AnyElement,
    on_open: OpenLink,
}

struct LinkedTabTextPrepaint {
    prepainted_links: Vec<usize>,
    extra_hits: Vec<(Hitbox, OpenLink)>,
}

/// A single [`TabText`] with inline pressable link controls positioned over
/// each URL's laid-out glyph rect(s) (U36c2w).
struct LinkedTabText {
    text: AnyElement,
    layout: TabTextLayout,
    links: Vec<InlineLink>,
}

impl Element for LinkedTabText {
    type RequestLayoutState = ();
    type PrepaintState = LinkedTabTextPrepaint;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let text_id = self.text.request_layout(window, cx);
        (text_id, ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> LinkedTabTextPrepaint {
        self.text.prepaint(window, cx);
        let lines = self.layout.lines().unwrap_or_default();
        let line_height = if !lines.is_empty() {
            self.layout
                .size()
                .map(|s| s.height / (lines.len() as f32))
                .unwrap_or(px(24.))
        } else {
            px(24.)
        };
        let mut prepainted_links = Vec::with_capacity(self.links.len());
        let mut extra_hits = Vec::new();
        for (idx, link) in self.links.iter_mut().enumerate() {
            let mut rects = Vec::new();
            for (line_idx, line_range) in lines.iter().enumerate() {
                let s = link.range.start.max(line_range.start);
                let e = link.range.end.min(line_range.end);
                if s < e {
                    let x0 = self
                        .layout
                        .x_for(line_idx, s - line_range.start)
                        .unwrap_or(0.);
                    let x1 = self
                        .layout
                        .x_for(line_idx, e - line_range.start)
                        .unwrap_or(x0);
                    let y = line_height * (line_idx as f32);
                    rects.push(Bounds {
                        origin: bounds.origin + point(px(x0), y),
                        size: size(px((x1 - x0).max(1.)), line_height),
                    });
                }
            }
            if let Some((first, rest)) = rects.split_first() {
                link.element.prepaint_as_root(
                    first.origin,
                    first.size.map(AvailableSpace::Definite),
                    window,
                    cx,
                );
                prepainted_links.push(idx);
                for &r in rest {
                    let hitbox = window.insert_hitbox(r, HitboxBehavior::Normal);
                    extra_hits.push((hitbox, link.on_open.clone()));
                }
            }
        }
        LinkedTabTextPrepaint {
            prepainted_links,
            extra_hits,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _: &mut (),
        prepaint: &mut LinkedTabTextPrepaint,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.text.paint(window, cx);
        for &idx in &prepaint.prepainted_links {
            self.links[idx].element.paint(window, cx);
        }
        for (hitbox, on_open) in prepaint.extra_hits.drain(..) {
            window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
            window.on_mouse_event(move |ev: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Bubble
                    && ev.button == MouseButton::Left
                    && hitbox.is_hovered(window)
                {
                    on_open(window, cx);
                }
            });
        }
    }
}

impl IntoElement for LinkedTabText {
    type Element = Self;

    fn into_element(self) -> Self {
        self
    }
}
