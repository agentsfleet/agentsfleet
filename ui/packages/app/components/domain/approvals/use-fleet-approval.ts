"use client";

import { useEffect, useState } from "react";
import { z } from "zod";
import { Hostname } from "@/lib/api/fleet-detail";
import { APPROVAL_GATE_TYPE, APPROVAL_STATUS } from "@/lib/api/approvals-types";
import { listApprovalsAction } from "@/lib/actions/fleet-approvals";

const HostEvidence = z.object({
  kind: z.literal("host"), service: Hostname,
  redirect: z.object({tool: z.literal("web_fetch"), from_host: Hostname, to_host: Hostname}).nullish(),
}).refine(evidence => !evidence.redirect || evidence.redirect.to_host === evidence.service);

export type SummaryApproval = z.infer<typeof Gate> & {hostAccess?: z.infer<typeof HostEvidence>};
type ApprovalRead = {kind: "loading"} | {kind: "ready"; gate: SummaryApproval | null}
  | {kind: "failed"; retrying: boolean} | {kind: "inaccessible"; status: 401 | 403; retrying: boolean};
const Gate = z.object({gate_id: z.string().min(1), workspace_id: z.string(), fleet_id: z.string(), action_id: z.string().min(1).optional(),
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
      const gate = parsed.success ? safeGate(parsed.data[0]) : undefined;
      if (gate === undefined || gate && (gate.workspace_id !== workspaceId || gate.fleet_id !== fleetId)) {
        setRead({kind: "failed", retrying: false}); return;
      }
      setRead({kind: "ready", gate});
    }).catch(() => {if (current) setRead({kind: "failed", retrying: false});});
    return () => {current = false;};
  }, [workspaceId, fleetId, revision, count, retryRevision]);
  return {read, retry: () => {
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

// A host approval displays only the grant target and the verified redirect's
// hostnames, including its supporting evidence. Payloads may contain URLs.
function safeGate(gate?: z.infer<typeof Gate>): SummaryApproval | null | undefined {
  if (!gate) return null;
  if (gate.gate_type !== APPROVAL_GATE_TYPE.ACCESS || gate.evidence?.kind !== "host") return gate;
  const parsed = HostEvidence.safeParse(gate.evidence);
  if (!parsed.success) return undefined;
  const host = parsed.data;
  return {...gate, hostAccess: host, evidence: host, tool_name: "request_access", action_name: host.service,
    proposed_action: `Allow ${gate.fleet_name || "this fleet"} to reach ${host.service}?`, blast_radius: "", detail: ""};
}
