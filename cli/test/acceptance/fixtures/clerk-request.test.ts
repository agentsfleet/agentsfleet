import { afterEach, beforeEach, describe, expect, it, spyOn } from "bun:test";

import { CLERK_REQUEST_TIMEOUT_MS, ClerkRequestError, clerkRequest, redactValues } from "./clerk-request.ts";
import { CLERK_REVOKE_BUDGET_MS } from "./constants.ts";

// A fixture decides "already gone" from these codes, so a body that only looks
// like Clerk's error must yield none rather than a code it never carried.
const NOT_FOUND = 404;

describe("ClerkRequestError", () => {
  it.each([
    ["text that is not JSON", "unavailable"],
    ["a JSON null", "null"],
    ["a JSON string", "\"resource_not_found\""],
    ["an object without errors", "{}"],
    ["errors that are not an array", "{\"errors\":{\"code\":\"resource_not_found\"}}"],
    ["entries without a string code", "{\"errors\":[{\"code\":7},{},null]}"],
  ])("reads no codes from %s", (_shape, detail) => {
    expect(new ClerkRequestError("POST", "/sessions/sess_x/revoke", NOT_FOUND, detail).codes).toEqual([]);
  });

  it("reads every code Clerk's error body carries", () => {
    const detail = JSON.stringify({ errors: [{ code: "resource_not_found" }, { code: "form_param_missing" }] });
    const error = new ClerkRequestError("POST", "/sessions/sess_x/revoke", NOT_FOUND, detail);
    expect(error.codes).toEqual(["resource_not_found", "form_param_missing"]);
    expect(error.status).toBe(NOT_FOUND);
    expect(error.name).toBe("ClerkRequestError");
  });
});

describe("clerkRequest", () => {
  let originalFetch: typeof globalThis.fetch;

  beforeEach(() => {
    originalFetch = globalThis.fetch;
    // A Clerk that never answers: the request ends only when its signal aborts.
    globalThis.fetch = Object.assign(
      (_input: Parameters<typeof fetch>[0], init?: Parameters<typeof fetch>[1]): Promise<Response> =>
        new Promise<Response>((_resolve, reject) => {
          const signal = init?.signal;
          if (!signal) return;
          if (signal.aborted) reject(signal.reason);
          signal.addEventListener("abort", () => reject(signal.reason));
        }),
      { preconnect: originalFetch.preconnect },
    );
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
  });

  it("ends a request Clerk never answers with the timeout's TimeoutError", async () => {
    const timedOut = new DOMException("The operation timed out.", "TimeoutError");
    const timeout = spyOn(AbortSignal, "timeout").mockReturnValue(AbortSignal.abort(timedOut));
    try {
      const caught = await clerkRequest("fixture-clerk-secret", "GET", "/domains").catch((error: unknown) => error);
      expect(caught).toBe(timedOut);
      expect(timeout).toHaveBeenCalledWith(CLERK_REQUEST_TIMEOUT_MS);
    } finally {
      timeout.mockRestore();
    }
  });

  it("times one request out inside the teardown's whole revoke budget", () => {
    expect(CLERK_REQUEST_TIMEOUT_MS).toBeLessThan(CLERK_REVOKE_BUDGET_MS);
  });
});

describe("redactValues", () => {
  it("replaces every copy of each value and skips empty ones", () => {
    expect(redactValues("pw=hunter2; again hunter2", ["hunter2", ""])).toBe("pw=[REDACTED]; again [REDACTED]");
  });
});
