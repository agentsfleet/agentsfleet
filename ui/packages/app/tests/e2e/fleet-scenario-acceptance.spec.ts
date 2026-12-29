import { expect, type Page } from "@playwright/test";
import { additionalToolCases, catalogToolCases, configuredToolCases, linkwardenToolCases, preferenceCases, savedToolTrace } from "../../../../../tests/fixtures/fleet-tool-cases";
import { FLEET_DETAIL, WORKSPACE } from "../helpers/fleet-fixtures";
import stories from "../../../../../tests/fixtures/fleets/hitl/conversations.json";
import fleets from "../../../../../tests/fixtures/fleets/hitl/scenarios.json";
import audit from "../../../../../tests/fixtures/fleets/hitl/tool-audit.json";
import tracks from "../../../../../tests/fixtures/fleets/hitl/tracks.json";
import { readPrimeFleets } from "../../../../../tests/fixtures/fleets/prime-fleet";
import { SCHEDULE_TURN } from "../helpers/schedule-activity";
import { test } from "./fixtures/chat-probe";

const prototype = new URL("../../../../../docs/human_app.html", import.meta.url).href;
const primes = readPrimeFleets();
const checks = [
  ...primes.map(prime => ({route: prime.name, name: prime.name, request: prime.first_message, followUps: prime.follow_ups,
    evidence: prime.proves, human: "", related: [] as string[], steps: [] as string[], files: prime.file_cases ?? []})),
  ...tracks.map(track => ({route: "hitl-" + track.id.toLowerCase(), name: track.name, request: track.goal,
    evidence: [track.evidence], followUps: [] as string[], human: track.human,
    related: [track.prime, track.reference], steps: track.steps ?? [], files: []})),
];
const receipts = [
  ...[...catalogToolCases, ...additionalToolCases, ...configuredToolCases].map(tool =>
    ({route: "tool-" + tool.name, name: tool.fleetName, tool, reply: null, hidden: false})),
  ...linkwardenToolCases.map(tool => ({route: tool.caseId, name: tool.fleetName, tool, reply: null, hidden: false})),
  ...preferenceCases.map((preference, index) => ({route: "preference-" + (index + 1), name: preference.fleetName,
    reply: preference.reply, hidden: true, tool: {name: preference.name, prompt: preference.prompt, status: "succeeded",
      label: "", arguments: {text: "private input marker"}, output: ["private output marker"]}})),
];

async function openList(page: Page) {
  const list = page.locator("#workspace-fleets");
  if (!await list.isVisible()) await page.getByRole("button", {name: "Your Fleets", exact: true}).click();
  return list;
}

async function visitFleet(page: Page, route: string, name: string) {
  await page.goto(prototype + "#empty");
  const list = await openList(page);
  const link = list.locator(`[href="#${route}"]`);
  await expect(link).toHaveText(name);
  await link.press("Enter");
  await expect(page).toHaveURL(prototype + "#" + route);
  await expect(list.locator('[aria-current="page"]')).toHaveText(name);
  await expect(page.locator("#page-title")).toHaveText(name);
  return page.locator("#transcript");
}

async function openCase(page: Page, route: string, name: string) {
  const section = fleets.flatMap(fleet => fleet.sections).find(group => group.cases.includes(route));
  if (!section) throw new Error("No section for " + route);
  if (route === "task-replies") return {content: await visitFleet(page, route, name), fleetName: name, embedded: false};
  const tool = receipts.some(receipt => receipt.route === route) || route === "linkwarden-tools";
  const states = section.name === "Chat states";
  const home = tool ? audit.route : states ? "chat-outcomes" : "linkwarden-restore";
  const fleetName = tool ? "Tool walkthrough" : states ? "Chat outcomes" : "Restore and verify";
  const transcript = await visitFleet(page, home, fleetName);
  if (route === home) return {content: transcript, fleetName, embedded: false};
  if (route === "linkwarden-tools") {
    await page.getByRole("link", {name: "Tool catalog"}).click();
    return {content: page.locator("#transcript"), fleetName, embedded: false};
  }
  if (!tool) await transcript.locator(".fleet-example-group > summary").filter({hasText: section.name}).press("Enter");
  const content = transcript.locator(`[data-embedded-case="${route}"]`);
  await expect(content.getByRole("heading", {name, exact: true})).toBeVisible();
  await expect(page).toHaveURL(prototype + "#" + home);
  expect(page.context().pages()).toHaveLength(1);
  return {content, fleetName, embedded: true};
}

