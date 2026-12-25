// @vitest-environment node
import { afterEach, describe, expect, it, vi } from "vitest";
import { POSTHOG_PRIVACY_OPTIONS, sanitizeOutgoingEvent } from "../lib/analytics/auth-privacy";

function makeWindow(pathname = "/w/ws_1/fleets") {
  const storage = new Map<string, string>();
  return {
    location: { pathname },
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    localStorage: {
      getItem: (key: string) => storage.get(key) ?? null,
      setItem: (key: string, value: string) => void storage.set(key, value),
      removeItem: (key: string) => void storage.delete(key),
    },
  };
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

describe("posthog privacy hardening and identity isolation", () => {
  it("strips /sign-in referrers and query/hash fragments without dropping dashboard events", () => {
    vi.stubGlobal("window", makeWindow("/w/ws_1/fleets/f_1"));
    const event = {
      event: "fleet_viewed",
      properties: {
        $referrer: "https://app-dev.agentsfleet.net/sign-in?redirect_url=%2Fw%2Fws_1",
        $referring_domain: "app-dev.agentsfleet.net",
        $session_entry_referrer: "https://app-dev.agentsfleet.net/sign-in",
        $current_url: "https://app-dev.agentsfleet.net/w/ws_1/fleets/f_1?token=raw_secret#frag",
        $el_text: "private chat prompt text",
        utm_source: "mail",
        fleet_id: "f_1",
      },
      $set_once: {
        $initial_referrer: "https://app-dev.agentsfleet.net/oauth/consent",
        $initial_current_url: "https://app-dev.agentsfleet.net/sign-in",
      },
    };

    const result = sanitizeOutgoingEvent(event);
    expect(result).toBe(event);
    expect(result?.properties).toEqual({
      $current_url: "https://app-dev.agentsfleet.net/w/ws_1/fleets/f_1",
      fleet_id: "f_1",
    });
    expect(result?.$set_once).toEqual({});
  });

  it("drops events whose own current URL or payload targets an authentication route", () => {
    vi.stubGlobal("window", makeWindow("/w/ws_1/fleets"));
    const authUrlEvent = {
      event: "$pageview",
      properties: { $current_url: "https://app-dev.agentsfleet.net/sign-in?code=abc" },
    };
    expect(sanitizeOutgoingEvent(authUrlEvent)).toBeNull();

    const authTargetEvent = {
      event: "navigation_clicked",
      properties: { target: "/oauth/consent?state=xyz" },
    };
    expect(sanitizeOutgoingEvent(authTargetEvent)).toBeNull();
  });

  it("initializes posthog with hardened privacy defaults and contains capture throws", async () => {
    vi.resetModules();
    const client = {
      init: vi.fn(),
      capture: vi.fn(() => { throw new Error("blocked transport"); }),
      identify: vi.fn(),
      reset: vi.fn(),
      group: vi.fn(),
      setPersonProperties: vi.fn(),
    };
    vi.doMock("posthog-js", () => ({ default: client }));
    vi.stubGlobal("window", makeWindow("/w/ws_1/fleets"));
    vi.stubGlobal("requestIdleCallback", (cb: () => void) => { cb(); return 1; });
    vi.stubEnv("NEXT_PUBLIC_POSTHOG_KEY", "phc_live");
    vi.stubEnv("NEXT_PUBLIC_POSTHOG_ENABLED", "true");

    const mod = await import("../lib/analytics/posthog");
    await mod.initAnalytics();

    expect(client.init).toHaveBeenCalledWith(
      "phc_live",
      expect.objectContaining(POSTHOG_PRIVACY_OPTIONS),
    );
    expect(() => mod.trackAppEvent("navigation_clicked", { source: "nav", surface: "app" })).not.toThrow();
  });

  it("resets persisted SDK groups when a different user signs in on a shared browser reload", async () => {
    vi.resetModules();
    const sharedWindow = makeWindow("/w/ws_2/fleets");
    sharedWindow.localStorage.setItem("uz_analytics_identified", "1");
    const calls: string[] = [];
    const client = {
      init: vi.fn(),
      capture: vi.fn((name: string) => calls.push(`capture:${name}`)),
      identify: vi.fn((id: string) => calls.push(`identify:${id}`)),
      reset: vi.fn(() => calls.push("reset")),
      group: vi.fn((_t: string, ws: string) => calls.push(`group:${ws}`)),
      setPersonProperties: vi.fn(),
      get_distinct_id: vi.fn(() => "user_A"),
    };
    vi.doMock("posthog-js", () => ({ default: client }));
    vi.stubGlobal("window", sharedWindow);
    vi.stubGlobal("requestIdleCallback", (cb: () => void) => { cb(); return 1; });
    vi.stubEnv("NEXT_PUBLIC_POSTHOG_KEY", "phc_live");
    vi.stubEnv("NEXT_PUBLIC_POSTHOG_ENABLED", "true");

    const mod = await import("../lib/analytics/posthog");
    const pending = mod.initAnalytics(() => ({ id: "user_B", email: "b@example.test" }));
    mod.setAnalyticsContext({ workspaceId: "ws_2", workspaceCount: 1 });
    mod.trackAppEvent("navigation_clicked", { source: "nav", surface: "app" });
    await pending;

    expect(calls).toEqual([
      "reset",
      "identify:user_B",
      "group:ws_2",
      "capture:navigation_clicked",
    ]);
  });
});
