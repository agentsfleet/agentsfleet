import { describe, expect, it } from "vitest";
import { EMPTY_VALUE, PRICE_UNKNOWN, formatRatePerMtok, formatContextTokens, formatRatesPerMtok, modelLabel } from "./display";

describe("model display", () => {
  it("keeps catalogue names and exact custom identifiers", () => {
    expect(modelLabel("accounts/fireworks/models/glm-5p3-flash", "GLM 5.3 Flash")).toBe("GLM 5.3 Flash");
    expect(modelLabel("custom/provider-name:latest")).toBe("custom/provider-name:latest");
    expect(modelLabel("exact-id", null)).toBe("exact-id");
  });
  it("formats exact context integers and marks absent values", () => {
    expect(formatContextTokens(1_048_576)).toBe("1,048,576");
    expect(formatContextTokens(200_000)).toBe("200,000");
    expect(formatContextTokens(512)).toBe("512");
    expect(formatContextTokens(undefined)).toBe(EMPTY_VALUE);
    expect(formatRatesPerMtok(null)).toBe(PRICE_UNKNOWN);
  });

  it.each([
    ["0.006", "6000000"], ["0.015", "15000000"], ["0.0375", "37500000"], ["0.075", "75000000"],
    ["0.125", "125000000"], ["0.1875", "187500000"], ["0.000000001", "1"],
  ])("keeps the exact rate %s visible", (rate, nanos) => {
    expect(formatRatesPerMtok({
      input_nanos_per_mtok: "150000000",
      cached_input_nanos_per_mtok: nanos,
      output_nanos_per_mtok: "500000000",
    })).toBe(`0.15 / ${rate} / 0.50`);
  });
});

it("keeps unknown and int64 prices exact", () => {
  expect(formatRatePerMtok(null)).toBe(PRICE_UNKNOWN);
  expect(formatRatePerMtok("9223372036854775807")).toBe("9223372036.854775807");
});
