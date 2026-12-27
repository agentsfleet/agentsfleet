import { describe, expect, it } from "vitest";
import { isDefiniteRefusal } from "./errors";

describe("isDefiniteRefusal", () => {
  it.each([undefined, 200, 408, 429, 500, 502, 503])("treats status %s as uncertain rather than a definite refusal", (status) => {
    expect(isDefiniteRefusal(status)).toBe(false);
  });

  it.each([400, 401, 403, 404, 409, 413, 422, 499])("treats client refusal %i as a definite refusal", (status) => {
    expect(isDefiniteRefusal(status)).toBe(true);
  });
});
