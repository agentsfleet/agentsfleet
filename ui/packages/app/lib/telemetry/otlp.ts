// Zero-dependency OTLP/HTTP JSON span exporter for Next.js server routes & SSR.
// Emits W3C Trace Context spans to Grafana Tempo (`service.name = agentsfleet-app`)
// when `OTEL_EXPORTER_OTLP_ENDPOINT` is configured; pure no-op otherwise.

import { after } from "next/server";
import { DEFAULT_APPROVAL_READ_TIMEOUT_MS } from "@/lib/api/timeout-defaults";

export type SpanAttributes = Record<string, string | number | boolean>;

export interface OtlpConfig {
  readonly endpoint: string | null;
  readonly headers: Readonly<Record<string, string>>;
}

type SpanRecord = {
  traceId: string;
  spanId: string;
  parentSpanId?: string;
  name: string;
  kind: number;
  startTimeUnixNano: string;
  endTimeUnixNano: string;
  attributes: Array<{ key: string; value: { stringValue?: string; intValue?: string; boolValue?: boolean } }>;
  status: { code: number; message?: string };
};

const SERVICE_NAME = "agentsfleet-app";
const SPAN_KIND_CLIENT = 3;
const STATUS_CODE_OK = 1;
const STATUS_CODE_ERROR = 2;
const HEX = "0123456789abcdef";
const TRACE_ID_LEN = 32;
const SPAN_ID_LEN = 16;
const NS_PER_MS = 1_000_000n;
// Bounded by the shared short read timeout (`DEFAULT_APPROVAL_READ_TIMEOUT_MS`)
// so background `after()` telemetry flushes never outlive a serverless grace window.
const EXPORT_TIMEOUT_MS = DEFAULT_APPROVAL_READ_TIMEOUT_MS;
const TRACEPARENT_RE = /^00-([0-9a-f]{32})-([0-9a-f]{16})-[0-9a-f]{2}$/;
const ZERO_TRACE_ID = "00000000000000000000000000000000";
const ZERO_SPAN_ID = "0000000000000000";

class OtlpExporter {
  #config: OtlpConfig;

  constructor(env: Record<string, string | undefined>) {
    this.#config = resolveOtlpConfig(env);
  }

  reload(env: Record<string, string | undefined>): OtlpConfig {
    this.#config = resolveOtlpConfig(env);
    return this.#config;
  }

  configured(): boolean {
    return this.#config.endpoint !== null;
  }

  send(span: SpanRecord): void {
    const { endpoint, headers } = this.#config;
    if (!endpoint) return;
    try {
      const payload = JSON.stringify({
        resourceSpans: [{
          resource: { attributes: [{ key: "service.name", value: { stringValue: SERVICE_NAME } }] },
          scopeSpans: [{ scope: { name: SERVICE_NAME }, spans: [span] }],
        }],
      });
      const flush = () =>
        fetch(endpoint, {
          method: "POST",
          headers,
          body: payload,
          signal: AbortSignal.timeout(EXPORT_TIMEOUT_MS),
        }).then((res) => res.body?.cancel()).catch(() => undefined);
      try {
        after(flush);
      } catch {
        void flush();
      }
    } catch {
      return;
    }
  }
}

const exporter = new OtlpExporter(process.env);

/** Parses `OTEL_EXPORTER_OTLP_HEADERS` (`key=value,key2=value2`) safely without throwing on raw `%`. */
export function parseOtlpHeaders(raw: string | undefined): Record<string, string> {
  if (!raw) return {};
  const headers: Record<string, string> = {};
  for (const pair of raw.split(",")) {
    const eq = pair.indexOf("=");
    if (eq <= 0) continue;
    const key = pair.slice(0, eq).trim();
    const value = pair.slice(eq + 1).trim();
    if (key && value) headers[key] = safeDecode(value);
  }
  return headers;
}

