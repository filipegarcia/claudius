import type { Metadata } from "next";
import { Geist, Geist_Mono } from "next/font/google";
import Script from "next/script";
import { Suspense } from "react";
import "katex/dist/katex.min.css";
import "./globals.css";
import { CommandPalette } from "@/components/overlays/CommandPalette";
import { PaneLabelsHost } from "@/components/overlays/PaneLabelsHost";
import { CustomizationBanner } from "@/components/customize/CustomizationBanner";
import { DeepLinksHandler } from "@/components/chrome/DeepLinksHandler";
import { ElectronGlobalActions } from "@/components/chrome/ElectronGlobalActions";
import { FilePermissionsGate } from "@/components/chrome/FilePermissionsGate";
import { QuitWarningToast } from "@/components/chrome/QuitWarningToast";
import { TitleBar } from "@/components/chrome/TitleBar";
import { WebDesktopBanner } from "@/components/chrome/WebDesktopBanner";
import { UpdaterBanner } from "@/components/updater/UpdaterBanner";
import { WhatsNewWindow } from "@/components/updater/WhatsNewWindow";
import { NotificationsProvider } from "@/components/notifications/NotificationsProvider";
import { CommunityNotificationsProvider } from "@/components/community/CommunityNotificationsProvider";

const geistSans = Geist({
  variable: "--font-geist-sans",
  subsets: ["latin"],
});

const geistMono = Geist_Mono({
  variable: "--font-geist-mono",
  subsets: ["latin"],
});

export const metadata: Metadata = {
  title: "Claudius",
  description: "Claude Code in the browser",
};

// Inline bootstrap that reads the saved theme out of localStorage and applies
// it to the documentElement *before* React hydrates. Avoids a flash of the
// default theme on reload. The allowlist here MUST stay in sync with the
// `ThemeId` union in `lib/client/theme.ts`.
//
// The same script also restores the chat-size overrides written by
// `useChatSize` (lib/client/chat-size.ts). Both values are clamped to the
// slider bounds in-line so a corrupt entry can't poison the CSS vars; the
// clamp bounds MUST stay in sync with `CHAT_SIZE_BOUNDS` in that file.
// Unset values intentionally do NOT set a CSS variable — the stylesheet's
// fluid `clamp()` rule in `globals.css` wins, which is the "auto" state.
const themeBootstrap = `(() => {
  try {
    var t = localStorage.getItem('claudius.theme');
    var allowed = { dark:1, light:1, midnight:1, paper:1, tui:1, 'tui-light':1, synthwave:1 };
    document.documentElement.dataset.theme = (t && allowed[t]) ? t : 'dark';
  } catch (_) {
    document.documentElement.dataset.theme = 'dark';
  }
  // Chat-size overrides (sliders in /settings → Chat size).
  try {
    var clamp = function(n, lo, hi) { return Math.max(lo, Math.min(hi, n)); };
    var cRaw = localStorage.getItem('claudius.chatColRem');
    var c = parseFloat(cRaw);
    if (cRaw === 'full') {
      document.documentElement.style.setProperty('--chat-col', '100%');
    } else if (isFinite(c)) {
      document.documentElement.style.setProperty('--chat-col', clamp(c, 36, 400) + 'rem');
    }
    var f = parseFloat(localStorage.getItem('claudius.chatTextPx'));
    if (isFinite(f)) {
      document.documentElement.style.setProperty('--chat-text', clamp(f, 13, 48) + 'px');
    }
  } catch (_) {}
  // Toggle Sidebar (⌘B): a hidden left nav rail stays out of the first
  // paint (globals.css reads the attribute); SideNav leaves it out once
  // hydrated. Key and attribute: lib/client/useSidebarHidden.ts.
  try {
    if (localStorage.getItem('claudius.sidebar.hidden') === '1') {
      document.documentElement.setAttribute('data-sidebar-hidden', '1');
    }
  } catch (_) {}
  // Electron detection — used by globals.css to add a 32px top padding to
  // the body so the workspace rail and chat shell never sit under the
  // OS-drawn traffic lights / our custom title bar. UA-sniffing the
  // "Electron" tag is the reliable signal — preload may or may not have
  // run by the time this script executes, so we can't depend on
  // window.claudius being present yet.
  try {
    if (navigator.userAgent.indexOf('Electron') !== -1) {
      document.documentElement.dataset.electron = '1';
    }
  } catch (_) {}
})();`;

export default function RootLayout({ children }: Readonly<{ children: React.ReactNode }>) {
  return (
    <html
      lang="en"
      className={`${geistSans.variable} ${geistMono.variable} h-full antialiased`}
      suppressHydrationWarning
    >
      <body className="h-full">
        {/* `beforeInteractive` ensures this runs before hydration so the saved
         * theme is applied without a flash. Per Next 16 docs this is the
         * supported way to inject inline scripts; raw `<script>` inside a
         * React-rendered tree triggers a hydration warning in React 19. */}
        <Script
          id="claudius-theme-bootstrap"
          strategy="beforeInteractive"
          dangerouslySetInnerHTML={{ __html: themeBootstrap }}
        />
        {/* Notifications provider wraps the whole app so the workspace
            switcher (and per-tile badges) can read the unread counts before
            the chat surface mounts. Suspense boundary is required because
            the provider reads useSearchParams() — Next 16 will error a
            static-rendered child if any descendant unconditionally reads
            search params without a Suspense ancestor. */}
        <Suspense fallback={null}>
          <NotificationsProvider>
            <CommunityNotificationsProvider>
              <div className="flex h-full flex-col">
                {/* Electron-only frameless-window title bar. Returns
                  * null in the browser build so the existing web
                  * chrome (the user's OS browser frame) stays the
                  * default. Phase 4 of
                  * docs/electron-conversion/PLAN.md. */}
                <TitleBar />
                <UpdaterBanner />
                {/* Post-update "What's new" — a floating window (fixed
                  * position, renders nothing until opened). */}
                <WhatsNewWindow />
                {/* Web-only: advertises the Electron desktop app as
                  * a long-running alternative to the browser tab.
                  * Dismissible; no-op in the Electron build. */}
                <WebDesktopBanner />
                <CustomizationBanner />
                <div className="min-h-0 flex-1">{children}</div>
              </div>
              {/* Electron-only: HUD that appears when the user presses
                * ⌘Q once, telling them to press again to confirm. The
                * matching menu-item intercept lives in
                * `electron/menu.ts` (`handleQuitChord`). No-op in the
                * browser build. */}
              <QuitWarningToast />
              {/* Cross-cut Cmd+K palette — Phase 5 of
                * docs/electron-conversion/PLAN.md. Renders nothing
                * until the chord opens it; safe to mount globally.
                * (Iter-18 bisect confirmed this is NOT the cause of
                * the CI playwright e2e hang — see PLAN.md known-issue
                * section.) */}
              <CommandPalette />
              {/* Routes claudius:// deep links into the next/navigation
                * router. No-op in the browser build. Phase 8 of
                * docs/electron-conversion/PLAN.md. */}
              <DeepLinksHandler />
              {/* Subscribes to OS menu actions (app.openWorkspace) and
                * dock-folder-drop events. No-op in the browser build.
                * Phase 8 follow-up. */}
              <ElectronGlobalActions />
              {/* First-launch macOS file-permission priming modal. Shows
                * once per install; no-op in the browser build and off
                * macOS. */}
              <FilePermissionsGate />
              <PaneLabelsHost />
            </CommunityNotificationsProvider>
          </NotificationsProvider>
        </Suspense>
      </body>
    </html>
  );
}
