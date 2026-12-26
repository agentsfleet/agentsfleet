/**
 * presentError — single entry point for dashboard error rendering.
 *
 * Every "Failed to <verb>" fallback in the TSX layer should route through
 * here so the operator sees a consistent voice + an actionable next step.
 *
 * Pattern (Captain's call):
 *   - Second person, present tense — "Couldn't delete this Fleet" beats
 *     "Failed to delete Fleet".
 *   - One line, ending on the next action the operator can take.
 *   - The UZ-XXX-NNN code is surfaced for support but never the lead;
 *     callers render it as a small monospaced trailer beneath the title.
 *
 * No localization: this maps to literal strings. A future i18n PR would
 * swap the map values to lookup keys without changing the call sites.
 */

import { ApiError, RETRY_CODE_TIMEOUT } from "@/lib/api/errors";

export const UPLOAD_UNAVAILABLE = "File uploads are temporarily unavailable.";
export const UNCONFIRMED_REQUEST_MESSAGE = "We couldn’t confirm this request. Please try again.";

/** Only typed API failures carry messages intended for the operator. */
export function unexpectedErrorMessage(cause: unknown, action: string): string {
  return presentErrorString({
    action,
    ...(cause instanceof ApiError ? { errorCode: cause.code, message: cause.message } : {}),
  });
}

export interface ErrorInput {
  /** ActionResult.error from a server action, or the thrown Error.message. */
  message?: string;
  /** UZ-XXX-NNN extracted by `withToken` from ApiError.code. */
  errorCode?: string;
  /**
   * What the operator was trying to do, in present-tense lowercase. Used
   * to construct the fallback when no errorCode matches. Examples:
   *   "delete this Fleet", "store the credential", "load more turns".
   */
  action: string;
}

export interface ErrorPresentation {
  /** Operator-first sentence. Sentence case unless a heading slot is used. */
  title: string;
  /** Optional second line — typically the next action. */
  body?: string;
  /** UZ-XXX-NNN to render as a small trailer. */
  code?: string;
}

interface CodeEntry {
  title: string;
  body?: string;
}

// Curated map. Add codes here as the dashboard surfaces them — every entry
// needs to read like a colleague telling you what happened, not a CLI
// traceback. The fallback at the bottom of presentError handles unmapped
// codes gracefully, so this list grows organically.
//
// `CURATED_ERROR_CODES` (below) is the public-facing key list — exported so
// the invariant test in errors.test.ts iterates the live set instead of a
// hand-typed shadow that goes stale the next time someone adds an entry.
//
// Every code that CAN be backend-authored now carries its friendly copy as
// `user_message` on the RFC 7807 error body (the field of that name on each
// entry in rustd/crates/foundation/af_core/src/problem/) instead of living here —
// client.ts/approvals.ts prefer it automatically, no call-site changes
// needed. What's left below is exactly the set that can't be: codes minted
// client-side that never round-trip to a real backend response, plus two
// dead entries kept as-is (see the note below).
const CODE_MAP = {
  // Minted in with-token.ts when no Bearer token exists at all.
  "UZ-AUTH-401": {
    title: "Your session expired",
    body: "Sign in again to keep going.",
  },
  // ALSO minted client-side (lib/actions/require-scope.ts's fail-fast
  // pre-check, before any request reaches the backend) — that path can't
  // read a backend user_message, so this entry has to stay even though
  // UZ-AUTH-022 also has one now for the real-HTTP-403 path.
  "UZ-AUTH-022": {
    title: "You need an additional scope for that",
    body: "Ask an agentsfleet admin to grant the scope this action requires.",
  },
  // Minted in lib/api/client.ts when a caller's timeout signal fires: the
  // backend never answered, so there is no user_message to prefer. The raw
  // ApiError message names the backend path for logs; this entry keeps that
  // path out of what the operator reads.
  [RETRY_CODE_TIMEOUT]: {
    title: "The request timed out",
    body: "The backend took too long to answer. Try again in a moment.",
  },
} as const satisfies Record<string, CodeEntry>;

