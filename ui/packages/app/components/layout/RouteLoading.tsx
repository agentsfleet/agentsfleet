import type { ReactNode } from "react";
import { Spinner } from "@agentsfleet/design-system";

export function RouteLoading({ fullScreen = false, label, children }: { fullScreen?: boolean; label?: string; children?: ReactNode }) {
  return (
    <div
      className={`flex w-full flex-1 flex-col items-center justify-center gap-lg p-xl ${fullScreen ? "min-h-dvh" : "min-h-full"}`}
    >
      <Spinner variant={fullScreen ? "full-screen" : "page"} label={label} srLabel="Loading…" aria-label={label ?? "Loading page"} />
      {children}
    </div>
  );
}
