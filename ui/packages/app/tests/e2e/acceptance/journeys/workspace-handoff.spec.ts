import { expect, test } from "@playwright/test";
import { verifyWorkspaceHandoff } from "../../../../../../../tests/fixtures/fleets/workspace-handoff";
import { listGatesForFleet } from "../fixtures/access";
import { signedInContext } from "../fixtures/auth";
import { awaitTerminalTurn } from "../fixtures/chat-walk";
import { POST_DEPLOY_TAG } from "../fixtures/constants";
import { assertPassed, classifyTerminalTurn } from "../fixtures/execution";
import { createFixtureFleet } from "../fixtures/fleet-create";
import { PRIME_PERSON, say } from "../fixtures/prime-walk";
import { getDefaultWorkspaceId, listWorkspaces } from "../fixtures/seed";
import { purgeFixtureFleet } from "../fixtures/teardown";

// The same budget as the two-turn Smith journey, including browser sign-in.
const JOURNEY_TIMEOUT_MS = 480_000;

test("two concurrent fleets reopen independent files from their own composers", {tag: POST_DEPLOY_TAG}, async ({ browser }) => {
  test.setTimeout(JOURNEY_TIMEOUT_MS);
  const workspace = await getDefaultWorkspaceId(PRIME_PERSON);
  const target = (await listWorkspaces(PRIME_PERSON)).find(item => item.id === workspace);
  if (!target || target.name?.toLowerCase() === "system") throw new Error("Expected a fixture workspace");
  const {context} = await signedInContext(browser, PRIME_PERSON);
  const created: string[] = [];
  try {
    await verifyWorkspaceHandoff(async (name, message) => {
      const {fleet, turnId} = await createFixtureFleet(PRIME_PERSON, workspace, {name, message});
      created.push(fleet.id);
      const first = await awaitTerminalTurn(workspace, fleet.id, {turn_id: turnId});
      assertPassed(classifyTerminalTurn(first));
      const page = await context.newPage();
      return {id: fleet.id, first, resume: async followUp => {
        const turn = await say(page, workspace, fleet.id, followUp);
        assertPassed(classifyTerminalTurn(turn));
        expect(await listGatesForFleet(PRIME_PERSON, workspace, fleet.id)).toEqual([]);
        await expect(page.getByRole("log", {name: "Chat"})).toContainText("-ready");
        return turn;
      }};
    });
  } finally {
    try {
      await Promise.all(created.map(id => purgeFixtureFleet(PRIME_PERSON, workspace, id)));
    } finally {
      await context.close();
    }
  }
});
