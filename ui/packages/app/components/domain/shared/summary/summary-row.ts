import type { KeyboardEvent } from "react";

export const SUMMARY_ROW = "flex min-w-0 items-center gap-md";
export const SUMMARY_ICON = "size-4 shrink-0 text-muted-foreground";

/** Arrow keys pan labels on touch and when the reader has requested reduced motion. */
export function panSummaryLabel(event: KeyboardEvent<HTMLElement>) {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const label = event.currentTarget.querySelector<HTMLElement>(".summary-action-label");
  if (!label || label.scrollWidth <= label.clientWidth || getComputedStyle(label).overflowX !== "auto") return;
  label.scrollLeft += (event.key === "ArrowLeft" ? -1 : 1) * label.clientWidth;
  event.preventDefault();
}
