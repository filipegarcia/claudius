import { redirect } from "next/navigation";
import { getCustomization, customizationSrcDir } from "@/lib/server/customizations-store";
import ChatSurface from "@/components/chat/ChatSurface";

/**
 * Detached chat window for a customization chat
 * (`/customize/<cust_id>/chat/window?session=<id>`) — the customization
 * counterpart of `app/[workspaceId]/chat/page.tsx`. Validates the id
 * server-side like the main customization chat route does.
 */
export default async function CustomizationChatWindowPage({
  params,
}: {
  params: Promise<{ id: string }>;
}) {
  const { id } = await params;
  const cust = await getCustomization(id);
  if (!cust) redirect("/customize");
  return (
    <ChatSurface kind="customization" id={id} cwd={customizationSrcDir(id)} variant="window" />
  );
}
