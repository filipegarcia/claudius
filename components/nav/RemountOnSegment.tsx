"use client";

import { Fragment, type ReactNode } from "react";
import { usePathname } from "next/navigation";
import { pathSegment } from "@/lib/shared/route-params";

/**
 * Remounts `children` when segment `index` of the URL changes. Only the
 * static export's layouts (the `layout.export.tsx` files under `app/`,
 * rust/TODO.md N04) use it.
 *
 * Next remounts a dynamic segment's subtree when its param changes: the
 * router keys each segment by its value (`/<ws>/sessions/a` →
 * `/<ws>/sessions/b` mounts a fresh page). The export prerenders each
 * dynamic segment once, with a placeholder (`__sid__`), and the Rust server
 * answers every real id with that placeholder's files, so both URLs carry the
 * same router tree and the page would keep its state (an open rename box, the
 * previous session's transcript until the new one loads). Keying the subtree
 * by the URL's own value brings back the remount. The pages already read the
 * id from the pathname (lib/shared/route-params.ts).
 */
export function RemountOnSegment({ index, children }: { index: number; children: ReactNode }) {
  const key = pathSegment(usePathname(), index) ?? "";
  return <Fragment key={key}>{children}</Fragment>;
}
