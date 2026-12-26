"use client";

import { useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import Link from "next/link";
import { AlertTriangle, ArrowLeft, Plus, RefreshCw, Save, Search, Settings as SettingsIcon, Trash2, X } from "lucide-react";
import { SideNav } from "@/components/nav/SideNav";
import { useActiveCwd } from "@/lib/client/useActiveCwd";
import { useSettings } from "@/lib/client/useSettings";
import type {
  ClaudeSettings,
  ModelPricingSettings,
  SettingsScope,
} from "@/lib/server/settings";
import {
  curatedPickerOptions,
  normalizeModelPicker,
  type ModelPickerOption,
  type ModelPickerSettings,
} from "@/lib/shared/model-picker-settings";
import { useTheme, THEMES, type ThemeId } from "@/lib/client/theme";
import { useLinkTarget } from "@/lib/client/link-target";
import { LINK_TARGETS } from "@/lib/shared/link-target";
import { autoMemoryValueFor, effectiveAutoMemory } from "@/lib/shared/auto-memory-setting";
import { useIsElectron } from "@/lib/client/useElectron";
import { EDITORS, useEditor, type EditorId } from "@/lib/client/ide";
import { UpdaterSettingsSection } from "@/components/updater/UpdaterSettingsSection";
import { ShortcutsSection } from "@/components/settings/ShortcutsSection";
import { RateLimitWarningSection } from "@/components/settings/RateLimitWarningSection";
import { ContextWarningSection } from "@/components/settings/ContextWarningSection";
import { ResumeFromSummarySection } from "@/components/settings/ResumeFromSummarySection";
import { GoalBannerSection } from "@/components/settings/GoalBannerSection";
import { LayoutSection } from "@/components/settings/LayoutSection";
import { BackupSection } from "@/components/settings/BackupSection";
import { ChatSizeSection } from "@/components/settings/ChatSizeSection";
import { FilePermissionsSection } from "@/components/settings/FilePermissionsSection";
import {
  ADVISOR_COPY,
  advisorOptions,
  advisorPickerState,
  type AdvisorChoice,
  hasFableModel,
  normalizeAdvisorChoice,
} from "@/lib/shared/advisor";
import { useMediaPreferences } from "@/lib/client/useMediaPreferences";
import { attributionFieldState } from "@/lib/shared/attribution-setting";
import { stringListSettingValue } from "@/lib/shared/string-list-setting";
import { settingOverriddenBy, settingOverrideNote } from "@/lib/shared/setting-override";
import {
  settingsSaveLanding,
  workspaceSwitchReseeds,
  type SettingsSaveState,
} from "@/lib/shared/settings-save-landing";
import {
  AUTO_COMPACT_WINDOW_MAX,
  AUTO_COMPACT_WINDOW_MIN,
  autoCompactWindowInputWarning,
  isAutoCompactWindowOutOfRange,
  parseAutoCompactWindowInput,
  readPerModelAutoCompact,
  setModelAutoCompactWindow,
} from "@/lib/shared/auto-compact-window";
import { cn } from "@/lib/utils/cn";
import { setStatusLineCommand, setStatusLineRefreshInterval, type StatusLineConfig } from "@/lib/shared/status-line";
import { nextWorktree, parseDirList } from "@/lib/shared/worktree-settings";
import { STATIC_OUTPUT_STYLES } from "@/lib/shared/output-styles";
import { MODEL_PRICING_MULTIPLIER_MAX } from "@/lib/shared/cost-pricing";

const SCOPE_LABELS: Record<SettingsScope, string> = {
  user: "User",
  project: "Project",
  local: "Local",
};

const SDK_THEMES = ["auto", "dark", "light", "dark-daltonized", "light-daltonized", "ansi"];
const OUTPUT_STYLES = STATIC_OUTPUT_STYLES;

export default function SettingsPage() {
  const cwd = useActiveCwd();

  const settings = useSettings(cwd);
  const [scope, setScope] = useState<SettingsScope>("user");
  const [showRaw, setShowRaw] = useState(false);
  // Settings search — Chrome/Firefox-style filter that hides any section whose
  // name/keywords don't match the query. Ignored in Raw JSON mode (one big
  // textarea, nothing to filter).
  const [query, setQuery] = useState("");
  const [draft, setDraft] = useState<ClaudeSettings>({});
  // CC 2.1.323 — the settings `draft` was seeded from. Save sends only the
  // keys that differ from it, merged server-side into a fresh read, so a hand
  // edit to settings.json made after the page loaded isn't undone.
  const [baseline, setBaseline] = useState<ClaudeSettings>({});
  const [rawDraft, setRawDraft] = useState<string>("");
  const [rawError, setRawError] = useState<string | null>(null);
  const [dirty, setDirty] = useState(false);
  // Set by the explicit Refresh button so the next payload re-seeds even
  // over an unsaved edit — "reload from disk" should mean exactly that.
  const [forceReseed, setForceReseed] = useState(false);
  // Bumped each time the draft is re-seeded. Keys the editors that keep
  // text of their own ("Other" and the auto-compact field), so they start
  // again from the draft only when it is re-seeded: a read that an
  // in-progress edit keeps from re-seeding leaves their unsaved text alone
  // (U21p13m).
  const [seedGen, setSeedGen] = useState(0);
  const [saving, setSaving] = useState(false);
  const theme = useTheme();
  const linkTarget = useLinkTarget();
  const isElectron = useIsElectron();
  const ide = useEditor();
  const mediaPref = useMediaPreferences();

  const active = settings.scopes.find((s) => s.scope === scope);
  // CC 2.1.327 — the note a row shows when a higher-precedence file also sets
  // its (single-value) key, so the value on this tab doesn't take effect.
  const overrideNote = (key: string) => {
    const o = settingOverriddenBy(key, scope, settings.scopes);
    return o ? <OverrideNote settingKey={key} text={settingOverrideNote(o)} /> : null;
  };

  // Re-seed draft whenever the active scope's settings load. Done during
  // render via the "store previous props" pattern so the reset isn't a
  // sync setState inside an effect body.
  // https://react.dev/reference/react/useState#storing-information-from-previous-renders
  //
  // Keyed by `(scope, JSON of active settings)` so a re-fetch that returns
  // the same payload doesn't gratuitously wipe an in-progress edit.
  //
  // An in-progress edit is NEVER re-seeded over. `useSettings` fetches
  // asynchronously (and refetches after every save), so a payload that
  // lands a beat after the user touched a field used to wipe the draft
  // *and* clear `dirty` — the edit silently reverted and Save greyed
  // itself out. That was the flake behind
  // `sdk-update-0.3.219-workflow-size-guideline.spec.ts`: the catalog row
  // renders before settings resolve, so selecting a value and clicking
  // Save raced the first fetch, and `onSave`'s `if (!dirty) return`
  // swallowed the write. `dirty` is cleared by `onSave` on a successful
  // write instead, which lets the following refetch re-seed normally.
  // Switching scope tabs still re-seeds unconditionally — the draft
  // belongs to the scope you left, so carrying it into another one would
  // be worse than losing it.
  const reseed = () => {
    setDraft(active?.settings ?? {});
    setBaseline(active?.settings ?? {});
    setRawDraft(JSON.stringify(active?.settings ?? {}, null, 2));
    setRawError(null);
    setDirty(false);
    setForceReseed(false);
    setSeedGen((n) => n + 1);
  };
  const activeKey = `${scope}:${JSON.stringify(active?.settings ?? {})}`;
  const [lastActiveKey, setLastActiveKey] = useState(activeKey);
  if (lastActiveKey !== activeKey) {
    const scopeChanged = !lastActiveKey.startsWith(`${scope}:`);
    setLastActiveKey(activeKey);
    if (scopeChanged || forceReseed || !dirty) reseed();
  }
  // A workspace switch re-seeds the Project and Local tabs (U21p13g): their
  // file is the workspace's, so an unsaved edit there belongs to the
  // workspace left, and saving it would write it into the new workspace's
  // file. The page isn't remounted on a switch, and the new workspace's read
  // wouldn't re-seed over a dirty draft. The user file is the same one from
  // every workspace, so an edit there stays.
  const [lastCwd, setLastCwd] = useState(cwd);
  if (lastCwd !== cwd) {
    setLastCwd(cwd);
    if (workspaceSwitchReseeds(scope)) reseed();
  }
  // What `onSave` compares with once its PUT lands (it can't read this
  // render's state after the `await`).
  const latest = useRef<SettingsSaveState>({ scope, cwd, draft, rawDraft });
  useLayoutEffect(() => {
    latest.current = { scope, cwd, draft, rawDraft };
  });

  const onSave = async () => {
    if (!dirty) return;
    setSaving(true);
    try {
      let toWrite = draft;
      if (showRaw) {
        let parsed: unknown;
        try {
          parsed = JSON.parse(rawDraft);
        } catch (err) {
          setRawError(err instanceof Error ? err.message : String(err));
          return;
        }
        // The save is a patch of top-level keys against the baseline, so
        // `null` or an array would be read as "remove every key".
        if (!parsed || typeof parsed !== "object" || Array.isArray(parsed)) {
          setRawError("Settings must be a JSON object");
          return;
        }
        toWrite = parsed as ClaudeSettings;
      } else {
        toWrite = dropBlankModelPickerRows(draft);
      }
      // Clearing `dirty` here (rather than letting the post-save refetch
      // do it) is what lets the re-seed guard above protect unsaved edits.
      // The saved document is the next patch's baseline: the refetch that
      // would re-seed it is skipped while the user keeps editing.
      //
      // Only while the saved file still shows (the same scope tab and, for
      // Project or Local, the same workspace: U21p13j, U21p13g), and
      // `dirty` only while the draft is still the one saved: an edit made
      // while the save was in flight stays unsaved, so the read-back doesn't
      // re-seed over it (U21p13e).
      const started: SettingsSaveState = { scope, cwd, draft, rawDraft };
      if (await settings.save(scope, toWrite, baseline)) {
        const landed = settingsSaveLanding(started, latest.current);
        if (landed.baseline) setBaseline(toWrite);
        if (landed.clean) setDirty(false);
      }
    } finally {
      setSaving(false);
    }
  };

  const update = (patch: Partial<ClaudeSettings>) => {
    setDraft((prev) => {
      const next = { ...prev, ...patch };
      // Strip keys explicitly set to undefined.
      for (const [k, v] of Object.entries(patch)) {
        if (v === undefined) delete (next as Record<string, unknown>)[k];
      }
      return next;
    });
    setDirty(true);
    // A fresh edit supersedes a Refresh whose payload never differed (so
    // the re-seed branch never ran to clear the flag) — otherwise that
    // stale intent would discard this edit on some later refetch.
    setForceReseed(false);
  };

  // Case-insensitive substring match for the settings search. Each section
  // declares a bag of keywords (its title plus the field labels / concepts it
  // contains) so a query like "compact" or "status line" reveals the right
  // section. Disabled in Raw JSON mode so the textarea is never hidden.
  const q = showRaw ? "" : query.trim().toLowerCase();
  const show = (keywords: string) => !q || keywords.toLowerCase().includes(q);

  // Self-contained sections — filtered as whole units (their bodies are custom
  // widgets, not a flat list of fields).
  const sEditor = show("open in editor file paths tool blocks url scheme editor vscode click-through");
  const sTheme = show("web app theme dark light color appearance browser ui");
  const sPreviews = show("previews images html render inline chat file browser preview toggle");
  const sChatSize = show(
    "chat size column width font body text reading column display zoom typography big screen large display retina",
  );
  // Link target is meaningful only inside the desktop app — in the browser
  // the OS / current tab decides where links open. Roll the platform gate
  // into the visibility flag so it also clears out of the search-match
  // accounting below (otherwise a "no matches" page could appear blank
  // because the only hit was hidden by the platform check).
  const sLinkTarget =
    isElectron &&
    show("link target external browser in-app viewer click open hyperlink electron");
  const sUpdater = show("updater auto update version release channel app update install");
  const sShortcuts = show("keyboard shortcuts keybindings tab cycling navigation side nav workspace");
  const sRateLimit = show("rate limit warning threshold usage pill chat");
  const sContext = show("context window warning compact banner threshold nudge chat");
  const sResumeSummary = show("resume from summary idle stale session compact tokens prompt cache don't ask again");
  const sGoalBanner = show("session goal prompt banner hide show header objective chat");
  const sLayout = show("layout tab placement session tabs strip bar vertical horizontal left right top dock sidebar activity panel right rail collapse hide show");
  const sBackup = show("backup restore export import config bundle json snapshot");
  // macOS file-permission priming — desktop-app only (the bridge doesn't
  // exist in the browser build), so fold the platform gate into visibility
  // like sLinkTarget does.
  const sFilePerms =
    isElectron &&
    show("file permissions macos tcc documents desktop downloads pictures music movies access folder privacy claude code");
  const sWorktree = show("worktree sparse paths sparsepaths sparse-checkout cone monorepo symlink directories symlinkdirectories node_modules disk bloat");
  // Model & UI / Memory — matched per row against each field's label, so a query
  // like "output style" or "automemorydirectory" reveals just that row. A match
  // on the section title forces all of its rows to show.
  const fModelUi = show("model & ui defaults startup");
  const rModel = fModelUi || show("model");
  const rCliTheme = fModelUi || show("theme (cli rendering)");
  const rOutputStyle = fModelUi || show("output style");
  const rStatusLine = fModelUi || show("status line script refresh interval padding");
  const sModelUi = rModel || rCliTheme || rOutputStyle || rStatusLine;

  const fMemory = show("memory");
  const rAutoMemory = fMemory || show("automemoryenabled auto-memory");
  const rAutoDream = fMemory || show("autodreamenabled auto-dream consolidation");
  const rAutoMemDir = fMemory || show("automemorydirectory directory");
  const rClaudeMdExcludes = fMemory || show("claudemdexcludes comma-separated globs");
  const sMemory = rAutoMemory || rAutoDream || rAutoMemDir || rClaudeMdExcludes;

  // Chat's card guard is a flat OR across all its rows' keywords.
  const sChat = show(
    "chat promptsuggestionenabled prompt suggestion follow-up chips composer emojicompletionenabled emoji shortcode autocomplete heart spellcheckenabled spellcheck spelling underline misspelled",
  );
  const sEnv = show("environment env variables key value");
  const sPlugins = show(
    "plugins enabled plugin marketplace syncclaudeaiplugins syncclaudeaiskills sync claude.ai account skills",
  );
  const sOther = show("other keys custom advanced extra json");

  // Catalog sections (data-driven) — filtered down to the matching fields, and
  // dropped entirely when nothing in them matches. A section-title match forces
  // all of its fields to show.
  const catalogEntries = Object.entries(CATALOG_SECTIONS)
    .map(([section, metas]) => {
      const forced = show(section);
      const visible = metas.filter((m) => forced || show(`${m.key} ${m.desc}`));
      return [section, visible] as const;
    })
    .filter(([, visible]) => visible.length > 0);

  const anyMatch =
    sEditor || sTheme || sPreviews || sChatSize || sLinkTarget || sUpdater || sShortcuts || sRateLimit || sContext || sResumeSummary || sGoalBanner || sLayout ||
    sBackup || sFilePerms || sWorktree || sModelUi || sMemory || sChat || sEnv || sPlugins || sOther ||
    catalogEntries.length > 0;
  const noMatches = !!q && !anyMatch;

  return (
    <div className="flex h-full">
      <SideNav running={false} />
      <main data-pane-name="settings-main" className="flex h-full flex-1 flex-col overflow-hidden">
        <header className="flex h-9 shrink-0 items-center gap-3 border-b border-[var(--border)] bg-[var(--panel)] px-4 text-xs">
          <Link href="/" className="flex items-center gap-1 text-[var(--muted)] hover:text-[var(--foreground)]">
            <ArrowLeft className="h-3.5 w-3.5" /> Chat
          </Link>
          <span className="opacity-50">·</span>
          <SettingsIcon className="h-3.5 w-3.5 text-[var(--muted)]" />
          <span className="font-medium">Settings</span>
          {settings.loading && <span className="text-[var(--muted)]">loading…</span>}
          {settings.error && <span className="text-red-400">{settings.error}</span>}
          {showRaw ? (
            <div className="flex-1" />
          ) : (
            <div className="flex-1 px-3">
              <div className="relative mx-auto max-w-md">
                <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--muted)]" />
                <input
                  value={query}
                  onChange={(e) => setQuery(e.target.value)}
                  placeholder="Search settings"
                  aria-label="Search settings"
                  className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] py-1 pl-8 pr-7 text-xs focus:outline-none"
                />
                {query && (
                  <button
                    onClick={() => setQuery("")}
                    title="Clear search"
                    aria-label="Clear search"
                    className="absolute right-1.5 top-1/2 flex h-5 w-5 -translate-y-1/2 items-center justify-center rounded text-[var(--muted)] hover:text-[var(--foreground)]"
                  >
                    <X className="h-3 w-3" />
                  </button>
                )}
              </div>
            </div>
          )}
          <button
            onClick={() => {
              setForceReseed(true);
              settings.refresh();
            }}
            className="flex items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-0.5 hover:bg-[var(--panel)]"
          >
            <RefreshCw className="h-3 w-3" /> Refresh
          </button>
          <button
            onClick={() => setShowRaw((s) => !s)}
            className={cn(
              "rounded-md border border-[var(--border)] px-2 py-0.5",
              showRaw ? "bg-[var(--panel)]" : "bg-[var(--panel-2)] hover:bg-[var(--panel)]",
            )}
          >
            {showRaw ? "Form" : "Raw JSON"}
          </button>
          <button
            onClick={onSave}
            disabled={!dirty || saving}
            className="flex items-center gap-1 rounded-md bg-[var(--accent)] px-2 py-0.5 text-white hover:opacity-90 disabled:opacity-40"
          >
            <Save className="h-3 w-3" />
            {saving ? "Saving…" : "Save"}
          </button>
        </header>

        {/* CC 2.1.327 — a save that didn't reach disk says so and names the
            file; the draft stays dirty so Save can be retried. Same strip as
            /permissions (CC 2.1.326). */}
        {settings.saveError && (
          <div
            role="alert"
            data-testid="settings-save-error"
            className="flex shrink-0 items-start gap-2 border-b border-red-500/30 bg-red-500/10 px-4 py-2 text-xs text-red-300"
          >
            <AlertTriangle className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span className="min-w-0 [overflow-wrap:anywhere]">{settings.saveError}</span>
          </div>
        )}

        <div className="flex items-center gap-2 border-b border-[var(--border)] bg-[var(--panel)]/40 px-4 py-2">
          {(["user", "project", "local"] as SettingsScope[]).map((s) => (
            <button
              key={s}
              onClick={() => setScope(s)}
              className={cn(
                "rounded-md border border-[var(--border)] px-3 py-1 text-xs",
                scope === s
                  ? "bg-[var(--panel-2)]"
                  : "bg-[var(--panel)] text-[var(--muted)] hover:text-[var(--foreground)]",
              )}
            >
              {SCOPE_LABELS[s]}
            </button>
          ))}
          <span className="ml-2 truncate font-mono text-[10px] text-[var(--muted)]">
            {active?.path ?? "—"}
          </span>
        </div>

        <div className="flex-1 overflow-y-auto scroll-thin pb-6">
          {/* Active-search indicator. The Settings tab stays mounted, so a
              query typed earlier persists when you return — and with only a
              few matches the rest of the page is empty, which reads as a
              broken/blank page. This banner makes the filtered state explicit
              and offers a one-click clear. Only shown when the query actually
              trims the list to some (non-zero) matches; the "No settings
              match" message below covers the zero-match case. */}
          {q && anyMatch && (
            <div className="mx-auto mt-3 flex max-w-4xl items-center gap-2 px-6 text-[11px] text-[var(--muted)]">
              <Search className="h-3 w-3 shrink-0" />
              <span>
                Filtered by “<span className="text-[var(--foreground)]">{query}</span>” — other
                settings are hidden.
              </span>
              <button
                onClick={() => setQuery("")}
                className="rounded border border-[var(--border)] bg-[var(--panel-2)] px-1.5 py-0.5 text-[var(--foreground)] hover:bg-[var(--panel)]"
              >
                Clear filter
              </button>
            </div>
          )}
          {/* Split layout: the centered `max-w-4xl` cap is great for cards but
              clips the chat-size preview behind it. The wrapper opens here for
              Editor + Theme, closes before ChatSizeSection (which spans the
              full scroll-container width), and reopens after for Link target
              onward. Each segment uses `mt-5` to mirror the original
              `space-y-5` rhythm between section cards. */}
          {(sEditor || sTheme || sPreviews) && (
          <div className="mx-auto max-w-4xl space-y-5 px-6 pt-6">
            {sEditor && (
            <Section
              title="Open in editor"
              subtitle="Click-through editor for file paths in tool blocks. URL scheme only — no install required."
            >
              <div className="flex flex-wrap gap-2">
                {EDITORS.map((e) => (
                  <button
                    key={e.id}
                    onClick={() => ide.setEditor(e.id as EditorId)}
                    className={cn(
                      "rounded-md border px-3 py-1.5 text-xs",
                      ide.editor === e.id
                        ? "border-[var(--accent)] bg-[var(--panel-2)]"
                        : "border-[var(--border)] bg-[var(--panel)] hover:bg-[var(--panel-2)]",
                    )}
                    title={e.hint}
                  >
                    {e.label}
                  </button>
                ))}
              </div>
              <div className="mt-2 font-mono text-[10px] text-[var(--muted)]">
                {EDITORS.find((e) => e.id === ide.editor)?.hint}
              </div>
            </Section>
            )}

            {sTheme && (
            <Section title="Web app theme" subtitle="Applies to the Claudius browser UI only.">
              <div className="flex flex-wrap gap-2">
                {THEMES.map((t) => (
                  <button
                    key={t.id}
                    onClick={() => theme.setTheme(t.id as ThemeId)}
                    className={cn(
                      "flex items-center gap-2 rounded-md border px-3 py-1.5 text-xs",
                      theme.theme === t.id
                        ? "border-[var(--accent)] bg-[var(--panel-2)]"
                        : "border-[var(--border)] bg-[var(--panel)] hover:bg-[var(--panel-2)]",
                    )}
                  >
                    <span className="flex gap-1">
                      <span
                        className="h-3 w-3 rounded-sm border border-black/10"
                        style={{ background: t.preview.bg }}
                      />
                      <span
                        className="h-3 w-3 rounded-sm border border-black/10"
                        style={{ background: t.preview.accent }}
                      />
                    </span>
                    {t.label}
                  </button>
                ))}
              </div>
            </Section>
            )}

            {sPreviews && (
            <Section
              title="Previews"
              subtitle="Show inline image and HTML previews in chat tool calls and the file browser."
            >
              <label className="flex cursor-pointer items-center gap-3">
                <input
                  type="checkbox"
                  checked={mediaPref.showPreviews}
                  onChange={(e) => mediaPref.setShowPreviews(e.target.checked)}
                  className="h-4 w-4 accent-[var(--accent)]"
                />
                <span className="text-xs">
                  Show file previews — images (PNG, GIF, SVG, …) and rendered HTML
                </span>
              </label>
              <p className="mt-1.5 text-[11px] text-[var(--muted)]">
                Stored locally in the browser. Images render expanded by default; HTML renders collapsed.
                All HTML runs inside a fully sandboxed iframe (no scripts).
              </p>
            </Section>
            )}

          </div>
          )}

          {/* Chat reading column + body text size. Rendered OUTSIDE the
              centered `max-w-4xl` wrapper so the live preview can span the
              full scroll-container width — wide-column choices (>56 rem)
              would otherwise clip behind the cap. ChatSizeSection re-applies
              its own `max-w-4xl` around the controls card so it stays
              visually matched to the other cards. Lives in localStorage
              (instant-apply, no Save). */}
          {sChatSize && (
            <div className="mt-5">
              <ChatSizeSection />
            </div>
          )}

          <div className="mx-auto max-w-4xl space-y-5 px-6 mt-5">
            {/* Link target is Electron-only — in the browser, OS / browser
                tab behavior handles where links open, so the setting has no
                effect and just clutters the page. Gated on `isElectron` so
                the section disappears entirely in the web build. */}
            {sLinkTarget && (
            <Section
              title="Link target"
              subtitle="Where clicked links open. Right-click still lets you override per-link."
            >
              <div className="flex flex-col gap-2">
                {LINK_TARGETS.map((opt) => (
                  <button
                    key={opt.id}
                    onClick={() => linkTarget.setTarget(opt.id)}
                    className={cn(
                      "flex flex-col items-start gap-1 rounded-md border px-3 py-2 text-left",
                      linkTarget.target === opt.id
                        ? "border-[var(--accent)] bg-[var(--panel-2)]"
                        : "border-[var(--border)] bg-[var(--panel)] hover:bg-[var(--panel-2)]",
                    )}
                    data-testid={`link-target-${opt.id}`}
                  >
                    <span className="text-xs font-medium">{opt.label}</span>
                    <span className="text-[10px] text-[var(--muted)]">{opt.description}</span>
                  </button>
                ))}
              </div>
            </Section>
            )}

            {/* Install-wide updater settings — independent of the User/Project/Local
                scope tabs above (those edit Claude's settings.json; this hits the
                separate updater.json store). Always visible regardless of scope. */}
            {sUpdater && <UpdaterSettingsSection />}

            {/* Browser-only keyboard shortcuts (tab cycling, side-nav nav, workspace
                cycling). Persisted to localStorage, so it sits outside the scope
                tabs above. The CLI input keybindings live on /keybindings. */}
            {sShortcuts && <ShortcutsSection />}

            {/* Browser-local threshold for the chat-side rate-limit pill —
                also outside the scope tabs because it's a Claudius UI knob,
                not a Claude Code settings.json value. */}
            {sRateLimit && <RateLimitWarningSection />}

            {/* Browser-local threshold for the chat-side context-window
                warning banner (the one-click Compact nudge). Also outside the
                scope tabs — a Claudius UI knob, separate from Claude Code's
                autoCompactEnabled / autoCompactWindow settings. */}
            {sContext && <ContextWarningSection />}

            {/* Browser-local on/off for the chat's "Resume from summary"
                offer (compact an idle, large session before its next turn).
                Its "Don't ask me again" button turns this off. */}
            {sResumeSummary && <ResumeFromSummarySection />}

            {/* Browser-local toggle to hide/restore the empty "Set a session
                goal" prompt in the chat header. A Claudius UI knob, separate
                from the goal data itself (which lives per-project). */}
            {sGoalBanner && <GoalBannerSection />}

            {/* Browser-local chat layout: dock position for the session tab
                strip (IntelliJ's Top / Left / Right, also on the strip's
                right-click menu) and whether the Activity panel is expanded
                or collapsed (also on the panel's header). */}
            {sLayout && <LayoutSection />}

            {/* Backup / restore the full Claudius config as one JSON bundle.
                Outside the scope tabs because it spans every scope and
                every workspace, not a single settings.json file. */}
            {sBackup && <BackupSection />}

            {/* macOS file-permission priming — front-load the OS Files &
                Folders prompts so Claude Code doesn't trip them at random.
                Desktop-app only; outside the scope tabs (the marker lives in
                Electron userData, not settings.json). */}
            {sFilePerms && <FilePermissionsSection />}

            {showRaw ? (
              <Section title="Raw JSON" subtitle="Direct edit of the settings file.">
                <textarea
                  value={rawDraft}
                  onChange={(e) => {
                    setRawDraft(e.target.value);
                    setDirty(true);
                    setForceReseed(false);
                    setRawError(null);
                  }}
                  spellCheck={false}
                  rows={28}
                  className="block w-full resize-none rounded-md border border-[var(--border)] bg-[var(--panel-2)] p-3 font-mono text-xs leading-5 focus:outline-none scroll-thin"
                />
                {rawError && (
                  <div className="mt-2 rounded-md border border-red-500/30 bg-red-500/10 px-2 py-1 text-[11px] text-red-300">
                    {rawError}
                  </div>
                )}
              </Section>
            ) : (
              <>
                {sModelUi && (
                <Section title="Model & UI" subtitle="Defaults Claude Code reads on startup.">
                  {rModel && (
                  <Field label="Model" note={overrideNote("model")}>
                    <input
                      value={(draft.model as string | undefined) ?? ""}
                      onChange={(e) => update({ model: e.target.value || undefined })}
                      placeholder="(unset — uses CLI default)"
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
                    />
                  </Field>
                  )}
                  {rCliTheme && (
                  <Field label="Theme (CLI rendering)" note={overrideNote("theme")}>
                    <select
                      value={(draft.theme as string | undefined) ?? ""}
                      onChange={(e) => update({ theme: e.target.value || undefined })}
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
                    >
                      <option value="">(unset)</option>
                      {SDK_THEMES.map((t) => (
                        <option key={t} value={t}>
                          {t}
                        </option>
                      ))}
                    </select>
                  </Field>
                  )}
                  {rOutputStyle && (
                  <Field label="Output style" note={overrideNote("outputStyle")}>
                    <select
                      value={(draft.outputStyle as string | undefined) ?? ""}
                      onChange={(e) => update({ outputStyle: e.target.value || undefined })}
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
                    >
                      <option value="">(unset)</option>
                      {OUTPUT_STYLES.map((t) => (
                        <option key={t} value={t}>
                          {t}
                        </option>
                      ))}
                    </select>
                  </Field>
                  )}
                  {rStatusLine && (
                  <>
                  <Field label="Status line script">
                    <input
                      value={(draft.statusLine as StatusLineConfig | undefined)?.command ?? ""}
                      onChange={(e) => {
                        const sl = draft.statusLine as StatusLineConfig | undefined;
                        update({ statusLine: setStatusLineCommand(sl, e.target.value) });
                      }}
                      placeholder="/path/to/statusline.sh"
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
                    />
                  </Field>
                  <Field label="Refresh interval (s)">
                    <input
                      type="number"
                      min={0}
                      disabled={!(draft.statusLine as StatusLineConfig | undefined)?.command}
                      value={(draft.statusLine as StatusLineConfig | undefined)?.refreshInterval ?? ""}
                      onChange={(e) => {
                        const sl = draft.statusLine as StatusLineConfig | undefined;
                        const raw = e.target.value.trim();
                        if (!raw) {
                          update({ statusLine: setStatusLineRefreshInterval(sl, undefined) });
                          return;
                        }
                        const n = Number(raw);
                        if (Number.isFinite(n) && n >= 0) {
                          update({ statusLine: setStatusLineRefreshInterval(sl, n) });
                        }
                      }}
                      placeholder="(event-driven only)"
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none disabled:opacity-50"
                    />
                  </Field>
                  </>
                  )}
                </Section>
                )}

                {sMemory && (
                <Section title="Memory">
                  {rAutoMemory && (
                  <ToggleRow
                    label="autoMemoryEnabled"
                    note={overrideNote("autoMemoryEnabled")}
                    testId="settings-auto-memory-enabled"
                    // CC 2.1.345 — absent means inherited (default on);
                    // unchecking writes `false`, checking removes the key
                    // (or writes `true` only to override an inherited `false`).
                    checked={effectiveAutoMemory(scope, settings.scopes, draft.autoMemoryEnabled)}
                    onChange={(b) =>
                      update({
                        autoMemoryEnabled: autoMemoryValueFor(
                          b,
                          effectiveAutoMemory(scope, settings.scopes, undefined),
                        ),
                      })
                    }
                    description="Enable auto-memory for this project. When false, Claude will not read from or write to the auto-memory directory."
                  />
                  )}
                  {rAutoDream && (
                  <ToggleRow
                    label="autoDreamEnabled"
                    note={overrideNote("autoDreamEnabled")}
                    checked={Boolean(draft.autoDreamEnabled)}
                    onChange={(b) => update({ autoDreamEnabled: b ? true : undefined })}
                    description="Enable background memory consolidation (auto-dream). When set, overrides the server-side default."
                  />
                  )}
                  {rAutoMemDir && (
                  <Field label="autoMemoryDirectory" note={overrideNote("autoMemoryDirectory")}>
                    <input
                      value={(draft.autoMemoryDirectory as string | undefined) ?? ""}
                      onChange={(e) => update({ autoMemoryDirectory: e.target.value || undefined })}
                      placeholder="~/.claude/projects/<sanitized-cwd>/memory/"
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
                    />
                  </Field>
                  )}
                  {rClaudeMdExcludes && (
                  <Field label="claudeMdExcludes (comma-separated globs)">
                    <input
                      value={
                        Array.isArray(draft.claudeMdExcludes)
                          ? (draft.claudeMdExcludes as string[]).join(", ")
                          : (draft.claudeMdExcludes as string | undefined) ?? ""
                      }
                      onChange={(e) => {
                        const v = e.target.value;
                        const arr = v
                          .split(",")
                          .map((s) => s.trim())
                          .filter(Boolean);
                        update({ claudeMdExcludes: arr.length ? arr : undefined } as Partial<ClaudeSettings>);
                      }}
                      placeholder="**/secrets/**, vendor/**"
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
                    />
                  </Field>
                  )}
                </Section>
                )}

                {sWorktree && (
                <Section
                  title="Worktree"
                  subtitle="Git worktree creation options (the --worktree flag / EnterWorktree)."
                >
                  <Field label="sparsePaths (comma-separated dirs)">
                    <input
                      value={(draft.worktree?.sparsePaths ?? []).join(", ")}
                      onChange={(e) => {
                        const arr = parseDirList(e.target.value);
                        update({ worktree: nextWorktree(draft.worktree, { sparsePaths: arr.length ? arr : undefined }) });
                      }}
                      placeholder="apps/web, packages/ui"
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
                    />
                    <p className="mt-1 text-[11px] text-[var(--muted)]">
                      Directories to include when creating worktrees, via git sparse-checkout (cone mode). Dramatically faster in large monorepos.
                    </p>
                  </Field>
                  <Field label="symlinkDirectories (comma-separated dirs)">
                    <input
                      value={(draft.worktree?.symlinkDirectories ?? []).join(", ")}
                      onChange={(e) => {
                        const arr = parseDirList(e.target.value);
                        update({ worktree: nextWorktree(draft.worktree, { symlinkDirectories: arr.length ? arr : undefined }) });
                      }}
                      placeholder="node_modules, .cache, .bin"
                      className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
                    />
                    <p className="mt-1 text-[11px] text-[var(--muted)]">
                      Directories symlinked from the main repository to each worktree to avoid disk bloat.
                    </p>
                  </Field>
                </Section>
                )}

                {sChat && (
                <Section title="Chat">
                  <ToggleRow
                    label="promptSuggestionEnabled"
                    testId="settings-prompt-suggestion-enabled"
                    checked={draft.promptSuggestionEnabled !== false}
                    onChange={(b) => update({ promptSuggestionEnabled: b ? undefined : false })}
                    description="Show AI-predicted follow-up prompts as clickable chips under the composer after each turn. On by default. After 8 turns in a row with no action by you (such as turns for finished background tasks), suggestions thin out; set CLAUDE_CODE_ENABLE_PROMPT_SUGGESTION=true to get one after every turn."
                  />
                  <ToggleRow
                    label="emojiCompletionEnabled"
                    checked={draft.emojiCompletionEnabled !== false}
                    onChange={(b) => update({ emojiCompletionEnabled: b ? undefined : false })}
                    description='Type ":heart:" to insert ❤️, or ":hea" to see suggestions, in the message composer. On by default.'
                  />
                  <ToggleRow
                    label="spellcheckEnabled"
                    checked={draft.spellcheckEnabled !== false}
                    onChange={(b) => update({ spellcheckEnabled: b ? undefined : false })}
                    description="Underline misspelled words as you type in the message composer, using the browser's native spellcheck. On by default."
                  />
                  <ToggleRow
                    label="showMessageTimestamps"
                    checked={draft.showMessageTimestamps !== false}
                    onChange={(b) => update({ showMessageTimestamps: b ? undefined : false })}
                    description="Show the time each chat message was sent. On by default; turn it off to show times only when you hover over a message."
                  />
                  <ToggleRow
                    label="sessionRecapEnabled"
                    checked={draft.sessionRecapEnabled !== false}
                    onChange={(b) => update({ sessionRecapEnabled: b ? undefined : false })}
                    description='Show a "where were we?" one-line recap above the composer when you return after stepping away (≥5 min). On by default. Triggered automatically on tab refocus.'
                  />
                  <ToggleRow
                    label="queueDispatchMode = asap"
                    checked={draft.queueDispatchMode === "asap"}
                    onChange={(b) =>
                      update({ queueDispatchMode: b ? "asap" : undefined })
                    }
                    description='When you send a message while the agent is still working, "wait" (default) stages it in the queue strip until the current turn ends. "asap" mirrors the Claude Code TUI — the message is pushed to the agent immediately and runs as the very next turn, with no queue-strip step. Per-message override available via the "Send now" button on individual queued messages.'
                  />
                </Section>
                )}

                {catalogEntries.map(([section, metas]) => (
                  <Section
                    key={section}
                    // CC 2.1.327 — /mcp links rejected / unapproved project
                    // servers here (`enabledMcpjsonServers`, `disabledMcpjsonServers`).
                    id={section === "MCP" ? "mcp" : undefined}
                    title={section}
                    subtitle="Claude Code settings from the SDK. Blank / “Default” means the key is absent and Claude Code's built-in default applies."
                  >
                    {metas.map((m) => (
                      <CatalogField
                        // autoCompactWindow keeps typed text locally (CC 2.1.304
                        // warnings), so it starts again from the draft when
                        // the draft is re-seeded, the same way OtherEditor is
                        // keyed below (U21p13m).
                        key={m.key === "autoCompactWindow" ? `${m.key}:${scope}:${seedGen}` : m.key}
                        meta={m}
                        draft={draft}
                        update={update}
                        note={overrideNote(m.key)}
                      />
                    ))}
                  </Section>
                ))}

                {sEnv && (
                <Section title="Environment">
                  <EnvEditor
                    value={(draft.env as Record<string, string> | undefined) ?? {}}
                    onChange={(env) =>
                      update({ env: Object.keys(env).length ? (env as ClaudeSettings["env"]) : undefined })
                    }
                  />
                </Section>
                )}

                {sPlugins && (
                <Section title="Plugins" subtitle="Read-only here — manage via /plugin (Phase 13).">
                  <pre className="rounded-md border border-[var(--border)] bg-[var(--panel-2)] p-3 font-mono text-[11px] scroll-thin overflow-auto">
                    {JSON.stringify(draft.enabledPlugins ?? {}, null, 2)}
                  </pre>
                  <ToggleRow
                    label="syncClaudeAiPlugins"
                    checked={draft.syncClaudeAiPlugins !== false}
                    onChange={(b) => update({ syncClaudeAiPlugins: b ? undefined : false })}
                    description="Sync plugins you've enabled on claude.ai into every session (only applies when signed in with your Claude account). Only 'off' is honored here — turning this on doesn't enable the feature early if your account doesn't already have it. On by default."
                  />
                  <ToggleRow
                    label="syncClaudeAiSkills"
                    checked={draft.syncClaudeAiSkills !== false}
                    onChange={(b) => update({ syncClaudeAiSkills: b ? undefined : false })}
                    description="Sync skills you've enabled on claude.ai into every session (only applies when signed in with your Claude account). Only 'off' is honored here — turning this on doesn't enable the feature early if your account doesn't already have it. On by default."
                  />
                </Section>
                )}

                {sOther && (
                <Section
                  title="Other"
                  subtitle="Every other key in this file, editable. Booleans become toggles, scalars become inputs, and objects/arrays get a JSON editor."
                >
                  <OtherEditor key={`${scope}:${seedGen}`} draft={draft} update={update} />
                </Section>
                )}

                {noMatches && (
                  <div className="py-10 text-center text-xs text-[var(--muted)]">
                    No settings match “{query}”.
                  </div>
                )}
              </>
            )}
          </div>
        </div>
      </main>
    </div>
  );
}

