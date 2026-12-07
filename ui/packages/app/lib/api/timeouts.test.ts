import { describe, expect, it } from "vitest";
import {
  API_TIMEOUTS,
  DEFAULT_APPROVAL_READ_TIMEOUT_MS,
  DEFAULT_PROXY_READ_TIMEOUT_MS,
  DEFAULT_PROXY_WRITE_TIMEOUT_MS,
  DEFAULT_STREAM_HANDSHAKE_TIMEOUT_MS,
  DEFAULT_STREAM_ROTATION_MS,
  approvalReadTimeoutMs,
  proxyReadTimeoutMs,
  proxyWriteTimeoutMs,
  resolveApiTimeouts,
  streamHandshakeTimeoutMs,
  streamRotationMs,
} from "./timeouts";

describe("API transport timeouts", () => {
  it("returns built-in defaults when env overrides are unset", () => {
    expect(Object.isFrozen(API_TIMEOUTS)).toBe(true);
    expect(streamHandshakeTimeoutMs()).toBe(DEFAULT_STREAM_HANDSHAKE_TIMEOUT_MS);
    expect(streamRotationMs()).toBe(DEFAULT_STREAM_ROTATION_MS);
    expect(approvalReadTimeoutMs()).toBe(DEFAULT_APPROVAL_READ_TIMEOUT_MS);
    expect(proxyReadTimeoutMs()).toBe(DEFAULT_PROXY_READ_TIMEOUT_MS);
    expect(proxyWriteTimeoutMs()).toBe(DEFAULT_PROXY_WRITE_TIMEOUT_MS);
  });

  it("honors positive integer environment overrides and ignores invalid values", () => {
    const resolved = resolveApiTimeouts({
      AGENTSFLEET_STREAM_HANDSHAKE_TIMEOUT_MS: "12000",
      AGENTSFLEET_STREAM_ROTATION_MS: "180000",
      AGENTSFLEET_APPROVAL_READ_TIMEOUT_MS: "5000",
      AGENTSFLEET_PROXY_READ_TIMEOUT_MS: "15000",
      AGENTSFLEET_PROXY_WRITE_TIMEOUT_MS: "45000",
    });

    expect(Object.isFrozen(resolved)).toBe(true);
    expect(resolved.streamHandshakeMs).toBe(12_000);
    expect(resolved.streamRotationMs).toBe(180_000);
    expect(resolved.approvalReadMs).toBe(5_000);
    expect(resolved.proxyReadMs).toBe(15_000);
    expect(resolved.proxyWriteMs).toBe(45_000);

    for (const bad of ["0", "-10", "abc", "12.5", "   ", "9999999999", "9".repeat(400)]) {
      expect(resolveApiTimeouts({ AGENTSFLEET_PROXY_READ_TIMEOUT_MS: bad }).proxyReadMs).toBe(
        DEFAULT_PROXY_READ_TIMEOUT_MS,
      );
    }
  });
});
