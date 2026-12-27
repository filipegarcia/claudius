"use client";

/**
 * Mounts cross-cut Electron event subscriptions (menu actions, dock
 * file drops) from the root layout. Renders nothing — exists only as
 * a client-component host for `useElectronGlobalActions()`.
 *
 * Phase 8 follow-up of docs/electron-conversion/PLAN.md.
 */
import { useElectronGlobalActions } from "@/lib/client/useElectronGlobalActions";
import { useElectronMenuSync } from "@/lib/client/useElectronMenuSync";
import { useSidebarShortcut } from "@/lib/client/useSidebarHidden";

export function ElectronGlobalActions() {
  useElectronGlobalActions();
  // Keep the native menu's accelerators in sync with the user's
  // shortcut overrides (Phase 3 follow-up).
  useElectronMenuSync();
  // Toggle Sidebar (⌘B): View → Toggle Sidebar in Electron, the
  // registry's chord in the browser.
  useSidebarShortcut();
  return null;
}
