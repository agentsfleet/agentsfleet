// Zero-dependency OTLP/HTTP JSON span exporter for Next.js server routes & SSR.
// Emits W3C Trace Context spans to Grafana Tempo (`service.name = agentsfleet-app`)
// when `OTEL_EXPORTER_OTLP_ENDPOINT` is configured; pure no-op otherwise.

const SERVICE_NAME = "agentsfleet-app";
const SPAN_KIND_CLIENT = 3;
const STATUS_CODE_OK = 1;
const STATUS_CODE_ERROR = 2;
const HEX = "0123456789abcdef";
const TRACE_ID_LEN = 32;
const SPAN_ID_LEN = 16;
const NS_PER_MS = 1_000_000n;
const EXPORT_TIMEOUT_MS = 2_000;

export type SpanAttributes = Record<string, string | number | boolean>;

type SpanRecord = {
  traceId: string;
  spanId: string;
  name: string;
  kind: number;
  startTimeUnixNano: string;
  endTimeUnixNano: string;
  attributes: Array<{ key: string; value: { stringValue?: string; intValue?: string; boolValue?: boolean } }>;
  status: { code: number; message?: string };
};

function randomHex(length: number): string {
  const bytes = new Uint8Array(length);
  crypto.getRandomValues(bytes);
  let out = "";
  for (const byte of bytes) out += HEX[byte % HEX.length];
  return out;
}

/** Parses `OTEL_EXPORTER_OTLP_HEADERS` (`key=value,key2=value2`) into a header map. */
export function parseOtlpHeaders(raw: string | undefined): Record<string, string> {
  if (!raw) return {};
  const headers: Record<string, string> = {};
  for (const pair of raw.split(",")) {
    const eq = pair.indexOf("=");
    if (eq <= 0) continue;
    const key = pair.slice(0, eq).trim();
    const value = pair.slice(eq + 1).trim();
    if (key && value) headers[key] = decodeURIComponent(value);
  }
  return headers;
}

function encodeAttributes(attrs: SpanAttributes) {
  return Object.entries(attrs).map(([key, value]) => {
    if (typeof value === "number") return { key, value: { intValue: String(Math.trunc(value)) } };
    if (typeof value === "boolean") return { key, value: { boolValue: value } };
    return { key, value: { stringValue: value } };
  });
}

function tracesEndpoint(): string | null {
  const raw = process.env.OTEL_EXPORTER_OTLP_ENDPOINT?.trim();
  if (!raw) return null;
  const trimmed = raw.replace(/\/+$/, "");
  return trimmed.endsWith("/v1/traces") ? trimmed : `${trimmed}/v1/traces`;
}

function exportSpan(span: SpanRecord): void {
  const url = tracesEndpoint();
  if (!url) return;
  const payload = {
    resourceSpans: [{
      resource: { attributes: [{ key: "service.name", value: { stringValue: SERVICE_NAME } }] },
      scopeSpans: [{ scope: { name: SERVICE_NAME }, spans: [span] }],
    }],
  };
  const headers: Record<string, string> = {
    ...parseOtlpHeaders(process.env.OTEL_EXPORTER_OTLP_HEADERS),
    "Content-Type": "application/json",
  };
  // Fire-and-forget: observability export must never fail or delay user requests.
  void fetch(url, {
    method: "POST",
    headers,
    body: JSON.stringify(payload),
    signal: AbortSignal.timeout(EXPORT_TIMEOUT_MS),
  }).catch(() => undefined);
}

/**
 * Wraps an outbound server call in a W3C trace span, providing the matching
 * `traceparent` header so `agentsfleetd` links its server span as a child.
 */
export async function withServerSpan<T>(
  name: string,
  attrs: SpanAttributes,
  fn: (traceparent: string, recordAttr: (key: string, value: string | number | boolean) => void) => Promise<T>,
): Promise<T> {
  const traceId = randomHex(TRACE_ID_LEN);
  const spanId = randomHex(SPAN_ID_LEN);
  const traceparent = `00-${traceId}-${spanId}-01`;
  const startNs = BigInt(Date.now()) * NS_PER_MS;
  const collected: SpanAttributes = { ...attrs };
  const recordAttr = (key: string, value: string | number | boolean) => { collected[key] = value; };
  try {
    const result = await fn(traceparent, recordAttr);
    exportSpan({
      traceId, spanId, name, kind: SPAN_KIND_CLIENT,
      startTimeUnixNano: startNs.toString(),
      endTimeUnixNano: (BigInt(Date.now()) * NS_PER_MS).toString(),
      attributes: encodeAttributes(collected),
      status: { code: STATUS_CODE_OK },
    });
    return result;
  } catch (error) {
    exportSpan({
      traceId, spanId, name, kind: SPAN_KIND_CLIENT,
      startTimeUnixNano: startNs.toString(),
      endTimeUnixNano: (BigInt(Date.now()) * NS_PER_MS).toString(),
      attributes: encodeAttributes(collected),
      status: { code: STATUS_CODE_ERROR, message: error instanceof Error ? error.name : "error" },
    });
    throw error;
  }
}

/** Hook for Next.js `instrumentation.ts` startup registration. */
export function telemetryConfigured(): boolean {
  return tracesEndpoint() !== null;
}