/** Parses OTLP environment variables once into a frozen configuration object. */
export function resolveOtlpConfig(env: Record<string, string | undefined>): OtlpConfig {
  const raw = env.OTEL_EXPORTER_OTLP_ENDPOINT?.trim();
  const trimmed = raw ? raw.replace(/\/+$/, "") : "";
  const endpoint = trimmed
    ? (trimmed.endsWith("/v1/traces") ? trimmed : `${trimmed}/v1/traces`)
    : null;
  const parsed = parseOtlpHeaders(env.OTEL_EXPORTER_OTLP_HEADERS);
  const filtered: Record<string, string> = {};
  for (const [key, value] of Object.entries(parsed)) {
    if (key.toLowerCase() !== "content-type") filtered[key] = value;
  }
  const headers = Object.freeze({
    ...filtered,
    "Content-Type": "application/json",
  });
  return Object.freeze({ endpoint, headers });
}

/** Re-reads OTLP env vars into the exporter cache (for tests mutating `process.env`). */
export function reloadOtlpConfig(): OtlpConfig {
  return exporter.reload(process.env);
}

/** Hook for Next.js `instrumentation.ts` startup registration. */
export function telemetryConfigured(): boolean {
  return exporter.configured();
}

/**
 * Wraps an outbound server call in a W3C trace span, providing the matching
 * `traceparent` header so `agentsfleetd` links its server span as a child.
 * When `parentTraceparent` is provided and valid, inherits its `traceId` and
 * records its `spanId` as `parentSpanId`.
 */
export async function withServerSpan<T>(
  name: string,
  attrs: SpanAttributes,
  fn: (traceparent: string, recordAttr: (key: string, value: string | number | boolean) => void) => Promise<T>,
  parentTraceparent?: string,
): Promise<T> {
  const parent = parseParent(parentTraceparent);
  const traceId = parent?.traceId ?? randomHex(TRACE_ID_LEN);
  const spanId = randomHex(SPAN_ID_LEN);
  const traceparent = `00-${traceId}-${spanId}-01`;
  const startNs = BigInt(Date.now()) * NS_PER_MS;
  const collected: SpanAttributes = { ...attrs };
  const recordAttr = (key: string, value: string | number | boolean) => { collected[key] = value; };
  const base = {
    traceId,
    spanId,
    ...(parent ? { parentSpanId: parent.spanId } : {}),
    name,
    kind: SPAN_KIND_CLIENT,
    startTimeUnixNano: startNs.toString(),
  };
  try {
    const result = await fn(traceparent, recordAttr);
    exporter.send({
      ...base,
      endTimeUnixNano: (BigInt(Date.now()) * NS_PER_MS).toString(),
      attributes: encodeAttributes(collected),
      status: { code: STATUS_CODE_OK },
    });
    return result;
  } catch (error) {
    exporter.send({
      ...base,
      endTimeUnixNano: (BigInt(Date.now()) * NS_PER_MS).toString(),
      attributes: encodeAttributes(collected),
      status: { code: STATUS_CODE_ERROR, message: error instanceof Error ? error.name : "error" },
    });
    throw error;
  }
}

function safeDecode(value: string): string {
  try {
    return decodeURIComponent(value);
  } catch {
    return value;
  }
}

function parseParent(raw: string | undefined): { traceId: string; spanId: string } | null {
  if (!raw) return null;
  const trimmed = raw.trim();
  if (!TRACEPARENT_RE.test(trimmed)) return null;
  const traceId = trimmed.slice(3, 35);
  const spanId = trimmed.slice(36, 52);
  if (traceId === ZERO_TRACE_ID || spanId === ZERO_SPAN_ID) return null;
  return { traceId, spanId };
}

function randomHex(length: number): string {
  const bytes = new Uint8Array(length);
  crypto.getRandomValues(bytes);
  let out = "";
  for (const byte of bytes) out += HEX[byte % HEX.length];
  return out;
}

function encodeAttributes(attrs: SpanAttributes) {
  return Object.entries(attrs).map(([key, value]) => {
    if (typeof value === "number") return { key, value: { intValue: String(Math.trunc(value)) } };
    if (typeof value === "boolean") return { key, value: { boolValue: value } };
    return { key, value: { stringValue: value } };
  });
}
