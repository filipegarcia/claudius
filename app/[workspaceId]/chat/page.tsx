"use client";

import { useParams } from "next/navigation";
import ChatSurface from "@/components/chat/ChatSurface";

/**
 * Detached chat window — one chat, no tab strip or side rail
 * (`/<wks_id>/chat?session=<id>`). Opened by double-clicking a session tab, or
 * its right-click "Open in new window", which moves the session out of the
 * main window's strip. The `[workspaceId]` layout validates the id.
 *
 * Shares {@link ChatSurface} with the main chat (`variant="window"`): it keeps
 * `?session=` in sync like the main chat does, but never writes the persisted
 * open-tab list, which belongs to the main window.
 */
export default function WorkspaceChatWindowPage() {
  const params = useParams<{ workspaceId: string }>();
  const workspaceId = params?.workspaceId ?? "";
  return <ChatSurface kind="workspace" id={workspaceId} cwd={null} variant="window" />;
}
