import type {Page} from "@playwright/test";
import {equal, ok} from "node:assert/strict";
import {FLEET_DETAIL, FLEET_ID, WORKSPACE} from "@/tests/helpers/fleet-fixtures";
import {SCHEDULE_TURN} from "@/tests/helpers/schedule-activity";
import {savedToolTrace} from "@fixtures/fleet-tool-cases";
import {capture} from "../evidence";
import {checkNeutralInk, checkQuestionNeutral, DOCUMENT, ink, load, mount} from "../reference";
import {check, onPage, type Surface} from "./harness";

export function errorTiers(surface: Surface) {
  const {options: {output, reference}, theme, probe} = surface;
  return check(surface, {
    home: "chat-outcomes",
    id: "three-tier-error-model",
    title: "Three-tier error model (recovered, amber attention, waiting question, red failure & retry demotion)",
    expected: "Tier 1 recovered calls neutral/green header + amber details (zero red); Tier 2 attention/approval/cancel/policy in amber, and an old question that waits with no expiry; Tier 3 red only on latest unresolved failure, muted row after confirmed retry (not repeated text).",
  }, async (page, r) => {
    await mount(page, reference);
    await load(page, DOCUMENT + "#chat-outcomes", theme);
    await referenceTiers(page, surface);
    r.reference = await capture(page.locator("#chat-outcomes"), output, r.key, "reference");
    if (probe) r.actual = await onPage(surface, 1440, (app) => appTiers(app, probe, surface, r.key));
    return "Tier 1 amber/green, Tier 2 amber, Tier 3 red verified" +
      (probe ? " + React recovered amber, non-retry preservation, and waiting question verified" : "");
  });
}

async function referenceTiers(page: Page, {colors}: Surface) {
  // Tier 1: a recovered group has a green checkmark, amber detail inside, and zero red.
  const recovered = page.locator("#chat-outcomes");
  const groups = recovered.locator("details.tool-example-group");
  ok(await groups.count(), "The recovered turn shows no tool group");
  for (const group of await groups.all()) {
    const icon = group.locator(":scope > summary > i[data-icon='check-circle']");
    equal(await ink(icon), colors.success, "Recovered group checkmark must be green");
    await group.locator(":scope > summary").press("Enter");
  }
  const states = recovered.locator('.tool-example-row[data-state="Recovered"] .row-state');
  ok(await states.count(), "Expected recovered tool rows across groups");
  equal(await ink(states.first()), colors.attention, "Recovered row status must be warm amber");
  equal(await recovered.locator('[data-status="fleet_error"], .model-failure').count(), 0, "Recovered turn must contain zero red failure elements");

  // Tier 2: policy refusal, cancellation, pending question, pending approval in amber.
  for (const text of ["Shared memory access wasn’t granted. I used the local notes.", "You stopped this turn.", "Waiting for your reply"]) {
    const line = page.locator("#chat-attention").getByText(text, {exact: true});
    equal(await ink(line), colors.attention, `Tier 2 '${text}' must be warm amber`);
  }
  const approval = page.locator("#restore-write-request .inline-chat-label");
  await checkNeutralInk(approval, "Approval prompt");
  equal(await ink(approval.getByText("Pending", {exact: true})), colors.attention, "Pending approval must use warm amber");

  // Tier 3: an unresolved failure is red.
  equal(await ink(page.locator("#chat-retry .model-failure")), colors.failure, "Unresolved failure must be red");
}

const turn = (id: string, fields: object) => ({
  ...SCHEDULE_TURN,
  turn_id: id,
  fleet_id: FLEET_ID,
  actor: "steer:fixture-owner",
  event_type: "chat",
  request_json: JSON.stringify({message: "Verify Linkwarden title fix"}),
  ...fields,
});
const FAILED = turn("0199a801-1000-7000-8000-0000000000f1", {
  status: "fleet_error",
  response_text: "",
  failure_label: "provider_timeout",
  failure_detail: "The model timed out.",
  tool_calls: null,
});
// The same words again are a new request, not a confirmed retry.
const REPEATED = turn("0199a801-1000-7000-8000-0000000000f2", {
  status: "processed",
  response_text: "Second independent turn with identical text.",
  tool_calls: savedToolTrace([
    {name: "run_command", label: "Ran command", arguments: {command_line: "pnpm test"}, output: ["fail"], status: "failed", exitCode: 1},
    {name: "run_command", label: "Ran command", arguments: {command_line: "pnpm test --runInBand"}, output: ["pass"], status: "succeeded", exitCode: 0},
  ]),
});
const OLD_QUESTION = {
  gate_id: "old-title-question",
  fleet_id: FLEET_ID,
  fleet_name: "Chat outcomes",
  workspace_id: WORKSPACE,
  action_id: "ask-punctuation",
  tool_name: "ask_user",
  action_name: "ask",
  gate_type: "question",
  status: "pending",
  proposed_action: "Should saved titles keep punctuation?",
  evidence: {},
  blast_radius: "",
  detail: "",
  created_at: "2023-01-01T00:00:00Z",
  resolved_at: null,
  resolved_by: "",
  resolved_by_name: "",
};

async function appTiers(app: Page, probe: string, {colors, options, theme}: Surface, key: string) {
  const answer = (url: string, items: object[]) =>
    app.route(url, (route) => route.fulfill({json: {items, total: items.length, next_cursor: null}}));
  await answer("**/fleets*", [{...FLEET_DETAIL, name: "Chat outcomes"}]);
  await answer(`**/fleets/${FLEET_ID}/messages?*`, [FAILED, REPEATED]);
  await answer(`**/workspaces/${WORKSPACE}/approvals*`, [OLD_QUESTION]);
  await load(app, `${probe}/w/${WORKSPACE}/fleets/${FLEET_ID}?restoreChat=1&approvalRoute=1&acceptanceFleet=Chat%20outcomes`, theme);
  const chat = app.getByRole("log", {name: "Chat"});
  await chat.getByRole("alert").first().waitFor();
  equal(await chat.getByText("Previous attempt stopped — retried and succeeded below").count(), 0, "Repeated message text alone must not demote an earlier failure");

  // A recovered call keeps its note for the opened row, in amber.
  await chat.getByRole("button", {name: /^Tool activity:/}).last().press("Enter");
  const row = chat.locator('li[data-state="recovered"]').first();
  await row.getByRole("button", {expanded: false}).press("Enter");
  equal(await ink(row.getByText(/Exit 1 \(recovered\)/)), colors.attention, "React recovered tool note must be warm amber");

  // An old question waits like a new one: neutral prompt, no expiry, starters that focus the composer.
  await checkQuestionNeutral(chat);
  equal(await chat.getByText(/expired|deadline/i).count(), 0, "React question must name no expiry");
  await chat.getByRole("button", {name: "My preference…", exact: true}).click();
  const composer = app.locator('[data-aui-composer-type="thread"] textarea');
  ok(await composer.evaluate((el) => el === document.activeElement), "React question starter must focus composer");
  equal(await composer.inputValue(), "My preference is ", "React question starter must begin the reply");
  return capture(chat.locator('[data-role="assistant"]').last(), options.output, key, "target");
}