function Section({
  id,
  title,
  subtitle,
  children,
}: {
  /** Anchor for deep links (e.g. /mcp's `/settings#mcp`). */
  id?: string;
  title: string;
  subtitle?: string;
  children: React.ReactNode;
}) {
  return (
    <section id={id} className="rounded-lg border border-[var(--border)] bg-[var(--panel)]/40 p-4">
      <h2 className="text-sm font-medium">{title}</h2>
      {subtitle && <p className="mt-0.5 text-[11px] text-[var(--muted)]">{subtitle}</p>}
      <div className="mt-3 space-y-3">{children}</div>
    </section>
  );
}

function Field({ label, note, children }: { label: string; note?: React.ReactNode; children: React.ReactNode }) {
  const field = (
    <label className="block">
      <div className="mb-1 text-[10px] uppercase tracking-wide text-[var(--muted)]">{label}</div>
      {children}
    </label>
  );
  // The note sits outside the <label> so it doesn't become part of the
  // control's accessible name.
  if (!note) return field;
  return (
    <div>
      {field}
      {note}
    </div>
  );
}

/**
 * CC 2.1.327 — "<Scope> (<file>) takes precedence" under a row whose key a
 * higher-precedence settings file also sets. See `settingOverriddenBy`.
 */
function OverrideNote({ settingKey, text }: { settingKey: string; text: string }) {
  return (
    <p data-testid={`setting-override-${settingKey}`} className="mt-1 text-[11px] text-[var(--muted)]">
      {text}
    </p>
  );
}

