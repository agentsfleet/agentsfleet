import { describe, expect, it } from "vitest";
import { ApiError, isDefiniteRefusal } from "./errors";

describe("isDefiniteRefusal", () => {
  it.each([undefined, 200, 408, 429, 500, 502, 503])("treats status %s as uncertain rather than a definite refusal", (status) => {
    expect(isDefiniteRefusal(status)).toBe(false);
  });

  it.each([400, 401, 403, 404, 409, 413, 422, 499])("treats client refusal %i as a definite refusal", (status) => {
    expect(isDefiniteRefusal(status)).toBe(true);
  });
});

describe("ApiError", () => {
  it("is instanceof ApiError and Error", () => {
    const e = new ApiError("not found", 404, "UZ-001");
    expect(e).toBeInstanceOf(ApiError);
    expect(e).toBeInstanceOf(Error);
    expect(e.name).toBe("ApiError");
  });

  it("carries status, code, and message", () => {
    const e = new ApiError("conflict", 409, "UZ-AGT-020");
    expect(e.status).toBe(409);
    expect(e.code).toBe("UZ-AGT-020");
    expect(e.message).toBe("conflict");
  });

  it("carries optional requestId", () => {
    const e = new ApiError("err", 500, "UZ-500", "req_abc");
    expect(e.requestId).toBe("req_abc");
  });

  it("requestId is undefined when not provided", () => {
    const e = new ApiError("err", 500, "UZ-500");
    expect(e.requestId).toBeUndefined();
  });
});
