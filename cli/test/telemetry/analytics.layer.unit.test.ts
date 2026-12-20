import { describe, expect, it } from "bun:test";
import type { Effect as EffectType } from "effect";
import type { Analytics as AnalyticsService } from "../../src/services/telemetry/analytics.service.ts";
import { STUB } from "./analytics.layer.fixture.ts";

// Imports happen AFTER the mock.module call above resolves.
const { analyticsLayer } = await import("../../src/services/telemetry/analytics.layer.ts");
const { Analytics } = await import("../../src/services/telemetry/analytics.service.ts");
const { withAnalyticsContext } = await import(
  "../../src/services/telemetry/analytics-context.ts"
);
const { cliConfigLayer } = await import("../../src/services/config.ts");
const { Effect, Layer } = await import("effect");

const EXPECTED_REQUEST_TIMEOUT_MS = 1_000;

function getAnalytics() {
  return Effect.gen(function* () {
    return yield* Analytics;
  }).pipe(Effect.provide(Layer.provide(analyticsLayer, cliConfigLayer)));
}

const withAnalytics = (
  fn: (svc: AnalyticsService) => EffectType.Effect<void>,
): Promise<void> =>
  Effect.runPromise(
    Effect.scoped(
      Effect.gen(function* () {
        const svc = yield* getAnalytics();
        yield* fn(svc);
      }),
    ),
  );

