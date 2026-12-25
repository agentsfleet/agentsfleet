import type { ActionResult } from "@/lib/actions/with-token";
import { isCorrectable } from "@/lib/api/refusal";

type Failure = Extract<ActionResult<unknown>, {ok: false}>;
const errors: Record<string, string> = {
  "UZ-MCP-001": "This server is no longer available.",
  "UZ-MCP-002": "This slug is already in use. Choose a different one.",
  "UZ-MCP-003": "Use a public HTTPS endpoint.",
  "UZ-MCP-004": "Choose an available workspace secret.",
  "UZ-MCP-005": "Connection failed. Check the endpoint and retry.",
};
export function failure(result: Failure) {
  if (result.status === 412 || result.status === 428) return "This server changed elsewhere. Review its current settings before trying again.";
  // The daemon names the field and its rule; the form keeps no copy of either.
  if (isCorrectable(result.errorCode) && result.error) return result.error;
  // Only the daemon knows every rule an address has to pass, its length included.
  const sentence = (result.errorCode === "UZ-MCP-003" && result.error) || (result.errorCode && errors[result.errorCode]);
  return sentence ? `${sentence} (${result.errorCode})` : "Couldn’t complete the request. Try again.";
}