test("each named case belongs to exactly one fleet in the compact sidebar", async ({page}) => {
  await page.goto(prototype);
  const list = await openList(page);
  await expect(list.getByRole("link")).toHaveText(["Restore and verify", "Background tasks", "Chat outcomes", "Tool walkthrough"]);
  const routes = fleets.flatMap(fleet => fleet.sections.flatMap(section => section.cases));
  const expected = [...stories.map(story => story.route), ...receipts.map(({route}) => route), ...checks.map(({route}) => route)];
  expect(routes.sort()).toEqual(expected.sort());
  await expect(page.getByRole("combobox", {name: /^(Scenario|Chat status)$/})).toHaveCount(0);
  expect(tracks.map(track => track.id)).toEqual(["E1", "E2", "F1", "F2", "G1", "G2", "G3",
    "H1", "H2", "H3", "H4", "H5a", "H5b", "H6", "H7", "I1"]);
});

test("Background tasks keeps directions and replies in chat and run details on the card", async ({page}) => {
  const chat = await visitFleet(page, "task-replies", "Background tasks");
  const run = chat.getByRole("article", {name: "Example stopped task run"});
  await expect(chat.getByRole("heading", {name: "Book 8 ICP-fit demos by 31 Jan 2027"})).toHaveCount(1);
  await expect(run.getByText("Stopped", {exact: true})).toBeVisible();
  await expect(run.getByRole("button", {name: "Try again"})).toBeVisible();
  await expect(run.locator("dd")).toHaveText(["6 of 6 steps done", "72 used · 1 didn’t work", "Didn’t finish"]);
  const conversation = chat.locator(".user-bubble p, .assistant-turn > p");
  await expect(conversation).toHaveText([
    /^Book 8 demos/, /^I’ll shortlist/, /^I found 14 matches/,
    "Start with the five UK accounts. Hold the other nine.", /^I sent the five/,
    "Check the calendar for bookings before doing anything else.", /^Two demos are confirmed/,
    /^Recheck the bookings/, /^Give me a subject line/, /^What shipped this week/, /^I verified both bookings/,
  ]);
  await expect(chat.locator(".user-turn").nth(1)).toContainText("Start with the five UK accounts.");
  await expect(run.locator("summary")).toHaveText(["Technical details (110 entries)"]);
  await expect(run.getByText("Progress saved. You can try again from here.")).toBeVisible();
  await run.getByText("Technical details (110 entries)").press("Enter");
  await expect(run.getByRole("button", {name: "Copy output"})).toBeVisible();
  await expect(conversation.nth(3)).toBeVisible();
});

test("Background tasks directs one reply to the task and leaves other chat alone", async ({page}) => {
  const chat = await visitFleet(page, "task-replies", "Background tasks");
  const update = chat.locator(".assistant-turn").filter({hasText: "I verified both bookings"});
  const unrelated = chat.locator(".assistant-turn").filter({hasText: "What shipped this week"});
  await expect(update).toBeInViewport();
  await expect(update).toContainText("Book 8 demos");
  await expect(unrelated.getByRole("button", {name: "Reply to task"})).toHaveCount(0);
  const input = page.locator("#message");
  const reply = update.getByRole("button", {name: "Reply to task"});
  const clear = page.getByRole("button", {name: "Cancel task reply"});
  expect(await reply.evaluate(button => button.scrollHeight <= button.clientHeight + 1)).toBe(true);
  await reply.click();
  await expect(input).toBeFocused();
  await expect(page.getByText("Replying to Book 8 demos")).toBeInViewport();
  await input.fill("Keep the nine on hold.");
  await clear.click();
  await expect(input).toHaveValue("Keep the nine on hold.");
  await expect(clear).toBeHidden();
  const summary = page.locator("#fleet-summary");
  await expect(summary).toContainText("Needs reply");
  await summary.getByRole("button", {name: "Reply to task"}).click();
  await expect(input).toBeFocused();
  await expect(input).toBeInViewport();
  await expect(input).toHaveValue("Keep the nine on hold.");
  await input.press("Enter");
  await expect(chat.locator(".user-turn").last()).toContainText("Book 8 demos");
  await expect(clear).toBeHidden();
  await input.fill("Make the subject line shorter.");
  await input.press("Enter");
  await expect(chat.locator(".user-turn").last()).toContainText("Make the subject line shorter.");
  await expect(chat.locator(".user-turn").last()).not.toContainText("Book 8 demos");
  await expect(summary).toContainText("Sent to fleet");
  await summary.getByRole("button", {name: /Latest update/}).click();
  await expect(update).toBeFocused();
  await expect(update).toBeInViewport();
});

