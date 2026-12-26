import { initAnalytics, trackAppEvent } from "./lib/analytics/posthog";
import {
  isSensitiveAuthUrl,
  onAuthenticationRoute,
  stripUrlQueryAndHash,
} from "./lib/analytics/auth-privacy";

const BROWSER_RUNTIME = "browser_runtime" as const;
const UI_RUNTIME_ERROR = "ui_runtime_error" as const;

const STANDARD_ERROR_NAMES: ReadonlySet<string> = new Set([
  "Error",
  "TypeError",
  "RangeError",
  "SyntaxError",
  "ReferenceError",
  "URIError",
  "EvalError",
  "AggregateError",
  "DOMException",
  "AbortError",
  "SecurityError",
  "QuotaExceededError",
  "NetworkError",
  "TimeoutError",
  "ChunkLoadError",
]);

try {
  if (!onAuthenticationRoute()) void initAnalytics(() => undefined);

  window.addEventListener("error", (event) => {
    try {
      if (onAuthenticationRoute()) return;
      trackAppEvent(UI_RUNTIME_ERROR, {
        source: "window_error",
        surface: BROWSER_RUNTIME,
        error_code: classifyErrorCode(event.error),
      });
    } catch {
      // Runtime listener errors must never trigger recursive uncaught exceptions.
    }
  });

  window.addEventListener("unhandledrejection", (event) => {
    try {
      if (onAuthenticationRoute()) return;
      trackAppEvent(UI_RUNTIME_ERROR, {
        source: "window_unhandled_rejection",
        surface: BROWSER_RUNTIME,
        error_code: classifyErrorCode(event.reason),
      });
    } catch {
      // Runtime listener errors must never trigger recursive uncaught exceptions.
    }
  });
} catch {
  // Instrumentation failures must never impact app startup.
}

export function onRouterTransitionStart(url: string, navigationType: "push" | "replace" | "traverse") {
  try {
    if (onAuthenticationRoute() || isSensitiveAuthUrl(url)) return;
    trackAppEvent("page_navigation_started", {
      source: "app_router",
      surface: "navigation",
      target: stripUrlQueryAndHash(url),
      reason: navigationType,
    });
  } catch {
    // Navigation instrumentation must never break route transitions.
  }
}

// Classify runtime failures by an explicit allowlist of standard error classes
// so mutable `Error.name` strings or serialized rejection payloads never leak.
function classifyErrorCode(value: unknown): string {
  try {
    if (value instanceof Error) {
      const name = value.name;
      if (STANDARD_ERROR_NAMES.has(name)) return name;
    }
    return typeof value === "string" ? "StringRejection" : "UnknownError";
  } catch {
    return "UnknownError";
  }
}
