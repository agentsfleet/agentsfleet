import { expect } from "@playwright/test";
import { test } from "./fixtures/chat-probe";
import { FLEET_ID, WORKSPACE } from "@/tests/helpers/fleet-fixtures";

// A request waits until a person decides, so one raised long ago still offers
// Approve. The route stands in for the daemon's approval list.
const APPROVALS_PATH = `/backend/v1/workspaces/${WORKSPACE}/approvals`;

test("a request raised years ago still takes a decision and recovers the recorded one", async ({page, chatProbe, isMobile}) => {
  const errors: string[] = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.setViewportSize({width: isMobile ? 390 : 1480, height: 1000});
  const gate = {gate_id: "old-release-approval", fleet_id: FLEET_ID, fleet_name: "Release watch", workspace_id: WORKSPACE,
    action_id: "publish-runner-image", tool_name: "registry", action_name: "publish", gate_type: "destructive_action",
    proposed_action: "Publish runner image", evidence: {}, blast_radius: "Production registry · Release tag", status: "pending",
    detail: "", created_at: "2023-01-01T00:00:00Z",
    resolved_at: null, resolved_by: "", resolved_by_name: ""};
  let listReads = 0;
  await page.route(url => url.pathname === APPROVALS_PATH, route => {
    listReads++;
    return route.fulfill({json: {items: [gate], next_cursor: null}});
  });
  await page.route(url => url.pathname === `${APPROVALS_PATH}/${gate.gate_id}`, route => {
    expect(route.request().method()).toBe("GET");
    return route.fulfill({json: {...gate, status: "denied", resolved_at: new Date().toISOString(), resolved_by: "reviewer", resolved_by_name: "Release reviewer"}});
  });
  await page.goto(`${chatProbe}?visual=1&state=completed&approvalRoute=1`);
  const gateSelector = `[data-approval-gate="${gate.gate_id}"]`;
  const inline = page.getByRole("log", {name: "Chat"}).locator(gateSelector);
  await expect(inline.getByText(gate.proposed_action, {exact: true})).toBeVisible();
  await expect(inline.getByRole("button", {name: "Approve", exact: true})).toBeEnabled();

  const card = page.getByRole("region", {name: "Current work"}).locator(gateSelector);
  await expect(card.getByText(gate.proposed_action, {exact: true})).toBeVisible();
  await expect(card.getByRole("button", {name: "Approve", exact: true})).toBeHidden();
  await expect(card.locator("summary")).toContainText("Pending");
  await card.locator("summary").press("Enter");
  for (const view of [inline, card]) await expect(view).not.toContainText(/expire|deadline/i);
  await expect(card.getByRole("button", {name: "Approve", exact: true})).toBeEnabled();
  await expect(card.getByRole("button", {name: "Deny", exact: true})).toHaveCount(0);
  await expect(card.getByText(gate.blast_radius)).toBeVisible();
  for (const gateView of [inline, card]) {
    const choice = gateView.getByRole("button", {name: "Approve", exact: true});
    const dimensions = await choice.evaluate(button => ({
      height: button.clientHeight, width: button.clientWidth, label: button.querySelector("span")?.clientHeight,
    }));
    expect(dimensions.height).toBeGreaterThanOrEqual(isMobile ? 44 : 36);
    expect(dimensions.width).toBeLessThan(90);
    expect(dimensions.label).toBe(28);
  }
  const initialReads = listReads;
  await card.getByRole("button", {name: "Approve", exact: true}).click();
  await expect(card.locator("summary")).toContainText("Unconfirmed");
  await card.getByRole("button", {name: "Check status"}).click();
  await expect(card.getByText("Request denied.")).toBeVisible();
  await expect(card.getByText("Release reviewer")).toBeVisible();
  await expect(card.getByRole("button", {name: "Check remaining requests"})).toBeVisible();
  expect(listReads).toBe(initialReads);
  expect(errors).toEqual([]);
});
