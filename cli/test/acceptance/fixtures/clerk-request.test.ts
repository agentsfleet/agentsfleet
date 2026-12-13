import { describe, expect, it } from "bun:test";

import { ClerkRequestError, redactValues } from "./clerk-request.ts";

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

describe("redactValues", () => {
  it("replaces every copy of each value and skips empty ones", () => {
    expect(redactValues("pw=hunter2; again hunter2", ["hunter2", ""])).toBe("pw=[REDACTED]; again [REDACTED]");
  });
});