function ToggleRow({
  label,
  description,
  checked,
  onChange,
  note,
  testId,
}: {
  label: string;
  description: string;
  checked: boolean;
  onChange: (b: boolean) => void;
  note?: React.ReactNode;
  testId?: string;
}) {
  const row = (
    <label className="flex cursor-pointer items-start gap-3 rounded-md border border-[var(--border)] bg-[var(--panel-2)]/40 p-2">
      <input
        type="checkbox"
        data-testid={testId}
        checked={checked}
        onChange={(e) => onChange(e.target.checked)}
        className="mt-0.5 h-3.5 w-3.5"
      />
      <div className="flex-1">
        <div className="font-mono text-xs">{label}</div>
        <div className="text-[11px] text-[var(--muted)]">{description}</div>
      </div>
    </label>
  );
  // Same as `Field`: the note sits outside the <label> so it doesn't become
  // part of the checkbox's accessible name (or toggle it when clicked).
  if (!note) return row;
  return (
    <div>
      {row}
      <div className="pl-[34px]">{note}</div>
    </div>
  );
}

function EnvEditor({ value, onChange }: { value: Record<string, string>; onChange: (v: Record<string, string>) => void }) {
  const entries = useMemo(() => Object.entries(value), [value]);
  const [k, setK] = useState("");
  const [v, setV] = useState("");
  return (
    <div>
      <ul className="space-y-1">
        {entries.map(([key, val]) => (
          <li
            key={key}
            className="flex items-center gap-2 rounded-md border border-[var(--border)] bg-[var(--panel-2)]/40 px-2 py-1"
          >
            <code className="flex-1 truncate font-mono text-[11px]">{key}</code>
            <input
              value={val}
              onChange={(e) => onChange({ ...value, [key]: e.target.value })}
              className="flex-1 rounded-md border border-[var(--border)] bg-[var(--panel)] px-2 py-1 font-mono text-[11px] focus:outline-none"
            />
            <button
              onClick={() => {
                const copy = { ...value };
                delete copy[key];
                onChange(copy);
              }}
              className="rounded p-0.5 text-[var(--muted)] hover:bg-[var(--panel)] hover:text-red-400"
              title="Remove"
            >
              <X className="h-3 w-3" />
            </button>
          </li>
        ))}
      </ul>
      <div className="mt-2 flex gap-2">
        <input
          value={k}
          onChange={(e) => setK(e.target.value)}
          placeholder="KEY"
          className="flex-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 font-mono text-[11px] focus:outline-none"
        />
        <input
          value={v}
          onChange={(e) => setV(e.target.value)}
          placeholder="value"
          className="flex-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 font-mono text-[11px] focus:outline-none"
        />
        <button
          onClick={() => {
            if (!k.trim()) return;
            onChange({ ...value, [k.trim()]: v });
            setK("");
            setV("");
          }}
          disabled={!k.trim()}
          className="rounded-md bg-[var(--accent)] px-2 py-1 text-[11px] text-white hover:opacity-90 disabled:opacity-40"
        >
          Add
        </button>
      </div>
    </div>
  );
}

