//! [`AssetsPage`]: `app/[workspaceId]/assets/page.tsx`, its `useAssets`
//! (`lib/client/useAssets.ts`) and `FileDetail`'s state
//! (`components/files/FileDetail.tsx`) as a model without GPUI. Each action
//! returns the [`Out`]s to carry out; each reply comes back through its
//! `*_settled` method.
//!
//! The rules, as the TS runs them:
//! - mounting reads the first page (`loading` starts true, useAssets.ts:24);
//!   a change of the scope, the type or the query reads again without
//!   "loading…" (the effect's deps, :63); Re-index is `refresh(true)`
//!   (page.tsx:52): "loading…" and a read with `backfill=1`. The trigger
//!   keeps its `backfill`, so every later read of the effect backfills too,
//!   until a plain `refresh()` (the one after a delete) clears it;
//! - a newer read aborts the one in flight (only the latest reply counts);
//!   a read that lands replaces the items and the cursor and clears the
//!   error; one that fails keeps both and shows its message; either ends
//!   "loading…" (:43-59);
//! - Load more shows while there is a cursor (`hasMore`), and appends the
//!   next page when it answers ok (nothing otherwise; no guard against a
//!   second click, and a filter change doesn't drop its reply, :67-82);
//! - a tile opens the detail over that row's cwd (`a.cwd ?? cwd`), which
//!   reads its uses (`null` is "Loading…" until they land; a failed read is
//!   `[]`, a rejected one stays "Loading…", useAssets.ts:84-89);
//! - Delete asks `confirm()` first, then disables itself ("Deleting…");
//!   ok refreshes the list (no backfill) and closes the detail, whatever
//!   detail is open by then; not ok enables the button again and shows
//!   nothing (FileDetail.tsx:37-54);
//! - a use's link goes to `/?session=…&at=…` and closes the detail
//!   (FileDetail.tsx:116-118); the header's "Chat" goes to `/`;
//! - a new root under the page (the workspace's `rootPath` moved,
//!   U21p6i4) closes the detail (page.tsx:27-30) and reads the list again
//!   (the effect's `cwd` dep), aborting the read in flight, with no
//!   "loading…": the items, the cursor, the error, the filters and the
//!   trigger's `backfill` stay until it answers. A Load more sent for the
//!   old root is dropped. A delete `confirm()` that is up stays until it
//!   is answered (the TS's blocks the page), then the detail closes.

use crate::types::{AssetRow, IaScope, Scope, TypeFilter, UseRow, search_params};
use claudius_agent::js;

/// The page size (`limit: "60"`, useAssets.ts:39).
pub const LIMIT: &str = "60";

/// The `confirm()` before a delete (FileDetail.tsx:40).
pub const DELETE_CONFIRM: &str =
    "Removes from your file gallery. Conversations that included this file are unaffected.";

/// One list read's parameters.
#[derive(Clone, Debug, PartialEq)]
pub struct ListQuery {
    pub cwd: String,
    pub scope: Scope,
    pub type_filter: TypeFilter,
    pub q: String,
    /// `backfill=1` (the main read only).
    pub backfill: bool,
    /// `cursor` (Load more only).
    pub cursor: Option<f64>,
}

impl ListQuery {
    /// The URL: `/api/assets?${params}`, the params in the hook's order
    /// (`scope, type, q, limit[, cursor]`, then `cwd` when non-empty, then
    /// `backfill`).
    pub fn url(&self) -> String {
        let cursor = self.cursor.map(js::number_to_string);
        let mut pairs: Vec<(&str, &str)> = vec![
            ("scope", self.scope.as_str()),
            ("type", self.type_filter.as_str()),
            ("q", &self.q),
            ("limit", LIMIT),
        ];
        if let Some(c) = &cursor {
            pairs.push(("cursor", c));
        }
        if !self.cwd.is_empty() {
            pairs.push(("cwd", &self.cwd));
        }
        if self.backfill {
            pairs.push(("backfill", "1"));
        }
        format!("/api/assets?{}", search_params(&pairs))
    }
}

/// A list page: the items and `nextCursor`.
pub type Listing = (Vec<AssetRow>, Option<f64>);

/// What the page asks its host to do.
#[derive(Clone, Debug, PartialEq)]
pub enum Out {
    /// The main read, answered through [`AssetsPage::list_settled`] with
    /// `read`.
    List { read: u64, query: ListQuery },
    /// Load more, answered through [`AssetsPage::more_settled`].
    More { query: ListQuery },
    /// `fetchUses(cwd, hash)`, answered through
    /// [`AssetsPage::uses_settled`] with `detail`.
    Uses {
        detail: u64,
        cwd: String,
        hash: String,
    },
    /// `deleteAssetClient(cwd, hash)`, answered through
    /// [`AssetsPage::delete_settled`] with `detail`.
    Delete {
        detail: u64,
        cwd: String,
        hash: String,
    },
    /// A `<Link href>`.
    Navigate(String),
}

