"use client";

import { useCallback, useLayoutEffect, useRef } from "react";

/**
 * A callback whose identity never changes but which always calls the latest
 * `fn`, so an inline handler from a parent doesn't defeat `memo()` on the rows
 * it is handed to. Undefined stays undefined (rows hide the control). Only for
 * event handlers: calling it while rendering would see the previous commit's.
 */
export function useStableCallback<A extends unknown[], R>(
  fn: ((...args: A) => R) | undefined,
): ((...args: A) => R) | undefined {
  const latest = useRef(fn);
  useLayoutEffect(() => {
    latest.current = fn;
  });
  const stable = useCallback((...args: A) => latest.current!(...args), []);
  return fn ? stable : undefined;
}