const KNOWN_KEYS = new Set([
  "model",
  "theme",
  "outputStyle",
  "statusLine",
  "permissions",
  "hooks",
  "mcpServers",
  "autoMemoryEnabled",
  "autoDreamEnabled",
  "autoMemoryDirectory",
  "promptSuggestionEnabled",
  "emojiCompletionEnabled",
  "spellcheckEnabled",
  "showMessageTimestamps",
  "sessionRecapEnabled",
  "queueDispatchMode",
  "claudeMdExcludes",
  "enabledPlugins",
  "env",
  "disableAllHooks",
  "worktree",
]);

// Catalog of Claude Code settings.json keys worth surfacing as labeled
// fields, transcribed VERBATIM from the SDK's `Settings` interface JSDoc in
// `node_modules/@anthropic-ai/claude-agent-sdk/sdk.d.ts`. Deliberately
// curated, not exhaustive: managed/enterprise-only keys (allowManaged*Only,
// strictKnownMarketplaces, modelOverrides, availableModels, *McpServers
// allow/deny lists, etc.), keys already covered by their own UI sections,
// and complex nested objects (worktree, hooks…) are omitted — the latter
// fall through to the generic "Other" editor. (`attribution` is surfaced as a
// hide-all toggle via a dedicated control; its object form still falls
// through to "Other".) When the SDK bumps,
// diff this table against the new sdk.d.ts.
type CatalogType = "boolean" | "number" | "string" | "string[]" | "enum";
type SettingMeta = {
  key: keyof ClaudeSettings & string;
  type: CatalogType;
  desc: string;
  section: string;
  deprecated?: boolean;
  options?: string[];
  placeholder?: string;
};
const SDK_SETTINGS_CATALOG: SettingMeta[] = [
  {
    key: "advisorModel",
    type: "string",
    section: "Model & behavior",
    placeholder: "opus",
    desc: "Advisor model for the server-side advisor tool.",
  },
  {
    key: "language",
    type: "string",
    section: "Model & behavior",
    placeholder: "japanese",
    desc: 'Preferred language for Claude responses and voice dictation (e.g., "japanese", "spanish")',
  },
  {
    key: "fastMode",
    type: "boolean",
    section: "Model & behavior",
    desc: "When true, fast mode is enabled. When absent or false, fast mode is off. On Google Cloud a saved value is ignored: use /fast each session.",
  },
  {
    // CC 2.1.234 — resume automatically once the claude.ai usage limit resets.
    key: "autoContinueAtUsageLimit",
    type: "boolean",
    section: "Model & behavior",
    desc: "When true, a session paused at the usage limit continues automatically once the limit resets.",
  },
  {
    key: "workflowSizeGuideline",
    type: "enum",
    section: "Model & behavior",
    options: ["unrestricted", "small", "medium", "large"],
    desc: 'Advisory size guideline for "ultracode" (Dynamic Workflows) — how large a fan-out the model should aim for when it plans a workflow run. Absent leaves the SDK default.',
  },
  {
    // Claude Code 2.1.243 — curate the /model picker with an ordered,
    // labeled list of models. Rendered with a custom list editor —
    // `ModelPickerCatalogField` below — since the value is a structured
    // {options[], replaceBuiltInOptions} object (the SDK shape; CC 2.1.345),
    // not a scalar. `type` is a formality here
    // (the custom-field early-return in `CatalogField` short-circuits
    // before it's read).
    key: "modelPicker",
    type: "string",
    section: "Model & behavior",
    desc: "Curate the /model picker with an ordered, labeled list of models (any id spelling, including Vertex/Bedrock ids) — appended to or replacing the built-in lineup.",
  },
  {
    // Claude Code 2.1.243 — org-contracted per-model rates + discount
    // multiplier for the Cost page, instead of LiteLLM list price. Custom
    // list editor — `ModelPricingCatalogField` below — same reasoning as
    // modelPicker above.
    key: "modelPricing",
    type: "string",
    section: "Cost & pricing",
    desc: "Organization-contracted per-model $/MT rates and/or a discount multiplier, used on the Cost page instead of LiteLLM list price where a rate matches.",
  },
  {
    key: "alwaysThinkingEnabled",
    type: "boolean",
    section: "Thinking & effort",
    desc: "When false, thinking is disabled. When absent or true, thinking is enabled automatically for supported models.",
  },
  {
    key: "showThinkingSummaries",
    type: "boolean",
    section: "Thinking & effort",
    desc: "Request API-side thinking summaries and show them in the conversation and in the transcript view (ctrl+o). Set explicitly to override the default for your install.",
  },
  {
    key: "effortLevel",
    type: "enum",
    section: "Thinking & effort",
    options: ["low", "medium", "high", "xhigh"],
    // CC 2.1.280 (F12) — this top-level value is the legacy fallback; once you
    // set effort per model (via /effort, saved to modelSettings.<model>.
    // effortLevel), newer models read that instead and ignore this one.
    desc: "Persisted effort level — the legacy fallback for supported models. A per-model effort set with /effort (stored under modelSettings.<model>.effortLevel) takes precedence, and newer models (e.g. Opus 5.5) use only the per-model value, ignoring this one.",
  },
  {
    // SDK 0.3.267 — org/user-level ceiling: an /effort or /model pick, a CLI
    // flag, CLAUDE_CODE_EFFORT_LEVEL, or a model default above this is
    // clamped to it. `modelSettings.<model>.maxEffortLevel` is the per-model
    // override for this same cap; it stays out of this catalog (a nested
    // per-model map, not a scalar) and falls through to the generic "Other"
    // JSON editor, same as `modelSettings.<model>.effortLevel`.
    key: "maxEffortLevel",
    type: "enum",
    section: "Thinking & effort",
    options: ["low", "medium", "high", "xhigh", "max"],
    desc: "Maximum effort level. Anything above it is clamped to it, on every provider including Bedrock, Vertex and Foundry.",
  },
  {
    // SDK 0.3.340 — managed-settings effort pin. Options exclude "max" (the
    // SDK type is low | medium | high | xhigh). The engine enforces it over
    // /effort, --effort, CLAUDE_CODE_EFFORT_LEVEL and effortLevel.
    key: "lockedEffortLevel",
    type: "enum",
    section: "Thinking & effort",
    options: ["low", "medium", "high", "xhigh"],
    desc: "Effort level that people cannot change: it applies instead of /effort, --effort, CLAUDE_CODE_EFFORT_LEVEL, effortLevel, and the effort of skills and agents. A lower maxEffortLevel in managed settings still applies, and a model without the level runs at the nearest one it has. Intended for managed settings; use effortLevel for a starting value people can change.",
  },
  {
    key: "autoCompactEnabled",
    type: "boolean",
    section: "Context & compaction",
    desc: "Automatically compact conversation when context fills",
  },
  {
    key: "autoCompactWindow",
    type: "number",
    section: "Context & compaction",
    desc: "Auto-compact window size",
  },
  {
    // SDK 0.3.290 — opt-out toggle. SDK 0.3.314 reworded the JSDoc from
    // "setting it to true does not turn idle compaction on" to "Defaults to
    // true", so the copy now states the default. (0.3.292 re-added it under
    // "Model & behavior"; one row per key — the catalog keys must stay
    // unique, see settings-catalog-keys.test.ts.)
    key: "idleCompaction",
    type: "boolean",
    section: "Context & compaction",
    desc: "Set to false to stop Claude Code from compacting a long conversation while the session is idle, or before your first message when you resume one whose prompt cache has expired. Defaults to true.",
  },
  {
    key: "promptCacheTtl",
    type: "enum",
    section: "Context & compaction",
    options: ["5m", "1h"],
    desc: 'Prompt cache TTL for the main conversation (interactive, -p and SDK turns, plus the helpers that run inline with it): "5m" or "1h". Unset = automatic: 1 hour on a Claude subscription within its usage limits, 5 minutes on an API key, Bedrock, Vertex or Foundry. 1-hour cache writes are billed at a higher rate; the cache stays warm across longer breaks. The CLAUDE_CODE_PROMPT_CACHE_TTL environment variable takes precedence.',
  },
  {
    key: "subagentPromptCacheTtl",
    type: "enum",
    section: "Context & compaction",
    options: ["5m", "1h"],
    desc: 'Prompt cache TTL for everything outside the main conversation — subagents, workflows, background and helper requests: "5m" or "1h". Unset = automatic (5 minutes unless ENABLE_PROMPT_CACHING_1H=1). The CLAUDE_CODE_SUBAGENT_PROMPT_CACHE_TTL environment variable takes precedence.',
  },
  {
    key: "cleanupPeriodDays",
    type: "number",
    section: "Storage & sessions",
    placeholder: "30",
    desc: "Number of days to retain chat transcripts before automatic cleanup (default: 30). Minimum 1. Use a large value for long retention; use --no-session-persistence to disable transcript writes entirely. Cleanup deletes data only on this computer, not anything stored by Anthropic.",
  },
  {
    // SDK 0.3.248 — retention ceiling for transcripts written by a
    // desktop-host surface (Claude Desktop, Cowork), which are otherwise
    // exempt from the cleanupPeriodDays sweep above. Claudius itself isn't
    // one of those hosts, so this never governs Claudius's own transcripts —
    // it's surfaced here purely as a passthrough for a user who also runs
    // one of those hosts and wants the same settings.json to bound both.
    key: "desktopSessionCleanupPeriodDays",
    type: "number",
    section: "Storage & sessions",
    placeholder: "0",
    desc: "Retention ceiling (days) for session transcripts written by a desktop-host surface (Claude Desktop, Cowork), which are otherwise exempt from cleanupPeriodDays. 0 (default) = no ceiling, kept until deleted another way. Does not affect Claudius's own transcripts.",
  },
  {
    key: "feedbackSurveyRate",
    type: "number",
    section: "Storage & sessions",
    placeholder: "0.05",
    desc: "Probability (0–1) that the session quality survey appears when eligible. 0.05 is a reasonable starting point.",
  },
  {
    key: "feedbackDrafts",
    type: "enum",
    section: "Storage & sessions",
    options: ["notify", "quiet", "off"],
    desc: "Deprecated (SDK 0.3.347): Claude no longer drafts feedback, so this has no effect. Settings files that still hold it keep loading.",
  },
  {
    key: "respectGitignore",
    type: "boolean",
    section: "Files",
    desc: "Whether file picker should respect .gitignore files (default: true). Note: .ignore files are always respected.",
  },
  {
    // CC 2.1.281 (F7) — hide-all attribution toggle. The full `boolean |
    // object` shape is handled by the dedicated `AttributionCatalogField`
    // (an object config stays editable via the "Other" JSON editor).
    key: "attribution",
    type: "boolean",
    section: "Git",
    desc: 'Attribution in commits and PRs. Default shows the standard Claude Code attribution; "Hidden" writes `attribution: false` to suppress all of it (same as empty commit/PR text and no session link). For per-field customization (custom commit/PR text, session URL), edit the object form as raw JSON in the "Other" section below. Supersedes the deprecated includeCoAuthoredBy.',
  },
  {
    // SDK 0.3.305 — names the claude.ai Project this session is attributed to
    // in the organization's usage reports (ID or UUID). CC 2.1.327: behind a
    // Claude apps gateway that sets admin.billing_group_tag, it names the
    // session's billing group.
    key: "attributionProject",
    type: "string",
    section: "Git",
    placeholder: "claude_proj_…",
    desc: "The claude.ai Project this session names for your organization's usage reports: the Project's ID, starting with \"claude_proj_\" or \"chan_\", or the UUID of a \"claude_proj_\" Project. An empty string names none and stops lower-precedence files from naming one. Only sent when Claude Code uses your claude.ai login and connects directly to the Anthropic API — except through a Claude apps gateway that sets admin.billing_group_tag, where the value names the session's billing group instead. CLAUDE_CODE_ATTRIBUTION_PROJECT takes precedence.",
  },
  {
    key: "includeCoAuthoredBy",
    type: "boolean",
    section: "Git",
    deprecated: true,
    desc: "Deprecated — use `attribution` instead. Include Claude's `Co-Authored-By: Claude <noreply@anthropic.com>` trailer in commits and PRs (default: true). Turn off to omit it.",
  },
  {
    key: "includeGitInstructions",
    type: "boolean",
    section: "Git",
    desc: "Include built-in commit and PR workflow instructions in Claude's system prompt (default: true)",
  },
  {
    key: "prUrlTemplate",
    type: "string",
    section: "Git",
    placeholder: "https://reviews.example.com/{owner}/{repo}/pull/{number}",
    desc: "URL template for PR links in the footer badge and inline messages. Placeholders: {host} {owner} {repo} {number} {url}.",
  },
  {
    key: "enableAllProjectMcpServers",
    type: "boolean",
    section: "MCP",
    desc: "Whether to automatically approve all MCP servers in the project",
  },
  {
    key: "enabledMcpjsonServers",
    type: "string[]",
    section: "MCP",
    placeholder: "server-a, server-b",
    desc: "List of approved MCP servers from .mcp.json",
  },
  {
    key: "disabledMcpjsonServers",
    type: "string[]",
    section: "MCP",
    placeholder: "server-c",
    desc: "List of rejected MCP servers from .mcp.json",
  },
  {
    // SDK 0.3.268 — managed plugins whose hooks run first, outermost, in
    // the listed order. Only honored from managed settings (or, on a
    // machine with none, from user settings for your own plugins).
    key: "prependPlugins",
    type: "string[]",
    section: "Plugins",
    placeholder: "plugin@marketplace",
    desc: "Managed plugins (plugin@marketplace ids) whose hooks run first, outermost, in the listed order. Managed-settings-only (or user settings when no managed tier exists).",
  },
  {
    // SDK 0.3.268 — same managed-plugin-ordering feature, opposite end:
    // hooks run last, innermost, just above the built-ins.
    key: "appendPlugins",
    type: "string[]",
    section: "Plugins",
    placeholder: "plugin@marketplace",
    desc: "Managed plugins (plugin@marketplace ids) whose hooks run last among plugins, innermost, in the listed order. Managed-settings-only (or user settings when no managed tier exists).",
  },
  {
    key: "skillListingMaxDescChars",
    type: "number",
    section: "Skills",
    placeholder: "1536",
    desc: "Per-skill description character cap in the skill listing sent to Claude (default: 1536). Descriptions longer than this are truncated. Raise to opt in to higher per-turn context cost.",
  },
  {
    key: "skillListingBudgetFraction",
    type: "number",
    section: "Skills",
    placeholder: "0.01",
    desc: "Fraction of the context window (in characters) reserved for the skill listing sent to Claude (default: 0.01 = 1%). When the listing exceeds this, descriptions are shortened to fit. Raise to opt in to higher per-turn context cost.",
  },
  {
    key: "disableSkillShellExecution",
    type: "boolean",
    section: "Skills",
    desc: "Disable inline shell execution in skills and custom slash commands from user, project, or plugin sources. Commands are replaced with a placeholder instead of being run.",
  },
  {
    key: "skipDangerousModePermissionPrompt",
    type: "boolean",
    section: "Permissions",
    desc: "Whether the user has accepted the bypass permissions mode dialog",
  },
  {
    key: "disableAutoMode",
    type: "enum",
    section: "Permissions",
    options: ["disable"],
    desc: 'Disable Auto mode (the autonomous permission mode) entirely — hides "Auto" from the mode picker and the Shift+Tab cycle. Default/absent leaves Auto mode available. Matches the SDK\'s single-literal key exactly (no separate "enabled" value).',
  },
  {
    // SDK 0.3.312 — sibling of skipDangerousModePermissionPrompt for Auto mode.
    key: "skipAutoPermissionPrompt",
    type: "boolean",
    section: "Permissions",
    desc: "Whether the user has accepted the auto mode opt-in dialog",
  },
  {
    // SDK 0.3.312 — plan mode can borrow Auto mode's classifier semantics.
    key: "useAutoModeDuringPlan",
    type: "boolean",
    section: "Permissions",
    desc: "Whether plan mode uses auto mode semantics when auto mode is available (SDK default: true)",
  },
  {
    key: "crossSessionInbound",
    type: "enum",
    section: "Collaboration",
    options: ["accept", "hold", "refuse"],
    desc: "How inbound cross-session SendMessage peer turns (a SendMessage fired from another of your sessions, for agent-to-agent communication) are handled here: 'accept' delivers them so Claude may act, 'hold' parks them for your review without letting Claude act, 'refuse' opts this session out. Default/absent uses the SDK's permission-mode parity (auto-deliver only when the sender's mode class matches yours). An SDK session with CLAUDE_CONFIG_DIR set that loads no user settings refuses messages from sessions of another config directory unless this is 'accept'.",
  },
  {
    key: "dialogExpiry",
    type: "enum",
    section: "Dialogs & messaging",
    options: ["60s", "5m", "10m", "never"],
    desc: "Max time a permission/user dialog forwarded to a remote client stays parked awaiting an answer, and how long a HELD cross-session message awaits approval, before either resolves to its safe no-action default (cancelled / dropped-with-denial). Most dialogs default to 5m (default/absent); \"never\" disables the deadline. Local-only permission prompts are unaffected.",
  },
  {
    key: "defaultShell",
    type: "enum",
    section: "Shell",
    options: ["bash", "powershell"],
    desc: "Default shell for input-box ! commands. Defaults to 'bash' on all platforms (no Windows auto-flip).",
  },
  {
    // SDK 0.3.319. CC 2.1.335 — managed-only (sdk.d.ts), so the row says so
    // and `MANAGED_ONLY_SETTING_KEYS` skips the override note.
    key: "disableWindowsBashCommandSplit",
    type: "boolean",
    section: "Shell",
    desc: "Windows only. Keep every Bash command in a single argument to bash so endpoint security tools that match text in process command lines see it whole. Otherwise Claude Code may split a long command over several arguments. With true, a command of about 7,000 characters or more (fewer if full of quotes) may reach bash cut short and usually fails with a syntax error. Only honored from managed settings; ignored in user, project, local and --settings sources.",
  },
  {
    // SDK 0.3.319
    key: "disableReplyCheck",
    type: "boolean",
    section: "Dialogs & messaging",
    desc: "Disable the reply check in Claude Tag sessions on a self-hosted runner. The check re-prompts Claude (at most four times a turn) when a turn ends without a call to one of Claude Tag's reply tools. It is not a hook, so disableAllHooks does not affect it.",
  },
  {
    // SDK 0.3.269
    key: "bashEditDiffEnabled",
    type: "boolean",
    section: "Shell",
    desc: "Whether the Bash tool shows a diff of the files a Bash command changed (PostToolUse Bash hooks get the changed-file list in tool_response). Set to false to turn that off. Default: off, except in auto and bypassPermissions modes when the Bash tool handles file edits or the model's configuration turns it on. Only user, flag or policy settings can turn it on in other modes.",
  },
  {
    // SDK 0.3.261 — config-passthrough only, same reasoning as
    // `keybindingFlavor` below: the bundled `claude` binary truncates a
    // successful Bash/PowerShell tool result to this many characters
    // before it ever reaches Claudius over the control protocol, so
    // there's no browser-side truncation to mirror.
    key: "bashOutputMaxChars",
    type: "number",
    section: "Shell",
    placeholder: "30000",
    desc: "How many characters of a successful Bash/PowerShell command's output Claude receives inline (default 30000; clamps to 4000-128000). Output past this is saved to a file and Claude receives a short preview plus the path. Replaces BASH_MAX_OUTPUT_LENGTH, which on its own only sizes the read-back window.",
  },
  {
    // SDK 0.3.277 — the TaskOutput tool this setting governed was removed
    // upstream (see sdk-tools.d.ts: TaskOutputInput/TaskOutputOutput are
    // gone from ToolInputSchemas/ToolOutputSchemas); the SDK's own JSDoc
    // now reads "Deprecated: no longer has any effect". Left in the
    // catalog as passthrough (still a valid settings.json key some
    // installs may carry) but the copy below no longer describes live
    // behavior.
    key: "taskOutputMaxChars",
    type: "number",
    section: "Shell",
    placeholder: "32000",
    desc: "Deprecated: no longer has any effect (the TaskOutput tool was removed). Read a background task's output file with the Read tool instead.",
  },
  {
    // SDK 0.3.261 — deprecated: the JSDoc now reads "no longer has any
    // effect. The prompt's word-editing keys always follow Bash (readline)
    // conventions." (a doc-only change, the key itself is unremoved). Kept
    // in the catalog — Claudius never strips unknown/stale keys from a
    // hand-edited settings.json, and an old install may still have it set
    // — but the description is updated so it stops promising behavior the
    // SDK no longer provides.
    key: "keybindingFlavor",
    type: "enum",
    section: "Shell",
    options: ["classic", "readline"],
    desc: 'Deprecated as of Claude Code 2.1.261 — no longer has any effect; the CLI\'s own prompt always follows Bash (readline) word-editing conventions now. Safe to remove; kept here only so an existing value in settings.json is visible and editable.',
  },
  {
    // SDK 0.3.257 — drives the clock format in Claudius's browser UI (CC
    // 2.1.257 / F4) and in the bundled CLI's TUI. See
    // `lib/shared/time-format.ts`.
    key: "timeFormat",
    type: "string",
    section: "Display",
    placeholder: "auto",
    desc: 'Clock format for Claudius\'s message timestamps and turn-end clock (and the CLI\'s own UI): "auto" (default, follows the locale), "12-hour", "24-hour", "24-hour-utc", or a strftime pattern such as "%H:%M" (any value containing "%"). A strftime pattern applies only in the CLI; in the browser it falls back to the locale clock, but "timeZone" below is still honored.',
  },
  {
    key: "timeZone",
    type: "string",
    section: "Display",
    placeholder: "UTC",
    desc: 'IANA time zone for Claudius\'s message timestamps and turn-end clock (and the CLI\'s own UI), e.g. "UTC" or "Europe/Dublin". Default: the system time zone. An unrecognized name is ignored.',
  },
  {
    // SDK 0.3.283 — honored in Claudius's browser UI (CC 2.1.282 / F3): the
    // column count maps to the `ch` unit and caps prose blocks via the
    // `--prose-max-width` CSS variable (see `lib/client/prose-width.ts`). The
    // same key is still read by the bundled `claude` binary's TUI.
    key: "maxProseWidth",
    type: "number",
    section: "Display",
    placeholder: "(full width)",
    desc: "Maximum width, in columns, of the prose in Claude's responses (paragraphs, headings, lists, blockquotes). Minimum 40; tables and code blocks keep full width. Unset uses the full chat-column width. Applies in Claudius's browser UI (each column ≈ one character) and in the CLI's own TUI.",
  },
  {
    // CC 2.1.287 (F9). The OS "Reduce motion" setting is honored automatically
    // via a CSS media query; this forces it on regardless. See
    // `lib/client/useReducedMotionSetting.ts` + the rules in app/globals.css.
    key: "prefersReducedMotion",
    type: "boolean",
    section: "Display",
    desc: "Reduce or disable animations for accessibility (spinner shimmer, the running-tool dot, flash effects). Your OS 'Reduce motion' setting is always honored; turning this on forces reduced motion even when the OS doesn't request it.",
  },
  {
    key: "forceLoginMethod",
    type: "enum",
    section: "Authentication",
    // CC 2.1.261 (F11) — SDK adds "gateway" (the Cloud gateway OIDC device
    // flow, paired with forceLoginGatewayUrl below). sdk.d.ts: the type is
    // 'claudeai' | 'console' | 'gateway'.
    options: ["claudeai", "console", "gateway"],
    desc: 'Force a specific login method: "claudeai" for a Claude subscription (individual, Team, or Enterprise plans), "console" for Console billing, "gateway" for the Cloud gateway OIDC device flow (paired with forceLoginGatewayUrl).',
  },
  {
    key: "forceLoginGatewayUrl",
    type: "string",
    section: "Authentication",
    placeholder: "https://gateway.example.com",
    desc: 'Cloud gateway URL to pre-fill and auto-connect to during login, alongside forceLoginMethod: "gateway". Honored only from admin-controlled managed settings.',
  },
  {
    // SDK 0.3.268 — lets /login accept a gateway inside a listed public
    // block over a direct connection, for orgs that number their internal
    // gateway from a public IPv4 range instead of private space (where no
    // entry here is needed).
    key: "gatewayInternalNetworks",
    type: "string[]",
    section: "Authentication",
    placeholder: "203.0.113.0/24",
    desc: "IPv4 CIDR blocks (at most 4, each /8 to /32) your Cloud gateway sits in, letting /login reach a gateway numbered from your organization's public range. Managed-settings-only.",
  },
  {
    key: "apiKeyHelper",
    type: "string",
    section: "Authentication",
    placeholder: "/path/to/key-helper.sh",
    desc: "Path to a script that outputs authentication values",
  },
  {
    // SDK 0.3.341 — runs a command whose stdout is a JSON object of headers.
    key: "customHeadersHelper",
    type: "string",
    section: "Authentication",
    placeholder: "/path/to/headers-helper.sh",
    desc: "Command that outputs a JSON object of HTTP headers to add to model requests. Set in managed settings (or MDM), it also adds them to sign-in, token refresh and settings requests to a Claude apps gateway; requests that carry them follow no redirect. Re-runs in the background after 5 minutes (CLAUDE_CODE_CUSTOM_HEADERS_HELPER_TTL_MS).",
  },
  {
    key: "proxyAuthHelper",
    type: "string",
    section: "Authentication",
    desc: "Shell command that outputs a Proxy-Authorization header value (EAP)",
  },
  {
    key: "awsCredentialExport",
    type: "string",
    section: "Authentication",
    placeholder: "/path/to/aws-creds.sh",
    desc: "Path to a script that exports AWS credentials",
  },
  {
    key: "awsAuthRefresh",
    type: "string",
    section: "Authentication",
    placeholder: "/path/to/aws-refresh.sh",
    desc: "Path to a script that refreshes AWS authentication",
  },
  {
    key: "gcpAuthRefresh",
    type: "string",
    section: "Authentication",
    placeholder: "gcloud auth application-default login",
    desc: "Command to refresh GCP authentication (e.g., gcloud auth application-default login)",
  },
];
const CATALOG_KEYS = new Set(SDK_SETTINGS_CATALOG.map((s) => s.key));
const CATALOG_SECTIONS = SDK_SETTINGS_CATALOG.reduce<Record<string, SettingMeta[]>>((acc, m) => {
  (acc[m.section] ??= []).push(m);
  return acc;
}, {});

