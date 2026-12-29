// @vitest-environment node
import { afterEach, describe, expect, it, vi } from "vitest";
import { sanitizeOutgoingEvent } from "../lib/analytics/analytics-client";
import { isSensitiveAuthUrl, sanitizeProps } from "../lib/analytics/auth-privacy";
// The browser extension bundle reads location on import. The bootstrap suite exercises it in a DOM.
vi.mock("posthog-js/dist/extension-bundles", () => ({ AnalyticsExtensions: {autocapture: class {}} }));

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

function baseReloadClient(getDistinctId: () => unknown) {
  return {
    init: vi.fn(),
    capture: vi.fn(),
    identify: vi.fn(),
    group: vi.fn(),
    setPersonProperties: vi.fn(),
    get_distinct_id: getDistinctId,
  };
}

async function bootReload(
  win: ReturnType<typeof makeWindow>,
  client: ReturnType<typeof baseReloadClient> & { reset?: ReturnType<typeof vi.fn> },
): Promise<void> {
  vi.resetModules();
  vi.doMock("posthog-js/dist/module.slim", () => ({ default: client }));
  vi.stubGlobal("window", win);
  vi.stubGlobal("requestIdleCallback", (cb: () => void) => { cb(); return 1; });
  vi.stubEnv("NEXT_PUBLIC_POSTHOG_KEY", "phc_live");
  const mod = await import("../lib/analytics/posthog");
  await mod.initAnalytics(() => ({ id: "user_B", email: "b@example.test" }));
  mod.trackAppEvent("navigation_clicked", { source: "nav", surface: "app" });
}

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

describe("posthog outgoing event scrubbing", () => {
  it("sends no workspace, route or person on setup, even after SDK enrichment", () => {
    vi.stubGlobal("window", makeWindow("/w/ws_1/fleets/f_1"));
    const outgoing = () => sanitizeOutgoingEvent({
      event: "ai_app_setup_used", $set: {email: "private"}, $set_once: {name: "private"},
      properties: {app: "grok_build", token: "project", distinct_id: "user", path: "/w/ws_1/fleets/f_1",
        $groups: {workspace: "ws_1"}, $session_id: "session", $device_id: "device"},
    });
    const first = outgoing();
    expect(first).toEqual({event: "ai_app_setup_used", properties: {
      app: "grok_build", token: "project", distinct_id: expect.any(String), $process_person_profile: false, $ip: null,
    }});
    expect(outgoing()?.properties.distinct_id).not.toBe(first?.properties.distinct_id);
  });

  it("strips /sign-in referrers, session-entry URLs, nested $set fields, and URL query/hash", () => {
    vi.stubGlobal("window", makeWindow("/w/ws_1/fleets/f_1"));
    const event = {
      event: "fleet_viewed",
      properties: {
        $referrer: "https://app-dev.agentsfleet.net/sign-in?redirect_url=%2Fw%2Fws_1",
        $referring_domain: "app-dev.agentsfleet.net",
        $session_entry_url: "https://app-dev.agentsfleet.net/w/ws_1?__clerk_db_jwt=secret#hash",
        $session_entry_referrer: "https://app-dev.agentsfleet.net/sign-in",
        $session_entry_utm_source: "newsletter",
        $current_url: "https://app-dev.agentsfleet.net/w/ws_1/fleets/f_1?token=raw_secret#frag",
        $pathname: "/w/ws_1/caf\u00e9?debug=1#top",
        target: "/w/ws_1/fleets/f_1?filter=secret#sec",
        $el_text: "private chat prompt text",
        ph_keyword: "secret search",
        utm_source: "mail",
        gclid: "click_123",
        gad_source: "ads",
        li_fat_id: "li_123",
        _kx: "kx_123",
        fleet_id: "f_1",
        $set: { $initial_referrer: "https://app-dev.agentsfleet.net/sign-in", workspace_plan: "pro" },
        $set_once: { $initial_current_url: "https://app-dev.agentsfleet.net/sign-in", gad_source: "1" },
      },
      $set: { $initial_utm_source: "ads", path: "/w/ws_1/rel" },
      $set_once: { $initial_referrer: "https://app-dev.agentsfleet.net/oauth/consent", _kx: "1" },
    };

    const result = sanitizeOutgoingEvent(event);
    expect(result).toBe(event);
    expect(result?.properties).toEqual({
      $current_url: "https://app-dev.agentsfleet.net/w/ws_1/fleets/f_1",
      $pathname: "/w/ws_1/caf\u00e9",
      target: "/w/ws_1/fleets/f_1",
      fleet_id: "f_1",
      $set: { workspace_plan: "pro" },
    });
    expect(result?.$set).toEqual({ path: "/w/ws_1/rel" });
    expect(result?.$set_once).toBeUndefined();
  });

  it("drops auth routes across URL fields, nested $set/$set_once, mixed case, and partial percent-encoding", () => {
    vi.stubGlobal("window", makeWindow("/w/ws_1/fleets"));
    expect(sanitizeOutgoingEvent({ properties: { $current_url: "https://app-dev.agentsfleet.net/Sign-In?code=abc" } })).toBeNull();
    expect(sanitizeOutgoingEvent({ properties: { target: "/OAUTH/consent?state=xyz" } })).toBeNull();
    expect(sanitizeOutgoingEvent({ properties: { $set: { target: "/sign-in" } } })).toBeNull();
    expect(sanitizeOutgoingEvent({ properties: { $set_once: { path: "/sign-up" } } })).toBeNull();
    expect(sanitizeOutgoingEvent({ $set: { path: "/sign-in" } })).toBeNull();
    expect(sanitizeOutgoingEvent({ $set_once: { path: "/oauth/device" } })).toBeNull();
    expect(isSensitiveAuthUrl("?q=100%&redirect_url=%2Foauth%2Fconsent")).toBe(true);
    expect(isSensitiveAuthUrl("/w/1?redirect_url=%2Fsign-in&code=secret")).toBe(true);
    expect(isSensitiveAuthUrl("?q=%FF&redirect_url=%2Foauth%2Fconsent")).toBe(true);
    expect(isSensitiveAuthUrl("/workspaces/%FF")).toBe(false);
    expect(sanitizeOutgoingEvent(null)).toBeNull();
    expect(sanitizeOutgoingEvent(["ok"])).toEqual(["ok"]);
    expect(sanitizeProps({ source: "nav", surface: "app", workspace_count: Number.NaN })).toEqual({
      source: "nav",
      surface: "app",
    });

    vi.stubGlobal("window", makeWindow("/sign-in"));
    expect(sanitizeOutgoingEvent({ event: "fleet_viewed", properties: {} })).toBeNull();
  });
});

