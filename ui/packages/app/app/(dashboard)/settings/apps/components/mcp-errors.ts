import { invalidWorkspace } from "@/lib/apps/workspace";
import { isCorrectable } from "@/lib/api/refusal";
import type { ActionResult } from "@/lib/actions/with-token";

type Failure = Extract<ActionResult<unknown>, {ok: false}>;
const ERRORS = new Map<string, string>([
  ["UZ-MCP-001", "This server is no longer available."],
  ["UZ-MCP-002", "This slug is already in use. Choose a different one."],
  ["UZ-MCP-003", "Use a public HTTPS endpoint."],
  ["UZ-MCP-004", "Enter a token or API key for this server."],
  ["UZ-MCP-005", "Connection failed. Check the endpoint and retry."],
  ["UZ-AUTH-026", "Only organization owners can change Apps & tools."],
]);
export function failure(result: Failure) {
  if (result.error === invalidWorkspace.error) return invalidWorkspace.error;
  if (result.status === 412 || result.status === 428) return "This server changed elsewhere. Review its current settings before trying again.";
  // The daemon names the field and its rule; the form keeps no copy of either.
  if (isCorrectable(result.errorCode) && result.error) return result.error;
  // Only the daemon knows every rule an address has to pass, its length included.
  const sentence = (result.errorCode === "UZ-MCP-003" && result.error) || (result.errorCode ? ERRORS.get(result.errorCode) : undefined);
  return sentence ? `${sentence} (${result.errorCode})` : "Couldn’t complete the request. Try again.";
}
