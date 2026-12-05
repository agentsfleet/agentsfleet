import type { ComponentProps, KeyboardEvent } from "react";
import { cn } from "@agentsfleet/design-system";

type Props = Pick<ComponentProps<"span">, "children" | "className" | "title" | "role" | "id" | "aria-hidden">;

/** The outer span stays in its row; only the text inside it can move. */
export function OverflowLabel({children, className, ...props}: Props) {
  return <span {...props} className={cn("overflow-label", className)}><span>{children}</span></span>;
}

/** Arrow keys pan labels on touch and when the reader has requested reduced motion. */
export function panOverflowLabel(event: KeyboardEvent<HTMLElement>) {
  if (event.key !== "ArrowLeft" && event.key !== "ArrowRight") return;
  if (event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const label = event.currentTarget.querySelector<HTMLElement>(".overflow-label");
  if (!label || label.scrollWidth <= label.clientWidth || getComputedStyle(label).overflowX !== "auto") return;
  label.scrollLeft += (event.key === "ArrowLeft" ? -1 : 1) * label.clientWidth;
  event.preventDefault();
}
