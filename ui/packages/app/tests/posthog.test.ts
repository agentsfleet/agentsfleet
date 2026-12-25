// @vitest-environment node
// Stays on the node environment because two tests below exercise the
// "no window / server-side" branch of the analytics module. Under happy-dom
// `window` is always defined, which defeats that assertion.
import { beforeEach, describe, expect, it, vi } from "vitest";
import { EVENTS } from "../lib/analytics/events";

type MockClient = {
  init: ReturnType<typeof vi.fn>;
  capture: ReturnType<typeof vi.fn>;
  identify: ReturnType<typeof vi.fn>;
  reset?: ReturnType<typeof vi.fn>;
  group?: ReturnType<typeof vi.fn>;
  setPersonProperties?: ReturnType<typeof vi.fn>;
};

// Minimal in-memory localStorage so the identified-marker logic is exercisable
// from the node environment (this file avoids happy-dom on purpose — see top).
function createLocalStorage() {
  const store = new Map<string, string>();
  return {
    getItem: (key: string) => store.get(key) ?? null,
    setItem: (key: string, value: string) => void store.set(key, value),
    removeItem: (key: string) => void store.delete(key),
  };
}

function createWindow(pathname = "/workspaces") {
  return {
    location: { pathname },
    addEventListener: vi.fn(),
    removeEventListener: vi.fn(),
    localStorage: createLocalStorage(),
  };
}

function clientWithGroups() {
  return {
    init: vi.fn(),
    capture: vi.fn(),
    identify: vi.fn(),
    reset: vi.fn(),
    group: vi.fn(),
    setPersonProperties: vi.fn(),
  };
}

type LoadModuleOptions = {
  env?: Record<string, string | undefined>;
  pathname?: string;
  withWindow?: boolean;
  withIdleCallback?: boolean;
  client?: MockClient;
  windowObj?: object;
};

async function loadModule(options: LoadModuleOptions = {}) {
  vi.resetModules();

  const client = options.client ?? {
    init: vi.fn(),
    capture: vi.fn(),
    identify: vi.fn(),
  };

  vi.doMock("posthog-js", () => ({
    default: client,
  }));

  if (options.withWindow === false) {
    vi.unstubAllGlobals();
  } else {
    vi.stubGlobal("window", options.windowObj ?? createWindow(options.pathname));
    if (options.withIdleCallback !== false) {
      vi.stubGlobal(
        "requestIdleCallback",
        vi.fn((callback: () => void) => {
          callback();
          return 1;
        }),
      );
    } else {
      vi.stubGlobal("requestIdleCallback", undefined);
    }
  }

  vi.unstubAllEnvs();
  for (const key of ["NEXT_PUBLIC_POSTHOG_KEY", "NEXT_PUBLIC_POSTHOG_HOST", "NEXT_PUBLIC_POSTHOG_ENABLED"]) vi.stubEnv(key, undefined);
  for (const [key, value] of Object.entries(options.env ?? {})) {
    if (value === undefined) continue;
    vi.stubEnv(key, value);
  }

  const mod = await import("../lib/analytics/posthog");
  return { mod, client };
}

async function loadReadyModule(options: LoadModuleOptions = {}) {
  const result = await loadModule({
    ...options,
    env: { NEXT_PUBLIC_POSTHOG_KEY: "phc_live", ...options.env },
  });
  await result.mod.initAnalytics();
  return result;
}

async function loadDeferredModule(options: {
  pathname?: string;
  windowObj?: object;
  client?: MockClient;
} = {}) {
  const client = options.client ?? clientWithGroups();
  let resolveImport!: (value: { default: MockClient }) => void;
  const importGate = new Promise<{ default: MockClient }>((resolve) => {
    resolveImport = resolve;
  });
  vi.resetModules();
  vi.doMock("posthog-js", () => importGate);
  vi.stubGlobal("window", options.windowObj ?? createWindow(options.pathname));
  vi.stubEnv("NEXT_PUBLIC_POSTHOG_KEY", "phc_live");
  const mod = await import("../lib/analytics/posthog");
  const initPromise = mod.initAnalytics();
  return {
    mod,
    client,
    initPromise,
    finishImport: async () => {
      resolveImport({ default: client });
      await initPromise;
    },
  };
}

