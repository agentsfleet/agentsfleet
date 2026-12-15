"use client";

import type { ApprovalDecision } from "@/lib/api/approvals-types";
import type { ApprovalIdentity, RecordedApproval } from "@/lib/api/approval-resolution";
import { useLayoutEffect, useRef, useState } from "react";
import { answerApprovalAction, approveApprovalAction, checkApprovalStatusAction, denyApprovalAction } from "@/lib/actions/fleet-approvals";
import { checkApprovalDirectOrAction, resolveApprovalDirectOrAction } from "@/lib/auth/browser-approval-api";
import { APPROVAL_DECISION } from "@/lib/api/approvals-types";
import { confirmedApprovalResolution } from "@/lib/api/approval-resolution";
import { presentErrorString } from "@/lib/errors";
import { captureProductEvent } from "@/lib/analytics/posthog";
import { EVENTS } from "@/lib/analytics/events";

type Operation = "deciding" | "checking";
type Feedback = {kind: "idle"} | {kind: "open"; status: "pending" | "timed_out"}
  | {kind: "refused" | "uncertain" | "inaccessible"; message: string};
const UNKNOWN_DECISION = "The decision could not be confirmed. Review the request's current status before trying again.";
const UNKNOWN_STATUS = "Couldn’t confirm this request’s status. Check again before submitting a decision.";
const INACCESSIBLE = "This request is unavailable. Check your sign-in and workspace access.";

function useApprovalOperation(onFailure: (kind: Operation) => void) {
  const [operation, setOperation] = useState<Operation | null>(null);
  const busy = useRef(false);
  const generation = useRef(0);
  useLayoutEffect(() => () => {generation.current += 1;}, []);

  async function run(kind: Operation, perform: (current: () => boolean) => Promise<void>) {
    if (busy.current) return;
    busy.current = true;
    const mine = generation.current;
    const current = () => generation.current === mine;
    setOperation(kind);
    try {
      await perform(current);
    } catch {
      if (current()) onFailure(kind);
    } finally {
      if (current()) {busy.current = false; setOperation(null);}
    }
  }
  return {operation, run};
}

const unconfirmedRead = (previous: Feedback): Feedback =>
  previous.kind === "inaccessible" ? previous : {kind: "uncertain", message: UNKNOWN_STATUS};

function fallbackApprovalAction(workspaceId: string, gateId: string, decision: ApprovalDecision, trimmed: string) {
  if (decision === APPROVAL_DECISION.ANSWER) return answerApprovalAction(workspaceId, gateId, trimmed);
  return (decision === APPROVAL_DECISION.APPROVE ? approveApprovalAction : denyApprovalAction)(workspaceId, gateId, trimmed || undefined);
}

/** The caller keys the component by its signed-in scope and gate. Reads and writes share one in-flight slot. */
export function useApprovalDecision(identity: ApprovalIdentity, onResolved: (receipt: RecordedApproval) => void) {
  const {workspace_id, fleet_id, gate_id, action_id} = identity;
  const [feedback, setFeedback] = useState<Feedback>({kind: "idle"});
  const {operation, run} = useApprovalOperation(kind => setFeedback(kind === "checking" ? unconfirmedRead : {kind: "uncertain", message: UNKNOWN_DECISION}));
  const locked = feedback.kind === "uncertain" || feedback.kind === "inaccessible";

  function checkStatus() {
    return run("checking", async current => {
      const result = await checkApprovalDirectOrAction(
        {workspace_id, fleet_id, gate_id, action_id},
        () => checkApprovalStatusAction({workspace_id, fleet_id, gate_id, action_id}),
      );
      if (!current()) return;
      if (!result.ok) {
        setFeedback(result.status === 401 || result.status === 403 || result.status === 404 ? {kind: "inaccessible", message: INACCESSIBLE} : unconfirmedRead);
        return;
      }
      if (result.data.kind === "open") setFeedback({kind: "open", status: result.data.status});
      else {setFeedback({kind: "idle"}); onResolved(result.data.receipt);}
    });
  }

  async function resolve(decision: ApprovalDecision, text = "") {
    if (locked) return;
    let confirmed: RecordedApproval | undefined;
    await run("deciding", async current => {
      setFeedback({kind: "idle"});
      const trimmed = text.trim();
      const answering = decision === APPROVAL_DECISION.ANSWER;
      const fields = answering ? {answer: trimmed} : trimmed ? {reason: trimmed} : {};
      const result = await resolveApprovalDirectOrAction(
        workspace_id, gate_id, decision, fields,
        () => fallbackApprovalAction(workspace_id, gate_id, decision, trimmed),
      );
      if (!current()) return;
      if (!result.ok) {
        setFeedback(!result.status || result.status === 408 || result.status >= 500
          ? {kind: "uncertain", message: UNKNOWN_DECISION}
          : {kind: "refused", message: presentErrorString({errorCode: result.errorCode, message: result.error, action: `${decision} this request`})});
        return;
      }
      const outcome = confirmedApprovalResolution(result.data, gate_id, decision);
      if (!outcome || (action_id !== undefined && outcome.data.action_id !== action_id)) throw new Error("Unconfirmed approval decision");
      if (outcome.kind === "resolved") captureProductEvent(EVENTS.approval_resolved, {gate_id, decision, has_reason: !answering && trimmed.length > 0});
      confirmed = outcome.data;
      onResolved(confirmed);
    });
    return confirmed;
  }
  return {pending: operation !== null, checking: operation === "checking", locked, feedback,
    error: "message" in feedback ? feedback.message : null, resolve, checkStatus};
}