type Patch = Partial<ClaudeSettings>;

function OtherEditor({
  draft,
  update,
}: {
  draft: ClaudeSettings;
  update: (patch: Patch) => void;
}) {
  const others = Object.entries(draft).filter(
    ([k, v]) =>
      (!KNOWN_KEYS.has(k) && !CATALOG_KEYS.has(k)) ||
      // CC 2.1.281 (F7) — `attribution` is a catalog key, but only its simple
      // boolean hide-all case is editable there. When it holds a custom object
      // the catalog control steps aside and points here, so it must remain
      // listed in Other (the filter would otherwise hide a configured object).
      (k === "attribution" && v !== null && typeof v === "object"),
  );
  return (
    <div className="space-y-2">
      {others.length === 0 ? (
        <div className="text-[11px] italic text-[var(--muted)]">No other keys.</div>
      ) : (
        others.map(([key, value]) => (
          <OtherRow key={key} name={key} value={value} update={update} />
        ))
      )}
      <AddKeyRow draft={draft} update={update} />
    </div>
  );
}

function RemoveBtn({ onClick }: { onClick: () => void }) {
  return (
    <button
      onClick={onClick}
      title="Remove key"
      className="shrink-0 rounded p-1 text-[var(--muted)] hover:bg-[var(--panel)] hover:text-red-400"
    >
      <X className="h-3 w-3" />
    </button>
  );
}

function OtherRow({
  name,
  value,
  update,
}: {
  name: string;
  value: unknown;
  update: (patch: Patch) => void;
}) {
  const remove = () => update({ [name]: undefined } as Patch);

  if (typeof value === "boolean") {
    return (
      <div className="flex items-center gap-2">
        <label className="flex flex-1 cursor-pointer items-center gap-3 rounded-md border border-[var(--border)] bg-[var(--panel-2)]/40 p-2">
          <input
            type="checkbox"
            checked={value}
            onChange={(e) => update({ [name]: e.target.checked } as Patch)}
            className="h-3.5 w-3.5"
          />
          <span className="flex-1 font-mono text-xs">{name}</span>
        </label>
        <RemoveBtn onClick={remove} />
      </div>
    );
  }

  if (typeof value === "number") {
    return (
      <Field label={name}>
        <div className="flex items-center gap-2">
          <input
            type="number"
            value={Number.isFinite(value) ? value : ""}
            onChange={(e) => {
              if (e.target.value === "") return;
              const n = Number(e.target.value);
              if (!Number.isNaN(n)) update({ [name]: n } as Patch);
            }}
            className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
          />
          <RemoveBtn onClick={remove} />
        </div>
      </Field>
    );
  }

  if (typeof value === "string") {
    return (
      <Field label={name}>
        <div className="flex items-center gap-2">
          <input
            value={value}
            onChange={(e) => update({ [name]: e.target.value } as Patch)}
            className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none"
          />
          <RemoveBtn onClick={remove} />
        </div>
      </Field>
    );
  }

  // Objects, arrays, and null fall back to a JSON editor.
  return <JsonRow name={name} value={value} update={update} onRemove={remove} />;
}

