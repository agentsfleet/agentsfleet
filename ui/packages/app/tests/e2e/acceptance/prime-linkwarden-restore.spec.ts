import { expect, test } from "@playwright/test";
import { REPLY_ID_SUFFIX } from "@/components/domain/conversation/thread/useFleetThreadEntries";
import { restoreProofFile, restoreProofLine } from "../../../../../../tests/fixtures/linkwarden-restore-probe";
import { test as replay } from "../fixtures/chat-probe";
import { captureFleetReceipt } from "../fixtures/fleet-receipt-screenshot";
import { verifyFleetToolVisuals } from "../fixtures/fleet-tool-visuals";
import { signInAs } from "./fixtures/auth";
import { POST_DEPLOY_TAG } from "./fixtures/constants";
import { assertPassed, classifyTerminalTurn } from "./fixtures/execution";
import { awaitFirstTurnSettled, createFixtureFleet } from "./fixtures/fleet-create";
import { workspaceHref } from "./fixtures/nav";
import { entry, PRIME_FLEET, primeFleet, proofs } from "./fixtures/prime-fleets";
import { PRIME_PERSON, say } from "./fixtures/prime-walk";
import { getDefaultWorkspaceId } from "./fixtures/seed";
import { purgeFixtureFleet } from "./fixtures/teardown";

const fixture = primeFleet(PRIME_FLEET.linkwardenRestore);
const proof = proofs(fixture, 2);

test(proof(0), {tag: POST_DEPLOY_TAG}, async ({page}, info) => {
  test.setTimeout(420_000);
  const workspace = await getDefaultWorkspaceId(PRIME_PERSON);
  const {fleet, turnId} = await createFixtureFleet(PRIME_PERSON, workspace, {name: fixture.name, message: fixture.first_message});
  try {
    await awaitFirstTurnSettled(PRIME_PERSON, workspace, fleet.id, turnId);
    await signInAs(page, PRIME_PERSON);
    const turn = await say(page, workspace, fleet.id, entry(fixture, fixture.follow_ups, 0, "restore check"));
    assertPassed(classifyTerminalTurn(turn));
    const calls = turn.tool_calls?.calls ?? [];
    expect(calls).toEqual(expect.arrayContaining([
      expect.objectContaining({name: "file_write", status: "succeeded", changes: expect.arrayContaining([expect.objectContaining({path: restoreProofFile})])}),
      expect.objectContaining({name: "file_read", status: "succeeded", output_head: expect.stringContaining(restoreProofLine)}),
      expect.objectContaining({name: "shell", status: "succeeded", exit_code: 0, output_head: expect.stringContaining(restoreProofLine)}),
    ]));
    await page.emulateMedia({reducedMotion: "reduce"});
    for (const width of [1280, 390]) {
      await page.setViewportSize({width, height: 900});
      await page.goto(workspaceHref(workspace, `fleets/${fleet.id}`));
      const chat = page.getByRole("log", {name: "Chat"});
      const reply = chat.locator(`[data-message-id="${turn.turn_id}${REPLY_ID_SUFFIX}"]`);
      const groups = reply.getByRole("button", {name: /^Tool activity:/});
      await expect(groups.first()).toBeVisible();
      for (const group of await groups.all()) await group.click();
      const shell = reply.locator('li[data-tool="shell"]').filter({hasText: `cat ${restoreProofFile}`}).first();
      await shell.getByRole("button", {expanded: false}).first().click();
      await expect(shell.getByLabel("Command result")).toContainText(restoreProofLine);
      await expect(shell.locator("[data-command-outcome]")).toHaveText("exit 0");
      await expect(shell.getByText("Additional input")).toHaveCount(0);
      await captureFleetReceipt(shell, info, `live-restore-command-${width}`);
      const writes = reply.locator('li[data-tool="file_write"]');
      for (const write of await writes.all()) await write.getByRole("button", {expanded: false}).first().click();
      const edit = writes.filter({has: page.locator("[data-changed-file]").filter({hasText: restoreProofFile})}).first();
      await expect(edit.locator("[data-changed-file]")).toHaveText(restoreProofFile);
      await captureFleetReceipt(edit, info, `live-restore-file-${width}`);
    }
  } finally {
    await purgeFixtureFleet(PRIME_PERSON, workspace, fleet.id);
  }
});

replay(proof(1), {tag: POST_DEPLOY_TAG}, async ({page, chatProbe}, info) => {
  replay.setTimeout(120_000);
  for (const scenario of ["catalog", "linkwarden"] as const) {
    await verifyFleetToolVisuals(page, chatProbe, info, scenario);
  }
});
