// tracingLayer coverage. Env-driven runtime layer + span behaviour +
// exporter dispatch.

import { afterEach, beforeEach, describe, expect, it } from "bun:test";
import { Effect, Layer, Option, Tracer, Context } from "effect";
import { existsSync, readdirSync } from "node:fs";
import path from "node:path";
import { useFreshStateDir } from "../helpers-cli-state.ts";
import { telemetryRuntimeLayer } from "../../src/services/telemetry/runtime.layer.ts";
import { tracingLayer } from "../../src/services/telemetry/tracing.layer.ts";
import { Tracing } from "../../src/services/telemetry/tracing.service.ts";

const ENV_KEYS = [
  "AGENTSFLEET_TELEMETRY_DISABLED",
  "DO_NOT_TRACK",
  "AGENTSFLEET_TELEMETRY_DEBUG",
  "CI",
  "GITHUB_ACTIONS",
  "GITLAB_CI",
  "CIRCLECI",
  "JENKINS_URL",
  "BUILDKITE",
] as const;

const stateDir = useFreshStateDir();
const saved: Record<string, string | undefined> = {};
let savedIsTty: unknown;

beforeEach(() => {
  for (const k of ENV_KEYS) saved[k] = process.env[k];
  for (const k of ENV_KEYS) delete process.env[k];
  savedIsTty = process.stdout.isTTY;
  Object.defineProperty(process.stdout, "isTTY", { value: false, configurable: true });
});

afterEach(() => {
  for (const k of ENV_KEYS) {
    if (saved[k] === undefined) delete process.env[k];
    else process.env[k] = saved[k];
  }
  Object.defineProperty(process.stdout, "isTTY", { value: savedIsTty, configurable: true });
});

function makeSpanOptions(
  overrides: Partial<{
    name: string;
    sampled: boolean;
    parent: Option.Option<Tracer.AnySpan>;
  }> = {},
) {
  return {
    name: overrides.name ?? "test-span",
    parent: overrides.parent ?? Option.none<Tracer.AnySpan>(),
    annotations: Context.empty() as Context.Context<never>,
    links: [] as Array<Tracer.SpanLink>,
    startTime: BigInt(Date.now()) * 1_000_000n,
    kind: "internal" as Tracer.SpanKind,
    root: false,
    sampled: overrides.sampled ?? true,
  };
}

const fullLayer = () => tracingLayer.pipe(Layer.provide(telemetryRuntimeLayer));

const withTracer = (
  fn: (tracer: Tracer.Tracer) => void,
): Promise<void> =>
  Effect.runPromise(
    Effect.gen(function* () {
      const tracer = yield* Tracing;
      fn(tracer);
    }).pipe(Effect.provide(fullLayer())),
  );

const hasNdjson = (dir: string): boolean => {
  const tracesDir = path.join(dir, "traces");
  return existsSync(tracesDir) && readdirSync(tracesDir).some((f) => f.endsWith(".ndjson"));
};

describe("tracingLayer — root span lifecycle & consent gate", () => {
  it("builds when consent=denied (AGENTSFLEET_TELEMETRY_DISABLED=1); span end skips ndjson export", async () => {
    process.env.AGENTSFLEET_TELEMETRY_DISABLED = "1";
    await withTracer((tracer) => {
      const span = tracer.span(makeSpanOptions());
      span.end(BigInt(Date.now() + 100) * 1_000_000n, { _tag: "Success", value: undefined } as never);
    });
    expect(hasNdjson(stateDir())).toBe(false);
  });

  it("runs a full root-span lifecycle: creates traces dir, attaches global + custom attributes, generates hex IDs, allows no-op events/links, and exports NDJSON on end", async () => {
    const HEX_32 = /^[0-9a-f]{32}$/;
    const HEX_16 = /^[0-9a-f]{16}$/;
    await withTracer((tracer) => {
      const span = tracer.span(makeSpanOptions());
      expect(span.traceId).toMatch(HEX_32);
      expect(span.spanId).toMatch(HEX_16);
      expect(span.attributes.get("schema_version")).toBe(1);
      expect(typeof span.attributes.get("device_id")).toBe("string");
      expect(typeof span.attributes.get("session_id")).toBe("string");
      expect(typeof span.attributes.get("is_first_run")).toBe("boolean");
      expect(span.attributes.get("is_tty")).toBe(false);
      expect(typeof span.attributes.get("is_ci")).toBe("boolean");
      expect(typeof span.attributes.get("os")).toBe("string");
      expect(typeof span.attributes.get("arch")).toBe("string");
      expect(typeof span.attributes.get("cli_version")).toBe("string");
      span.event("test-event", BigInt(Date.now()) * 1_000_000n, { key: "val" });
      span.addLinks([]);
      span.attribute("custom", "value");
      expect(span.attributes.get("custom")).toBe("value");
      span.end(BigInt(Date.now() + 200) * 1_000_000n, { _tag: "Success", value: undefined } as never);
      expect(span.status._tag).toBe("Ended");
    });
    expect(existsSync(path.join(stateDir(), "traces"))).toBe(true);
    expect(hasNdjson(stateDir())).toBe(true);
  });

  it("span end writes the debug-console line when AGENTSFLEET_TELEMETRY_DEBUG=1", async () => {
    process.env.AGENTSFLEET_TELEMETRY_DEBUG = "1";
    const chunks: string[] = [];
    const original = process.stderr.write.bind(process.stderr);
    process.stderr.write = ((chunk: unknown) => {
      chunks.push(String(chunk));
      return true;
    }) as typeof process.stderr.write;
    try {
      await withTracer((tracer) => {
        const span = tracer.span(makeSpanOptions({ name: "debug-span" }));
        span.end(BigInt(Date.now() + 50) * 1_000_000n, { _tag: "Success", value: undefined } as never);
      });
      expect(chunks.join("")).toContain("debug-span");
    } finally {
      process.stderr.write = original;
    }
  });

  it("span end skips unsampled spans (no NDJSON export)", async () => {
    await withTracer((tracer) => {
      const span = tracer.span(makeSpanOptions({ sampled: false }));
      span.end(BigInt(Date.now() + 100) * 1_000_000n, { _tag: "Success", value: undefined } as never);
    });
    expect(hasNdjson(stateDir())).toBe(false);
  });

  it("CI env var flips is_ci=true on the span attributes", async () => {
    process.env.CI = "true";
    await withTracer((tracer) => {
      const span = tracer.span(makeSpanOptions());
      expect(span.attributes.get("is_ci")).toBe(true);
    });
  });

  it("child span inherits traceId from parent span", async () => {
    await withTracer((tracer) => {
      const parent = tracer.span(makeSpanOptions({ name: "parent" }));
      const child = tracer.span(
        makeSpanOptions({ name: "child", parent: Option.some(parent) }),
      );
      expect(child.traceId).toBe(parent.traceId);
    });
  });

  it("span end with Failure exit still exports without throwing", async () => {
    await withTracer((tracer) => {
      const span = tracer.span(makeSpanOptions({ name: "failing-span" }));
      const fakeFailure = {
        _tag: "Failure",
        cause: { _tag: "Fail", error: "boom" },
      } as never;
      span.end(BigInt(Date.now() + 50) * 1_000_000n, fakeFailure);
    });
    expect(hasNdjson(stateDir())).toBe(true);
  });
});