test("the MCP discovery and connector examples each have a named receipt", async ({page}) => {
  await openCase(page, "mcp-scout", "MCP tools");
  const transcript = page.locator("#transcript");
  await transcript.locator('details[data-tool="tool_search"] > summary').press("Enter");
  // The two lists are snapshots, so they are read again until the drawer and every receipt have rendered.
  await expect(async () => {
    const discovered = await transcript.getByRole("list", {name: "Discovered tools"}).getByRole("listitem").allTextContents();
    const calls = await transcript.locator('details[data-tool^="mcp__"]').evaluateAll(rows =>
      rows.map(row => row.getAttribute("data-tool") ?? ""));
    expect([...new Set([...calls, ...discovered])].sort()).toEqual(configuredToolCases.map(tool => tool.name).sort());
  }).toPass({timeout: 5_000});
});

test("workspace search opens a named fleet by its recorded tool identifier", async ({page}) => {
  await page.goto(prototype);
  await page.keyboard.press("Control+k");
  const query = page.getByRole("searchbox", {name: "Search fleets and pages"});
  await query.fill("file_read");
  await query.press("Enter");
  await expect(page).toHaveURL(prototype + "#tool-file_read");
  await expect(page.locator("#page-title")).toHaveText("Tool walkthrough");
  await expect(page.locator("#transcript")).toContainText("CAUSE.md");
});

test("stopping work and leaving a draft only affect the selected example", async ({page}) => {
  await page.goto(prototype + "#chat-active");
  const draft = page.locator("#message");
  await page.getByRole("button", {name: "Stop", exact: true}).click();
  await draft.fill("Keep the failed test output.");
  await page.goto(prototype + "#chat-queued");
  await expect(draft).toHaveValue("");
  await expect(page.locator("#review-current")).toContainText("Queued");
  await page.goto(prototype + "#chat-active");
  await expect(draft).toHaveValue("Keep the failed test output.");
  await expect(page.locator("#review-current")).toContainText("Run stopped.");
});

test("a release tool audit opens every saved receipt in a single fleet transcript", async ({page}) => {
  test.setTimeout(90_000);
  const transcript = await visitFleet(page, audit.route, "Tool walkthrough");
  await expect(transcript.locator(".audit-chapter h2")).toHaveText(audit.stages.map(stage => stage.name));
  await expect(transcript.locator(".audit-turn")).toHaveCount(receipts.length);
  await expect(transcript.locator(".audit-turn .formatted-message p")).toHaveText(receipts.map(() => /\S+/));
  const embedded = await transcript.locator("[data-embedded-case]").evaluateAll(nodes =>
    nodes.map(node => node.getAttribute("data-embedded-case") ?? ""));
  expect(embedded.sort()).toEqual(receipts.map(receipt => receipt.route).sort());
  for (const {route, tool, hidden, reply} of receipts) {
    const turn = transcript.locator(`[data-embedded-case="${route}"]`);
    await expect(turn.locator(".user-bubble")).toHaveText(tool.prompt);
    if (hidden) {
      await expect(turn).toContainText(reply!);
      await expect(turn.locator("[data-tool]")).toHaveCount(0);
    } else {
      const receipt = turn.locator(`[data-tool="${tool.name}"]`);
      await receipt.locator(":scope > summary").press("Enter");
      await expect(receipt.locator(".trace-detail > *").first()).toBeVisible();
    }
  }
  await expect(page).toHaveURL(prototype + "#" + audit.route);
});