function JsonRow({
  name,
  value,
  update,
  onRemove,
}: {
  name: string;
  value: unknown;
  update: (patch: Patch) => void;
  onRemove: () => void;
}) {
  // Local text buffer so partial/invalid JSON doesn't fight the controlled
  // input. Each keystroke that parses cleanly commits to the draft (so a
  // Save without blurring never drops the edit); an unparseable buffer keeps
  // the last valid value and surfaces the error. The parent re-mounts this
  // row when the draft is re-seeded (OtherEditor is keyed by scope and
  // seedGen) so the seed never goes stale.
  const [text, setText] = useState(() => JSON.stringify(value, null, 2));
  const [err, setErr] = useState<string | null>(null);
  const onText = (next: string) => {
    setText(next);
    try {
      update({ [name]: JSON.parse(next) } as Patch);
      setErr(null);
    } catch (e) {
      setErr(e instanceof Error ? e.message : String(e));
    }
  };
  return (
    <Field label={name}>
      <div className="flex items-start gap-2">
        <div className="flex-1">
          <textarea
            value={text}
            onChange={(e) => onText(e.target.value)}
            spellCheck={false}
            rows={Math.min(10, Math.max(2, text.split("\n").length))}
            className="block w-full resize-y rounded-md border border-[var(--border)] bg-[var(--panel-2)] p-2 font-mono text-[11px] leading-5 focus:outline-none scroll-thin"
          />
          {err && (
            <div className="mt-1 rounded-md border border-red-500/30 bg-red-500/10 px-2 py-1 text-[11px] text-red-300">
              {err}
            </div>
          )}
        </div>
        <RemoveBtn onClick={onRemove} />
      </div>
    </Field>
  );
}

const NEW_KEY_TYPES = ["string", "boolean", "number", "json"] as const;
type NewKeyType = (typeof NEW_KEY_TYPES)[number];

function AddKeyRow({ draft, update }: { draft: ClaudeSettings; update: (patch: Patch) => void }) {
  const [name, setName] = useState("");
  const [type, setType] = useState<NewKeyType>("string");
  const trimmed = name.trim();
  const duplicate = trimmed in draft;
  const add = () => {
    if (!trimmed || duplicate) return;
    const init: unknown =
      type === "boolean" ? true : type === "number" ? 0 : type === "json" ? {} : "";
    update({ [trimmed]: init } as Patch);
    setName("");
    setType("string");
  };
  return (
    <div className="mt-1 flex flex-wrap items-center gap-2 border-t border-[var(--border)] pt-2">
      <input
        value={name}
        onChange={(e) => setName(e.target.value)}
        onKeyDown={(e) => {
          if (e.key === "Enter") add();
        }}
        placeholder="newSettingKey"
        className="flex-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 font-mono text-[11px] focus:outline-none"
      />
      <select
        value={type}
        onChange={(e) => setType(e.target.value as NewKeyType)}
        className="rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 text-[11px] focus:outline-none"
      >
        {NEW_KEY_TYPES.map((t) => (
          <option key={t} value={t}>
            {t}
          </option>
        ))}
      </select>
      <button
        onClick={add}
        disabled={!trimmed || duplicate}
        title={duplicate ? "Key already exists" : undefined}
        className="rounded-md bg-[var(--accent)] px-2 py-1 text-[11px] text-white hover:opacity-90 disabled:opacity-40"
      >
        Add key
      </button>
    </div>
  );
}

function CatalogField({
  meta,
  draft,
  update,
  note,
}: {
  meta: SettingMeta;
  draft: ClaudeSettings;
  update: (patch: Patch) => void;
  /** CC 2.1.327 — "<Scope> (<file>) takes precedence", when another file wins. */
  note?: React.ReactNode;
}) {
  const value = (draft as Record<string, unknown>)[meta.key];
  const set = (v: unknown) => update({ [meta.key]: v } as Patch);

  // `advisorModel` gets a rich, Claude Code-style picker instead of the
  // generic free-form text input. The radio options + copy come from
  // `lib/shared/advisor.ts`, which is also what the SessionCard's
  // ModelPicker renders — so the two surfaces stay in lock-step. Power
  // users can still drop the value via the "default" row.
  if (meta.key === "advisorModel") {
    return <AdvisorCatalogField value={value} set={set} />;
  }
  if (meta.key === "modelPicker") {
    return <ModelPickerCatalogField value={value} set={set} />;
  }
  if (meta.key === "modelPricing") {
    return <ModelPricingCatalogField value={value} set={set} />;
  }
  if (meta.key === "attribution") {
    return <AttributionCatalogField value={value} set={set} note={note} />;
  }
  if (meta.key === "autoCompactWindow") {
    return <AutoCompactWindowCatalogField draft={draft} update={update} note={note} />;
  }
  const inputCls =
    "w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 font-mono text-xs focus:outline-none";
  const selectCls =
    "w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none";

  let control: React.ReactNode;
  if (meta.type === "boolean") {
    const cur = value === true ? "true" : value === false ? "false" : "";
    control = (
      <select
        value={cur}
        onChange={(e) => set(e.target.value === "" ? undefined : e.target.value === "true")}
        className={selectCls}
      >
        <option value="">Default</option>
        <option value="true">On (true)</option>
        <option value="false">Off (false)</option>
      </select>
    );
  } else if (meta.type === "enum") {
    control = (
      <select
        value={typeof value === "string" ? value : ""}
        onChange={(e) => set(e.target.value || undefined)}
        className={selectCls}
      >
        <option value="">Default</option>
        {meta.options?.map((o) => (
          <option key={o} value={o}>
            {o}
          </option>
        ))}
      </select>
    );
  } else if (meta.type === "number") {
    control = (
      <input
        type="number"
        value={typeof value === "number" ? value : ""}
        placeholder={meta.placeholder ?? "(default)"}
        onChange={(e) => {
          if (e.target.value === "") return set(undefined);
          const n = Number(e.target.value);
          if (!Number.isNaN(n)) set(n);
        }}
        className={inputCls}
      />
    );
  } else if (meta.type === "string[]") {
    // CC 2.1.299 parity — a plain string is a one-item list, not empty.
    const arr = stringListSettingValue(value);
    control = (
      <input
        value={arr.join(", ")}
        placeholder={meta.placeholder ?? "a, b, c"}
        onChange={(e) => {
          const list = e.target.value
            .split(",")
            .map((s) => s.trim())
            .filter(Boolean);
          set(list.length ? list : undefined);
        }}
        className={inputCls}
      />
    );
  } else {
    control = (
      <input
        value={typeof value === "string" ? value : ""}
        placeholder={meta.placeholder ?? "(unset)"}
        onChange={(e) => set(e.target.value || undefined)}
        className={inputCls}
      />
    );
  }

  const isSet = value !== undefined;
  return (
    <div
      data-testid={`catalog-field-${meta.key}`}
      className="rounded-md border border-[var(--border)] bg-[var(--panel-2)]/40 p-2"
    >
      <div className="mb-1 flex items-center gap-2">
        <span className="font-mono text-xs">{meta.key}</span>
        {meta.deprecated && (
          <span className="rounded bg-amber-500/15 px-1.5 py-0.5 text-[9px] uppercase tracking-wide text-amber-400">
            deprecated
          </span>
        )}
        <span
          className={cn(
            "ml-auto text-[9px] uppercase tracking-wide",
            isSet ? "text-[var(--accent)]" : "text-[var(--muted)]",
          )}
        >
          {isSet ? "overridden" : "default"}
        </span>
      </div>
      <p className="mb-2 text-[11px] leading-4 text-[var(--muted)]">{meta.desc}</p>
      {control}
      {note}
    </div>
  );
}

/**
 * Custom catalog row for `modelPicker` (Claude Code 2.1.243) — curate the
 * `/model` picker with an ordered, labeled list of models. The value is a
 * structured `{options[], replaceBuiltInOptions}` object, so it gets a small
 * list editor (add/remove rows of model + label) instead of the generic
 * scalar inputs, and a toggle for "append after the built-in lineup" vs
 * "replace it" (Default row + these options). Applied server-side by
 * `lib/server/model-picker-curation.ts` to whatever `/api/models` and
 * `/api/sessions/[id]/model` already return.
 *
 * CC 2.1.345 — this editor used to write Claudius's own `{mode, entries}`
 * shape, which the SDK doesn't read (and which hid an `opusplan` row set the
 * SDK way). It now reads either shape via `normalizeModelPicker` and always
 * writes the SDK's `{options, replaceBuiltInOptions}` — so the first edit of
 * a legacy value migrates it. Unedited per-row fields (`description`,
 * `behavesAs`) are preserved.
 */
/**
 * Save-time cleanup for the `modelPicker` editor: drop blank rows
 * (`{model: ""}` from "Add model" never filled in) so the engine never sees
 * an empty model id. Done at save, not in the editor's `commit`, because
 * the editor renders from the draft — filtering there would make a freshly
 * added row vanish before the user can type. Only touches an SDK-shape
 * `options` array that actually has a blank row; a legacy `{mode, entries}`
 * value is left as-is (it migrates on its first real edit).
 */
function dropBlankModelPickerRows(settings: ClaudeSettings): ClaudeSettings {
  const raw = (settings as Record<string, unknown>).modelPicker;
  if (!raw || typeof raw !== "object" || Array.isArray(raw)) return settings;
  const picker = raw as ModelPickerSettings;
  if (!Array.isArray(picker.options)) return settings;
  const isBlank = (o: unknown) =>
    Boolean(o) && typeof o === "object" && typeof (o as ModelPickerOption).model === "string" &&
    (o as ModelPickerOption).model.trim().length === 0;
  if (!picker.options.some(isBlank)) return settings;
  const options = picker.options.filter((o) => !isBlank(o));
  const next = { ...settings } as Record<string, unknown>;
  if (options.length === 0 && picker.replaceBuiltInOptions !== true) {
    delete next.modelPicker;
  } else {
    next.modelPicker = { ...picker, options };
  }
  return next as ClaudeSettings;
}

function ModelPickerCatalogField({
  value,
  set,
}: {
  value: unknown;
  set: (v: unknown) => void;
}) {
  const picker = normalizeModelPicker(value);
  const { options, replaceBuiltInOptions } = picker;
  const isSet = options.length > 0 || replaceBuiltInOptions;
  // Replace with nothing to replace with collapses /model to the Default row.
  const replaceIsEmpty = replaceBuiltInOptions && curatedPickerOptions(picker).length === 0;

  const commit = (nextOptions: ModelPickerOption[], nextReplace: boolean) => {
    // Persist whenever there's an option to curate OR replace was
    // explicitly turned on — a bare `options.length > 0` check would
    // silently discard a "replace" pick made before the first row is added
    // (the next `set(undefined)` would forget it).
    if (nextOptions.length === 0 && !nextReplace) {
      set(undefined);
      return;
    }
    const next: ModelPickerSettings = { options: nextOptions };
    if (nextReplace) next.replaceBuiltInOptions = true;
    set(next);
  };

  const updateOption = (i: number, patch: Partial<ModelPickerOption>) => {
    const next = options.slice();
    const merged: ModelPickerOption = { ...next[i], ...patch };
    if (!merged.label) delete merged.label;
    next[i] = merged;
    commit(next, replaceBuiltInOptions);
  };

  return (
    <div
      data-testid="catalog-field-modelPicker"
      className="rounded-md border border-[var(--border)] bg-[var(--panel-2)]/40 p-3"
    >
      <div className="mb-1 flex items-center gap-2">
        <span className="font-mono text-xs">modelPicker</span>
        <span
          className={cn(
            "ml-auto text-[9px] uppercase tracking-wide",
            isSet ? "text-[var(--accent)]" : "text-[var(--muted)]",
          )}
        >
          {isSet ? "overridden" : "default"}
        </span>
      </div>
      <p className="mb-2 text-[11px] leading-4 text-[var(--muted)]">
        Curate the /model picker with an ordered, labeled list of models (any id spelling,
        including Vertex/Bedrock ids, or an alias such as opusplan).
      </p>
      <div className="mb-2 flex items-center gap-2 text-[11px]">
        <span className="text-[var(--muted)]">Mode:</span>
        <select
          data-testid="model-picker-mode"
          value={replaceBuiltInOptions ? "replace" : "append"}
          onChange={(e) => commit(options, e.target.value === "replace")}
          className="rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-1.5 py-1 text-[11px] focus:outline-none"
        >
          <option value="append">Append after built-in lineup</option>
          <option value="replace">Replace built-in lineup (keeps Default)</option>
        </select>
      </div>
      {replaceIsEmpty && (
        <div
          data-testid="model-picker-replace-empty-warning"
          className="mb-2 rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-1 text-[10px] text-amber-300"
        >
          Replace with no models leaves only Default in /model — add a model or switch to Append.
        </div>
      )}
      <ul className="space-y-1.5">
        {options.map((option, i) => (
          <li key={i} className="flex items-center gap-1.5">
            <input
              data-testid="model-picker-entry-id"
              value={option.model}
              placeholder="opusplan / claude-opus-4-8@20260115 / bedrock:anthropic.claude-…"
              onChange={(e) => updateOption(i, { model: e.target.value })}
              className="min-w-0 flex-[2] rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 font-mono text-[11px] focus:outline-none"
            />
            <input
              data-testid="model-picker-entry-label"
              value={option.label ?? ""}
              placeholder="Label (optional)"
              onChange={(e) => updateOption(i, { label: e.target.value || undefined })}
              className="min-w-0 flex-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 text-[11px] focus:outline-none"
            />
            <button
              type="button"
              data-testid="model-picker-entry-remove"
              onClick={() =>
                commit(
                  options.filter((_, j) => j !== i),
                  replaceBuiltInOptions,
                )
              }
              className="shrink-0 rounded-md border border-[var(--border)] bg-[var(--panel-2)] p-1 text-[var(--muted)] hover:text-red-400"
              title="Remove"
            >
              <Trash2 className="h-3 w-3" />
            </button>
          </li>
        ))}
      </ul>
      <button
        type="button"
        data-testid="model-picker-add-entry"
        onClick={() => commit([...options, { model: "" }], replaceBuiltInOptions)}
        className="mt-2 flex items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 text-[11px] hover:bg-[var(--panel)]"
      >
        <Plus className="h-3 w-3" /> Add model
      </button>
    </div>
  );
}