describe("analyticsLayer", () => {
  it("uses bounded delivery settings and flushes without shutdown on scope close", async () => {
    await withAnalytics(() => Effect.void);
    expect(STUB.options).toMatchObject({
      fetchRetryCount: 0,
      flushAt: 50,
      flushInterval: 0,
      requestTimeout: EXPECTED_REQUEST_TIMEOUT_MS,
    });
    expect(STUB.flushCalls).toBe(1);
    expect(STUB.shutdownCalls).toBe(0);
  });

  it("emits when env is clean (default consent=granted, supabase parity)", async () => {
    await withAnalytics((svc) => svc.capture("evt", { a: 1 }));
    expect(STUB.captured).toHaveLength(1);
  });

  it.each([
    { envKey: "AGENTSFLEET_TELEMETRY_DISABLED" },
    { envKey: "DO_NOT_TRACK" },
  ])("returns a noop service when $envKey=1", async ({ envKey }) => {
    process.env[envKey] = "1";
    await withAnalytics((svc) =>
      Effect.gen(function* () {
        yield* svc.capture("evt", { a: 1 });
        yield* svc.identify("user-1", { p: 1 });
        yield* svc.alias("user-1", "alias-1");
        yield* svc.groupIdentify("workspace", "ws-1", { p: 2 });
      }),
    );
    expect(STUB.captured).toEqual([]);
    expect(STUB.identified).toEqual([]);
    expect(STUB.aliased).toEqual([]);
    expect(STUB.groupIdentified).toEqual([]);
    expect(STUB.shutdownCalls).toBe(0);
  });

  it("capture merges base properties + AnalyticsContext + per-call properties", async () => {
    await withAnalytics((svc) =>
      svc.capture("evt", { custom: "x", drop: undefined }).pipe(
        withAnalyticsContext({
          command_run_id: "rid-1",
          command: "login",
          flags_used: ["a"],
          flag_values: { a: 1 },
          groups: { workspace: "ws-1" },
        }),
      ),
    );
    expect(STUB.captured).toHaveLength(1);
    const evt = STUB.captured[0]!;
    expect(evt.event).toBe("evt");
    expect(typeof evt.distinctId).toBe("string");
    expect(evt.groups).toEqual({ workspace: "ws-1" });
    expect(evt.properties?.platform).toBe("cli");
    expect(evt.properties?.schema_version).toBe(1);
    expect(typeof evt.properties?.device_id).toBe("string");
    expect(typeof evt.properties?.$session_id).toBe("string");
    expect(evt.properties?.command_run_id).toBe("rid-1");
    expect(evt.properties?.command).toBe("login");
    expect(evt.properties?.flags_used).toEqual(["a"]);
    expect(evt.properties?.flag_values).toEqual({ a: 1 });
    expect(evt.properties?.custom).toBe("x");
    expect(Object.hasOwn(evt.properties ?? {}, "drop")).toBe(false);
  });

  it.each([
    {
      label: "non-interactive fallback when no agent is detected",
      tty: false as boolean | null,
      ci: false,
      expectedAiTool: "unknown_non_interactive" as string | undefined,
    },
    {
      label: "continuous-integration fallback when no agent is detected",
      tty: null as boolean | null,
      ci: true,
      expectedAiTool: "ci" as string | undefined,
    },
    {
      label: "omits ai_tool for an interactive terminal when no agent is detected",
      tty: true as boolean | null,
      ci: false,
      expectedAiTool: undefined as string | undefined,
    },
  ])("capture $label", async ({ tty, ci, expectedAiTool }) => {
    if (ci) process.env.CI = "1";
    const restoreStdout = tty === null ? null : STUB.forceStdoutIsTty(tty);
    try {
      await withAnalytics((svc) => svc.capture("evt"));
      if (expectedAiTool === undefined) {
        expect(Object.hasOwn(STUB.captured[0]?.properties ?? {}, "ai_tool")).toBe(false);
      } else {
        expect(STUB.captured[0]?.properties?.ai_tool).toBe(expectedAiTool);
      }
    } finally {
      restoreStdout?.();
    }
  });

  it.each([
    {
      label: "defaults distinctId to runtime deviceId without context or telemetry.json",
      persistedDistinctId: null as string | null,
      contextDistinctId: null as string | null,
      expected: null as string | null,
    },
    {
      label: "uses runtime distinctId from telemetry.json when set",
      persistedDistinctId: "user-rt",
      contextDistinctId: null,
      expected: "user-rt",
    },
    {
      label: "uses context.distinct_id with highest precedence",
      persistedDistinctId: "user-rt",
      contextDistinctId: "user-ctx",
      expected: "user-ctx",
    },
  ])("capture $label", async ({ persistedDistinctId, contextDistinctId, expected }) => {
    if (persistedDistinctId !== null) {
      STUB.writeTelemetryJson({
        consent: "granted",
        device_id: "ignored",
        session_id: "ignored",
        session_last_active: Date.now(),
        distinct_id: persistedDistinctId,
      });
    }
    await withAnalytics((svc) =>
      contextDistinctId === null
        ? svc.capture("evt")
        : svc.capture("evt").pipe(withAnalyticsContext({ distinct_id: contextDistinctId })),
    );
    expect(STUB.captured).toHaveLength(1);
    const evt = STUB.captured[0]!;
    if (expected === null) {
      expect(evt.distinctId).toBe(evt.properties?.device_id as string);
      expect(evt.groups).toBeUndefined();
    } else {
      expect(evt.distinctId).toBe(expected);
    }
  });

  it("identify passes through with cli_version / os / arch + extras", async () => {
    await withAnalytics((svc) => svc.identify("user-1", { email: "kk@example.com" }));
    expect(STUB.identified).toHaveLength(1);
    const ident = STUB.identified[0]!;
    expect(ident.distinctId).toBe("user-1");
    expect(ident.properties?.email).toBe("kk@example.com");
    expect(typeof ident.properties?.cli_version).toBe("string");
    expect(typeof ident.properties?.os).toBe("string");
    expect(typeof ident.properties?.arch).toBe("string");
  });

  it("identify with no extra properties only emits cli_version / os / arch", async () => {
    await withAnalytics((svc) => svc.identify("user-1"));
    expect(Object.keys(STUB.identified[0]?.properties ?? {}).sort()).toEqual([
      "arch",
      "cli_version",
      "os",
    ]);
  });

  it("alias passes through unchanged", async () => {
    await withAnalytics((svc) => svc.alias("user-1", "alias-1"));
    expect(STUB.aliased).toEqual([{ distinctId: "user-1", alias: "alias-1" }]);
  });

  it("groupIdentify uses context.distinct_id when present", async () => {
    await withAnalytics((svc) =>
      svc
        .groupIdentify("workspace", "ws-1", { plan: "pro" })
        .pipe(withAnalyticsContext({ distinct_id: "user-ctx" })),
    );
    expect(STUB.groupIdentified).toHaveLength(1);
    const g = STUB.groupIdentified[0]!;
    expect(g.groupType).toBe("workspace");
    expect(g.groupKey).toBe("ws-1");
    expect(g.distinctId).toBe("user-ctx");
    expect(g.properties).toEqual({ plan: "pro" });
  });

  it("groupIdentify falls back to runtime deviceId when context lacks distinct_id", async () => {
    await withAnalytics((svc) => svc.groupIdentify("workspace", "ws-2"));
    expect(typeof STUB.groupIdentified[0]?.distinctId).toBe("string");
    expect(STUB.groupIdentified[0]?.distinctId.length).toBeGreaterThan(0);
  });

  it("ignores a flush failure when the scope closes", async () => {
    STUB.flushError = new Error("unreachable telemetry host");
    await withAnalytics(() => Effect.void);
    expect(STUB.flushCalls).toBe(1);
    expect(STUB.shutdownCalls).toBe(0);
  });
});
