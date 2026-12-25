// What a person reads when the daemon refuses a request. A problem body carries
// two sentences: `user_message`, one curated sentence per code, and `detail`,
// which only the refusal itself could write.
//
// For a request the person can correct, the curated sentence is the same
// whatever was wrong ("That request wasn't valid"), so it says nothing to act
// on. The detail names the field and its rule, and the app keeps no copy of
// that rule, so the detail is what is shown.

import { z } from "zod";

/** The parts of the daemon's RFC 7807 problem body a refusal is read from. */
export const ProblemSchema = z.object({
  user_message: z.string().optional(),
  detail: z.string().optional(),
  title: z.string().optional(),
  error_code: z.string().optional(),
});
export type Refusal = z.infer<typeof ProblemSchema>;

/** `INVALID_REQUEST` and `PAYLOAD_TOO_LARGE` in `rustd/crates/foundation/af_core/src/error_code/request.rs`. */
const CORRECTABLE: ReadonlySet<string | undefined> = new Set(["UZ-REQ-001", "UZ-REQ-002"]);

/** Whether the daemon refused what the person typed, so its message names the field and its rule. */
export function isCorrectable(code: string | undefined): boolean {
  return CORRECTABLE.has(code);
}

/** The daemon's sentence for the person, or undefined when it wrote none for them. */
export function refusalSentence({ user_message: curated, detail, error_code: code }: Refusal): string | undefined {
  return isCorrectable(code) ? detail ?? curated : curated;
}

/** The same, falling back to the diagnostic text where a surface has nothing better to say. */
export function refusalText(refusal: Refusal): string | undefined {
  return refusalSentence(refusal) ?? refusal.detail ?? refusal.title;
}
