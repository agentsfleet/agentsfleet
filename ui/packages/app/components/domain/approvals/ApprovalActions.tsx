"use client";

import type { ApprovalDecision } from "@/lib/api/approvals-types";
import type { ApprovalStatus } from "@/lib/api/approvals";
import type { ReactNode } from "react";
import type { RecordedApproval } from "@/lib/api/approval-resolution";
import { useEffect, useState } from "react";
import { Alert, Button, Dialog, DialogContent, DialogHeader, DialogTitle, Time, cn } from "@agentsfleet/design-system";
import { CaretDownIcon, ShieldCheckIcon } from "@phosphor-icons/react/ssr";
import { SUMMARY_ICON, SUMMARY_ROW } from "../shared/summary/summary-row";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import { APPROVAL_DECISION, APPROVAL_GATE_TYPE } from "@/lib/api/approvals-types";
import { useApprovalDecision } from "./use-approval-decision";
import { readApprovalAction } from "@/lib/actions/fleet-approvals";
import { Gate, type SummaryApproval } from "./use-fleet-approval";
import { AccessRequest, useAccessTitle } from "./AccessRequest";
import { FleetPayloadDisclosure } from "../activity/messages/FleetPayloadDisclosure";
import { PersonLabel } from "../shared/identity/PersonLabel";

type Props = {inline: boolean; gate: SummaryApproval; onStart: () => void; onNext: () => void; onResolved: (fleetId: string) => void};

const REQUEST_STATUS: Record<ApprovalStatus, string> = {
  pending: "Pending", timed_out: "Deadline passed", approved: "Approved",
  denied: "Denied", answered: "Answered", archived: "Archived",
};

const DECISION_BUTTON = "approval-choice px-0 py-0 max-summary:min-h-11";

function DecisionReceipt({receipt, onNext}: {receipt: RecordedApproval; onNext: () => void}) {
  return <><output className="block text-label">Request {receipt.outcome.replaceAll("_", " ")}.</output>
    <p className="text-eyebrow text-muted-foreground">Decided <Time value={receipt.resolved_at} /> by <PersonLabel actor={receipt.resolved_by} name={receipt.resolved_by_name ?? ""} /></p>
    <Button variant="ghost" size="sm" onClick={onNext}>Check remaining requests</Button></>;
}

/**
 * Approval is the decision itself; the action remains in this fleet's conversation.
 * An expired deadline leaves the recorded request actionable.
 */
export function ApprovalActions({inline, gate, onStart, onNext, onResolved}: Props) {
  const [open, setOpen] = useState(false);
  const [receipt, setReceipt] = useState<RecordedApproval | null>(null);
  const {pending, checking, locked, feedback, error, resolve, checkStatus} = useApprovalDecision(gate, result => {setReceipt(result); onResolved(gate.fleet_id);});
  const accessTitle = useAccessTitle(gate);
  const check = <Button variant="ghost" size="sm" onClick={() => void checkStatus()} disabled={pending} aria-busy={checking}>
    <span data-chat-loading={checking}>{checking ? "Checking status…" : "Check status"}</span></Button>;
  if (feedback.kind === "inaccessible") return <><Alert variant="destructive">{feedback.message}</Alert>{check}</>;
  const disabled = pending || locked;
  const status = feedback.kind === "open" ? feedback.status : gate.status;
  const access = gate.gate_type === APPROVAL_GATE_TYPE.ACCESS;
  const title = (access && accessTitle) || gate.proposed_action || `${gate.tool_name}:${gate.action_name}`;
  const decide = (decision: ApprovalDecision) => {onStart(); void resolve(decision, "");};
  const deny = access && <Button variant="ghost" size="compact" className={DECISION_BUTTON} disabled={disabled} aria-busy={pending}
    onClick={() => decide(APPROVAL_DECISION.DENY)}><span>Deny</span></Button>;
  const evidence = gate.evidence && Object.keys(gate.evidence).length > 0 ? JSON.stringify(gate.evidence) : null;
  const body = <div className="space-y-md py-sm text-label leading-label">
      {access ? <AccessRequest gate={gate} /> : <>
        <p className="wrap-anywhere">{gate.tool_name} · {gate.action_name}</p>
        {gate.blast_radius && <p className="wrap-anywhere text-muted-foreground">{gate.blast_radius}</p>}
      </>}
      {gate.detail && <p className="wrap-anywhere">{gate.detail}</p>}
      {!receipt && gate.expires_at && <p className="text-eyebrow leading-eyebrow text-muted-foreground">Deadline <Time value={gate.expires_at} /></p>}
      {!access && evidence && <FleetPayloadDisclosure json={evidence} inline />}
      {feedback.kind === "open" ? <output className="block text-label">This request is still awaiting a decision.</output> : null}
      {receipt ? <DecisionReceipt receipt={receipt} onNext={onNext} /> :
        <div className="flex flex-wrap gap-md">
          <Button variant="ghost" size="compact" className={DECISION_BUTTON} disabled={disabled} aria-busy={pending}
            onClick={() => decide(APPROVAL_DECISION.APPROVE)}><span className="approve">Approve</span></Button>
          {deny}
        </div>}
      {pending && !checking ? <output data-chat-loading="true">Sending decision…</output> : null}
      {error ? <><Alert variant="destructive" className="wrap-anywhere px-lg py-md">{error}</Alert>{check}</> : null}
      {access && evidence && <FleetPayloadDisclosure label="Request details" json={evidence} />}
    </div>;
  return <ApprovalDisclosure inline={inline} gateId={gate.gate_id} title={title} decided={receipt !== null}
    status={receipt?.outcome ?? status} locked={locked} open={open} onToggle={setOpen} body={body} />;
}

