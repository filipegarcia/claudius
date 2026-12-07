//! [`CommunityNotifier`]: the community notifications (U16c) running over
//! a [`CommunityData`], as `CommunityNotificationsProvider` runs
//! `useCommunityNotificationsState` at the layout root: one per app, alive
//! as long as the shell, whatever the route.
//!
//! The host tells it each frame what the page knows ([`NotifierHost`]: the
//! consent in the store, and while the chat is mounted its nick, the room
//! and the DM peer in view), reads its counts for the badges, and carries
//! out its [`NotifierEvent`]s: the store writes, the shared message cache's
//! writes, and the OS notifications. The rules are [`CommunityNotify`]'s;
//! this runs its [`NotifyReq`]s.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui_kit::{Context, EventEmitter, Task};

use crate::data::CommunityData;
use crate::notify::{
    CacheOp, CommunityNotify, NotifyLocal, NotifyReply, NotifyReq, NotifyToast, ROOMS_POLL_MS,
};
use crate::types::Consent;

/// What the notifier asks of its host.
#[derive(Clone, Debug, PartialEq)]
pub enum NotifierEvent {
    /// `localStorage.setItem` (`Some`) / `removeItem` (`None`).
    Store { key: String, value: Option<String> },
    /// A write to the per-room message cache the page shares.
    Cache(CacheOp),
    /// An OS notification (`new Notification(...)`).
    Toast(NotifyToast),
}

/// What the page tells the hook, read by the host each frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NotifierHost {
    /// `readCommunityConsent()` (the store's, as the `storage` listener
    /// reads it).
    pub consent: Option<Consent>,
    /// `Some` while `CommunityChat` is mounted: what its three effects push
    /// (`setViewingRoom(visible ? currentRoom : null)`,
    /// `setViewingPeer(visible ? currentPeer : null)`, `setMyNick(nick)`).
    pub chat: Option<ChatInView>,
}

/// The mounted chat's side of [`NotifierHost`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatInView {
    pub nick: Option<String>,
    /// The room in view (`None` while the window is hidden).
    pub room: Option<String>,
    /// The DM peer in view (`None` while the window is hidden).
    pub peer: Option<String>,
}

/// See the module docs.
pub struct CommunityNotifier {
    data: Arc<dyn CommunityData>,
    /// The store's values until the first [`Self::set_host`] mounts it.
    local: Option<NotifyLocal>,
    model: Option<CommunityNotify>,
    clock: fn() -> f64,
    rooms: Option<Task<()>>,
    streams: HashMap<u64, Task<()>>,
    dm_stream: Option<Task<()>>,
    /// The chat was mounted on the last frame (its unmount pushes nulls).
    chat_mounted: bool,
}

impl EventEmitter<NotifierEvent> for CommunityNotifier {}

impl CommunityNotifier {
    /// The notifier over `data`, with the store's values; it mounts on the
    /// first [`Self::set_host`].
    pub fn new(data: Arc<dyn CommunityData>, local: NotifyLocal, _cx: &mut Context<Self>) -> Self {
        CommunityNotifier {
            data,
            local: Some(local),
            model: None,
            clock: crate::page::now_ms,
            rooms: None,
            streams: HashMap::new(),
            dm_stream: None,
            chat_mounted: false,
        }
    }

    /// `Date.now()` (tests): set before the first [`Self::set_host`].
    pub fn set_clock(&mut self, clock: fn() -> f64) {
        self.clock = clock;
    }

    /// The model, once mounted.
    pub fn model(&self) -> Option<&CommunityNotify> {
        self.model.as_ref()
    }

    /// `unreadCount` (0 before the mount).
    pub fn unread_count(&self) -> u32 {
        self.model.as_ref().map_or(0, CommunityNotify::unread_count)
    }

    /// The bell (off before the mount).
    pub fn enabled(&self) -> bool {
        self.model.as_ref().is_some_and(CommunityNotify::enabled)
    }

    /// The page's badges: the bell and the counts.
    pub fn badges(&self) -> crate::view::Badges {
        match &self.model {
            Some(m) => crate::view::Badges {
                enabled: m.enabled(),
                unread_by_room: m.unread_by_room().clone(),
                unread_by_peer: m.unread_by_peer().clone(),
            },
            None => crate::view::Badges::default(),
        }
    }

