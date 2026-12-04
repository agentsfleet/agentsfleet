import { expect, it } from "vitest";
import { checkedApproval, confirmedApprovalResolution } from "./approval-resolution";

const receipt = {gate_id: "gate", action_id: "action", outcome: "approved", resolved_at: "2026-11-12T12:00:00Z", resolved_by: "reviewer"};
const identity = {gate_id: "gate", workspace_id: "workspace", fleet_id: "fleet", action_id: "action"};
const recorded = {...identity, status: "approved", resolved_at: receipt.resolved_at, resolved_by: "reviewer", resolved_by_name: "Release reviewer"};

it.each(["pending", "timed_out"])("keeps an unanswered %s gate actionable", status => {
  expect(checkedApproval({...recorded, status, resolved_at: null, resolved_by: ""}, identity)).toEqual({kind: "open", status});
});

it.each(["approved", "denied", "answered", "archived", "timed_out"])("reads the recorded %s outcome and its actual decider", status => {
  expect(checkedApproval({...recorded, status, evidence: {private: true}}, identity)).toEqual({
    kind: "decided", receipt: {...receipt, outcome: status, resolved_by_name: "Release reviewer"},
  });
});

it.each([null, {...recorded, workspace_id: "other"}, {...recorded, fleet_id: "other"}, {...recorded, gate_id: "other"},
  {...recorded, action_id: "other"}, {...recorded, status: "unknown"}, {...recorded, status: "pending"},
  {...recorded, resolved_at: null}, {...recorded, status: "pending", resolved_at: null}, {...recorded, resolved_by: ""},
  {...recorded, resolved_at: "invalid"}])("rejects another gate or an inconsistent recorded state %#", value => {
  expect(checkedApproval(value, identity)).toBeNull();
});

it("accepts the requested decision only for the matching gate", () => {
  const value = {kind: "resolved", data: receipt};
  expect(confirmedApprovalResolution(value, "gate", "approve")).toEqual(value);
  expect(confirmedApprovalResolution(value, "other", "approve")).toBeNull();
  expect(confirmedApprovalResolution(value, "gate", "deny")).toBeNull();
  expect(confirmedApprovalResolution({...value, data: {...receipt, outcome: "denied"}}, "gate", "deny")).not.toBeNull();
});

it("confirms an answer only from an answered receipt", () => {
  const value = {kind: "resolved", data: {...receipt, outcome: "answered"}};
  expect(confirmedApprovalResolution(value, "gate", "answer")).toEqual(value);
  expect(confirmedApprovalResolution(value, "gate", "deny")).toBeNull();
  expect(confirmedApprovalResolution({kind: "resolved", data: receipt}, "gate", "answer")).toBeNull();
});

it.each(["approved", "denied", "answered", "timed_out", "archived"])("accepts a recorded competing terminal outcome: %s", outcome => {
  const value = {kind: "already_resolved", data: {...receipt, outcome, error_code: "UZ-APPROVAL-006", detail: "Already decided"}};
  expect(confirmedApprovalResolution(value, "gate", "deny")).toEqual(value);
});

it.each([null, {}, {kind: "resolved", data: {...receipt, outcome: "pending"}},
  {kind: "already_resolved", data: receipt}, {kind: "already_resolved", data: {...receipt, error_code: "UZ-OTHER", detail: "Conflict"}},
  {kind: "resolved", data: {...receipt, resolved_at: "invalid"}},
])("refuses missing, malformed or nonterminal receipts %#", value => {
  expect(confirmedApprovalResolution(value, "gate", "approve")).toBeNull();
});
