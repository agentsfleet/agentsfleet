/** Server-sent event helpers for specs that stand in for the fleet's live stream. */
import type { Route } from "@playwright/test";
import { OUTPUT_KINDS } from "@/lib/streaming/fleet-stream-attempt";

export const SSE_CONTENT_TYPE = "text/event-stream";

/** Matches both direct (`/v1/.../turns/stream`) and proxy (`/live/v1/.../turns/stream`) stream paths. */
export function isFleetStreamPathname(pathname: string, streamPath: string): boolean {
  const direct = streamPath.replace(/^\/live/, "");
  return pathname === direct || pathname === `/live${direct}`;
}

/** Echoes CORS headers when intercepting a cross-origin direct browser stream in Playwright. */
export function streamCorsHeaders(route: Route): Record<string, string> {
  const origin = route.request().headers()["origin"];
  return origin
    ? {
        "access-control-allow-origin": origin,
        "access-control-allow-methods": "GET, OPTIONS",
        "access-control-allow-headers": "authorization, accept, traceparent, tracestate",
        vary: "origin",
      }
    : {};
}

// The daemon stamps every output frame with its run's fence, as a decimal
// string (afd_fleet `run/activity/published.rs`), and the page drops an output
// frame without one. A stand-in frame is the first attempt's unless it names
// another fence itself.
const FIRST_ATTEMPT_FENCE = "1";

export function sseFrame(kind: string, payload: Record<string, unknown>): string {
  const fenced = OUTPUT_KINDS.has(kind) && !("fencing_token" in payload)
    ? { ...payload, fencing_token: FIRST_ATTEMPT_FENCE }
    : payload;
  return `event: ${kind}\ndata: ${JSON.stringify({ kind, ...fenced })}\n\n`;
}
