import { initAnalytics, trackAppEvent } from "./lib/analytics/posthog";
import { isSensitiveAuthUrl, onAuthenticationRoute } from "./lib/analytics/auth-privacy";

const BROWSER_RUNTIME = "browser_runtime" as const;
const UI_RUNTIME_ERROR = "ui_runtime_error" as const;
const SAFE_ERROR_NAME_RE = /^[A-Za-z][A-Za-z0-9_]{0,63}$/;

// Classify runtime failures by error class name only — raw messages and
// serialized rejection payloads can carry URLs, API fragments, or secrets.
function classifyErrorCode(value: unknown): string {
  if (value instanceof Error && SAFE_ERROR_NAME_RE.test(value.name)) {
    return value.name;
  }
  return typeof value === "string" ? "StringRejection" : "UnknownError";
}

try {
  if (!onAuthenticationRoute()) void initAnalytics(() => undefined);

  window.addEventListener("error", (event) => {
    if (onAuthenticationRoute()) return;
    trackAppEvent(UI_RUNTIME_ERROR, {
      source: "window_error",
      surface: BROWSER_RUNTIME,
      error_code: classifyErrorCode(event.error),
    });
  });

  window.addEventListener("unhandledrejection", (event) => {
    if (onAuthenticationRoute()) return;
    trackAppEvent(UI_RUNTIME_ERROR, {
      source: "window_unhandled_rejection",
      surface: BROWSER_RUNTIME,
      error_code: classifyErrorCode(event.reason),
    });
  });
} catch {
  // Instrumentation failures must never impact app startup.
}

export function onRouterTransitionStart(url: string, navigationType: "push" | "replace" | "traverse") {
  if (onAuthenticationRoute() || isSensitiveAuthUrl(url)) return;
  trackAppEvent("page_navigation_started", {
    source: "app_router",
    surface: "navigation",
    target: url,
    reason: navigationType,
  });
}