/**
 * Custom catalog row for `modelPricing` (Claude Code 2.1.243) — an
 * organization's contracted per-model $/MT rates and a pricing multiplier,
 * applied on the Cost page instead of LiteLLM list price. Same reasoning as
 * `ModelPickerCatalogField` above for why this gets a bespoke editor
 * instead of the generic scalar inputs. Rate math lives in
 * `lib/server/model-pricing-override.ts`.
 *
 * Claude Code 2.1.271 extended the multiplier from a discount-only knob
 * (< 1) to also cover markup, up to {@link MODEL_PRICING_MULTIPLIER_MAX}x,
 * for internal chargeback rates — the field is relabelled "Pricing
 * multiplier" (was "Discount multiplier"). The input itself commits
 * whatever's typed unclamped (a managed settings.json can set a value
 * outside this ceiling directly too); an out-of-range value surfaces an
 * inline warning instead, and the ceiling is enforced only where cost is
 * actually computed (`applyModelPricing` in
 * `lib/server/model-pricing-override.ts`).
 */
function ModelPricingCatalogField({
  value,
  set,
}: {
  value: unknown;
  set: (v: unknown) => void;
}) {
  const current: ModelPricingSettings =
    value && typeof value === "object" ? (value as ModelPricingSettings) : {};
  const rateEntries = Object.entries(current.rates ?? {});
  const isSet =
    (typeof current.discountMultiplier === "number" && current.discountMultiplier > 0) ||
    rateEntries.length > 0;

  const commit = (next: ModelPricingSettings) => {
    const hasRates = next.rates && Object.keys(next.rates).length > 0;
    // Any explicitly-typed number counts as "set", including 0/negative —
    // those are invalid (ignored by `applyModelPricing`) but the field
    // still needs to hold and show them with the warning below, rather
    // than silently discarding the keystroke and reverting to blank.
    const hasDiscount =
      typeof next.discountMultiplier === "number" && Number.isFinite(next.discountMultiplier);
    set(hasRates || hasDiscount ? next : undefined);
  };

  const numInput = (
    testid: string,
    val: number | undefined,
    onChange: (n: number | undefined) => void,
    placeholder: string,
  ) => (
    <input
      data-testid={testid}
      type="number"
      step="0.01"
      value={val ?? ""}
      placeholder={placeholder}
      onChange={(e) => onChange(e.target.value === "" ? undefined : Number(e.target.value))}
      className="w-full min-w-0 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-1.5 py-1 font-mono text-[10px] focus:outline-none"
    />
  );

  return (
    <div
      data-testid="catalog-field-modelPricing"
      className="rounded-md border border-[var(--border)] bg-[var(--panel-2)]/40 p-3"
    >
      <div className="mb-1 flex items-center gap-2">
        <span className="font-mono text-xs">modelPricing</span>
        <span
          className={cn(
            "ml-auto text-[9px] uppercase tracking-wide",
            isSet ? "text-[var(--accent)]" : "text-[var(--muted)]",
          )}
        >
          {isSet ? "overridden" : "default"}
        </span>
      </div>
      <p className="mb-2 text-[11px] leading-4 text-[var(--muted)]">
        Organization-contracted per-model $/MT rates and/or a pricing multiplier, used on the
        Cost page instead of LiteLLM list price where a rate matches.
      </p>
      <div className="mb-1 flex items-center gap-2 text-[11px]">
        <span className="text-[var(--muted)]">Pricing multiplier:</span>
        <div className="w-20">
          <input
            data-testid="model-pricing-discount"
            type="number"
            step="0.01"
            min="0"
            max={MODEL_PRICING_MULTIPLIER_MAX}
            value={current.discountMultiplier ?? ""}
            placeholder="0.9"
            onChange={(e) => {
              if (e.target.value === "") {
                commit({ ...current, discountMultiplier: undefined });
                return;
              }
              // Commit the raw typed value, same as every sibling numeric
              // field in this catalog (the rate inputs via `numInput` below
              // never clamp either). A managed settings.json can also write
              // a value above the ceiling directly — clamping in place here
              // would both fight mid-typing keystrokes (typing "100" digit
              // by digit gets stuck at "10") AND silently overwrite a value
              // this field never set, hiding what was actually configured.
              // The warning below surfaces the *effective* value instead;
              // `applyModelPricing` is the one place that actually enforces
              // the ceiling.
              const n = Number(e.target.value);
              if (!Number.isNaN(n)) commit({ ...current, discountMultiplier: n });
            }}
            className="w-full min-w-0 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-1.5 py-1 font-mono text-[10px] focus:outline-none"
          />
        </div>
      </div>
      {typeof current.discountMultiplier === "number" &&
        Number.isFinite(current.discountMultiplier) &&
        (current.discountMultiplier > MODEL_PRICING_MULTIPLIER_MAX ||
          current.discountMultiplier <= 0) && (
          <div
            data-testid="model-pricing-discount-warning"
            className="mb-2 rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-1 text-[10px] text-amber-300"
          >
            {current.discountMultiplier <= 0
              ? "0 or negative — ignored; the base cost is used unmultiplied."
              : `Effective: ${MODEL_PRICING_MULTIPLIER_MAX}x — values above ${MODEL_PRICING_MULTIPLIER_MAX} clamp to it on the Cost page.`}
          </div>
        )}
      <p className="mb-3 text-[10px] leading-4 text-[var(--muted)]">
        0.1–{MODEL_PRICING_MULTIPLIER_MAX} — e.g. 0.9 for a 10% discount, or up to{" "}
        {MODEL_PRICING_MULTIPLIER_MAX}x for a marked-up internal chargeback rate (stored as the{" "}
        <code>discountMultiplier</code> key). Values above {MODEL_PRICING_MULTIPLIER_MAX} clamp to
        it.
      </p>
      <ul className="space-y-2">
        {rateEntries.map(([model, rate], i) => (
          <li key={i} className="rounded border border-[var(--border)] p-2">
            <div className="mb-1.5 flex items-center gap-1.5">
              <input
                data-testid="model-pricing-rate-key"
                value={model}
                placeholder="opus / claude-opus-4-8"
                onChange={(e) => {
                  const nextRates = { ...current.rates };
                  delete nextRates[model];
                  nextRates[e.target.value] = rate;
                  commit({ ...current, rates: nextRates });
                }}
                className="min-w-0 flex-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 font-mono text-[11px] focus:outline-none"
              />
              <button
                type="button"
                data-testid="model-pricing-rate-remove"
                onClick={() => {
                  const nextRates = { ...current.rates };
                  delete nextRates[model];
                  commit({ ...current, rates: nextRates });
                }}
                className="shrink-0 rounded-md border border-[var(--border)] bg-[var(--panel-2)] p-1 text-[var(--muted)] hover:text-red-400"
                title="Remove"
              >
                <Trash2 className="h-3 w-3" />
              </button>
            </div>
            <div className="grid grid-cols-5 gap-1">
              {numInput(
                "model-pricing-rate-input",
                rate.input,
                (n) =>
                  commit({
                    ...current,
                    rates: { ...current.rates, [model]: { ...rate, input: n } },
                  }),
                "in $/MT",
              )}
              {numInput(
                "model-pricing-rate-output",
                rate.output,
                (n) =>
                  commit({
                    ...current,
                    rates: { ...current.rates, [model]: { ...rate, output: n } },
                  }),
                "out $/MT",
              )}
              {numInput(
                "model-pricing-rate-cache-read",
                rate.cacheRead,
                (n) =>
                  commit({
                    ...current,
                    rates: { ...current.rates, [model]: { ...rate, cacheRead: n } },
                  }),
                "cache read",
              )}
              {numInput(
                "model-pricing-rate-cache-write-5m",
                rate.cacheWrite5m,
                (n) =>
                  commit({
                    ...current,
                    rates: { ...current.rates, [model]: { ...rate, cacheWrite5m: n } },
                  }),
                "write 5m",
              )}
              {numInput(
                "model-pricing-rate-cache-write-1h",
                rate.cacheWrite1h,
                (n) =>
                  commit({
                    ...current,
                    rates: { ...current.rates, [model]: { ...rate, cacheWrite1h: n } },
                  }),
                "write 1h",
              )}
            </div>
          </li>
        ))}
      </ul>
      <button
        type="button"
        data-testid="model-pricing-add-rate"
        onClick={() =>
          commit({ ...current, rates: { ...current.rates, "": {} } })
        }
        className="mt-2 flex items-center gap-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 text-[11px] hover:bg-[var(--panel)]"
      >
        <Plus className="h-3 w-3" /> Add model rate
      </button>
    </div>
  );
}

/**
 * CC 2.1.288 (F8) — per-model `autoCompactWindow` overrides. Edits both the
 * top-level `autoCompactWindow` (a number) and the per-model entries under
 * `modelSettings.<model>.autoCompactWindow` ('auto' | number), where
 * `/autocompact` saves. Keyed on `autoCompactWindow` (NOT `modelSettings`) so
 * the per-model `effortLevel`/`maxEffortLevel` keys stay in the "Other" editor.
 * Existing rows are read-only on the model id (they come from `/autocompact`,
 * keyed by canonical model name) and edit/remove just the window; a separate
 * add-form holds a new model id in local state until "Add", so an empty key
 * never reaches settings.json.
 */
function AutoCompactWindowCatalogField({
  draft,
  update,
  note,
}: {
  draft: ClaudeSettings;
  update: (patch: Patch) => void;
  note?: React.ReactNode;
}) {
  const topLevel = (draft as Record<string, unknown>).autoCompactWindow;
  const modelSettings = (draft as Record<string, unknown>).modelSettings;
  const overrides = readPerModelAutoCompact(modelSettings);
  const isSet = topLevel !== undefined || overrides.length > 0;

  const [newModel, setNewModel] = useState("");
  const [newWindow, setNewWindow] = useState("");
  // Raw text of the top-level input while it's being edited (null = show the
  // saved value). See the input below.
  const [rawTop, setRawTop] = useState<string | null>(null);
  // Drop the raw text when the saved value changes from outside this input
  // (scope switch, Refresh, Raw JSON edit), so stale "ignored" text can't stick.
  // Typing that saves the value keeps it, because the text still parses to the
  // new value.
  const [seenTop, setSeenTop] = useState<unknown>(topLevel);
  if (seenTop !== topLevel) {
    setSeenTop(topLevel);
    if (rawTop !== null) {
      const p = parseAutoCompactWindowInput(rawTop, { allowAuto: false });
      const ours =
        (p.kind === "set" && p.value === topLevel) || (p.kind === "remove" && topLevel === undefined);
      if (!ours) setRawTop(null);
    }
  }

  const commitModel = (model: string, value: "auto" | number | undefined) => {
    update({ modelSettings: setModelAutoCompactWindow(modelSettings, model, value) } as Patch);
  };

  const inputCls =
    "w-full min-w-0 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 font-mono text-[11px] focus:outline-none";

  return (
    <div
      data-testid="catalog-field-autoCompactWindow"
      className="rounded-md border border-[var(--border)] bg-[var(--panel-2)]/40 p-2"
    >
      <div className="mb-1 flex items-center gap-2">
        <span className="font-mono text-xs">autoCompactWindow</span>
        <span
          className={cn(
            "ml-auto text-[9px] uppercase tracking-wide",
            isSet ? "text-[var(--accent)]" : "text-[var(--muted)]",
          )}
        >
          {isSet ? "overridden" : "default"}
        </span>
      </div>
      <p className="mb-2 text-[11px] leading-4 text-[var(--muted)]">
        Auto-compact window size, in tokens ({AUTO_COMPACT_WINDOW_MIN.toLocaleString()}–
        {AUTO_COMPACT_WINDOW_MAX.toLocaleString()}; <code>k</code> and <code>M</code> suffixes
        work, e.g. 200k). The top-level value applies to every model without its own window
        below.
      </p>
      {/* CC 2.1.304 — a text input (not `type="number"`) so `200k` / `1M` can
          be typed; the raw text is kept while editing so an unparseable value
          stays visible next to its "ignored" warning, and blur snaps a parsed
          value back to the saved token count. */}
      <input
        data-testid="auto-compact-window-top"
        type="text"
        inputMode="decimal"
        value={rawTop ?? (topLevel === undefined ? "" : String(topLevel))}
        placeholder="(default) e.g. 200k"
        onChange={(e) => {
          setRawTop(e.target.value);
          const parsed = parseAutoCompactWindowInput(e.target.value, { allowAuto: false });
          if (parsed.kind === "remove") update({ autoCompactWindow: undefined } as Patch);
          else if (parsed.kind === "set") update({ autoCompactWindow: parsed.value } as Patch);
        }}
        onBlur={() => {
          if (rawTop !== null && autoCompactWindowInputWarning(rawTop, { allowAuto: false }) !== "ignored") {
            setRawTop(null);
          }
        }}
        className={inputCls}
      />
      {(rawTop !== null && autoCompactWindowInputWarning(rawTop, { allowAuto: false }) === "ignored") ||
      // A non-number already in settings.json (e.g. a hand-written "200k"
      // string) is flagged too, rather than shown as an empty "(default)" box.
      (topLevel !== undefined && typeof topLevel !== "number") ? (
        <AutoCompactWindowWarning
          testId="auto-compact-window-top-warning"
          kind="ignored"
          current={
            typeof topLevel === "number" ? topLevel : topLevel === undefined ? "default" : undefined
          }
        />
      ) : (
        isAutoCompactWindowOutOfRange(topLevel) && (
          <AutoCompactWindowWarning testId="auto-compact-window-top-warning" kind="out-of-range" />
        )
      )}
      {/* After the top-level control it describes, like every other row. */}
      {note}

      {overrides.length > 0 && (
        <p
          data-testid="auto-compact-window-precedence"
          className="mt-2 text-[10px] leading-4 text-amber-300/90"
        >
          Overridden for {overrides.length} model{overrides.length === 1 ? "" : "s"} below — those
          windows replace the value above for those models (saved by /autocompact).
        </p>
      )}

      <ul className="mt-2 space-y-1.5">
        {overrides.map(({ model, window }) => (
          <PerModelAutoCompactRow
            key={model}
            model={model}
            window={window}
            onCommit={(value) => commitModel(model, value)}
          />
        ))}
      </ul>

      <div className="mt-2 flex items-center gap-1.5 border-t border-[var(--border)] pt-2">
        <input
          data-testid="auto-compact-window-new-model"
          value={newModel}
          placeholder="claude-opus-4-8"
          onChange={(e) => setNewModel(e.target.value)}
          className="min-w-0 flex-1 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 font-mono text-[11px] focus:outline-none"
        />
        <input
          data-testid="auto-compact-window-new-window"
          value={newWindow}
          placeholder="auto / 200k"
          onChange={(e) => setNewWindow(e.target.value)}
          className="w-28 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 font-mono text-[11px] focus:outline-none"
        />
        <button
          type="button"
          data-testid="auto-compact-window-add"
          disabled={newModel.trim() === "" || parseAutoCompactWindowInput(newWindow).kind !== "set"}
          onClick={() => {
            const parsed = parseAutoCompactWindowInput(newWindow);
            if (parsed.kind !== "set") return;
            commitModel(newModel.trim(), parsed.value);
            setNewModel("");
            setNewWindow("");
          }}
          className="shrink-0 rounded-md border border-[var(--border)] bg-[var(--panel-2)] p-1 text-[var(--accent)] hover:bg-[var(--panel)] disabled:opacity-40"
          title="Add a per-model window"
        >
          <Plus className="h-3 w-3" />
        </button>
      </div>
      {newWindow.trim() !== "" && autoCompactWindowInputWarning(newWindow, { perModel: true }) && (
        <AutoCompactWindowWarning
          testId="auto-compact-window-new-warning"
          kind={autoCompactWindowInputWarning(newWindow, { perModel: true })!}
          perModel
        />
      )}
    </div>
  );
}