/// The open `FileDetail`.
#[derive(Clone, Debug, PartialEq)]
pub struct Detail {
    /// Its mount (a reply for an earlier one is dropped).
    pub id: u64,
    pub asset: AssetRow,
    /// `asset.cwd ?? cwd`.
    pub cwd: String,
    /// `useState<UseRow[] | null>(null)`.
    pub uses: Option<Vec<UseRow>>,
    pub deleting: bool,
    /// The delete `confirm()` is up.
    pub confirm: bool,
}

/// The page's state (see the module docs).
#[derive(Clone, Debug, PartialEq)]
pub struct AssetsPage {
    cwd: String,
    /// `useState<Scope>("project")`.
    pub scope: Scope,
    /// `useState<TypeFilter>("all")`.
    pub type_filter: TypeFilter,
    pub query: String,
    pub items: Vec<AssetRow>,
    /// `useState(true)`.
    pub loading: bool,
    pub error: Option<String>,
    pub next_cursor: Option<f64>,
    /// `refetchTrigger.backfill`.
    backfill: bool,
    /// The latest read's id (an older reply was aborted).
    read: u64,
    pub detail: Option<Detail>,
    details: u64,
    /// The root moved while the delete `confirm()` was up: the detail
    /// closes once it is answered.
    closes_detail: bool,
}

