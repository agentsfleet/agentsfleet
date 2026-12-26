"use client";

import { useEffect, useState } from "react";

/** How long a request runs before the page offers a way out of it. It ends nothing. */
// not a limit: it only times when a way out is offered
export const SLOW_REQUEST_MS = 5_000;

/** True once `active` has lasted a moment, so a quick request never shows a control. */
export function useSlowRequest(active: boolean): boolean {
  const [slow, setSlow] = useState(false);
  useEffect(() => {
    if (!active) return;
    const timer = setTimeout(() => setSlow(true), SLOW_REQUEST_MS);
    return () => { clearTimeout(timer); setSlow(false); };
  }, [active]);
  return active && slow;
}