describe("app analytics", () => {
  beforeEach(() => {
    vi.resetModules();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.unstubAllEnvs();
    vi.stubEnv("NEXT_PUBLIC_POSTHOG_ENABLED", undefined);
    vi.stubGlobal(
      "requestIdleCallback",
      vi.fn((callback: () => void) => {
        callback();
        return 1;
      }),
    );
  });

  it.each([
    ["enabled when key is present", { NEXT_PUBLIC_POSTHOG_KEY: "phc_test" }, true],
    ["disabled for 'false'", { NEXT_PUBLIC_POSTHOG_KEY: "phc_test", NEXT_PUBLIC_POSTHOG_ENABLED: "false" }, false],
    ["disabled for 'off'", { NEXT_PUBLIC_POSTHOG_KEY: "phc_test", NEXT_PUBLIC_POSTHOG_ENABLED: "off" }, false],
    ["disabled for 'no'", { NEXT_PUBLIC_POSTHOG_KEY: "phc_test", NEXT_PUBLIC_POSTHOG_ENABLED: "no" }, false],
  ] as const)("resolveConfig: %s", async (_label, env, enabled) => {
    const { mod } = await loadModule();
    const cfg = mod.appAnalyticsInternals.resolveConfig(env);
    expect(cfg.enabled).toBe(enabled);
    expect(cfg.host).toBe("https://us.i.posthog.com");
  });

  it("reads every NEXT_PUBLIC_POSTHOG_* key via static dot access so Next.js inlines them in client bundles", async () => {
    const { mod, client } = await loadModule({
      env: {
        NEXT_PUBLIC_POSTHOG_KEY: "phc_static_inline",
        NEXT_PUBLIC_POSTHOG_HOST: "https://eu.i.posthog.com",
        NEXT_PUBLIC_POSTHOG_ENABLED: "true",
      },
    });
    const fnSource = mod.initAnalytics.toString();
    expect(fnSource).not.toMatch(/resolveConfig\(\s*process\.env\s*\)/);
    expect(fnSource).toContain("process.env.NEXT_PUBLIC_POSTHOG_KEY");
    expect(fnSource).toContain("process.env.NEXT_PUBLIC_POSTHOG_HOST");
    expect(fnSource).toContain("process.env.NEXT_PUBLIC_POSTHOG_ENABLED");

    await mod.initAnalytics();
    expect(client.init).toHaveBeenCalledWith(
      "phc_static_inline",
      expect.objectContaining({ api_host: "https://eu.i.posthog.com" }),
    );
  });

  it("sanitizes payload to allowed keys and non-empty values", async () => {
    const { mod } = await loadModule();
    const props = mod.appAnalyticsInternals.sanitizeProps({
      source: " sidebar ",
      surface: "app",
      target: "",
      path: "/workspaces",
      workspace_id: " ws_123 ",
      has_error: false,
      workspace_count: 3,
      error_message: null as never,
      ignored: "value",
    } as unknown as Parameters<typeof mod.appAnalyticsInternals.sanitizeProps>[0]);
    expect(props).toEqual({
      source: "sidebar",
      surface: "app",
      path: "/workspaces",
      workspace_id: "ws_123",
      has_error: false,
      workspace_count: 3,
    });
  });

  it.each([
    ["on the server", { withWindow: false, env: { NEXT_PUBLIC_POSTHOG_KEY: "phc_test" } }],
    ["when disabled", { env: { NEXT_PUBLIC_POSTHOG_KEY: "phc_test", NEXT_PUBLIC_POSTHOG_ENABLED: "0" } }],
    ["when enabled is forced without a key", { env: { NEXT_PUBLIC_POSTHOG_ENABLED: "true" } }],
  ] as const)("does not initialize analytics %s", async (_label, options) => {
    const { mod, client } = await loadModule(options);
    await mod.initAnalytics();
    expect(client.init).not.toHaveBeenCalled();
  });

  it("initializes posthog once with the resolved config", async () => {
    const { mod, client } = await loadModule({
      pathname: "/workspaces/ws_123",
      env: {
        NEXT_PUBLIC_POSTHOG_KEY: "phc_live",
        NEXT_PUBLIC_POSTHOG_HOST: "https://eu.i.posthog.com",
      },
    });

    await mod.initAnalytics();
    await mod.initAnalytics();

    expect(client.init).toHaveBeenCalledTimes(1);
    expect(client.init).toHaveBeenCalledWith("phc_live", expect.objectContaining({
      api_host: "https://eu.i.posthog.com",
      capture_pageview: true,
      capture_pageleave: true,
    }));
  });

  it("waits for browser idle while preserving early identity, context, and product events", async () => {
    const client = clientWithGroups();
    const importClient = vi.fn(() => ({ default: client }));
    let runWhenIdle!: () => void;

    vi.resetModules();
    vi.doMock("posthog-js", importClient);
    vi.stubGlobal("window", createWindow("/fleets/zom_1"));
    vi.stubGlobal(
      "requestIdleCallback",
      vi.fn((callback: () => void) => {
        runWhenIdle = callback;
        return 1;
      }),
    );
    vi.stubEnv("NEXT_PUBLIC_POSTHOG_KEY", "phc_live");

    const mod = await import("../lib/analytics/posthog");
    const initPromise = mod.initAnalytics();
    mod.identifyAnalyticsUser({ id: "user_1", email: "user@example.com" });
    mod.setAnalyticsContext({ workspaceId: "ws_1", workspaceCount: 2 });
    mod.trackNavigationClicked({
      source: "sidebar",
      surface: "desktop",
      target: "fleets",
    });
    mod.captureProductEvent(EVENTS.fleet_viewed, {
      fleet_id: "zom_1",
      status: "active",
    });

    expect(importClient).not.toHaveBeenCalled();
    expect(client.identify).not.toHaveBeenCalled();
    expect(client.group).not.toHaveBeenCalled();
    expect(client.setPersonProperties).not.toHaveBeenCalled();
    expect(client.capture).not.toHaveBeenCalled();

    runWhenIdle();
    await initPromise;

    expect(importClient).toHaveBeenCalledTimes(1);
    expect(client.identify).toHaveBeenCalledWith("user_1", {
      user_id: "user_1",
      email: "user@example.com",
    });
    expect(client.group).toHaveBeenCalledWith("workspace", "ws_1");
    expect(client.setPersonProperties).toHaveBeenCalledWith({ workspace_count: 2 });
    expect(client.capture).toHaveBeenCalledWith("navigation_clicked", {
      path: "/fleets/zom_1",
      source: "sidebar",
      surface: "desktop",
      target: "fleets",
    });
    expect(client.capture).toHaveBeenCalledWith(EVENTS.fleet_viewed, {
      path: "/fleets/zom_1",
      fleet_id: "zom_1",
      status: "active",
    });
  });

  it("uses a delayed fallback when the browser has no idle callback", async () => {
    vi.useFakeTimers();
    try {
      const scheduleTimeout = vi.spyOn(globalThis, "setTimeout");
      const { mod, client } = await loadModule({
        withIdleCallback: false,
        env: { NEXT_PUBLIC_POSTHOG_KEY: "phc_live" },
      });

      const initPromise = mod.initAnalytics();
      expect(scheduleTimeout).toHaveBeenCalledWith(expect.any(Function), 1_500);
      expect(client.init).not.toHaveBeenCalled();

      await vi.runAllTimersAsync();
      await initPromise;
      expect(client.init).toHaveBeenCalledTimes(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it.each([
    {
      label: "identifies user once and suppresses duplicate identifies",
      user: { id: "user_123", email: "user@example.com" },
      repeat: true,
      hasIdentify: true,
      expectedProps: { user_id: "user_123", email: "user@example.com" },
    },
    {
      label: "identifies user when email is absent",
      user: { id: "user_789", email: null },
      repeat: false,
      hasIdentify: true,
      expectedProps: { user_id: "user_789" },
    },
    {
      label: "skips identify when the client has no identify method",
      user: { id: "user_456", email: null },
      repeat: false,
      hasIdentify: false,
      expectedProps: null,
    },
  ])("identifyAnalyticsUser: $label", async ({ user, repeat, hasIdentify, expectedProps }) => {
    const { mod, client } = await loadReadyModule(
      hasIdentify
        ? {}
        : {
            client: {
              init: vi.fn(),
              capture: vi.fn(),
              identify: undefined as unknown as ReturnType<typeof vi.fn>,
            },
          },
    );

    mod.identifyAnalyticsUser(user);
    if (repeat) mod.identifyAnalyticsUser(user);

    if (expectedProps) {
      expect(client.identify).toHaveBeenCalledTimes(1);
      expect(client.identify).toHaveBeenCalledWith(user.id, expectedProps);
    } else {
      expect(client.init).toHaveBeenCalledTimes(1);
    }
  });

  it.each([
    {
      label: "trackAppEvent attaches pathname fallback",
      pathname: "/workspaces/ws_123",
      emit: (mod: Awaited<ReturnType<typeof loadReadyModule>>["mod"]) => {
        mod.trackAppEvent("workspace_detail_viewed", {
          source: "workspace_page",
          surface: "workspace_detail",
          workspace_id: "ws_123",
          has_error: false,
        });
      },
      expected: [
        "workspace_detail_viewed",
        {
          source: "workspace_page",
          surface: "workspace_detail",
          workspace_id: "ws_123",
          has_error: false,
          path: "/workspaces/ws_123",
        },
      ] as const,
    },
    {
      label: "trackAppEvent captures when no properties are supplied",
      pathname: "/workspaces/ws_123",
      emit: (mod: Awaited<ReturnType<typeof loadReadyModule>>["mod"]) => {
        mod.trackAppEvent("heartbeat");
      },
      expected: ["heartbeat", { path: "/workspaces/ws_123" }] as const,
    },
    {
      label: "trackAppEvent skips capture when browser context disappears",
      pathname: "/workspaces/ws_123",
      emit: (mod: Awaited<ReturnType<typeof loadReadyModule>>["mod"]) => {
        vi.unstubAllGlobals();
        mod.trackAppEvent("workspace_detail_viewed", {
          source: "workspace_page",
          surface: "workspace_detail",
        });
      },
      expected: null,
    },
    {
      label: "trackNavigationClicked delegates through shared capture helper",
      pathname: "/workspaces",
      emit: (mod: Awaited<ReturnType<typeof loadReadyModule>>["mod"]) => {
        mod.trackNavigationClicked({
          source: "sidebar",
          surface: "workspace_list",
          target: "/workspaces/ws_123",
        });
      },
      expected: [
        "navigation_clicked",
        {
          source: "sidebar",
          surface: "workspace_list",
          target: "/workspaces/ws_123",
          path: "/workspaces",
        },
      ] as const,
    },
    {
      label: "captureProductEvent preserves every catalog prop (no allowlist drop)",
      pathname: "/fleets/new",
      emit: (mod: Awaited<ReturnType<typeof loadReadyModule>>["mod"]) => {
        mod.captureProductEvent(EVENTS.approval_resolved, {
          gate_id: "g1",
          decision: "approve",
          has_reason: true,
        });
      },
      expected: [
        EVENTS.approval_resolved,
        { path: "/fleets/new", gate_id: "g1", decision: "approve", has_reason: true },
      ] as const,
    },
    {
      label: "captureProductEvent drops undefined optional props",
      pathname: "/settings/models",
      emit: (mod: Awaited<ReturnType<typeof loadReadyModule>>["mod"]) => {
        mod.captureProductEvent(EVENTS.model_added, {
          provider: "anthropic",
          mode: "self_managed",
          model: undefined,
        });
      },
      expected: [
        EVENTS.model_added,
        { path: "/settings/models", provider: "anthropic", mode: "self_managed" },
      ] as const,
    },
    {
      label: "captureProductEvent sets person properties via $set atomically",
      pathname: "/credentials",
      emit: (mod: Awaited<ReturnType<typeof loadReadyModule>>["mod"]) => {
        mod.captureProductEvent(
          EVENTS.integration_requested,
          { integration_id: "zoho", integration_name: "Zoho" },
          { setPersonProperties: { last_integration_requested: "zoho" } },
        );
      },
      expected: [
        EVENTS.integration_requested,
        {
          path: "/credentials",
          integration_id: "zoho",
          integration_name: "Zoho",
          $set: { last_integration_requested: "zoho" },
        },
      ] as const,
    },
  ])("event capture: $label", async ({ pathname, emit, expected }) => {
    const { mod, client } = await loadReadyModule({ pathname });
    emit(mod);
    if (expected === null) {
      expect(client.capture).not.toHaveBeenCalled();
    } else {
      expect(client.capture).toHaveBeenCalledWith(expected[0], expected[1]);
    }
  });

  it("capture, identify, context, and reset are no-ops when analytics is disabled", async () => {
    const client = clientWithGroups();
    const { mod } = await loadReadyModule({
      client,
      env: { NEXT_PUBLIC_POSTHOG_ENABLED: "0" },
    });

    mod.captureProductEvent(EVENTS.fleet_viewed, { fleet_id: "zom_1", status: "running" });
    mod.identifyAnalyticsUser({ id: "user_1", email: null });
    mod.setAnalyticsContext({ workspaceId: "ws_1", workspaceCount: 3 });
    mod.resetAnalyticsIdentity();

    expect(client.capture).not.toHaveBeenCalled();
    expect(client.identify).not.toHaveBeenCalled();
    expect(client.group).not.toHaveBeenCalled();
    expect(client.setPersonProperties).not.toHaveBeenCalled();
    expect(mod.hasStaleAnalyticsIdentity()).toBe(false);
  });

  it("reset clears the posthog identity, the marker, and re-arms identify", async () => {
    const client = { init: vi.fn(), capture: vi.fn(), identify: vi.fn(), reset: vi.fn() };
    const { mod } = await loadReadyModule({ client });

    mod.identifyAnalyticsUser({ id: "user_123", email: null });
    expect(mod.hasStaleAnalyticsIdentity()).toBe(true);

    mod.resetAnalyticsIdentity();
    expect(client.reset).toHaveBeenCalledTimes(1);
    expect(mod.hasStaleAnalyticsIdentity()).toBe(false);

    // The cached identifiedUserId must clear too — a same-user re-login
    // re-identifies instead of being deduped against the pre-reset session.
    mod.identifyAnalyticsUser({ id: "user_123", email: null });
    expect(client.identify).toHaveBeenCalledTimes(2);
  });

  it("the identified marker persists across module reloads (hard-navigation sweep)", async () => {
    const sharedWindow = createWindow("/workspaces");
    vi.resetModules();
    vi.doMock("posthog-js", () => ({
      default: { init: vi.fn(), capture: vi.fn(), identify: vi.fn(), reset: vi.fn() },
    }));
    vi.stubGlobal("window", sharedWindow);
    vi.stubEnv("NEXT_PUBLIC_POSTHOG_KEY", "phc_live");
    let mod = await import("../lib/analytics/posthog");
    await mod.initAnalytics();
    mod.identifyAnalyticsUser({ id: "user_123", email: null });

    // Simulate the hard navigation: fresh module state, same localStorage.
    vi.resetModules();
    vi.doMock("posthog-js", () => ({
      default: { init: vi.fn(), capture: vi.fn(), identify: vi.fn(), reset: vi.fn() },
    }));
    mod = await import("../lib/analytics/posthog");
    expect(mod.hasStaleAnalyticsIdentity()).toBe(true);
    mod.resetAnalyticsIdentity();
    expect(mod.hasStaleAnalyticsIdentity()).toBe(false);
  });

  it("reset is safe when the client lacks reset or analytics is disabled", async () => {
    const { mod } = await loadReadyModule();
    mod.identifyAnalyticsUser({ id: "user_9", email: null });
    // The default mock client has no reset() — must not throw, still clears state.
    mod.resetAnalyticsIdentity();
    expect(mod.hasStaleAnalyticsIdentity()).toBe(false);
  });

  it("treats a throwing localStorage as no marker store (locked-down privacy mode)", async () => {
    const windowWithLockedStorage = {
      location: { pathname: "/workspaces" },
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
      get localStorage(): Storage {
        throw new Error("denied");
      },
    };
    vi.resetModules();
    vi.doMock("posthog-js", () => ({
      default: { init: vi.fn(), capture: vi.fn(), identify: vi.fn() },
    }));
    vi.stubGlobal("window", windowWithLockedStorage);
    vi.stubEnv("NEXT_PUBLIC_POSTHOG_KEY", "phc_live");
    const mod = await import("../lib/analytics/posthog");
    await mod.initAnalytics();

    // identify still works; the marker write is silently skipped…
    mod.identifyAnalyticsUser({ id: "user_locked", email: null });
    // …the module cache still reports staleness this page-load, and reset
    // clears it without throwing on the locked storage.
    expect(mod.hasStaleAnalyticsIdentity()).toBe(true);
    mod.resetAnalyticsIdentity();
    expect(mod.hasStaleAnalyticsIdentity()).toBe(false);
  });

  it("marker helpers are inert without a usable localStorage", async () => {
    // Window present but no localStorage at all (bare embeds / stubbed hosts).
    const bareWindow = {
      location: { pathname: "/workspaces" },
      addEventListener: vi.fn(),
      removeEventListener: vi.fn(),
    };
    vi.resetModules();
    vi.doMock("posthog-js", () => ({
      default: { init: vi.fn(), capture: vi.fn(), identify: vi.fn() },
    }));
    vi.stubGlobal("window", bareWindow);
    vi.stubEnv("NEXT_PUBLIC_POSTHOG_KEY", "phc_live");
    let mod = await import("../lib/analytics/posthog");
    await mod.initAnalytics();
    expect(mod.hasStaleAnalyticsIdentity()).toBe(false);

    // No window at all (server): same answer, no throw.
    vi.resetModules();
    vi.doMock("posthog-js", () => ({
      default: { init: vi.fn(), capture: vi.fn(), identify: vi.fn() },
    }));
    vi.unstubAllGlobals();
    mod = await import("../lib/analytics/posthog");
    expect(mod.hasStaleAnalyticsIdentity()).toBe(false);
    mod.resetAnalyticsIdentity();
  });

  it("a signed-out sweep that races the chunk load defers, keeps the marker, and resets once ready", async () => {
    const sharedWindow = createWindow("/workspaces");
    // Session 1: identify normally so the marker is persisted.
    {
      const { mod } = await loadReadyModule({ windowObj: sharedWindow });
      mod.identifyAnalyticsUser({ id: "user_123", email: null });
    }

    // Session 2 (hard navigation): the sweep fires while the chunk is in flight.
    const { mod, client, finishImport } = await loadDeferredModule({ windowObj: sharedWindow });

    expect(mod.hasStaleAnalyticsIdentity()).toBe(true);
    mod.resetAnalyticsIdentity();
    // The marker survives the race instead of being burned before the reset ran.
    expect(mod.hasStaleAnalyticsIdentity()).toBe(true);

    await finishImport();
    expect(client.reset).toHaveBeenCalledTimes(1);
    expect(mod.hasStaleAnalyticsIdentity()).toBe(false);
  });

  it("a sign-in queued after a deferred sweep survives the flush (reset does not cancel it)", async () => {
    const sharedWindow = createWindow("/workspaces");
    // Session 1: identify normally so the marker is persisted.
    {
      const { mod } = await loadReadyModule({ windowObj: sharedWindow });
      mod.identifyAnalyticsUser({ id: "user_old", email: null });
    }

    // Session 2 (hard navigation): the sweep defers while the chunk is in
    // flight, then the user completes a same-page sign-in before it lands.
    const { mod, client, finishImport } = await loadDeferredModule({ windowObj: sharedWindow });

    expect(mod.hasStaleAnalyticsIdentity()).toBe(true);
    mod.resetAnalyticsIdentity();
    mod.identifyAnalyticsUser({ id: "user_new", email: null });

    await finishImport();

    // The replayed sign-out must not cancel the newer sign-in.
    expect(client.reset).toHaveBeenCalledTimes(1);
    expect(client.identify).toHaveBeenCalledTimes(1);
    expect(client.identify).toHaveBeenCalledWith("user_new", { user_id: "user_new" });
    expect(mod.hasStaleAnalyticsIdentity()).toBe(true);
  });

  it("a failed chunk load disables analytics and keeps the deferred reset's marker for the next load", async () => {
    const sharedWindow = createWindow("/workspaces");
    {
      const { mod } = await loadReadyModule({ windowObj: sharedWindow });
      mod.identifyAnalyticsUser({ id: "user_123", email: null });
    }

    vi.resetModules();
    vi.doMock("posthog-js", () => {
      throw new Error("chunk blocked");
    });
    vi.stubGlobal("window", sharedWindow);
    vi.stubEnv("NEXT_PUBLIC_POSTHOG_KEY", "phc_live");
    const mod = await import("../lib/analytics/posthog");
    const initPromise = mod.initAnalytics();
    mod.resetAnalyticsIdentity();
    await initPromise;

    // The session degrades to analytics-off without throwing, and the sweep's
    // marker survives so the reset retries on the next load.
    mod.captureProductEvent(EVENTS.fleet_viewed, { fleet_id: "zom_1", status: "running" });
    expect(mod.hasStaleAnalyticsIdentity()).toBe(true);
  });

  it("a quota-throwing setItem never escapes identify", async () => {
    const quotaWindow = createWindow("/workspaces");
    quotaWindow.localStorage.setItem = () => {
      throw new Error("QuotaExceededError");
    };
    const { mod, client } = await loadReadyModule({ windowObj: quotaWindow });

    mod.identifyAnalyticsUser({ id: "user_q", email: null });

    // identify itself succeeded; the marker write was silently skipped.
    expect(client.identify).toHaveBeenCalledTimes(1);
    expect(mod.hasStaleAnalyticsIdentity()).toBe(true);
  });

  it("smuggled extra keys never reach the payload (runtime catalog allowlist)", async () => {
    const { mod, client } = await loadReadyModule({ pathname: "/fleets/new" });

    // Excess-property checks only cover object literals — a widened bag compiles.
    const widened = { fleet_id: "zom_1", status: "running", runner_token: "agt_rsmuggled" } as { fleet_id: string; status: string };
    mod.captureProductEvent(EVENTS.fleet_viewed, widened);

    expect(client.capture).toHaveBeenCalledWith(EVENTS.fleet_viewed, {
      path: "/fleets/new",
      fleet_id: "zom_1",
      status: "running",
    });
    expect(JSON.stringify(client.capture.mock.calls)).not.toContain("agt_rsmuggled");
  });

  it("a throwing posthog capture never escapes captureProductEvent", async () => {
    const client = {
      init: vi.fn(),
      capture: vi.fn(() => {
        throw new Error("posthog exploded");
      }),
      identify: vi.fn(),
    };
    const { mod } = await loadReadyModule({ client });

    // Call sites sit beside one-time secret reveals — a capture throw must
    // never reach them.
    expect(() => mod.captureProductEvent(EVENTS.api_key_minted, { api_key_id: "k1" })).not.toThrow();
    expect(client.capture).toHaveBeenCalledTimes(1);
  });

  // ── Group analytics + person context (Supabase-modeled group()/$set) ───────

  it.each([
    {
      label: "dedupes redundant group() binds for the same workspace id",
      withGroups: true,
      run: (mod: Awaited<ReturnType<typeof loadReadyModule>>["mod"]) => {
        mod.setAnalyticsContext({ workspaceId: "ws_1" });
        mod.setAnalyticsContext({ workspaceId: "ws_1" });
      },
      groupCalls: [["workspace", "ws_1"]],
      personCalls: [],
    },
    {
      label: "sanitizes person props and skips group without workspace id",
      withGroups: true,
      run: (mod: Awaited<ReturnType<typeof loadReadyModule>>["mod"]) => {
        mod.setAnalyticsContext({ workspaceCount: 3, plan: "" });
      },
      groupCalls: [],
      personCalls: [[{ workspace_count: 3 }]],
    },
    {
      label: "binds group without setting person props when only workspace id is given",
      withGroups: true,
      run: (mod: Awaited<ReturnType<typeof loadReadyModule>>["mod"]) => {
        mod.setAnalyticsContext({ workspaceId: "ws_2" });
      },
      groupCalls: [["workspace", "ws_2"]],
      personCalls: [],
    },
    {
      label: "tolerates a client lacking group() and setPersonProperties()",
      withGroups: false,
      run: (mod: Awaited<ReturnType<typeof loadReadyModule>>["mod"]) => {
        expect(() => mod.setAnalyticsContext({ workspaceId: "ws_1", workspaceCount: 2 })).not.toThrow();
      },
      groupCalls: [],
      personCalls: [],
    },
    {
      label: "re-binds workspace group after reset clears the group cache",
      withGroups: true,
      run: (mod: Awaited<ReturnType<typeof loadReadyModule>>["mod"]) => {
        mod.setAnalyticsContext({ workspaceId: "ws_1" });
        // posthog.reset() drops bound groups; our cache must clear too so the next
        // session re-binds the same workspace rather than deduping against the stale id.
        mod.resetAnalyticsIdentity();
        mod.setAnalyticsContext({ workspaceId: "ws_1" });
      },
      groupCalls: [["workspace", "ws_1"], ["workspace", "ws_1"]],
      personCalls: [],
    },
  ])("setAnalyticsContext: $label", async ({ withGroups, run, groupCalls, personCalls }) => {
    const client = withGroups ? clientWithGroups() : undefined;
    const { mod, client: loaded } = await loadReadyModule(client ? { client } : {});

    run(mod);

    if (withGroups) {
      expect(loaded.group?.mock.calls).toEqual(groupCalls);
      expect(loaded.setPersonProperties?.mock.calls).toEqual(personCalls);
    } else {
      expect(loaded.group).toBeUndefined();
    }
  });

  it("caps the pre-init product-event buffer so a stalled chunk load can't grow memory unbounded", async () => {
    const { mod, client, finishImport } = await loadDeferredModule({ pathname: "/fleets/new" });

    // Fire well past the cap (20) while the chunk is still in flight; the FIFO
    // drops the overflow rather than growing without bound.
    for (let i = 0; i < 50; i++) {
      mod.captureProductEvent(EVENTS.fleet_viewed, { fleet_id: `zom_${i}`, status: "running" });
    }
    await finishImport();
    expect(client.capture).toHaveBeenCalledTimes(20);
  });
});
