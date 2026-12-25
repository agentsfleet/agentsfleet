"use client";

import type { SummaryApproval } from "./use-fleet-approval";
import { useEffect, useState } from "react";
import { ChatCircleTextIcon } from "@phosphor-icons/react/ssr";
import { Button } from "@agentsfleet/design-system";
import { ApprovalActions } from "./ApprovalActions";
import { useFleetApproval } from "./use-fleet-approval";
import { SummaryDisclosure } from "../shared/summary/SummaryDisclosure";
import { useDisplayedGate } from "./FleetQuestionPresentation";
import { WorkSection } from "../shared/summary/WorkSection";
import { APPROVAL_GATE_TYPE, APPROVAL_STATUS } from "@/lib/api/approvals-types";
import { FleetQuestion, type BindFleetQuestion } from "./FleetQuestion";

type Props = {inline?: boolean; workspaceId: string; fleetId: string; revision: number; count: number; onResolved?: (fleetId: string) => void;
  bindQuestion?: BindFleetQuestion};

export function FleetApprovalSummary({inline = false, workspaceId, fleetId, revision, count, onResolved, bindQuestion}: Props) {
  const {read, retry} = useFleetApproval(workspaceId, fleetId, revision, count);
  const [selected, setSelected] = useState<{gate: SummaryApproval; decided: boolean} | null>(null);
  const inaccessible = read.kind === "inaccessible";
  useEffect(() => {if (inaccessible) setSelected(null);}, [inaccessible]);
  const readGate = read.kind === "ready" ? read.gate : null;
  const gate = inaccessible ? null : selected?.gate ?? readGate;
  const currentGate = selected?.decided ? null : gate;
  const hasAnotherGate = readGate !== null && readGate.gate_id !== gate?.gate_id;
  const pending = currentGate || hasAnotherGate ? true : read.kind === "ready" && !readGate ? false : null;
  useDisplayedGate(currentGate, pending, inline);
  const next = () => {setSelected(null); retry();};
  if (!gate && (read.kind === "ready" || read.kind === "loading" && count === 0)) return null;
  const needsApproval = gate ? !selected?.decided : count > 0;
  const question = gate?.gate_type === APPROVAL_GATE_TYPE.QUESTION;
  const retrying = "retrying" in read && read.retrying;
  const failureLabel = needsApproval ? "Request details unavailable." : "Couldn’t check approval status.";
  const waiting = question ? count - 1 : 0;
  const prompt = gate && question ? <>
    <FleetQuestion key={gate.gate_id} gate={gate} bind={bindQuestion} inline={inline}
      onStart={() => setSelected({gate, decided: false})} onResolved={next} />
    {waiting > 0 && <output className="block text-label text-muted-foreground">
      {waiting === 1 ? "1 more request is waiting. It opens" : `${waiting} more requests are waiting. The next one opens`} once you answer this one.
    </output>}
  </> : null;
  if (inline && prompt) return <section id="fleet-approvals" className="ph-no-capture ph-no-record" aria-label="Question for you">
    <h2 className={gate?.status === APPROVAL_STATUS.TIMED_OUT ? "sr-only" : "my-sm flex items-center gap-md text-conversation font-semibold"}>
      <ChatCircleTextIcon aria-hidden="true" size={16} />Question for you
    </h2>
    {prompt}
  </section>;
  return <WorkSection id="fleet-approvals" className="ph-no-capture ph-no-record" title={question ? "Question for you" : needsApproval ? "Needs your approval" : gate ? "Approval decision" : "Approvals"}
    count={!question && needsApproval && count > 0 ? count : undefined} attention={!question && needsApproval}>
    {prompt ?? (gate ? <ApprovalActions key={gate.gate_id} gate={gate} inline={inline} onStart={() => setSelected({gate, decided: false})} onNext={next}
      onResolved={fleet => {setSelected({gate, decided: true}); if (gate.gate_type === APPROVAL_GATE_TYPE.ACCESS) onResolved?.(fleet);}} /> : read.kind === "loading" ?
      <output className="text-eyebrow text-muted-foreground" data-chat-loading="true">Reading request…</output> :
      <SummaryDisclosure label={retrying ? "Checking approval status…" : failureLabel}>
        {read.kind === "inaccessible" ? <p>{read.status === 401 ? "Reload this page to sign in again."
          : "Switch accounts or ask your workspace owner for approval access."}</p> :
        <Button variant="ghost" size="sm" onClick={retrying ? undefined : retry} aria-disabled={retrying} aria-busy={retrying}>
          <span data-chat-loading={retrying}>{retrying ? "Checking…" : "Try again"}</span>
        </Button>}
      </SummaryDisclosure>)}
  </WorkSection>;
}
