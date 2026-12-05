"use client";

import type { ApprovalDecision } from "@/lib/api/approvals-types";
import type { ApprovalStatus } from "@/lib/api/approvals";
import type { ReactNode } from "react";
import type { RecordedApproval } from "@/lib/api/approval-resolution";
import type { SummaryApproval } from "./use-fleet-approval";
import { useId, useState } from "react";
import { Alert, Button, Label, Textarea, Time, cn } from "@agentsfleet/design-system";
import { CaretDownIcon, ShieldCheckIcon } from "@phosphor-icons/react/ssr";
import { SUMMARY_ICON, SUMMARY_ROW } from "../shared/summary/summary-row";
import { OverflowLabel, panOverflowLabel } from "@/components/shared/OverflowLabel";
import { APPROVAL_DECISION, APPROVAL_GATE_TYPE } from "@/lib/api/approvals-types";
import { useApprovalDecision } from "./use-approval-decision";
import { ApprovalRequestDetails } from "./ApprovalRequestDetails";
import { PersonLabel } from "../shared/identity/PersonLabel";

type Props = {inline: boolean; gate: SummaryApproval; onStart: () => void; onNext: () => void; onResolved: (fleetId: string) => void};

const REQUEST_STATUS: Record<ApprovalStatus, string> = {
  pending: "Pending", timed_out: "Deadline passed", approved: "Approved",
  denied: "Denied", answered: "Answered", archived: "Archived",
};

const BUTTON = "min-h-11 summary:min-h-10";
const SECONDARY_BUTTON = `${BUTTON} border-border`;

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
  const answerId = useId();
  const [open, setOpen] = useState(false);
  const [receipt, setReceipt] = useState<RecordedApproval | null>(null);
  const [reason, setReason] = useState("");
  const [answer, setAnswer] = useState("");
  const {pending, checking, locked, feedback, error, resolve, checkStatus} = useApprovalDecision(gate, result => {setReceipt(result); onResolved(gate.fleet_id);});
  const check = <Button variant="ghost" size="sm" onClick={() => void checkStatus()} disabled={pending} aria-busy={checking}>
    {checking ? "Checking status…" : "Check status"}</Button>;
  if (feedback.kind === "inaccessible") return <><Alert variant="destructive">{feedback.message}</Alert>{check}</>;
  const disabled = pending || locked;
  const status = feedback.kind === "open" ? feedback.status : gate.status;
  const title = gate.proposed_action || `${gate.tool_name}:${gate.action_name}`;
  const question = gate.gate_type === APPROVAL_GATE_TYPE.QUESTION;
  const access = gate.gate_type === APPROVAL_GATE_TYPE.ACCESS;
  const decide = (decision: ApprovalDecision, text: string) => {onStart(); void resolve(decision, text);};
  const deny = (question || access) && <Button variant="outline" className={SECONDARY_BUTTON} disabled={disabled} aria-busy={pending}
    onClick={() => decide(APPROVAL_DECISION.DENY, reason)}>{question ? "Dismiss" : "Deny"}</Button>;
  const body = <div className="space-y-md py-sm text-label leading-label">
      <ApprovalRequestDetails gate={gate} inline={inline} pending={pending} decided={receipt !== null} reason={reason} onReasonChange={setReason} />
      {feedback.kind === "open" ? <output className="block text-label">This request is still awaiting a decision.</output> : null}
      {receipt ? <DecisionReceipt receipt={receipt} onNext={onNext} /> : question ?
        <div className="space-y-md">
          <Label htmlFor={answerId}>Your answer</Label>
          <Textarea id={answerId} value={answer} onChange={event => setAnswer(event.currentTarget.value)} rows={2} disabled={pending} />
          <div className="grid grid-cols-2 gap-md">
            <Button className={BUTTON} disabled={disabled || !answer.trim()} aria-busy={pending}
              onClick={() => decide(APPROVAL_DECISION.ANSWER, answer)}>Send answer</Button>
            {deny}
          </div>
        </div> :
        <div className={cn("grid gap-md", access && "grid-cols-2")}>
          <Button className={BUTTON} disabled={disabled} aria-busy={pending}
            onClick={() => decide(APPROVAL_DECISION.APPROVE, reason)}>Approve</Button>
          {deny}
        </div>}
      {error ? <><Alert variant="destructive" className="wrap-anywhere px-lg py-md">{error}</Alert>{check}</> : null}
    </div>;
  return <ApprovalDisclosure inline={inline} gateId={gate.gate_id} title={title} decided={receipt !== null}
    status={receipt?.outcome ?? status} locked={locked} open={open} onToggle={setOpen} body={body} />;
}

function ApprovalDisclosure({inline, gateId, title, decided, status, locked, open, onToggle, body}: {
  inline: boolean; gateId: string; title: string; decided: boolean; status: ApprovalStatus; locked: boolean;
  open: boolean; onToggle: (open: boolean) => void; body: ReactNode;
}) {
  if (inline) return <div data-approval-gate={gateId}>
    <p className="flex items-start gap-sm text-label font-semibold">
      <ShieldCheckIcon className={SUMMARY_ICON} aria-hidden="true" /><span className="min-w-0 wrap-anywhere">{title}</span>
    </p>
    {body}
  </div>;
  return <details className="group/approval" open={open} data-approval-gate={gateId} onToggle={event => onToggle(event.currentTarget.open)}>
    <summary onKeyDown={panOverflowLabel} className={cn(SUMMARY_ROW, "min-h-9 list-none cursor-pointer rounded-chip py-sm text-label leading-label focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-ring max-summary:min-h-11 pointer-coarse:min-h-11")}>
      <ShieldCheckIcon className={SUMMARY_ICON} aria-hidden="true" />
      <OverflowLabel className="min-w-0 flex-1 font-medium" title={title}>{title}</OverflowLabel>
      <span className={cn("shrink-0 whitespace-nowrap text-eyebrow", decided ? "text-muted-foreground" : "text-warning")}>{locked ? "Unconfirmed" : REQUEST_STATUS[status]}</span>
      <CaretDownIcon size={14} aria-hidden="true" className="shrink-0 text-muted-foreground group-open/approval:rotate-180" />
    </summary>
    {open ? body : null}
  </details>;
}
