import type { ReactNode } from "react";
import { RemountOnSegment } from "@/components/nav/RemountOnSegment";

/**
 * The static export's layout for `/customize/<id>` and its `/chat`
 * (`bun run build:export`, rust/TODO.md N04). Only that build sees this file
 * (`pageExtensions: ["export.tsx", "tsx"]`, next.config.ts); a normal build
 * has no layout here.
 *
 * One placeholder customization id, `__cust__`: the pages land in
 * `out/customize/__cust__.html` and `out/customize/__cust__/chat.html`, which
 * the Rust server answers for every `/customize/<id>…` that isn't a static
 * sibling such as `/customize/settings` (`claudius_server::static_ui`, its
 * `CUST`). The pages read the real id from the pathname
 * (lib/shared/route-params.ts). `dynamicParams = false`: the export holds no
 * other value.
 *
 * `RemountOnSegment` keys the subtree by the URL's id, which Next does on
 * its own when the param itself changes.
 */
export function generateStaticParams() {
  return [{ id: "__cust__" }];
}

export const dynamicParams = false;

export default function CustomizationExportLayout({ children }: { children: ReactNode }) {
  return <RemountOnSegment index={1}>{children}</RemountOnSegment>;
}
