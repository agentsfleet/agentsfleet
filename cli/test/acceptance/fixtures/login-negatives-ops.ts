/**
 * Slice-owned helpers for `login-negatives.spec.ts`.
 *
 * The shared fixtures (cli.js, …) cover spawning; these helpers cover the credentials.json
 * assertions the negative-path spec needs and are NOT shared with other
 * slices — they live here so the spec stays under the file-length cap
 * without editing any shared fixture.
 *
 * On-disk schema note: the credentials.json record uses snake_case keys
 * (`token` / `refresh_token` / `expires_at` / `issuer` / `client_id` /
 * `saved_at` / `api_url`) — see `src/lib/state.ts` + `src/services/credentials.ts`.
 * The record type below mirrors that wire shape exactly; using a camelCase key
 * here would always read `undefined` and make assertions pass for the wrong reason.
 */

import fs from "node:fs/promises";

// `credentials.json` is the on-disk auth record `Credentials.saveAccessToken`
// writes; the device-flow + direct-token + piped-stdin paths all funnel
// through it. Mirrors the filename `lifecycle-after-login.spec.ts` reads.
export const CREDENTIALS_FILENAME = "credentials.json";

// `logout` clears credentials by overwriting the record with a null token
// (it does NOT unlink the file — see `clearCredentials` in src/lib/state.ts).
// The post-logout assertion therefore checks token-emptiness, not absence.
export interface CredentialsRecord {
  readonly token: string | null;
  readonly refresh_token?: string | null;
  readonly expires_at?: number | null;
  readonly issuer?: string | null;
  readonly client_id?: string | null;
  readonly saved_at?: number | null;
  readonly api_url?: string | null;
}

// Returns the parsed credentials.json, or null when the file is absent.
export async function readCredentials(
  credentialsPath: string,
): Promise<CredentialsRecord | null> {
  try {
    const raw = await fs.readFile(credentialsPath, "utf8");
    return JSON.parse(raw) as CredentialsRecord;
  } catch {
    return null;
  }
}

// True iff credentials.json exists on disk, without parsing it.
export async function credentialsExist(credentialsPath: string): Promise<boolean> {
  try {
    await fs.stat(credentialsPath);
    return true;
  } catch {
    return false;
  }
}

// True iff credentials.json holds a non-empty token. `logout` overwrites the
// file with `{ token: null }` rather than deleting it, so the post-logout
// contract is "no usable token persisted", not "file gone".
export async function credentialHasToken(credentialsPath: string): Promise<boolean> {
  const record = await readCredentials(credentialsPath);
  return typeof record?.token === "string" && record.token.length > 0;
}
