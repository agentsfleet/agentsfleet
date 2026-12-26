"use client";

import { useEffect, useRef, useState, type FocusEvent } from "react";

/** Long enough to read a sentence, an error included. */
// limit: AP06
export const NOTICE_MS = 8_000;

/**
 * Takes a notice away once it has been readable for `NOTICE_MS`. The clock
 * stops while the pointer or the focus is on it, and `id` starts it afresh for
 * the next notice. The returned handlers go on the notice's own element.
 */
export function useNoticeTimer({id, visible, dismiss}: {id: number; visible: boolean; dismiss: () => void}) {
  const [hovered, setHovered] = useState(false);
  const [focused, setFocused] = useState(false);
  const remaining = useRef(NOTICE_MS);
  useEffect(() => {remaining.current = NOTICE_MS;}, [id]);
  useEffect(() => {
    if (!visible || hovered || focused) return;
    const started = Date.now();
    const timer = setTimeout(dismiss, remaining.current);
    return () => {clearTimeout(timer); remaining.current = Math.max(0, remaining.current - (Date.now() - started));};
  }, [id, visible, hovered, focused, dismiss]);
  return {
    onMouseEnter: () => setHovered(true),
    onMouseLeave: () => setHovered(false),
    onFocusCapture: () => setFocused(true),
    onBlurCapture: (event: FocusEvent<HTMLElement>) => {if (!event.currentTarget.contains(event.relatedTarget)) setFocused(false);},
  };
}
