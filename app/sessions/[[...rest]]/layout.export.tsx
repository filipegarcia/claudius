import type { ReactNode } from "react";

/**
 * The static export's layout for the bare `/sessions/…` stub
 * (`bun run build:export`, rust/TODO.md N04). Only that build sees this file
 * (`pageExtensions: ["export.tsx", "tsx"]`, next.config.ts); a normal build
 * has no layout here.
 *
 * An export fails on a dynamic page without `generateStaticParams`, so the
 * catch-all is exported once, for its empty match: `out/sessions.html`. Behind
 * the Rust server it never renders as a page: rule R2
 * (`claudius_server::pages`) redirects every GET and HEAD under `/sessions`
 * before a file is looked up. The page reads the path from the URL anyway
 * (`BareRouteRedirect`). `dynamicParams = false`: the export holds no other
 * value.
 */
export function generateStaticParams() {
  return [{ rest: [] }];
}

export const dynamicParams = false;

export default function BareStubExportLayout({ children }: { children: ReactNode }) {
  return children;
}
