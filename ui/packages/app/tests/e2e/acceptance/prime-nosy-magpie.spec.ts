import {expect, test} from "@playwright/test";
import {signInAs} from "./fixtures/auth";
import {assertPassed, classifyTerminalTurn} from "./fixtures/execution";
import {workspaceHref} from "./fixtures/nav";
import {createPrimeFleet, entry, PRIME_FLEET, primeFleet, proofs} from "./fixtures/prime-fleets";
import {PRIME_PERSON, say} from "./fixtures/prime-walk";
import {getDefaultWorkspaceId} from "./fixtures/seed";
import {purgeFixtureFleet} from "./fixtures/teardown";

const fixture = primeFleet(PRIME_FLEET.nosyMagpie);
const proof = proofs(fixture, 1);
const DESTINATION = "https://www.iana.org/domains/reserved";
const TITLE = "IANA-managed Reserved Domains";

test(proof(0), async ({page}) => {
  test.setTimeout(420_000);
  const workspace = await getDefaultWorkspaceId(PRIME_PERSON);
  const fleet = await createPrimeFleet(PRIME_PERSON, workspace, fixture);
  try {
    await signInAs(page, PRIME_PERSON);
    await page.goto(workspaceHref(workspace, `fleets/${fleet.id}`));
    const allowAll = page.getByRole("switch", {name: "Allow all public internet access"});
    await allowAll.click();
    await expect(allowAll).toBeChecked();

    const question = entry(fixture, fixture.follow_ups, 0, "browser question");
    const turn = await say(page, workspace, fleet.id, question);
    assertPassed(classifyTerminalTurn(turn));
    const calls = turn.tool_calls?.calls ?? [];
    const opened = calls.findIndex(call => call.name === "browser_open" && call.status === "succeeded");
    const clicked = calls.findIndex(call => call.name === "browser" && call.status === "succeeded" && call.arguments.action === "click");
    const screenshot = calls.findIndex(call => call.name === "screenshot" && call.status === "succeeded");
    expect(opened).toBeGreaterThanOrEqual(0);
    expect(clicked).toBeGreaterThan(opened);
    expect(screenshot).toBeGreaterThan(clicked);
    expect(calls[clicked]?.arguments.target).toMatch(/\/e\d+$/);
    expect(calls[clicked]?.sources).toContainEqual({url: DESTINATION, title: TITLE});
    expect(turn.response_text).toContain(TITLE);
    expect(turn.response_text).toMatch(/\bblue\b/i);
    expect(turn.response_text).toMatch(/\bgreen\b/i);

    const sources = page.getByRole("region", {name: "Sources", exact: true});
    await expect(sources.getByRole("link", {name: TITLE})).toHaveAttribute("href", DESTINATION);
    await page.reload();
    await expect(sources.getByRole("link", {name: TITLE})).toHaveAttribute("href", DESTINATION);
    const chat = page.getByRole("log", {name: "Chat"});
    await expect(chat.locator('[data-role="assistant"]').last()).toContainText(TITLE);
  } finally {
    await purgeFixtureFleet(PRIME_PERSON, workspace, fleet.id);
  }
});
