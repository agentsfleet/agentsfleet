import { afterEach, describe, expect, it, vi } from "vitest";
import { parseOtlpHeaders, telemetryConfigured, withServerSpan } from "./otlp";
import { register } from "../../instrumentation";

afterEach(() => {
  vi.unstubAllEnvs();
  vi.unstubAllGlobals();
});

describe("parseOtlpHeaders", () => {
  it("parses comma-separated key=value pairs and ignores malformed entries", () => {
    expect(parseOtlpHeaders(undefined)).toEqual({});
    expect(parseOtlpHeaders("Authorization=Basic%20abc123, X-Tenant=dev, invalid, =empty, emptyval=")).toEqual({
      Authorization: "Basic abc123",
      "X-Tenant": "dev",
    });
  });
});

describe("withServerSpan and instrumentation register", () => {
  it("is a no-op when OTEL_EXPORTER_OTLP_ENDPOINT is unset", async () => {
    vi.stubEnv("OTEL_EXPORTER_OTLP_ENDPOINT", "");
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

  it("exports OTLP JSON spans on success and error, appending /v1/traces once and swallowing export errors", async () => {
    vi.stubEnv("OTEL_EXPORTER_OTLP_ENDPOINT", "https://otlp.example.test/otlp/");
    vi.stubEnv("OTEL_EXPORTER_OTLP_HEADERS", "Authorization=Basic%20dGVzdA==");
    const fetchSpy = vi.fn().mockResolvedValue(new Response("", { status: 200 }));
    vi.stubGlobal("fetch", fetchSpy);
    expect(telemetryConfigured()).toBe(true);
    expect(register()).toBe(true);

    await withServerSpan(
      "afd.http.request",
      { "http.request.method": "GET", ok: true, count: 3 },
      async (_tp, record) => {
        record("http.response.status_code", 200);
        return "done";
      },
    );
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    const [url, init] = fetchSpy.mock.calls[0] as [string, RequestInit];
    expect(url).toBe("https://otlp.example.test/otlp/v1/traces");
    expect(init.headers).toEqual({
      Authorization: "Basic dGVzdA==",
      "Content-Type": "application/json",
    });
    const body = JSON.parse(init.body as string);
    expect(body.resourceSpans[0].resource.attributes[0]).toEqual({
      key: "service.name",
      value: { stringValue: "agentsfleet-app" },
    });
    const span = body.resourceSpans[0].scopeSpans[0].spans[0];
    expect(span.name).toBe("afd.http.request");
    expect(span.status.code).toBe(1);

    // Explicit /v1/traces endpoint + rejected export + Error and non-Error throws.
    vi.stubEnv("OTEL_EXPORTER_OTLP_ENDPOINT", "https://otlp.example.test/v1/traces");
    fetchSpy.mockRejectedValue(new Error("collector down"));
    await expect(
      withServerSpan("afd.fail.error", {}, async () => {
        throw new TypeError("boom");
      }),
    ).rejects.toThrow("boom");
    await expect(
      withServerSpan("afd.fail.string", {}, async () => {
        throw "raw-fail";
      }),
    ).rejects.toBe("raw-fail");
    expect(fetchSpy).toHaveBeenCalledTimes(3);
    expect((fetchSpy.mock.calls[1] as [string])[0]).toBe("https://otlp.example.test/v1/traces");
  });
});
