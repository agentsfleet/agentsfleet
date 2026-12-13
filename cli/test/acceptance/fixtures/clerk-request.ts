/**
 * The Clerk Backend API request every acceptance fixture shares. A failed
 * request's error carries Clerk's response body with the caller's secrets
 * replaced, so a fixture failure never prints a password or ticket in CI logs.
 */

import { CLERK_API_BASE } from "./constants.ts";

type ClerkMethod = "GET" | "POST" | "PATCH";

const REDACTED_VALUE = "[REDACTED]";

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
    const detail = redactValues(await res.text(), redactedValues);
    throw new Error(`Clerk ${method} ${pathSuffix} → ${res.status}: ${detail}`);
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