describe("posthog init privacy defaults and identity isolation", () => {
  it("passes literal hardened privacy defaults, wires before_send scrubbing, and isolates capture throws", async () => {
    vi.resetModules();
    let beforeSend: ((event: unknown) => unknown) | undefined;
    const client = {
      init: vi.fn((_key: string, opts: { before_send?: (event: unknown) => unknown }) => {
        beforeSend = opts.before_send;
      }),
      capture: vi.fn(() => { throw new Error("blocked transport"); }),
      identify: vi.fn(),
      reset: vi.fn(),
      group: vi.fn(),
      setPersonProperties: vi.fn(),
    };
    vi.doMock("posthog-js/dist/module.slim", () => ({ default: client }));
    vi.stubGlobal("window", makeWindow("/w/ws_1/fleets"));
    vi.stubGlobal("requestIdleCallback", (cb: () => void) => { cb(); return 1; });
    vi.stubEnv("NEXT_PUBLIC_POSTHOG_KEY", "phc_live");

    const mod = await import("../lib/analytics/posthog");
    await mod.initAnalytics();

    expect(client.init).toHaveBeenCalledWith(
      "phc_live",
      expect.objectContaining({
        advanced_disable_flags: true,
        disable_session_recording: true,
        disable_external_dependency_loading: true,
        disable_capture_url_hashes: true,
        persistence: "localStorage",
        save_referrer: false,
        save_campaign_params: false,
        mask_all_text: true,
        mask_all_element_attributes: true,
      }),
    );
    const scrubbed = beforeSend?.({
      event: "fleet_viewed",
      properties: {
        $referrer: "https://app-dev.agentsfleet.net/sign-in",
        $current_url: "https://app-dev.agentsfleet.net/w/ws_1/fleets?q=1#top",
      },
    });
    expect(scrubbed).toEqual({
      event: "fleet_viewed",
      properties: { $current_url: "https://app-dev.agentsfleet.net/w/ws_1/fleets" },
    });
    expect(() => mod.trackAppEvent("navigation_clicked", { source: "nav", surface: "app" })).not.toThrow();
  });

  it("resets persisted SDK groups on different-user reload (even with queued identify) and skips reset for same user", async () => {
    const runReload = async (persistedId: string) => {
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
        get_distinct_id: vi.fn(() => persistedId),
      };
      vi.doMock("posthog-js/dist/module.slim", () => ({ default: client }));
      vi.stubGlobal("window", sharedWindow);
      vi.stubGlobal("requestIdleCallback", (cb: () => void) => { cb(); return 1; });
      vi.stubEnv("NEXT_PUBLIC_POSTHOG_KEY", "phc_live");

      const mod = await import("../lib/analytics/posthog");
      const pending = mod.initAnalytics(() => ({ id: "user_B", email: "b@example.test" }));
      mod.identifyAnalyticsUser({ id: "user_B", email: "b@example.test" });
      mod.setAnalyticsContext({ workspaceId: "ws_2", workspaceCount: 1 });
      mod.trackAppEvent("navigation_clicked", { source: "nav", surface: "app" });
      await pending;
      return calls;
    };

    expect(await runReload("user_A")).toEqual([
      "reset",
      "identify:user_B",
      "group:ws_2",
      "capture:navigation_clicked",
    ]);
    expect(await runReload("user_B")).toEqual([
      "identify:user_B",
      "group:ws_2",
      "capture:navigation_clicked",
    ]);
  });

  it("skips reset when the stale marker is absent from localStorage", async () => {
    const win = makeWindow("/w/ws_2/fleets");
    const client = { ...baseReloadClient(() => "anon_1"), reset: vi.fn() };
    await bootReload(win, client);
    expect(client.reset).not.toHaveBeenCalled();
    expect(client.capture).toHaveBeenCalledTimes(1);
  });

  it("continues safely when client.reset is absent on a different-user reload", async () => {
    const win = makeWindow("/w/ws_2/fleets");
    win.localStorage.setItem("uz_analytics_identified", "1");
    const client = baseReloadClient(() => "user_A");
    await bootReload(win, client);
    expect(client.capture).toHaveBeenCalledTimes(1);
  });

  it("skips reset when get_distinct_id throws, returns empty, or returns a non-string", async () => {
    for (const badReader of [
      () => { throw new Error("storage denied"); },
      () => "",
      () => ["user_A"],
    ]) {
      const win = makeWindow("/w/ws_2/fleets");
      win.localStorage.setItem("uz_analytics_identified", "1");
      const client = { ...baseReloadClient(badReader), reset: vi.fn() };
      await bootReload(win, client);
      expect(client.reset).not.toHaveBeenCalled();
      expect(client.capture).toHaveBeenCalledTimes(1);
    }
  });
});