/** Every code the dashboard currently maps to operator-friendly copy. */
export const CURATED_ERROR_CODES = Object.keys(CODE_MAP) as ReadonlyArray<keyof typeof CODE_MAP>;

// The codes the TS layer mints. `with-token.ts` mints UZ-AUTH-401 when the
// server-side Bearer is null; any future TS-side mint goes here, where
// `satisfies` catches drift between CODE_MAP keys and the minter sites at
// compile time: a minted code always has its copy.
const MINTED_CODES = {
  AUTH_401: "UZ-AUTH-401",
  INSUFFICIENT_SCOPE: "UZ-AUTH-022",
} as const satisfies Record<string, keyof typeof CODE_MAP>;

/**
 * Named lookup for backend error codes the TS layer mints or branches on, so
 * each code string lives in one place. A branched-on code carries its own
 * copy where it is read, and keeps the name of its Rust declaration.
 */
export const ERROR_CODE = {
  ...MINTED_CODES,
  /** A workspace that is not the caller's, and the code an `access_revoked`
   * frame carries. Mirrors `AUTH_FORBIDDEN` in
   * `rustd/crates/foundation/af_core/src/error_code/auth.rs`. */
  AUTH_FORBIDDEN: "UZ-AUTH-001",
  /** A credential the daemon refused at authentication, including a session
   * token that carries no tenant yet. Mirrors `AUTH_UNAUTHORIZED` in
   * `rustd/crates/foundation/af_core/src/error_code/auth.rs`. */
  AUTH_UNAUTHORIZED: "UZ-AUTH-002",
  /** A steer's operation id already names another message. Mirrors
   * `AGENTSFLEET_OPERATION_CONFLICT` in `rustd/crates/foundation/af_core/src/error_code/fleet.rs`. */
  AGENTSFLEET_OPERATION_CONFLICT: "UZ-AGT-016",
  UPLOAD_STORAGE_UNAVAILABLE: "UZ-AGT-028",
  /** The target fleet is absent from this workspace. Mirrors
   * `AGENTSFLEET_NOT_FOUND` in `rustd/crates/foundation/af_core/src/error_code/fleet.rs`. */
  AGENTSFLEET_NOT_FOUND: "UZ-AGT-009",
  /** The target fleet cannot accept new work. Mirrors
   * `AGENTSFLEET_NOT_ACTIVE` in `rustd/crates/foundation/af_core/src/error_code/fleet.rs`. */
  AGENTSFLEET_NOT_ACTIVE: "UZ-AGT-012",
} as const;

export function presentError(input: ErrorInput): ErrorPresentation {
  const { errorCode, message, action } = input;
  if (errorCode && Object.hasOwn(CODE_MAP, errorCode)) {
    const entry = CODE_MAP[errorCode as keyof typeof CODE_MAP];
    return { title: entry.title, body: entry.body, code: errorCode };
  }
  // Fallback. If the server gave us a usable message, surface it after the
  // verb-based lead; otherwise fall through to a single-sentence default.
  const trimmed = (message ?? "").trim();
  const lead = `Couldn't ${action}`;
  if (trimmed && !/^failed to/i.test(trimmed)) {
    return { title: `${lead} — ${trimmed.replace(/\.$/, "")}.`, code: errorCode };
  }
  return {
    title: `${lead}. Try again, or check Activity for what blocked it.`,
    code: errorCode,
  };
}

/**
 * Convenience for callers that only need a single string (e.g. the
 * `errorMessage` prop on ConfirmDialog). Joins title + body with `. `.
 *
 * Invariant: every entry in CODE_MAP has a title that does NOT end in
 * terminal punctuation, so we unconditionally insert the period — both
 * the unit test `presentError titles never end in terminal punctuation`
 * and the per-entry tone pass enforce that. A title ending in `.`/`!`/`?`
 * would produce a double-period here; that's intentional load-bearing
 * pressure on the next person adding to CODE_MAP.
 */
export function presentErrorString(input: ErrorInput): string {
  const p = presentError(input);
  if (!p.body) return p.title;
  return `${p.title}. ${p.body}`;
}