/**
 * One per-model `autoCompactWindow` override row. Keeps the typed text so the
 * CC 2.1.304 "ignored" / "out of range" warning can sit under the row while
 * the user types; a value that doesn't parse leaves the saved window alone.
 */
function PerModelAutoCompactRow({
  model,
  window,
  onCommit,
}: {
  model: string;
  window: unknown;
  onCommit: (value: "auto" | number | undefined) => void;
}) {
  const seed = typeof window === "number" || typeof window === "string" ? String(window) : "";
  const [raw, setRaw] = useState(seed);
  // Re-seed when the value changes from outside the input (e.g. a Raw JSON
  // edit). Typing that commits keeps the text, because it parses to the value.
  const [seenWindow, setSeenWindow] = useState<unknown>(window);
  if (seenWindow !== window) {
    setSeenWindow(window);
    const p = parseAutoCompactWindowInput(raw);
    if (!(p.kind === "set" && p.value === window)) setRaw(seed);
  }
  // A non-`auto` string already in settings.json (e.g. a hand-written "200k")
  // isn't a valid window, even though the same text typed here would be.
  const storedInvalid = window !== undefined && typeof window !== "number" && window !== "auto";
  const typed = autoCompactWindowInputWarning(raw, { perModel: true });
  const warning = storedInvalid && raw === seed ? "ignored" : typed;
  const current = typeof window === "number" || window === "auto" ? window : undefined;
  return (
    <li>
      <div className="flex items-center gap-1.5">
        <span className="min-w-0 flex-1 truncate font-mono text-[11px] text-[var(--muted)]" title={model}>
          {model}
        </span>
        <input
          data-testid="auto-compact-window-model-input"
          value={raw}
          placeholder="auto / 200k"
          onChange={(e) => {
            setRaw(e.target.value);
            const parsed = parseAutoCompactWindowInput(e.target.value);
            if (parsed.kind === "ignore") return;
            onCommit(parsed.kind === "remove" ? undefined : parsed.value);
          }}
          className="w-28 rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1 font-mono text-[11px] focus:outline-none"
        />
        <button
          type="button"
          data-testid="auto-compact-window-model-remove"
          onClick={() => onCommit(undefined)}
          className="shrink-0 rounded-md border border-[var(--border)] bg-[var(--panel-2)] p-1 text-[var(--muted)] hover:text-red-400"
          title="Remove this model's window"
        >
          <Trash2 className="h-3 w-3" />
        </button>
      </div>
      {warning && (
        <AutoCompactWindowWarning
          testId="auto-compact-window-model-warning"
          kind={warning}
          current={warning === "ignored" ? current : undefined}
          perModel
        />
      )}
    </li>
  );
}

/**
 * The amber note under an `autoCompactWindow` input (CC 2.1.304: "warns when a
 * value is out of range or ignored"). For "ignored", `current` is the value
 * the form actually holds (typing commits each prefix that parses, so this can
 * differ from what was last saved). An out-of-range `current` is flagged too.
 */
function AutoCompactWindowWarning({
  testId,
  kind,
  current,
  perModel = false,
}: {
  testId: string;
  kind: "ignored" | "out-of-range";
  current?: number | "auto" | "default";
  /** Per-model rows have a floor only (SDK 0.3.327: "at least 100000"). */
  perModel?: boolean;
}) {
  const stays =
    current === undefined
      ? ""
      : current === "default"
        ? " — the window stays at the default"
        : ` — the window stays ${typeof current === "number" ? current.toLocaleString() : current}`;
  return (
    <div
      data-testid={testId}
      data-warning-kind={kind}
      className="mt-1 rounded-md border border-amber-500/30 bg-amber-500/10 px-2 py-1 text-[10px] text-amber-300"
    >
      {kind === "ignored" ? (
        <>
          Not a token count, so it&apos;s ignored{stays}. Use a number like 200000, 200k or 1M.
          {isAutoCompactWindowOutOfRange(current, { perModel }) &&
            (perModel ? (
              <>
                {" "}
                That value is below {AUTO_COMPACT_WINDOW_MIN.toLocaleString()} — the engine may reject it.
              </>
            ) : (
              <>
                {" "}
                That value is outside {AUTO_COMPACT_WINDOW_MIN.toLocaleString()}–
                {AUTO_COMPACT_WINDOW_MAX.toLocaleString()} — the engine may reject it.
              </>
            ))}
        </>
      ) : (
        perModel ? (
          <>Below {AUTO_COMPACT_WINDOW_MIN.toLocaleString()} — the engine may reject it.</>
        ) : (
          <>
            Outside {AUTO_COMPACT_WINDOW_MIN.toLocaleString()}–
            {AUTO_COMPACT_WINDOW_MAX.toLocaleString()} — the engine may reject it.
          </>
        )
      )}
    </div>
  );
}

/**
 * CC 2.1.281 (F7) — the `attribution` catalog control. `attribution` is
 * `boolean | object` in the SDK: the toggle covers the simple Default vs.
 * `false` (hide-all) case, and when a custom object is configured it steps
 * aside (showing a hint) so toggling can't clobber the per-field config —
 * that stays editable as raw JSON in the "Other" section. "Default" writes
 * `undefined` (omits the key) rather than `true`, since `true` is explicitly
 * "same as leaving it out" and older Claude Code versions reject a bare
 * `true`/`false` in shared settings files.
 */
function AttributionCatalogField({
  value,
  set,
  note,
}: {
  value: unknown;
  set: (v: unknown) => void;
  note?: React.ReactNode;
}) {
  const state = attributionFieldState(value);
  const isSet = value !== undefined;
  return (
    <div
      data-testid="catalog-field-attribution"
      className="rounded-md border border-[var(--border)] bg-[var(--panel-2)]/40 p-2"
    >
      <div className="mb-1 flex items-center gap-2">
        <span className="font-mono text-xs">attribution</span>
        <span
          className={cn(
            "ml-auto text-[9px] uppercase tracking-wide",
            isSet ? "text-[var(--accent)]" : "text-[var(--muted)]",
          )}
        >
          {isSet ? "overridden" : "default"}
        </span>
      </div>
      <p className="mb-2 text-[11px] leading-4 text-[var(--muted)]">
        Attribution in commits and PRs. Default shows the standard Claude Code attribution;{" "}
        <span className="font-mono">Hidden</span> writes <span className="font-mono">attribution: false</span>{" "}
        to suppress all of it. For per-field customization (custom commit/PR text, session URL),
        edit the object form as raw JSON in the <span className="font-mono">Other</span> section
        below. Supersedes the deprecated <span className="font-mono">includeCoAuthoredBy</span>.
      </p>
      {state === "custom" ? (
        <p className="text-[11px] leading-4 text-[var(--muted)]">
          A custom attribution object is set — edit it as raw JSON in the{" "}
          <span className="font-mono">Other</span> section below.
        </p>
      ) : (
        <select
          value={state}
          onChange={(e) => set(e.target.value === "hidden" ? false : undefined)}
          className="w-full rounded-md border border-[var(--border)] bg-[var(--panel-2)] px-2 py-1.5 text-xs focus:outline-none"
        >
          <option value="default">Default (attribution shown)</option>
          <option value="hidden">Hidden (attribution: false)</option>
        </select>
      )}
      {note}
    </div>
  );
}

/**
 * Custom catalog row for `advisorModel` — replaces the generic free-form
 * text input with the Claude Code-style picker (3 fixed options, the
 * "(experimental)" header, the explanatory paragraph, the recommended
 * setup line, and a learn-more link). Mirrors the per-session picker in
 * `components/panels/widgets/ModelPicker.tsx` exactly: the copy and
 * options come from the same `lib/shared/advisor.ts` module.
 *
 * Selecting "No advisor" clears the key (writes `undefined`) so the key
 * disappears from settings.json rather than persisting as an empty
 * string — keeps the file tidy and matches the convention of the rest of
 * the catalog (blank ⇄ unset).
 */
function AdvisorCatalogField({
  value,
  set,
}: {
  value: unknown;
  set: (v: unknown) => void;
}) {
  // Normalize whatever's currently in settings.json to one of our known
  // choices. An unknown string (e.g. a hand-edited custom model id)
  // collapses to "no advisor" in the UI — but we preserve the raw value
  // until the user clicks a different row, so an accidental load of this
  // page can't silently nuke a power-user override.
  const saved = normalizeAdvisorChoice(value);
  const isSet = typeof value === "string" && value.length > 0;
  const customValue =
    isSet && saved === null ? (value as string) : null;

  // Fable 5 is only offered as an advisor to orgs that have access. This
  // page is session-less, so we probe `/api/models` — which opportunistically
  // borrows a live session's `supportedModels()`. We only trust the Fable
  // signal when the response came from a real session (`source: "session"`);
  // the static fallback lists Fable unconditionally and must NOT be read as
  // proof of access. Also keep the row when the persisted advisor already is
  // Fable and we have no live list to contradict it (see `advisorPickerState`).
  const [fableAccess, setFableAccess] = useState(false);
  // CC 2.1.295 parity — whether the probe returned a live session's list,
  // i.e. whether a *missing* Fable row is proof the account lacks it.
  const [authoritative, setAuthoritative] = useState(false);
  useEffect(() => {
    let cancelled = false;
    fetch("/api/models")
      .then((r) => (r.ok ? r.json() : null))
      .then(
        (
          data: {
            models?: Array<{ value?: string; resolvedModel?: string }>;
            source?: string;
          } | null,
        ) => {
          if (cancelled || !data) return;
          const live = data.source === "session";
          setAuthoritative(live);
          setFableAccess(live && hasFableModel(data.models));
        },
      )
      .catch(() => {
        // Probe failure → no Fable row. Safe default: withhold rather than
        // over-offer a model the org may not have.
      });
    return () => {
      cancelled = true;
    };
  }, []);

  // CC 2.1.295 parity — a saved Fable advisor that the live model list says
  // this account can't use opens on "No advisor" (with a note) instead of
  // force-adding and checking a Fable row. Rendering only: the saved value
  // stays put until the user clicks a row.
  const { current, includeFable, unavailable } = advisorPickerState(value, {
    fableAccess,
    authoritative,
  });
  const options = advisorOptions(includeFable);

  const pick = (choice: AdvisorChoice) => {
    // `null` → unset (`undefined`) so the key drops out of settings.json.
    // A string value persists verbatim.
    set(choice ?? undefined);
  };
  return (
    <div
      data-testid="catalog-field-advisorModel"
      className="rounded-md border border-[var(--border)] bg-[var(--panel-2)]/40 p-3"
    >
      <div className="mb-1 flex items-center gap-2">
        <span className="font-mono text-xs">advisorModel</span>
        <span className="rounded bg-amber-500/15 px-1.5 py-0.5 text-[9px] uppercase tracking-wide text-amber-400">
          experimental
        </span>
        <span
          className={cn(
            "ml-auto text-[9px] uppercase tracking-wide",
            isSet ? "text-[var(--accent)]" : "text-[var(--muted)]",
          )}
        >
          {isSet ? "overridden" : "default"}
        </span>
      </div>
      <div className="mb-2 text-sm font-medium">{ADVISOR_COPY.header}</div>
      <p className="mb-3 text-[11px] leading-snug text-[var(--muted)]">
        {ADVISOR_COPY.paragraph}
      </p>
      <ul
        role="radiogroup"
        aria-label={ADVISOR_COPY.header}
        className="space-y-1.5"
      >
        {options.map((opt) => {
          const isCurrent = opt.value === current && customValue === null;
          return (
            <li key={opt.value ?? "none"}>
              <button
                type="button"
                role="radio"
                aria-checked={isCurrent}
                data-testid="advisor-setting-option"
                data-advisor={opt.value ?? "none"}
                data-current={isCurrent ? "1" : "0"}
                onClick={() => pick(opt.value)}
                className={cn(
                  "flex w-full items-center gap-2 rounded border px-2 py-2 text-left transition",
                  isCurrent
                    ? "border-[var(--accent)]/50 bg-[var(--accent)]/10"
                    : "border-[var(--border)] bg-[var(--panel-2)] hover:bg-[var(--panel)]",
                )}
              >
                <span
                  className={cn(
                    "h-3 w-3 shrink-0 rounded-full border",
                    isCurrent
                      ? "border-[var(--accent)] bg-[var(--accent)]"
                      : "border-[var(--border)] bg-transparent",
                  )}
                />
                <span className="flex-1 truncate text-xs text-[var(--foreground)]">
                  {opt.label}
                </span>
                {opt.recommended && (
                  <span className="shrink-0 rounded border border-[var(--accent)]/40 bg-[var(--accent)]/10 px-1.5 py-px text-[9px] text-[var(--accent)]">
                    recommended
                  </span>
                )}
              </button>
            </li>
          );
        })}
        {customValue !== null && (
          <li>
            <div
              className="flex items-center gap-2 rounded border border-amber-500/30 bg-amber-500/5 px-2 py-2"
              title="A non-standard advisor model is persisted in settings.json. Pick one of the options above to overwrite it, or edit settings.json directly to keep it."
            >
              <span className="h-3 w-3 shrink-0 rounded-full border border-amber-500/40 bg-amber-500/20" />
              <span className="flex-1 truncate font-mono text-[11px] text-amber-200">
                {customValue}
              </span>
              <span className="shrink-0 rounded border border-amber-500/30 bg-amber-500/10 px-1.5 py-px text-[9px] text-amber-200">
                custom
              </span>
            </div>
          </li>
        )}
      </ul>
      {unavailable && (
        <p
          data-testid="advisor-setting-unavailable"
          className="mt-2 rounded border border-amber-500/30 bg-amber-500/5 px-2 py-1.5 text-[11px] leading-snug text-amber-200"
        >
          Saved advisor {unavailable} isn&apos;t available to this account — pick another, or keep No advisor.
        </p>
      )}
      <p className="mt-3 text-[11px] leading-snug text-[var(--muted)]">
        {ADVISOR_COPY.recommended}
      </p>
      <a
        href={ADVISOR_COPY.learnMoreUrl}
        target="_blank"
        rel="noopener noreferrer"
        className="mt-1.5 inline-flex items-center gap-1 text-[11px] text-[var(--accent)] hover:underline"
      >
        {ADVISOR_COPY.learnMoreLabel} →
      </a>
    </div>
  );
}
