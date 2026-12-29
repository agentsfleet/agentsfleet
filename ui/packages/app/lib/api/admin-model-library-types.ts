import { MAX_NANOS } from "./nanos";
export { MAX_NANOS as MAX_RATE_NANOS } from "./nanos";

export const NANOS_DECIMAL_PLACES = 9;
const INTEGER_NANOS = /^(?:0|[1-9]\d*)$/;
const INVALID_RATE = "Enter a non-negative decimal with at most nine fractional digits";
const RATE_OVERFLOW = "Price exceeds the maximum integer nanos amount";

export function nanosToUsdPerMtok(nanos: string): string {
  if (!INTEGER_NANOS.test(nanos)) throw new RangeError(INVALID_RATE);
  if (BigInt(nanos) > MAX_NANOS) throw new RangeError(RATE_OVERFLOW);
  const digits = nanos.padStart(NANOS_DECIMAL_PLACES + 1, "0");
  const whole = digits.slice(0, -NANOS_DECIMAL_PLACES);
  const fraction = digits.slice(-NANOS_DECIMAL_PLACES).replace(/0+$/, "");
  return fraction ? `${whole}.${fraction}` : whole;
}