for (const check of checks) {
  test(`live verification brief · ${check.name}`, async ({page}) => {
    const {content, embedded} = await openCase(page, check.route, check.name);
    await expect(content.locator(".user-bubble")).toHaveText([check.request, ...check.followUps]);
    await expect(content.getByRole("region", {name: "Evidence to collect"}).getByRole("listitem")).toHaveText(check.evidence);
    if (check.human) await expect(content.getByRole("region", {name: "Human checkpoint"})).toHaveText("Human checkpoint" + check.human);
    if (check.steps.length) {
      const walkthrough = content.getByRole("region", {name: "Walkthrough"});
      await expect(walkthrough.getByRole("listitem")).toHaveText(check.steps);
      await expect(walkthrough.getByRole("link", {name: audit.name})).toHaveAttribute("href", "#" + audit.route);
    }
    if (check.files.length) {
      const attachments = content.getByRole("region", {name: "Attachment checks"}).getByRole("listitem");
      await expect(attachments).toHaveText(check.files.map(file =>
        ("file" in file ? file.file : "Generated test image") + file.question + "Expected answer " + file.answer));
    }
    const references = embedded ? content : page.getByRole("complementary", {name: "Fleet summary"});
    for (const route of check.related) {
      const reference = references.locator(`a[href="#${route}"]`);
      await expect(reference).toHaveText(stories.find(story => story.route === route)?.name ??
        receipts.find(item => item.route === route)?.name ?? primes.find(prime => prime.name === route)?.name ?? "Missing scenario");
    }
  });
}

for (const {route, name, expected: evidence} of stories) {
  test(`fleet conversation · ${name}`, async ({page}) => {
    const {content} = await openCase(page, route, name);
    if (route === "linkwarden-tools") await expect(page.getByRole("searchbox", {name: "Search tool examples"})).toBeVisible();
    else {
      if (route === "chat-history") {
        await content.getByText("Show 400 earlier messages", {exact: true}).press("Enter");
        await expect(content.locator(".review-history-turn")).toHaveCount(400);
      }
      await expect(content).toContainText(route === "chat-queued" ? "Queued" : route === "chat-running" ? "Working" : evidence);
    }
  });
}

for (const [index, scenario] of receipts.entries()) {
  const {route, name, tool, hidden} = scenario;
  test(`individual tool receipt · ${name} (${tool.name})`, async ({page, chatProbe}) => {
    const {fleetName, content: design} = await openCase(page, route, name);
    await expect(design.locator(".user-bubble")).toHaveText(tool.prompt);
    if (hidden) {
      await expect(design).toContainText(scenario.reply!);
      await expect(design.locator("[data-tool]")).toHaveCount(0);
      await expect(design).not.toContainText(tool.name);
    } else {
      const example = design.locator(`details[data-tool="${tool.name}"]`);
      await example.locator(":scope > summary").press("Enter");
      await expect(example.locator(".trace-detail")).toBeVisible();
    }

    const id = "0199a801-1000-7000-8000-" + (index + 1).toString().padStart(12, "0");
    const turn = {...SCHEDULE_TURN, fleet_id: id, actor: "steer:fixture-owner", event_type: "chat",
      request_json: JSON.stringify({message: tool.prompt}), response_text: scenario.reply, tool_calls: savedToolTrace([tool])};
    await page.route(/\/fleets(\?|$)/u, route => route.fulfill({json: {items: [{...FLEET_DETAIL, id, name: fleetName}], next_cursor: null, total: null}}));
    await page.route(`**/fleets/${id}/messages?*`, route => route.fulfill({json: {items: [turn], next_cursor: null, total: null}}));
    await page.goto(`${chatProbe}/w/${WORKSPACE}/fleets/${id}?restoreChat=1&acceptanceFleet=${encodeURIComponent(fleetName)}`);
    const chat = page.getByRole("log", {name: "Chat"});
    await expect(chat).toContainText(tool.prompt);
    await expect(chat.getByTestId("chat-message-header").last()).toContainText(fleetName);
    if (hidden) {
      await expect(chat).toContainText(scenario.reply!);
      await expect(chat.getByRole("button", {name: /^Tool activity:/})).toHaveCount(0);
      await expect(chat).not.toContainText(/private (input|output) marker/);
      await expect(chat).not.toContainText(tool.name);
    } else {
      const group = chat.getByRole("button", {name: /^Tool activity:/});
      if (await group.count()) await group.click();
      const receipt = chat.locator(`li[data-tool="${tool.name}"]`);
      if (tool.status) {
        // An acknowledged asynchronous command can still have an open session.
        const state = "expectedState" in tool ? tool.expectedState ?? tool.status : tool.status;
        await expect(receipt).toHaveAttribute("data-state", state === "failed" ? "recovered" : state);
      }
      const disclose = receipt.getByRole("button", {expanded: false}).first();
      await disclose.press("Enter");
      await expect(receipt.getByRole("button", {expanded: true}).first()).toBeVisible();
      if (additionalToolCases.some(item => item.name === tool.name)) await expect(receipt).toContainText(tool.output[0]!);
    }
  });
}
