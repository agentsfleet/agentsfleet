import type { Locator, Page } from "@playwright/test";
import type { ApprovalGate } from "@/lib/api/approvals";
import { expect } from "@playwright/test";
import { APPROVAL_GATE_TYPE } from "@/lib/api/approvals-types";
import { workspaceHref } from "./nav";

type Card = Pick<ApprovalGate, "gate_id" | "gate_type" | "proposed_action" | "evidence">;

/** What a person clicks on an access card, and the sentence the card answers with. */
export const CARD_DECISION = {
  approve: {button: "Approve", outcome: "Request approved."},
  deny: {button: "Deny", outcome: "Request denied."},
} as const;
export type CardDecision = (typeof CARD_DECISION)[keyof typeof CARD_DECISION];

/** Opens the fleet's chat at its inline approval card. */
export async function openFleetRequest(page: Page, workspaceId: string, fleetId: string, gate: Card, timeoutMs: number): Promise<Locator> {
  const request = page.getByRole("log", {name: "Chat"}).locator(`[data-approval-gate="${gate.gate_id}"]`);
  const title = request.getByText(expectedCardTitle(gate), {exact: true});
  if (!(await title.isVisible().catch(() => false))) {
    await page.goto(`${workspaceHref(workspaceId, `fleets/${fleetId}`)}#fleet-approvals`);
  }
  await expect(title).toBeVisible({timeout: timeoutMs});
  return request;
}

/** One click on the fleet's own card, and the card saying what was decided. */
export async function decideFleetRequest(
  page: Page, workspaceId: string, fleetId: string, gate: Card, decision: CardDecision, timeoutMs: number,
  opened?: Locator,
): Promise<void> {
  const request = opened ?? await openFleetRequest(page, workspaceId, fleetId, gate, timeoutMs);
  await request.getByRole("button", {name: decision.button, exact: true}).click();
  await expect(request.getByText(decision.outcome, {exact: true})).toBeVisible({timeout: timeoutMs});
  await expect(request.getByRole("button", {name: decision.button, exact: true})).toHaveCount(0);
}

function expectedCardTitle(gate: Card): string {
  const service = gate.evidence?.service;
  if (gate.gate_type === APPROVAL_GATE_TYPE.ACCESS && typeof service === "string" && service.length > 0) {
    return `Restore ${service} access?`;
  }
  return gate.proposed_action;
}
