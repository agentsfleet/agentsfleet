/**
 * The Clerk Backend API request every acceptance fixture shares. A failed
 * request throws a `ClerkRequestError` carrying the status and Clerk's error
 * codes, with the caller's secrets replaced in Clerk's response body, so a
 * fixture failure never prints a password or ticket in CI logs.
 */

import { Option, Schema } from "effect";

import { CLERK_API_BASE } from "./constants.ts";

type ClerkMethod = "GET" | "POST" | "PATCH";

/**
 * How long one Clerk Backend API request, its body included, may take. Indy named 10 s
 * (Dec 14, 2026): calls measured 0.4-0.9 s, and it fires inside the teardown's 20 s budget.
 */
export const CLERK_REQUEST_TIMEOUT_MS = 10_000;
const REDACTED_VALUE = "[REDACTED]";
const ClerkErrorBodySchema = Schema.Struct({ errors: Schema.Array(Schema.Struct({ code: Schema.String })) });

export class ClerkRequestError extends Error {
  readonly status: number;
  readonly codes: ReadonlyArray<string>;

  constructor(method: ClerkMethod, pathSuffix: string, status: number, detail: string) {
    super(`Clerk ${method} ${pathSuffix} → ${status}: ${detail}`);
    this.name = "ClerkRequestError";
    this.status = status;
    this.codes = readErrorCodes(detail);
  }
}

export async function clerkRequest(
  clerkSecret: string,
  method: ClerkMethod,
  pathSuffix: string,
  body?: unknown,
  redactedValues: ReadonlyArray<string> = [],
): Promise<unknown> {
  const res = await fetch(`${CLERK_API_BASE}${pathSuffix}`, {
    method,
    headers: authHeaders(clerkSecret),
    body: body !== undefined ? JSON.stringify(body) : undefined,
    signal: AbortSignal.timeout(CLERK_REQUEST_TIMEOUT_MS),
  });
  if (!res.ok) {
    throw new ClerkRequestError(method, pathSuffix, res.status, redactValues(await res.text(), redactedValues));
  }
  return res.json();
}

export function redactValues(input: string, values: ReadonlyArray<string>): string {
  return values.reduce(
    (redacted, value) => value ? redacted.replaceAll(value, REDACTED_VALUE) : redacted,
    input,
  );
}

function authHeaders(clerkSecret: string): Record<string, string> {
  if (!clerkSecret) throw new Error("clerkSecret missing — pass CLERK_SECRET_KEY explicitly");
  return {
    Authorization: `Bearer ${clerkSecret}`,
    "Content-Type": "application/json",
  };
}

/** Reads the `errors[].code` values from a Clerk error body; any other body has none. */
function readErrorCodes(detail: string): ReadonlyArray<string> {
  let parsed: unknown;
  try {
    parsed = JSON.parse(detail);
  } catch {
    return [];
  }
  const body = Schema.decodeUnknownOption(ClerkErrorBodySchema)(parsed);
  return Option.isSome(body) ? body.value.errors.map((error) => error.code) : [];
}
