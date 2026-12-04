/**
 * Type contract for the `window.claudius` bridge exposed by
 * `electron/preload.ts`.
 *
 * Phase 2 of docs/electron-conversion/PLAN.md.
 *
 * Single source of truth shared between:
 *  - `electron/preload.ts` (implementation; runs in the preload sandbox)
 *  - `lib/client/useElectron.ts` (React-side feature detection + helpers)
 *  - any component that wants to call a native affordance and fall back
 *    when `window.claudius` is `undefined` (i.e. the browser build).
 *
 * **Invariant:** the contract MUST stay strictly additive. Removing a
 * method or narrowing a signature breaks shipped Electron builds whose
 * bundled renderer is older than the main process they're loaded into
 * (rare today; not impossible once auto-update lands in Phase 7).
 */

/** Shape of the OS-notification payload sent from the renderer. */
export type ClaudiusNotificationOpts = {
  title: string;
  body: string;
  /**
   * When set, clicking the notification focuses the window and tells
   * the renderer to `switchSession(sessionId)`. Plumbed through in
   * Phase 6.
   */
  sessionId?: string;
  /** Override silent / default beep behavior. */
  silent?: boolean;
};

/** Status events surfaced by `electron-updater` to the renderer. */
export type ClaudiusUpdaterStatus =
  /**
   * Nothing known yet — emitted before the first check completes and by builds
   * with no feed to check. Deliberately NOT a claim of being up to date; the
   * UI must not say "you're on the latest version" for this. Added meaning in
   * bridgeVersion 10.
   */
  | { kind: "idle" }
  | { kind: "checking" }
  /**
   * A check completed and this build is the newest published one. The only
   * state that justifies "you're on the latest version". Added in
   * bridgeVersion 10.
   */
  | { kind: "up-to-date"; version: string }
  /**
   * The update check couldn't reach GitHub (wifi change, VPN, DNS, captive
   * portal) or GitHub answered 5xx/429. Transient and retryable — not a
   * release-pipeline failure.
   * Added in bridgeVersion 10.
   */
  | { kind: "offline"; message: string }
  | { kind: "available"; version: string; size?: number }
  | { kind: "downloading"; percent: number }
  /**
   * The zip is on disk and we are unpacking + staging the new `.app`
   * (ditto extract, quarantine strip). Distinct from `downloading` so the
   * update modal can render "Install" as its own step — unpacking a ~370 MB
   * bundle takes long enough that a stalled 100% progress bar reads as a
   * hang. Added in bridgeVersion 9.
   */
  | { kind: "installing"; version: string }
  | { kind: "downloaded"; version: string }
  | { kind: "error"; message: string }
  /**
   * macOS-specific terminal state: the bundle swap was denied by the
   * system's App Management policy (System Settings → Privacy & Security
   * → App Management). We classify these out of the generic `error` bucket
   * so the renderer can show a one-click "Open Settings" remediation
   * instead of a cryptic `EPERM`/`EACCES` blob. `message` is the raw
   * underlying error for diagnostics. Added in bridgeVersion 7.
   */
  | { kind: "blocked-app-management"; message: string }
  /**
   * The newest GitHub release exists but is missing its update manifest
   * (`latest-mac.yml` / `latest-linux.yml`). A release-pipeline failure, not
   * "up to date" — the renderer shows a muted, dismissable notice instead of
   * the green "You're on the latest version". `message` is the raw
   * electron-updater error for diagnostics.
   */
  | { kind: "feed-unavailable"; message: string }
  /**
   * macOS-only: an update is published but this build cannot install it in
   * place. Our certless release pipeline ad-hoc signs the macOS bundle, and
   * Squirrel.Mac refuses to swap an update that doesn't satisfy the installed
   * app's designated code requirement (ad-hoc builds never do). Rather than
   * download an update that fails post-quit with "code failed to satisfy
   * specified code requirement(s)", the main process surfaces this state so the
   * renderer can prompt a manual download. `url` is the GitHub Releases page
   * carrying the DMG.
   */
  | { kind: "manual-download"; version: string; url: string };

/** File-dialog filter, matching Electron's `FileFilter`. */
export type ClaudiusFileFilter = {
  name: string;
  extensions: string[];
};

