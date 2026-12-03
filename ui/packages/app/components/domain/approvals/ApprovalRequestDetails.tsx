"use client";

import type { SummaryApproval } from "./use-fleet-approval";
import { useId } from "react";
import { Label, Textarea, Time } from "@agentsfleet/design-system";
import { APPROVAL_GATE_TYPE, APPROVAL_STATUS } from "@/lib/api/approvals-types";
import { FleetPayloadDisclosure } from "../activity/messages/FleetPayloadDisclosure";
import { AccessRequest } from "./AccessRequest";

type Props = {gate: SummaryApproval; pending: boolean; decided: boolean; reason: string; onReasonChange: (value: string) => void};

export function ApprovalRequestDetails({gate, pending, decided, reason, onReasonChange}: Props) {
  const reasonId = useId();
  const access = gate.gate_type === APPROVAL_GATE_TYPE.ACCESS;
  return <>
    <p className="wrap-anywhere">{gate.tool_name} · {gate.action_name}</p>
    {gate.blast_radius ? <p className="wrap-anywhere text-muted-foreground">{gate.blast_radius}</p> : null}
    {access ? <AccessRequest gate={gate} /> : null}
    {gate.detail ? <p className="wrap-anywhere">{gate.detail}</p> : null}
    {!decided && !gate.hostAccess && gate.status === APPROVAL_STATUS.TIMED_OUT ? <p className="text-muted-foreground">Deadline passed</p> : null}
    {!decided && gate.expires_at ? <p className="text-eyebrow text-muted-foreground">{gate.hostAccess ? "Respond by" : "Deadline"} <Time value={gate.expires_at} /></p> : null}
    {gate.evidence && Object.keys(gate.evidence).length > 0 ? <FleetPayloadDisclosure json={JSON.stringify(gate.evidence)} inline /> : null}
    {!decided && (access || gate.gate_type === APPROVAL_GATE_TYPE.QUESTION) ? <div className="space-y-md">
      <Label htmlFor={reasonId}>Reason (optional)</Label>
      <Textarea id={reasonId} value={reason} onChange={event => onReasonChange(event.currentTarget.value)} rows={2} disabled={pending} />
    </div> : null}
  </>;
}
