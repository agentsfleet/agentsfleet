"use client";

import { useEffect, useState } from "react";
import { z } from "zod";
import { APPROVAL_STATUS } from "@/lib/api/approvals-types";
import { listApprovalsAction } from "@/lib/actions/fleet-approvals";

export type SummaryApproval = z.infer<typeof Gate>;
type ApprovalRead = {kind: "loading"} | {kind: "ready"; gate: SummaryApproval | null; revision: number; count: number}
  | {kind: "failed"; retrying: boolean} | {kind: "inaccessible"; status: 401 | 403; retrying: boolean};
export const Gate = z.object({gate_id: z.string().min(1), workspace_id: z.string(), fleet_id: z.string(), action_id: z.string().min(1).optional(),
  fleet_name: z.string().optional(), status: z.enum([APPROVAL_STATUS.PENDING, APPROVAL_STATUS.TIMED_OUT]), gate_type: z.string().optional(), proposed_action: z.string(), tool_name: z.string(), action_name: z.string(), blast_radius: z.string(),
  detail: z.string().optional(), evidence: z.record(z.string(), z.unknown()).optional(), expires_at: z.iso.datetime({offset: true}).optional()});

/** One bounded read per observed gate change. Key the caller by authenticated scope. */
export function useFleetApproval(workspaceId: string, fleetId: string, revision: number, count: number) {
  const [read, setRead] = useState<ApprovalRead>({kind: "loading"});
  const [retryRevision, setRetryRevision] = useState(0);
  useEffect(() => {
    let current = true;
    setRead(previous => startRead(previous, true));
    void listApprovalsAction(workspaceId, {fleetId, status: "pending", limit: 1}).then(result => {
      if (!current) return;
      if (!result.ok) {
        const {status} = result;
        setRead(status === 401 || status === 403 ? {kind: "inaccessible", status, retrying: false} : {kind: "failed", retrying: false});
        return;
      }
      const parsed = z.array(Gate).safeParse(result.data.items);
      const gate = parsed.success ? (parsed.data[0] ?? null) : undefined;
      if (gate === undefined || gate && (gate.workspace_id !== workspaceId || gate.fleet_id !== fleetId)) {
        setRead({kind: "failed", retrying: false}); return;
      }
      setRead({kind: "ready", gate, revision, count});
    }).catch(() => {if (current) setRead({kind: "failed", retrying: false});});
    return () => {current = false;};
  }, [workspaceId, fleetId, revision, count, retryRevision]);
  const staleEmpty = read.kind === "ready" && !read.gate && (read.revision !== revision || read.count !== count);
  const currentRead: ApprovalRead = staleEmpty ? {kind: "loading"} : read;
  return {read: currentRead, retry: () => {
    setRead(previous => startRead(previous, false));
    setRetryRevision(value => value + 1);
  }};
}

function startRead(previous: ApprovalRead, keepGate: boolean): ApprovalRead {
  // Keep an open disclosure mounted so its retry and result stay visible.
  if ("retrying" in previous) return previous.retrying ? previous : {...previous, retrying: true};
  // A live update can arrive while the operator is clicking the verified card.
  if (previous.kind === "loading" || keepGate && previous.gate) return previous;
  return {kind: "loading"};
}
