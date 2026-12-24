import type { ComponentProps } from "react";
import { cn } from "../utils";

type Props = ComponentProps<"p"> & { tone?: "neutral" | "success" | "error" };

/** Keep the text accessible. The dot only reinforces the status. */
export function ServiceStatus({tone = "neutral", children, className, ...props}: Props) {
  return <p aria-live="polite" className={cn("flex min-w-0 items-baseline gap-sm text-label wrap-anywhere",
    tone === "error" ? "text-destructive" : "text-muted-foreground", className)} {...props}>
    <span aria-hidden="true" className={cn("size-1.5 shrink-0 rounded-full", tone === "success" ? "bg-success" : "bg-current")} />
    {children}
  </p>;
}
