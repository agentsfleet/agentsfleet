import { afterEach, describe, expect, it, vi } from "vitest";

const { afterMock } = vi.hoisted(() => ({ afterMock: vi.fn() }));
vi.mock("next/server", () => ({ after: afterMock }));

import { parseOtlpHeaders, reloadOtlpConfig, resolveOtlpConfig, telemetryConfigured, withServerSpan } from "./otlp";
import { register } from "@/instrumentation";

afterEach(() => {
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
  afterMock.mockReset();
  reloadOtlpConfig();
});

describe("parseOtlpHeaders", () => {
  it("parses comma-separated key=value pairs, ignores malformed entries, and never throws on raw %", () => {
    expect(parseOtlpHeaders(undefined)).toEqual({});
    expect(parseOtlpHeaders("Authorization=Basic%20abc123, X-Tenant=dev, Raw=%E0%A4%A, invalid, =empty, emptyval=")).toEqual({
      Authorization: "Basic abc123",
      "X-Tenant": "dev",
      Raw: "%E0%A4%A",
    });
  });
});

describe("withServerSpan and instrumentation register", () => {
  it("is a no-op when OTEL_EXPORTER_OTLP_ENDPOINT is unset", async () => {
    vi.stubEnv("OTEL_EXPORTER_OTLP_ENDPOINT", "");
    reloadOtlpConfig();
    const fetchSpy = vi.fn();
    vi.stubGlobal("fetch", fetchSpy);
    expect(telemetryConfigured()).toBe(false);
    expect(register()).toBe(false);

    const out = await withServerSpan("test.noop", { route: "/healthz" }, async (traceparent) => {
      expect(traceparent).toMatch(/^00-[0-9a-f]{32}-[0-9a-f]{16}-01$/);
      return "ok";
    });
    expect(out).toBe("ok");
    expect(fetchSpy).not.toHaveBeenCalled();
  });

  it("exports OTLP JSON spans via after() with parent linking and Content-Type normalization", async () => {
    vi.stubEnv("OTEL_EXPORTER_OTLP_ENDPOINT", "https://otlp.example.test/otlp/");
    vi.stubEnv("OTEL_EXPORTER_OTLP_HEADERS", "Authorization=Basic%20dGVzdA==,content-type=text/plain");
    reloadOtlpConfig();
    const fetchSpy = vi.fn().mockResolvedValue(new Response("", { status: 200 }));
    vi.stubGlobal("fetch", fetchSpy);
    afterMock.mockImplementation((cb: () => Promise<void>) => { void cb(); });
    expect(telemetryConfigured()).toBe(true);
    expect(register()).toBe(true);

    const parent = "00-4bf92f3577b34da6a3ce929d0e0e4736-00f067aa0ba902b7-01";
    await withServerSpan(
      "afd.http.request",
      { "http.request.method": "GET", ok: true, count: 3 },
      async (tp, record) => {
        expect(tp.startsWith("00-4bf92f3577b34da6a3ce929d0e0e4736-")).toBe(true);
        record("http.response.status_code", 200);
        return "done";
      },
      parent,
    );
    expect(afterMock).toHaveBeenCalledTimes(1);
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    const [url, init] = fetchSpy.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("https://otlp.example.test/otlp/v1/traces");
    expect(init.headers).toEqual({ Authorization: "Basic dGVzdA==", "Content-Type": "application/json" });
    const span = JSON.parse(init.body as string).resourceSpans[0].scopeSpans[0].spans[0];
    expect(span.traceId).toBe("4bf92f3577b34da6a3ce929d0e0e4736");
    expect(span.parentSpanId).toBe("00f067aa0ba902b7");
    expect(span.status.code).toBe(1);
  });

  it("isolates export/body-cancel faults, falls back outside request scope, and rejects invalid parents", async () => {
    vi.stubEnv("OTEL_EXPORTER_OTLP_ENDPOINT", "https://otlp.example.test/v1/traces");
    reloadOtlpConfig();
    afterMock.mockImplementation(() => { throw new Error("outside request scope"); });
    const brokenBody = new Response("x", { status: 200 });
    if (brokenBody.body) vi.spyOn(brokenBody.body, "cancel").mockRejectedValueOnce(new Error("cancel abort"));
    const fetchSpy = vi.fn().mockResolvedValueOnce(brokenBody).mockRejectedValue(new Error("collector down"));
    vi.stubGlobal("fetch", fetchSpy);

    await expect(withServerSpan("afd.cancel.safe", {}, async () => "ok")).resolves.toBe("ok");
    await expect(
      withServerSpan("afd.fail.error", {}, async () => { throw new TypeError("boom"); }, "invalid-parent"),
    ).rejects.toThrow("boom");
    await expect(
      withServerSpan(
        "afd.fail.string",
        {},
        async () => { throw "raw-fail"; },
        "00-00000000000000000000000000000000-00f067aa0ba902b7-01",
      ),
    ).rejects.toBe("raw-fail");
    await expect(
      withServerSpan(
        "afd.fail.zero-span",
        {},
        async () => { throw new Error("zero-span"); },
        "00-4bf92f3577b34da6a3ce929d0e0e4736-0000000000000000-01",
      ),
    ).rejects.toThrow("zero-span");
    expect(fetchSpy).toHaveBeenCalledTimes(4);

    const spyStringify = vi.spyOn(JSON, "stringify").mockImplementationOnce(() => { throw new Error("serialize"); });
    await expect(withServerSpan("afd.serialize", {}, async () => "safe")).resolves.toBe("safe");
    spyStringify.mockRestore();
    expect(resolveOtlpConfig({}).endpoint).toBeNull();
  });
});
