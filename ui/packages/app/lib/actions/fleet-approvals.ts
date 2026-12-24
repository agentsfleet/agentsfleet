"use server";

import type { ActionResult } from "@/lib/actions/with-token";
import type { ApprovalsListResponse, ListApprovalsOpts, ResolveOutcome } from "@/lib/api/approvals";
import type { ApprovalIdentity, CheckedApproval } from "@/lib/api/approval-resolution";
import { withToken } from "@/lib/actions/with-token";
import { answerApproval as apiAnswerApproval, approveApproval as apiApproveApproval, denyApproval as apiDenyApproval, getApproval, getApprovalStatus, listApprovals as apiListApprovals } from "@/lib/api/approvals";

/** Read fleet approval requests using the current authenticated session. */
export async function listApprovalsAction(
  workspaceId: string,
  opts: ListApprovalsOpts = {},
): Promise<ActionResult<ApprovalsListResponse>> {
  return withToken((token) => apiListApprovals(workspaceId, token, opts));
}

export async function readApprovalAction(workspaceId: string, gateId: string): Promise<ActionResult<unknown>> {
  return withToken(token => getApproval(workspaceId, gateId, token));
}

export async function checkApprovalStatusAction(identity: ApprovalIdentity): Promise<ActionResult<CheckedApproval>> {
  return withToken(token => getApprovalStatus(identity, token));
}

export async function approveApprovalAction(
  workspaceId: string,
  gateId: string,
  reason?: string,
): Promise<ActionResult<ResolveOutcome>> {
  return withToken((t) => apiApproveApproval(workspaceId, gateId, t, reason));
}

export async function denyApprovalAction(
  workspaceId: string,
  gateId: string,
  reason?: string,
): Promise<ActionResult<ResolveOutcome>> {
  return withToken((t) => apiDenyApproval(workspaceId, gateId, t, reason));
}

export async function answerApprovalAction(
  workspaceId: string,
  gateId: string,
  answer: string,
): Promise<ActionResult<ResolveOutcome>> {
  return withToken((t) => apiAnswerApproval(workspaceId, gateId, t, answer));
}
