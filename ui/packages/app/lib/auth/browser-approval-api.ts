import type { ActionResult } from "@/lib/actions/with-token";
import type { ApprovalDecision } from "@/lib/api/approvals-types";
import type { ResolveOutcome } from "@/lib/api/approvals";
import type { ApprovalIdentity, CheckedApproval } from "@/lib/api/approval-resolution";
import { checkedApproval, confirmedApprovalResolution } from "@/lib/api/approval-resolution";
import { DEFAULT_APPROVAL_READ_TIMEOUT_MS, DEFAULT_PROXY_WRITE_TIMEOUT_MS } from "@/lib/api/timeout-defaults";
import { directRequestOrAction, parseDirectProblem, readProblemFields } from "./browser-api";

/** Direct browser -> API approval status check with Server Action fallback. */
export function checkApprovalDirectOrAction(
  identity: ApprovalIdentity,
  fallback: () => Promise<ActionResult<CheckedApproval>>,
): Promise<ActionResult<CheckedApproval>> {
  const path = `/v1/workspaces/${encodeURIComponent(identity.workspace_id)}/approvals/${encodeURIComponent(identity.gate_id)}`;
  return directRequestOrAction(
    path,
    { method: "GET", cache: "no-store", signal: AbortSignal.timeout(DEFAULT_APPROVAL_READ_TIMEOUT_MS) },
    fallback,
    async (res) => {
      if (!res.ok) return parseDirectProblem(res);
      const checked = checkedApproval(await res.json(), identity);
      if (!checked) {
        return {
          ok: false,
          error: "The request status could not be confirmed.",
          status: 502,
          errorCode: "UZ-UNKNOWN",
        };
      }
      return { ok: true, data: checked };
    },
  );
}

/** Direct browser -> API approval decision (approve/deny/answer) with Server Action fallback. */
export function resolveApprovalDirectOrAction(
  workspaceId: string,
  gateId: string,
  decision: ApprovalDecision,
  fields: { reason?: string; answer?: string },
  fallback: () => Promise<ActionResult<ResolveOutcome>>,
): Promise<ActionResult<ResolveOutcome>> {
  const path = `/v1/workspaces/${encodeURIComponent(workspaceId)}/approvals/${encodeURIComponent(gateId)}/${decision}`;
  return directRequestOrAction(
    path,
    {
      method: "POST",
      body: JSON.stringify(fields),
      signal: AbortSignal.timeout(DEFAULT_PROXY_WRITE_TIMEOUT_MS),
    },
    fallback,
    async (res) => {
      const body = await readJsonOrRethrowInterrupt(res);
      if (res.status === 200 || res.status === 409) {
        const outcome = confirmedApprovalResolution(
          { kind: res.status === 200 ? "resolved" : "already_resolved", data: body },
          gateId,
          decision,
        );
        if (outcome) return { ok: true, data: outcome };
        if (res.status === 200) {
          return {
            ok: false,
            error: "The decision could not be confirmed. Review the request's current status before trying again.",
            status: 502,
            errorCode: "UZ-UNKNOWN",
          };
        }
      }
      const err = readProblemFields(body);
      return {
        ok: false,
        error: err.user_message ?? err.detail ?? err.title ?? `Resolve failed: HTTP ${res.status}`,
        status: res.status,
        errorCode: err.error_code ?? "UZ-UNKNOWN",
      };
    },
  );
}

async function readJsonOrRethrowInterrupt(res: Response): Promise<unknown> {
  try {
    return await res.json();
  } catch (cause) {
    if (cause instanceof Error && (cause.name === "AbortError" || cause.name === "TimeoutError")) {
      throw cause;
    }
    return null;
  }
}