impl AssetsPage {
    /// The page mounted over `cwd` (the active workspace's root), and its
    /// first read.
    pub fn mount(cwd: &str) -> (AssetsPage, Vec<Out>) {
        let mut page = AssetsPage {
            cwd: cwd.to_owned(),
            scope: Scope::Project,
            type_filter: TypeFilter::All,
            query: String::new(),
            items: Vec::new(),
            loading: true,
            error: None,
            next_cursor: None,
            backfill: false,
            read: 0,
            detail: None,
            details: 0,
            closes_detail: false,
        };
        let outs = page.fetch();
        (page, outs)
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    /// `useActiveCwd()` changed under the mounted page: the workspace's
    /// root moved (another client's save, another window's move), and the
    /// page stays, as the TS's does once `useWorkspaces`' re-read lands
    /// (U21p6i4). The render-phase reset closes the detail (page.tsx:27-30)
    /// and the list effect reads the new root (useAssets.ts:33-63, the read
    /// in flight aborted), without "loading…" and with the trigger's
    /// `backfill` as it is. The scope, the type, the query, the items, the
    /// cursor and the error stay until the read answers. A delete
    /// `confirm()` that is up keeps its detail until it is answered: the
    /// TS's `confirm()` blocks the page, so the move lands after it. The
    /// same root does nothing.
    pub fn set_cwd(&mut self, cwd: &str) -> Vec<Out> {
        if self.cwd == cwd {
            return Vec::new();
        }
        self.cwd = cwd.to_owned();
        if self.detail.as_ref().is_some_and(|d| d.confirm) {
            self.closes_detail = true;
        } else {
            self.detail = None;
        }
        self.fetch()
    }

    /// `hasMore`: `nextCursor != null`.
    pub fn has_more(&self) -> bool {
        self.next_cursor.is_some()
    }

    /// The toggle's side.
    pub fn ia_scope(&self) -> IaScope {
        IaScope::of(self.scope)
    }

    /// Whether the read in flight would backfill (`refetchTrigger.backfill`).
    pub fn backfills(&self) -> bool {
        self.backfill
    }

    fn query_for(&self, cursor: Option<f64>) -> ListQuery {
        ListQuery {
            cwd: self.cwd.clone(),
            scope: self.scope,
            type_filter: self.type_filter,
            q: self.query.clone(),
            backfill: cursor.is_none() && self.backfill,
            cursor,
        }
    }

    /// The effect's fetch: a new read (aborting the one in flight).
    fn fetch(&mut self) -> Vec<Out> {
        self.read += 1;
        vec![Out::List {
            read: self.read,
            query: self.query_for(None),
        }]
    }

    /// The header toggle (page.tsx:45): a new scope reads again.
    pub fn set_ia_scope(&mut self, side: IaScope) -> Vec<Out> {
        self.set_scope(side.scope())
    }

    pub fn set_scope(&mut self, scope: Scope) -> Vec<Out> {
        if self.scope == scope {
            return Vec::new();
        }
        self.scope = scope;
        self.fetch()
    }

    /// A type button (page.tsx:64).
    pub fn set_type(&mut self, t: TypeFilter) -> Vec<Out> {
        if self.type_filter == t {
            return Vec::new();
        }
        self.type_filter = t;
        self.fetch()
    }

    /// The search field's `onChange`: each new text reads again.
    pub fn set_query(&mut self, q: &str) -> Vec<Out> {
        if self.query == q {
            return Vec::new();
        }
        self.query = q.to_owned();
        self.fetch()
    }

    /// `refresh(backfill)` (useAssets.ts:62): "loading…" and a new read.
    pub fn refresh(&mut self, backfill: bool) -> Vec<Out> {
        self.loading = true;
        self.backfill = backfill;
        self.fetch()
    }

    /// Re-index (page.tsx:52): `refresh(true)`.
    pub fn reindex(&mut self) -> Vec<Out> {
        self.refresh(true)
    }

    /// The main read answered (useAssets.ts:47-59); an aborted one is
    /// dropped.
    pub fn list_settled(&mut self, read: u64, reply: Result<Listing, String>) -> Vec<Out> {
        if read != self.read {
            return Vec::new();
        }
        match reply {
            Ok((items, cursor)) => {
                self.items = items;
                self.next_cursor = cursor;
                self.error = None;
            }
            Err(e) => self.error = Some(e),
        }
        self.loading = false;
        Vec::new()
    }

    /// Load more (useAssets.ts:67): nothing without a cursor.
    pub fn load_more(&mut self) -> Vec<Out> {
        match self.next_cursor {
            None => Vec::new(),
            Some(c) => vec![Out::More {
                query: self.query_for(Some(c)),
            }],
        }
    }

    /// Load more answered: `None` is a reply that wasn't ok, or a rejection
    /// (nothing changes); a page is appended with its cursor. `cwd` is the
    /// root it was sent over: a page for a root the page has left is
    /// dropped (the TS appends it, as it does one sent before a filter
    /// change; U21p6i4).
    pub fn more_settled(&mut self, cwd: &str, reply: Option<Listing>) -> Vec<Out> {
        if cwd != self.cwd {
            return Vec::new();
        }
        if let Some((items, cursor)) = reply {
            self.items.extend(items);
            self.next_cursor = cursor;
        }
        Vec::new()
    }

    /// A tile's click (`onSelect`): the detail opens and reads the uses.
    pub fn select(&mut self, index: usize) -> Vec<Out> {
        let Some(asset) = self.items.get(index).cloned() else {
            return Vec::new();
        };
        self.details += 1;
        self.closes_detail = false;
        let cwd = asset.effective_cwd(&self.cwd);
        let out = Out::Uses {
            detail: self.details,
            cwd: cwd.clone(),
            hash: asset.hash.clone(),
        };
        self.detail = Some(Detail {
            id: self.details,
            asset,
            cwd,
            uses: None,
            deleting: false,
            confirm: false,
        });
        vec![out]
    }

    /// The overlay's close (X, Escape, the backdrop).
    pub fn close(&mut self) -> Vec<Out> {
        self.detail = None;
        self.closes_detail = false;
        Vec::new()
    }

    /// The uses answered: `None` is a rejection (they stay "Loading…").
    pub fn uses_settled(&mut self, detail: u64, uses: Option<Vec<UseRow>>) -> Vec<Out> {
        if let Some(d) = self.detail.as_mut().filter(|d| d.id == detail)
            && uses.is_some()
        {
            d.uses = uses;
        }
        Vec::new()
    }

    /// The Delete button: its `confirm()` (the button is disabled while it
    /// deletes).
    pub fn ask_delete(&mut self) -> Vec<Out> {
        if let Some(d) = self.detail.as_mut().filter(|d| !d.deleting) {
            d.confirm = true;
        }
        Vec::new()
    }

    /// The `confirm()`'s answer: OK deletes. A root that moved while it was
    /// up closes the detail now ([`AssetsPage::set_cwd`]); the delete goes
    /// on, and its answer refreshes the list over the new root.
    pub fn answer_delete(&mut self, ok: bool) -> Vec<Out> {
        let Some(d) = self.detail.as_mut().filter(|d| d.confirm) else {
            return Vec::new();
        };
        d.confirm = false;
        let mut outs = Vec::new();
        if ok {
            d.deleting = true;
            outs.push(Out::Delete {
                detail: d.id,
                cwd: d.cwd.clone(),
                hash: d.asset.hash.clone(),
            });
        }
        if std::mem::take(&mut self.closes_detail) {
            self.detail = None;
        }
        outs
    }

    /// The `DELETE` answered (`res.ok`): ok refreshes the list and closes
    /// whatever detail is open; the detail that sent it stops "Deleting…".
    pub fn delete_settled(&mut self, detail: u64, ok: bool) -> Vec<Out> {
        if let Some(d) = self.detail.as_mut().filter(|d| d.id == detail) {
            d.deleting = false;
        }
        if !ok {
            return Vec::new();
        }
        let outs = self.refresh(false);
        self.detail = None;
        outs
    }

    /// A use's link (FileDetail.tsx:116): the chat at that message, and the
    /// detail closes.
    pub fn open_use(&mut self, index: usize) -> Vec<Out> {
        let Some(href) = self
            .detail
            .as_ref()
            .and_then(|d| d.uses.as_ref())
            .and_then(|u| u.get(index))
            .map(UseRow::href)
        else {
            return Vec::new();
        };
        self.detail = None;
        vec![Out::Navigate(href)]
    }

    /// The header's "Chat" (`<Link href="/">`).
    pub fn chat_link(&mut self) -> Vec<Out> {
        vec![Out::Navigate("/".into())]
    }
}
