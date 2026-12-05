import type { ReactNode } from "react";
import { RemountOnSegment } from "@/components/nav/RemountOnSegment";

/**
 * The static export's layout for `/<workspaceId>/sessions/<id>`
 * (`bun run build:export`, rust/TODO.md N04). Only that build sees this file
 * (`pageExtensions: ["export.tsx", "tsx"]`, next.config.ts); a normal build
 * has no layout here.
 *
 * One placeholder session id, `__sid__`: the page lands in
 * `out/__ws__/sessions/__sid__.html`, which the Rust server answers for every
 * `/wks_<12 hex>/sessions/<id>` (`claudius_server::static_ui`, its `SID`).
 * The page reads the real id from the pathname (lib/shared/route-params.ts).
 * `dynamicParams = false`: the export holds no other value.
 *
 * `RemountOnSegment` keys the page by the URL's session id, which Next does
 * on its own when the param itself changes (a fork opens the new session's
 * page fresh).
 */
export function generateStaticParams() {
  return [{ id: "__sid__" }];
}

export const dynamicParams = false;

export default function SessionExportLayout({ children }: { children: ReactNode }) {
  return <RemountOnSegment index={2}>{children}</RemountOnSegment>;
}
