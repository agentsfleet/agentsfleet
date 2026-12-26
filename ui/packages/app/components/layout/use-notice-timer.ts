"use client";

import { useEffect, useRef, useState, type FocusEvent } from "react";

/** Long enough to read a non-error confirmation notice. */
// limit: AP06
export const NOTICE_MS = 8_000;

/**
 * Takes an informational or success notice away once it has been readable for
 * `NOTICE_MS`. Destructive error notices pass `persist: true` and stay visible
 * until dismissed. The clock stops while the pointer or the focus is on it,
 * and `id` starts it afresh for the next notice.
 */
export function useNoticeTimer({
  id,
  visible,
  dismiss,
  persist = false,
}: {
  id: number;
  visible: boolean;
  dismiss: () => void;
  persist?: boolean;
}) {
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const remaining = useRef(NOTICE_MS);
  useEffect(() => {remaining.current = NOTICE_MS;}, [id]);
  useEffect(() => {
    if (!visible) {setHovered(false); setFocused(false); return;}
    if (persist || hovered || focused) return;
    const started = Date.now();
    const timer = setTimeout(dismiss, remaining.current);
    return () => {clearTimeout(timer); remaining.current = Math.max(0, remaining.current - (Date.now() - started));};
  }, [id, visible, persist, hovered, focused, dismiss]);
  return {
    onMouseEnter: () => setHovered(true),
    onMouseLeave: () => setHovered(false),
    onFocusCapture: () => setFocused(true),
    onBlurCapture: (event: FocusEvent<HTMLElement>) => {if (!event.currentTarget.contains(event.relatedTarget)) setFocused(false);},
  };
}
