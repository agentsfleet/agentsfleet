// Server-side transport timeout defaults with optional positive-integer
// environment overrides. Keeps every proxy and upstream fetch bounded without
// forcing a redeploy when an operator tunes hosting timeouts.

import {
  DEFAULT_APPROVAL_READ_TIMEOUT_MS,
  DEFAULT_PROXY_READ_TIMEOUT_MS,
  DEFAULT_PROXY_WRITE_TIMEOUT_MS,
  DEFAULT_STREAM_HANDSHAKE_TIMEOUT_MS,
  DEFAULT_STREAM_ROTATION_MS,
} from "./timeout-defaults";

export interface ApiTimeouts {
  readonly streamHandshakeMs: number;
  readonly streamRotationMs: number;
  readonly approvalReadMs: number;
  readonly proxyReadMs: number;
  readonly proxyWriteMs: number;
}

// Node timers and AbortSignal.timeout clamp or throw past signed 32-bit ms.
const MAX_TIMEOUT_MS = 2_147_483_647;

export {
  DEFAULT_APPROVAL_READ_TIMEOUT_MS,
  DEFAULT_PROXY_READ_TIMEOUT_MS,
  DEFAULT_PROXY_WRITE_TIMEOUT_MS,
  DEFAULT_STREAM_HANDSHAKE_TIMEOUT_MS,
  DEFAULT_STREAM_ROTATION_MS,
};

export function resolveApiTimeouts(env: Record<string, string | undefined>): ApiTimeouts {
  return Object.freeze({
    streamHandshakeMs: positiveIntEnv(env.AGENTSFLEET_STREAM_HANDSHAKE_TIMEOUT_MS, DEFAULT_STREAM_HANDSHAKE_TIMEOUT_MS),
    streamRotationMs: positiveIntEnv(env.AGENTSFLEET_STREAM_ROTATION_MS, DEFAULT_STREAM_ROTATION_MS),
    approvalReadMs: positiveIntEnv(env.AGENTSFLEET_APPROVAL_READ_TIMEOUT_MS, DEFAULT_APPROVAL_READ_TIMEOUT_MS),
    proxyReadMs: positiveIntEnv(env.AGENTSFLEET_PROXY_READ_TIMEOUT_MS, DEFAULT_PROXY_READ_TIMEOUT_MS),
    proxyWriteMs: positiveIntEnv(env.AGENTSFLEET_PROXY_WRITE_TIMEOUT_MS, DEFAULT_PROXY_WRITE_TIMEOUT_MS),
  });
}

export const API_TIMEOUTS: ApiTimeouts = resolveApiTimeouts(process.env);

export function streamHandshakeTimeoutMs(): number {
  return API_TIMEOUTS.streamHandshakeMs;
}

export function streamRotationMs(): number {
  return API_TIMEOUTS.streamRotationMs;
}

export function approvalReadTimeoutMs(): number {
  return API_TIMEOUTS.approvalReadMs;
}

export function proxyReadTimeoutMs(): number {
  return API_TIMEOUTS.proxyReadMs;
}

export function proxyWriteTimeoutMs(): number {
  return API_TIMEOUTS.proxyWriteMs;
}

function positiveIntEnv(raw: string | undefined, fallback: number): number {
  const trimmed = raw?.trim();
  if (!trimmed || !/^\d+$/.test(trimmed)) return fallback;
  const parsed = Number.parseInt(trimmed, 10);
  return Number.isSafeInteger(parsed) && parsed > 0 && parsed <= MAX_TIMEOUT_MS ? parsed : fallback;
}
