import { beforeEach, describe, expect, it, vi } from "vitest";

type StubEvent = {
  readonly message?: string;
  readonly error?: unknown;
  readonly reason?: unknown;
};
type StubListener = (event: StubEvent) => void;
type StubWindow = {
  location: { href: string; pathname: string };
  addEventListener: ReturnType<typeof vi.fn>;
  __listeners: Map<string, StubListener>;
};

const initAnalytics = vi.fn();
const trackAppEvent = vi.fn();

vi.mock("../lib/analytics/posthog", () => ({
  initAnalytics,
  trackAppEvent,
}));

function stubWindow(pathname = "/"): StubWindow {
  const listeners = new Map<string, StubListener>();
  const win: StubWindow = {
    location: { href: `https://app.example.test${pathname}`, pathname },
    addEventListener: vi.fn((name: string, handler: StubListener) => {
      listeners.set(name, handler);
    }),
    __listeners: listeners,
  };
  vi.stubGlobal("window", win);
  return win;
}

describe("instrumentation-client", () => {
  let win: StubWindow;

  beforeEach(() => {
    vi.resetModules();
    initAnalytics.mockReset();
    trackAppEvent.mockReset();
    win = stubWindow("/");
  });

  it("initializes analytics and classifies window errors by allowlisted class name", async () => {
    await import("../instrumentation-client");
    expect(initAnalytics).toHaveBeenCalledTimes(1);
    expect(initAnalytics.mock.calls[0]?.[0]()).toBeUndefined();

    win.__listeners.get("error")?.({
      message: "boom https://secret.example?token=raw_secret",
      error: new TypeError("boom secret"),
    });
    win.__listeners.get("error")?.({ message: "", error: undefined });

    expect(trackAppEvent).toHaveBeenNthCalledWith(1, "ui_runtime_error", {
      source: "window_error",
      surface: "browser_runtime",
      error_code: "TypeError",
    });
    expect(trackAppEvent).toHaveBeenNthCalledWith(2, "ui_runtime_error", {
      source: "window_error",
      surface: "browser_runtime",
      error_code: "UnknownError",
    });
  });

  it("classifies unhandled rejections safely and never emits raw error strings or secret names", async () => {
    await import("../instrumentation-client");
    const circular: Record<string, unknown> = { token: "sk-live-secret" };
    circular.self = circular;
    const customName = new Error("secret");
    customName.name = "CANARY_VAULT";
    const emptyName = new Error("empty");
    emptyName.name = "";
    const longName = new Error("long");
    longName.name = "A".repeat(70);
    const nonAsciiName = new Error("non-ascii");
    nonAsciiName.name = "Err\u00e9";
    const throwingName = new Error("boom");
    Object.defineProperty(throwingName, "name", { get() { throw new Error("hostile"); } });

    for (const reason of [
      new RangeError("reject secret"),
      "string-reject secret",
      circular,
      BigInt(42),
      customName,
      emptyName,
      longName,
      nonAsciiName,
      throwingName,
    ]) {
      win.__listeners.get("unhandledrejection")?.({ reason });
    }

    expect(trackAppEvent.mock.calls.map(([, payload]) => payload.error_code)).toEqual([
      "RangeError",
      "StringRejection",
      "UnknownError",
      "UnknownError",
      "UnknownError",
      "UnknownError",
      "UnknownError",
      "UnknownError",
      "UnknownError",
    ]);
    for (const [, payload] of trackAppEvent.mock.calls) {
      expect(payload).not.toHaveProperty("error_message");
      expect(JSON.stringify(payload)).not.toContain("secret");
      expect(JSON.stringify(payload)).not.toContain("CANARY");
    }
  });

  it("tracks router transition start with query strings and hash fragments stripped", async () => {
    const mod = await import("../instrumentation-client");
    mod.onRouterTransitionStart("/workspaces/ws_123?__clerk_db_jwt=secret#tab", "push");

    expect(trackAppEvent).toHaveBeenCalledWith("page_navigation_started", {
      source: "app_router",
      surface: "navigation",
      target: "/workspaces/ws_123",
      reason: "push",
    });
  });

  it.each(["/oauth/consent", "/oauth/device", "/sign-in", "/sign-up/continue"])("keeps startup and runtime failures private on %s", async (path) => {
    win.location.pathname = path;
    const mod = await import("../instrumentation-client");
    expect(initAnalytics).not.toHaveBeenCalled();
    const sensitiveError = vi.fn(() => { throw new Error("Auth error details must not be read"); });
    const sensitiveRejection = vi.fn(() => { throw new Error("Auth rejection details must not be read"); });
    win.__listeners.get("error")?.({ get error() { return sensitiveError(); } });
    win.__listeners.get("unhandledrejection")?.({ get reason() { return sensitiveRejection(); } });
    mod.onRouterTransitionStart("/workspaces", "replace");
    expect(sensitiveError).not.toHaveBeenCalled();
    expect(sensitiveRejection).not.toHaveBeenCalled();
    expect(trackAppEvent).not.toHaveBeenCalled();
  });

  it("rechecks the current route for existing listeners after dashboard-to-auth navigation", async () => {
    await import("../instrumentation-client");
    win.location.pathname = "/oauth/consent";
    win.__listeners.get("error")?.({ message: "private callback details", error: new Error("private") });
    win.__listeners.get("unhandledrejection")?.({ reason: "private rejection details" });
    expect(trackAppEvent).not.toHaveBeenCalled();
    win.location.pathname = "/workspaces";
    win.__listeners.get("error")?.({ message: "product failure", error: new Error("product failure") });
    expect(trackAppEvent).toHaveBeenCalledExactlyOnceWith("ui_runtime_error", {
      source: "window_error",
      surface: "browser_runtime",
      error_code: "Error",
    });
  });

  it.each(["/oauth/consent?client_id=test&state=private", "/oauth/device?user_code=ABCD-EFGH", "/sign-in", "%2Fsign-up%2Fcontinue"])("does not forward an auth destination from the dashboard: %s", async (target) => {
    const mod = await import("../instrumentation-client");
    mod.onRouterTransitionStart(target, "push");
    expect(trackAppEvent).not.toHaveBeenCalled();
  });

  it("swallows runtime listener and router transition throws without rethrowing", async () => {
    const mod = await import("../instrumentation-client");
    trackAppEvent.mockImplementation(() => { throw new Error("analytics down"); });
    expect(() => win.__listeners.get("error")?.({ error: new TypeError("boom") })).not.toThrow();
    expect(() => win.__listeners.get("unhandledrejection")?.({ reason: new RangeError("rej") })).not.toThrow();
    expect(() => mod.onRouterTransitionStart("/workspaces/ws_1", "push")).not.toThrow();
  });

  it("swallows instrumentation startup failures", async () => {
    vi.resetModules();
    initAnalytics.mockImplementation(() => { throw new Error("init failed"); });
    vi.stubGlobal("window", {
      location: { href: "https://app.example.test/", pathname: "/" },
      addEventListener: vi.fn(() => { throw new Error("listener failed"); }),
    });

    await expect(import("../instrumentation-client")).resolves.toBeTruthy();
  });
});
