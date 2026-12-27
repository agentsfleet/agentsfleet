import { describe, expect, it } from "vitest";
import { MAX_RATE_NANOS, nanosToUsdPerMtok } from "./admin-model-library-types";

describe("exact catalogue money", () => {
  it.each([
    ["0", "0"], ["0.006", "6000000"], ["0.015", "15000000"], ["0.0375", "37500000"],
    ["0.0625", "62500000"], ["0.075", "75000000"], ["0.125", "125000000"], ["0.1875", "187500000"],
    ["0.000000001", "1"], ["9223372036.854775807", "9223372036854775807"],
  ])("displays %s from %s nanos exactly", (usd, nanos) => {
    expect(nanosToUsdPerMtok(nanos)).toBe(usd);
  });
  it("trims trailing decimal zeros", () => {
    expect(nanosToUsdPerMtok("150000000")).toBe("0.15");
  });
  it.each(["", "-1", "1.5", "01", "NaN"])("refuses malformed nanos %s", (value) => {
    expect(() => nanosToUsdPerMtok(value)).toThrow(RangeError);
  });
  it("refuses amounts above the signed 64-bit ceiling", () => {
    expect(() => nanosToUsdPerMtok(String(MAX_RATE_NANOS + 1n))).toThrow("maximum integer nanos");
  });
});