    /// What the page knows this frame: mounts the hook on the first call,
    /// then pushes what changed, in `CommunityChat`'s effect order (the
    /// room, the peer, the nick).
    pub fn set_host(&mut self, host: NotifierHost, cx: &mut Context<Self>) {
        if self.model.is_none() {
            let mut local = self.local.take().unwrap_or_default();
            local.consent = host.consent;
            let (model, out) =
                CommunityNotify::mount_with_clock(&self.data.server_url(), local, self.clock);
            self.model = Some(model);
            self.run(out, cx);
            cx.notify();
        }
        self.act(|m| m.set_consent(host.consent), cx);
        let mounted = host.chat.is_some();
        let chat = host.chat.unwrap_or_default();
        if mounted || self.chat_mounted {
            let (room, peer) = (chat.room.clone(), chat.peer.clone());
            if self
                .model
                .as_ref()
                .map(|m| m.viewing_room().map(str::to_owned))
                != Some(room.clone())
            {
                self.act(|m| m.set_viewing_room(room), cx);
            }
            if self
                .model
                .as_ref()
                .map(|m| m.viewing_peer().map(str::to_owned))
                != Some(peer.clone())
            {
                self.act(|m| m.set_viewing_peer(peer), cx);
            }
        }
        if mounted {
            self.act(|m| m.set_my_nick(chat.nick), cx);
        }
        self.chat_mounted = mounted;
    }

    /// The bell's toggle (`setEnabled(!enabled)`).
    pub fn toggle(&mut self, cx: &mut Context<Self>) {
        let next = !self.enabled();
        self.act(|m| m.set_enabled(next), cx);
    }

    /// Runs `f` on the model, then its requests; notifies when the badges
    /// changed.
    pub fn act(
        &mut self,
        f: impl FnOnce(&mut CommunityNotify) -> Vec<NotifyReq>,
        cx: &mut Context<Self>,
    ) {
        let before = self.badges();
        let Some(m) = self.model.as_mut() else {
            return;
        };
        let out = f(m);
        self.run(out, cx);
        if self.badges() != before {
            cx.notify();
        }
    }

    fn reply(&mut self, reply: NotifyReply, cx: &mut Context<Self>) {
        self.act(|m| m.reply(reply), cx);
    }

    fn run(&mut self, out: Vec<NotifyReq>, cx: &mut Context<Self>) {
        for req in out {
            let data = self.data.clone();
            match req {
                NotifyReq::Store { key, value } => cx.emit(NotifierEvent::Store {
                    key: key.to_owned(),
                    value,
                }),
                NotifyReq::Cache(op) => cx.emit(NotifierEvent::Cache(op)),
                NotifyReq::Toast(t) => cx.emit(NotifierEvent::Toast(t)),
                NotifyReq::Prefs => cx
                    .spawn(async move |this, cx| {
                        let prefs = data.prefs().await;
                        this.update(cx, |this, cx| this.reply(NotifyReply::Prefs(prefs), cx))
                            .ok();
                    })
                    .detach(),
                NotifyReq::StartRooms { poll } => {
                    self.rooms = Some(cx.spawn(async move |this, cx| {
                        loop {
                            let rooms = data.rooms().await;
                            let alive = this
                                .update(cx, |this, cx| {
                                    this.reply(NotifyReply::Rooms(poll, rooms), cx)
                                })
                                .is_ok();
                            if !alive {
                                break;
                            }
                            cx.background_executor()
                                .timer(Duration::from_millis(ROOMS_POLL_MS))
                                .await;
                        }
                    }));
                }
                NotifyReq::StopRooms => self.rooms = None,
                NotifyReq::OpenStream { stream, room, nick } => {
                    let mut s = data.stream(&room, nick.as_deref());
                    let task = cx.spawn(async move |this, cx| {
                        while let Some(msg) = s.next().await {
                            let alive = this
                                .update(cx, |this, cx| {
                                    this.reply(NotifyReply::Stream(stream, msg), cx)
                                })
                                .is_ok();
                            if !alive {
                                break;
                            }
                        }
                    });
                    self.streams.insert(stream, task);
                }
                // Dropping the tasks closes the connections.
                NotifyReq::CloseStreams => self.streams.clear(),
                NotifyReq::OpenDmStream { stream, nick } => {
                    self.dm_stream = None;
                    let mut s = data.dm_stream(&nick);
                    self.dm_stream = Some(cx.spawn(async move |this, cx| {
                        while let Some(msg) = s.next().await {
                            let alive = this
                                .update(cx, |this, cx| {
                                    this.reply(NotifyReply::DmStream(stream, msg), cx)
                                })
                                .is_ok();
                            if !alive {
                                break;
                            }
                        }
                    }));
                }
                NotifyReq::CloseDmStream => self.dm_stream = None,
            }
        }
    }
}
