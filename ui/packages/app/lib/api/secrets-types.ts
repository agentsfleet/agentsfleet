import type {Secret, SecretFleet} from "./secrets";

// Secret kinds, keyed off the server's `kind` discriminator. The string
// values are verbatim with `Kind::as_str` / `Classified::kind_str` in
// `afd_vault` (cross-runtime parity).
export const SECRET_KIND = {
  provider_key: "provider_key",
  custom_endpoint: "custom_endpoint",
  custom_secret: "custom_secret",
  platform_key: "platform_key",
  webhook_secret: "webhook_secret",
  connection: "connection",
  encryption_key: "encryption_key",
  unplaceable: "unplaceable",
} as const;

export type SecretKind = (typeof SECRET_KIND)[keyof typeof SECRET_KIND];

export const SIGN_IN_SHAPE = {
  token: "token",
  basic: "basic",
  headers: "headers",
} as const;

export type SignInShape = (typeof SIGN_IN_SHAPE)[keyof typeof SIGN_IN_SHAPE];

/** The recorded fleets, or `null` when access was not served or is not the served shape. */
export function fleetAccessOf(secret: Secret): SecretFleet[] | null {
  const served: unknown = secret.available_to;
  if (!Array.isArray(served)) return null;
  const fleets = served.filter((fleet): fleet is SecretFleet => typeof fleet?.id === "string" && typeof fleet?.name === "string" && fleet.name !== "");
  return fleets.length === served.length ? fleets : null;
}
