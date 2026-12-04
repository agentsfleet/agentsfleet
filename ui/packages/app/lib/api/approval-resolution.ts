import type { ApprovalDecision } from "./approvals-types";
import { z } from "zod";
import { APPROVAL_DECISION } from "./approvals-types";

const Receipt = z.object({
  gate_id: z.string().min(1), action_id: z.string().min(1),
  outcome: z.enum(["approved", "denied", "answered", "timed_out", "archived"]),
  resolved_at: z.iso.datetime({offset: true}), resolved_by: z.string().min(1),
});
export type RecordedApproval = z.infer<typeof Receipt> & {resolved_by_name?: string};
export type ApprovalIdentity = {workspace_id: string; fleet_id: string; gate_id: string; action_id?: string};
export type CheckedApproval = {kind: "open"; status: "pending" | "timed_out"} | {kind: "decided"; receipt: RecordedApproval};
const GateStatus = z.object({
  workspace_id: z.string(), fleet_id: z.string(), gate_id: z.string().min(1), action_id: z.string().min(1),
  status: z.string(), resolved_at: z.string().nullable(), resolved_by: z.string(), resolved_by_name: z.string().optional(),
});

/** The deadline can pass without a decision. Only a recorded receipt closes the request. */
export function checkedApproval(value: unknown, identity: ApprovalIdentity): CheckedApproval | null {
  const parsed = GateStatus.safeParse(value);
  if (!parsed.success) return null;
  const row = parsed.data;
  if (row.workspace_id !== identity.workspace_id || row.fleet_id !== identity.fleet_id || row.gate_id !== identity.gate_id ||
      (identity.action_id !== undefined && row.action_id !== identity.action_id)) return null;
  if (row.resolved_at === null) {
    return (row.status === "pending" || row.status === "timed_out") && row.resolved_by === ""
      ? {kind: "open", status: row.status} : null;
  }
  const receipt = Receipt.safeParse({...row, outcome: row.status});
  return receipt.success ? {kind: "decided", receipt: {...receipt.data, resolved_by_name: row.resolved_by_name}} : null;
}
const Outcome = z.discriminatedUnion("kind", [
  z.object({kind: z.literal("resolved"), data: Receipt}),
  z.object({kind: z.literal("already_resolved"), data: Receipt.extend({error_code: z.literal("UZ-APPROVAL-006"), detail: z.string()})}),
]);

const EXPECTED = {[APPROVAL_DECISION.APPROVE]: "approved", [APPROVAL_DECISION.DENY]: "denied", [APPROVAL_DECISION.ANSWER]: "answered"} as const;

/** A successful transport alone cannot confirm which request was decided. */
export function confirmedApprovalResolution(value: unknown, gateId: string, decision: ApprovalDecision): z.infer<typeof Outcome> | null {
  const parsed = Outcome.safeParse(value);
  if (!parsed.success || parsed.data.data.gate_id !== gateId) return null;
  const expected = EXPECTED[decision];
  if (parsed.data.kind === "resolved" && parsed.data.data.outcome !== expected) return null;
  return parsed.data;
}
