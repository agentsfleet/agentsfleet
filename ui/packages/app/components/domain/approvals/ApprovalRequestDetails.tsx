"use client";

import type { SummaryApproval } from "./use-fleet-approval";
import { Time } from "@agentsfleet/design-system";
import { APPROVAL_GATE_TYPE } from "@/lib/api/approvals-types";
import { FleetPayloadDisclosure } from "../activity/messages/FleetPayloadDisclosure";
import { AccessRequest } from "./AccessRequest";

type Props = {inline: boolean; gate: SummaryApproval; decided: boolean};

export function ApprovalRequestDetails({inline, gate, decided}: Props) {
  const access = gate.gate_type === APPROVAL_GATE_TYPE.ACCESS;
  return <>
    {inline && access ? null : <p className="wrap-anywhere">{gate.tool_name} · {gate.action_name}</p>}
    {gate.blast_radius ? <p className="wrap-anywhere text-muted-foreground">{gate.blast_radius}</p> : null}
    {access ? <AccessRequest gate={gate} /> : null}
    {gate.detail ? <p className="wrap-anywhere">{gate.detail}</p> : null}
    {!decided && gate.expires_at ? <p className="text-eyebrow text-muted-foreground">Deadline <Time value={gate.expires_at} /></p> : null}
    {gate.evidence && Object.keys(gate.evidence).length > 0 ? <FleetPayloadDisclosure json={JSON.stringify(gate.evidence)} inline /> : null}
  </>;
}
