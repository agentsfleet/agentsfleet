import { beforeEach, describe, expect, it, vi } from "vitest";

const initAnalytics = vi.fn();
const trackAppEvent = vi.fn();

vi.mock("../lib/analytics/posthog", () => ({
  initAnalytics,
  trackAppEvent,
}));

describe("instrumentation-client", () => {
  beforeEach(() => {
    vi.resetModules();
    initAnalytics.mockReset();
    trackAppEvent.mockReset();

    const listeners = new Map<string, EventListener>();
    vi.stubGlobal("window", {
      location: { href: "https://app.example.test/", pathname: "/" },
      addEventListener: vi.fn((name: string, handler: EventListener) => {
        listeners.set(name, handler);
      }),
      __listeners: listeners,
    });
  });

  it("initializes analytics and registers runtime listeners on import", async () => {
    await import("../instrumentation-client");

    expect(initAnalytics).toHaveBeenCalledTimes(1);
    expect(initAnalytics.mock.calls[0]![0]()).toBeUndefined(); // Bootstrap must replace the startup hold.

    const listeners = (window as typeof window & { __listeners: Map<string, EventListener> }).__listeners;
    listeners.get("error")?.({
      message: "boom https://secret.example?token=raw_secret",
      error: new TypeError("boom secret"),
    } as unknown as Event);
    listeners.get("error")?.({
      message: "",
      error: undefined,
    } as unknown as Event);
    listeners.get("unhandledrejection")?.({
      reason: new RangeError("reject secret"),
    } as unknown as Event);
    listeners.get("unhandledrejection")?.({
      reason: "string-reject secret",
    } as unknown as Event);
    const circular: Record<string, unknown> = { token: "sk-live-secret" };
    circular.self = circular;
    listeners.get("unhandledrejection")?.({ reason: circular } as unknown as Event);
    listeners.get("unhandledrejection")?.({ reason: BigInt(42) } as unknown as Event);

    expect(trackAppEvent).toHaveBeenCalledWith("ui_runtime_error", {
      source: "window_error",
      surface: "browser_runtime",
      error_code: "TypeError",
    });
    expect(trackAppEvent).toHaveBeenCalledWith("ui_runtime_error", {
      source: "window_error",
      surface: "browser_runtime",
      error_code: "UnknownError",
    });
    expect(trackAppEvent).toHaveBeenCalledWith("ui_runtime_error", {
      source: "window_unhandled_rejection",
      surface: "browser_runtime",
      error_code: "RangeError",
    });
    expect(trackAppEvent).toHaveBeenCalledWith("ui_runtime_error", {
      source: "window_unhandled_rejection",
      surface: "browser_runtime",
      error_code: "StringRejection",
    });
    expect(trackAppEvent).toHaveBeenCalledWith("ui_runtime_error", {
      source: "window_unhandled_rejection",
      surface: "browser_runtime",
      error_code: "UnknownError",
    });
    for (const [, payload] of trackAppEvent.mock.calls) {
      expect(payload).not.toHaveProperty("error_message");
      expect(JSON.stringify(payload)).not.toContain("secret");
    }
  });

  it("tracks router transition start", async () => {
    const mod = await import("../instrumentation-client");
    mod.onRouterTransitionStart("/workspaces/ws_123", "push");

    expect(trackAppEvent).toHaveBeenCalledWith("page_navigation_started", {
      source: "app_router",
      surface: "navigation",
      target: "/workspaces/ws_123",
      reason: "push",
    });
  });

  it.each(["/oauth/consent", "/oauth/device", "/sign-in", "/sign-up/continue"])("keeps startup and runtime failures private on %s", async (path) => {
    window.location.pathname = path;
    const mod = await import("../instrumentation-client");
    expect(initAnalytics).not.toHaveBeenCalled();
    const listeners = (window as typeof window & { __listeners: Map<string, EventListener> }).__listeners;
    const sensitiveError = vi.fn(() => { throw new Error("Auth error details must not be read"); });
    const sensitiveRejection = vi.fn(() => { throw new Error("Auth rejection details must not be read"); });
    listeners.get("error")?.({ get message() { return sensitiveError(); } } as unknown as Event);
    listeners.get("unhandledrejection")?.({ get reason() { return sensitiveRejection(); } } as unknown as Event);
    mod.onRouterTransitionStart("/workspaces", "replace");
    expect(sensitiveError).not.toHaveBeenCalled(); expect(sensitiveRejection).not.toHaveBeenCalled();
    expect(trackAppEvent).not.toHaveBeenCalled();
  });

  it("rechecks the current route for existing listeners after dashboard-to-auth navigation", async () => {
    await import("../instrumentation-client");
    expect(initAnalytics.mock.calls[0]![0]()).toBeUndefined();
    window.location.pathname = "/oauth/consent";
    const listeners = (window as typeof window & { __listeners: Map<string, EventListener> }).__listeners;
    listeners.get("error")?.({ message: "private callback details" } as unknown as Event);
    listeners.get("unhandledrejection")?.({ reason: "private rejection details" } as unknown as Event);
    expect(trackAppEvent).not.toHaveBeenCalled();
    window.location.pathname = "/workspaces";
    listeners.get("error")?.({ message: "product failure", error: new Error("product failure") } as unknown as Event);
    expect(trackAppEvent).toHaveBeenCalledExactlyOnceWith("ui_runtime_error", {
      source: "window_error", surface: "browser_runtime", error_code: "Error",
    });
  });

  it.each(["/oauth/consent?client_id=test&state=private", "/oauth/device?user_code=ABCD-EFGH", "/sign-in", "%2Fsign-up%2Fcontinue"])("does not forward an auth destination from the dashboard: %s", async (target) => {
    const mod = await import("../instrumentation-client");
    mod.onRouterTransitionStart(target, "push");
    expect(trackAppEvent).not.toHaveBeenCalled();
  });

  it("swallows instrumentation startup failures", async () => {
    vi.resetModules();
    initAnalytics.mockImplementation(() => {
      throw new Error("init failed");
    });
    vi.stubGlobal("window", {
      location: { href: "https://app.example.test/", pathname: "/" },
      addEventListener: vi.fn(() => {
        throw new Error("listener failed");
      }),
    });

    await expect(import("../instrumentation-client")).resolves.toBeTruthy();
  });
});