/**
 * One protected-folder outcome from the first-run permission-priming scan
 * (`permission.runScan`). `ok` is true when the folder was read without
 * error (access already granted, or just granted via the OS prompt);
 * `error` carries the raw message when the read failed (e.g. the user
 * denied the TCC prompt). Added in bridgeVersion 8.
 */
export type FilePermissionScanResult = {
  /** Display label: "Desktop", "Documents", "Downloads", "Movies", "Music", "Pictures". */
  category: string;
  /** Absolute path that was touched. */
  path: string;
  ok: boolean;
  error?: string;
};

/**
 * The bridge object that the preload mounts on `window`. Every
 * subsystem is namespaced so it's clear at the call site which phase
 * owns the path (and what to mock in unit tests).
 */
export type ClaudiusBridge = {
  /** Always `true` when present — useful as a feature-detection guard. */
  readonly isElectron: true;
  /** OS the renderer is running on. */
  readonly platform: NodeJS.Platform;
  /**
   * Coarse version identifier. Bumped whenever a new method is added
   * so the renderer can branch on capability tiers across older
   * packaged builds.
   *
   * Versions:
   *  - 1: initial menu + window bridge (Phase 2)
   *  - 2: notifications + badge + dialog + deepLinks + updater (Phases 6–8)
   *  - 3: menu.setAccelerators + menu.setRecording
   *  - 4: chat.onNewWithText + chat.onAppendToComposer (right-click extras)
   *  - 5: linkTarget.set (route external links to default browser or
   *       sandboxed in-app viewer)
   *  - 6: files.getPath (recover absolute OS path for a dropped File via
   *       webUtils.getPathForFile, so non-image chat drops can resolve to
   *       cwd-relative or absolute paths instead of basename-only)
   *  - 7: updater.openAppManagementSettings (deep-link to macOS
   *       Privacy & Security → App Management when an auto-update is
   *       denied by the OS) + `blocked-app-management` status variant
   *  - 8: permission.{status,runScan,markSeen} — first-run macOS TCC
   *       file-permission priming (front-load the Files & Folders prompts)
   */
  readonly bridgeVersion: number;

  /**
   * Subscribe to menu-driven actions. The OS menu (phase 3) and the
   * shortcut registry both dispatch into this single stream so the
   * renderer has one code path to handle them.
   *
   * @returns an unsubscribe function — call when the component
   *   unmounts.
   */
  menu: {
    on(action: string, cb: () => void): () => void;
    /**
     * Push the renderer's resolved shortcut bindings (as Electron
     * accelerator strings, keyed by action id) to the main process so
     * it can rebuild the native menu with the user's customized chords.
     * Lets a remap in /settings take effect on the OS-menu-owned
     * accelerators (tab navigation, command palette, …) that the
     * renderer's `keydown` listener can't reach while a text field is
     * focused. Added in bridgeVersion 3.
     */
    setAccelerators(accelerators: Record<string, string>): void;
    /**
     * Toggle "recording" mode for the /settings shortcut recorder. While
     * enabled, the native menu is rebuilt display-only (its accelerators
     * stop intercepting) and the reserved-chord swallow is suspended, so a
     * chord the menu owns (⌘T, ⌘W, …) reaches the recorder instead of
     * firing the menu item it's bound to. Always pair `true` with a later
     * `false`. Added in bridgeVersion 3.
     */
    setRecording(enabled: boolean): void;
  };

  /** Native window controls (phase 4). */
  window: {
    minimize(): void;
    maximize(): void;
    close(): void;
    toggleFullscreen(): void;
    toggleDevTools(): void;
  };

  /** Dock / taskbar unread badge (phase 6). */
  badge: {
    set(count: number): void;
  };

  /** OS notifications (phase 6). */
  notifications: {
    show(opts: ClaudiusNotificationOpts): void;
    /**
     * Subscribe to notification clicks. The callback receives the
     * `sessionId` originally attached to the notification so the
     * renderer can `switchSession(sessionId)`.
     */
    onClick(cb: (sessionId: string | undefined) => void): () => void;
  };

  /** Native file/folder dialogs (phase 8). */
  dialog: {
    openWorkspace(): Promise<string | null>;
    openFile(opts?: { filters?: ClaudiusFileFilter[] }): Promise<string | null>;
  };

  /**
   * Custom-protocol deep links (`claudius://...`). Fired both at cold
   * start (queued until renderer subscribes) and warm focus events
   * (phase 8).
   */
  deepLinks: {
    onOpen(cb: (url: string) => void): () => void;
  };

  /**
   * First-run macOS file-permission priming. The desktop app embeds Claude
   * Code, which reads files across the user's folders; macOS gates each
   * protected folder (Desktop/Documents/Downloads/Pictures/Music/Movies)
   * behind a TCC consent prompt that otherwise fires at unpredictable
   * times. These methods let the renderer show an explanatory modal once
   * and front-load all the prompts on the user's say-so. Added in
   * bridgeVersion 8. No-op-ish off macOS (`runScan` returns `[]`).
   */
  permission: {
    /** Has the priming step already run on this install? Also reports the
     * OS so the renderer can skip the flow entirely off macOS. */
    status(): Promise<{ completed: boolean; platform: NodeJS.Platform }>;
    /** Touch each protected folder once (triggering the OS prompts), then
     * persist the "done" marker. Resolves with the per-folder outcome. */
    runScan(): Promise<FilePermissionScanResult[]>;
    /** Mark priming complete WITHOUT scanning ("Don't show again"). */
    markSeen(): Promise<boolean>;
  };

  /** Auto-update lifecycle (phase 7). */
  updater: {
    check(): void;
    /**
     * Begin downloading the update the last `available` status announced.
     * Downloads no longer start on their own: the renderer asks first, so a
     * few-hundred-MB fetch is never kicked off behind the user's back.
     * Added in bridgeVersion 9.
     */
    download(): void;
    apply(): void;
    onStatus(cb: (status: ClaudiusUpdaterStatus) => void): () => void;
    /**
     * Open the macOS System Settings → Privacy & Security → App
     * Management pane so the user can flip Claudius to "allowed" and
     * unblock the next update. No-op on non-darwin platforms. Added in
     * bridgeVersion 7.
     */
    openAppManagementSettings(): void;
  };

  /**
   * OS-level "open folder/file as workspace" events — Phase 8.
   *
   * Fires when:
   *  - the user drops a folder on the dock icon (mac `open-file`)
   *  - the user double-clicks a folder while Claudius is the default
   *    handler (win/linux `open-file` via shell file association)
   *
   * The payload is the absolute path the OS handed us.
   */
  workspaces: {
    onOpenFolder(cb: (path: string) => void): () => void;
  };

  /**
   * Chat-pane affordances driven by the main process — currently the
   * right-click selection actions wired up in
   * `electron/ipc/context-menu.ts`. Renderer code prefills composers; no
   * push channel here auto-sends a message.
   *
   *  - `onNewWithText(text)` — "Start New Chat With Selection" / Quick
   *    Actions (Explain, Summarize). Creates a fresh session and prefills
   *    its composer. Added in bridgeVersion 4.
   *  - `onAppendToComposer(text)` — "Append Selection to Current Chat".
   *    Appends to the active session's composer instead of branching off.
   *    Added in bridgeVersion 4.
   */
  chat: {
    onNewWithText(cb: (text: string) => void): () => void;
    onAppendToComposer(cb: (text: string) => void): () => void;
  };

  /**
   * Outbound-link routing preference. Pushed by the renderer whenever the
   * user changes `Settings → Link target`; the main process caches it and
   * consults the cache inside `setWindowOpenHandler`. Added in
   * bridgeVersion 5.
   */
  linkTarget: {
    set(target: "external" | "in-app"): void;
  };

  /**
   * File-system helpers that need privileged Electron APIs the renderer
   * can't reach directly under contextIsolation. Added in bridgeVersion 6.
   */
  files: {
    /**
     * Recover the absolute filesystem path for a `File` produced by a
     * drag-and-drop, paste, or `<input type="file">` picker. Backed by
     * `webUtils.getPathForFile` (Electron's modern replacement for the
     * deprecated `file.path` getter on `File`).
     *
     * Returns `null` when no OS path is available — e.g. a `File`
     * synthesised from a `Blob`. Callers should fall back to `file.name`
     * (basename) in that case.
     */
    getPath(file: File): string | null;
  };
};

declare global {
  interface Window {
    /**
     * Present iff the renderer is running inside Electron's preload-
     * isolated context. In a regular browser tab this is `undefined`.
     */
    claudius?: ClaudiusBridge;
  }
}

// File is a .d.ts ambient module — keep an explicit `export {}` so
// TypeScript treats the file as a module rather than a script, which
// is the only way to mix `declare global` with named type exports.
export {};
