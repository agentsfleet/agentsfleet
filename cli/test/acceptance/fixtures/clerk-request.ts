/**
 * The Clerk Backend API request every acceptance fixture shares. A failed
 * request throws a `ClerkRequestError` carrying the status and Clerk's error
 * codes, with the caller's secrets replaced in Clerk's response body, so a
 * fixture failure never prints a password or ticket in CI logs.
 */

import { CLERK_API_BASE } from "./constants.ts";

type ClerkMethod = "GET" | "POST" | "PATCH";

const REDACTED_VALUE = "[REDACTED]";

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
  if (typeof parsed !== "object" || parsed === null || !("errors" in parsed) || !Array.isArray(parsed.errors)) return [];
  return parsed.errors.flatMap((error: unknown) =>
    typeof error === "object" && error !== null && "code" in error && typeof error.code === "string" ? [error.code] : []);
}