function ApprovalDisclosure({inline, gateId, title, decided, status, locked, open, onToggle, body}: {
  inline: boolean; gateId: string; title: string; decided: boolean; status: ApprovalStatus; locked: boolean;
  open: boolean; onToggle: (open: boolean) => void; body: ReactNode;
}) {
  if (inline) return <div tabIndex={-1} data-approval-gate={gateId}>
    <p className="flex items-start gap-sm text-conversation leading-conversation font-semibold">
      <ShieldCheckIcon className={SUMMARY_ICON} aria-hidden="true" /><span className="min-w-0 wrap-anywhere">{title}</span>
    </p>
    {body}
  </div>;
  return <details className="group/approval" open={open} data-approval-gate={gateId} onToggle={event => onToggle(event.currentTarget.open)}>
    <summary onKeyDown={panOverflowLabel} className={cn(SUMMARY_ROW, "min-h-9 list-none cursor-pointer rounded-chip py-sm text-label leading-label focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring max-summary:min-h-11 pointer-coarse:min-h-11")}>
      <ShieldCheckIcon className={SUMMARY_ICON} aria-hidden="true" />
      <OverflowLabel className="min-w-0 flex-1 font-medium" title={title}>{title}</OverflowLabel>
      <span className={cn("shrink-0 whitespace-nowrap text-eyebrow", decided ? "text-muted-foreground" : "text-(--provider-amber)")}>{locked ? "Unconfirmed" : REQUEST_STATUS[status]}</span>
      <CaretDownIcon size={14} aria-hidden="true" className="shrink-0 text-muted-foreground group-open/approval:rotate-180" />
    </summary>
    {open ? body : null}
  </details>;
}

/** A second request may not be the one currently shown in chat. Read only the selected gate. */
export function AccessReview({workspace, fleet, gateId, close, reload}: {
  workspace: string; fleet: string; gateId: string; close: () => void; reload: () => void;
}) {
  const [gate, setGate] = useState<SummaryApproval | null | undefined>(undefined);
  useEffect(() => {
    let active = true;
    void readApprovalAction(workspace, gateId).then(result => {
      if (!active) return;
      const parsed = Gate.safeParse(result.ok ? result.data : null);
      const row = parsed.data;
      setGate(row && row.gate_id === gateId && row.workspace_id === workspace &&
        row.fleet_id === fleet && row.gate_type === APPROVAL_GATE_TYPE.ACCESS ? row : null);
    }).catch(() => {if (active) setGate(null);});
    return () => {active = false;};
  }, [workspace, fleet, gateId]);
  return <Dialog open onOpenChange={close}>
    <DialogContent className="ph-no-capture ph-no-record max-h-[90dvh] overflow-y-auto" aria-describedby={undefined}>
      <DialogHeader><DialogTitle>Review access request</DialogTitle></DialogHeader>
      {gate === undefined ? <output>Reading request…</output> : gate === null ? <>
        <Alert>The request is no longer available or could not be verified.</Alert>
        <Button onClick={() => {reload(); close();}}>Refresh access</Button>
      </> : <ApprovalActions inline gate={gate} onStart={() => {}} onNext={close} onResolved={reload} />}
    </DialogContent>
  </Dialog>;
}
