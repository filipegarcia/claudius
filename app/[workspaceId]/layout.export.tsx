import type { ReactNode } from "react";
import { RemountOnSegment } from "@/components/nav/RemountOnSegment";
import { WorkspaceIdGuard } from "@/components/nav/WorkspaceRedirects";

/**
 * The `[workspaceId]` layout of the static export (`bun run build:export`,
 * rust/TODO.md N04). Only that build sees this file (`pageExtensions:
 * ["export.tsx", "tsx"]`, next.config.ts), and it sees it instead of
 * `layout.ts`, whose guard it renders the same way.
 *
 * An export prerenders a dynamic segment once per param that
 * `generateStaticParams` lists. Here that's one placeholder, `__ws__`: the
 * workspace pages land in `out/__ws__.html` and `out/__ws__/…`, and the Rust
 * server answers every `/wks_<12 hex>/…` with them (`claudius_server::
 * static_ui`, its `WS`). The pages read the real id from the pathname, never
 * from the params (lib/shared/route-params.ts). `dynamicParams = false`: the
 * export holds no other value.
 *
 * `RemountOnSegment` keys the subtree by the URL's id, which Next does on
 * its own when the param itself changes.
 */
export function generateStaticParams() {
  return [{ workspaceId: "__ws__" }];
}

export const dynamicParams = false;

export default function WorkspaceExportLayout({ children }: { children: ReactNode }) {
  return (
    <RemountOnSegment index={0}>
      <WorkspaceIdGuard>{children}</WorkspaceIdGuard>
    </RemountOnSegment>
  );
}
