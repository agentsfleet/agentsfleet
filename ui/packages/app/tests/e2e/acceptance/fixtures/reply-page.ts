/** A seeded fleet's chat whose live stream the test writes. A fleet is made by
 * its first message, so the page opens on that one settled turn; the backfill
 * reads empty, so every other row on screen came from the frames a test sends
 * or a send it made from the composer. */
import type { Locator, Page } from "@playwright/test";
import { expect } from "@playwright/test";
import type { TurnsPage } from "@/lib/api/turns";
import { isSteerMessagesPathname, STEER_DISPOSITION, type SteerAccepted } from "@/lib/api/fleets-types";
import { ACTOR } from "@/lib/turns/turn-summary";
import { fixtureSubject, signInAs } from "./auth";
import { FIXTURE_KEY } from "./constants";
import { workspaceHref } from "./nav";
import { pageEventStream, type ScheduledStream } from "./page-event-stream";
import { awaitFirstTurnSettled, createFixtureFleet } from "./fleet-create";
import { probeMessage } from "./probe";
import { getDefaultWorkspaceId, expectFleetActive } from "./seed";
import { assertDestructiveTargetIsSafe, purgeFixtureFleet } from "./teardown";

const EMPTY_HISTORY: TurnsPage = { items: [], next_cursor: null };
const CHAT_LABEL = "Fleet chat";
const TRANSCRIPT_LABEL = "Chat";
const COMPOSER_LABEL = "Chat composer";
const SEND_LABEL = "Send";
const HTTP_ACCEPTED = 202;
const STEER_ACCEPTED = "accepted";

/** `ownActor` is the signed-in operator's steer actor. `sendOwn` sends from
 * this tab's composer and answers the steer with a 202 naming `turnId`, so
 * the frames a test writes under `ownActor` next land on a turn this tab sent:
 * the one the thread anchors while its reply runs. The same actor arriving by
 * frame alone is the operator's turn from another tab. */
export type ReplyPage = {
  workspaceId: string;
  fleetId: string;
  chat: Locator;
  stream: ScheduledStream;
  ownActor: string;
  sendOwn: (text: string, turnId: string) => Promise<void>;
};

export async function withReplyPage(
  page: Page,
  purpose: string,
  body: (reply: ReplyPage) => Promise<void>,
): Promise<void> {
  const workspaceId = await getDefaultWorkspaceId(FIXTURE_KEY.regular);
  const created = await createFixtureFleet(FIXTURE_KEY.regular, workspaceId, { name: purpose, message: probeMessage(purpose) });
  const fleet = created.fleet;
  const streamPath = `/live/v1/workspaces/${workspaceId}/fleets/${fleet.id}/turns/stream`;
  const historyPath = streamPath.replace(/\/stream$/, "");
  const stream = await pageEventStream(page, streamPath);
  const errors: string[] = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await page.route((url) => url.pathname === historyPath, (route) => route.fulfill({ json: EMPTY_HISTORY }));
  try {
    await expectFleetActive(FIXTURE_KEY.regular, workspaceId, fleet.id);
    await awaitFirstTurnSettled(FIXTURE_KEY.regular, workspaceId, fleet.id, created.turnId);
    await signInAs(page, FIXTURE_KEY.regular);
    await page.goto(workspaceHref(workspaceId, `fleets/${fleet.id}`), { waitUntil: "domcontentloaded" });
    // Exact: the chat's loading placeholder is labelled "Loading fleet chat",
    // and the chat is only visible once the thread itself has mounted.
    const chat = page.getByLabel(CHAT_LABEL, { exact: true });
    await expect(chat).toBeVisible();
    await stream.connected;
    const ownActor = `${ACTOR.STEER_PREFIX}${fixtureSubject(FIXTURE_KEY.regular)}`;
    const sendOwn = (text: string, turnId: string) => sendFromComposer(page, workspaceId, fleet.id, text, turnId);
    await body({ workspaceId, fleetId: fleet.id, chat, stream, ownActor, sendOwn });
    expect(errors).toEqual([]);
  } finally {
    await page.goto("about:blank");
    await page.unrouteAll({ behavior: "wait" });
    assertDestructiveTargetIsSafe();
    await purgeFixtureFleet(FIXTURE_KEY.regular, workspaceId, fleet.id);
  }
}

// The steer never reaches the daemon: the test writes every frame of the turn,
// so the 202 is answered here and resolves once the page has been given it.
async function sendFromComposer(page: Page, workspaceId: string, fleetId: string, text: string, turnId: string): Promise<void> {
  const admitted = Promise.withResolvers<void>();
  const receipt: SteerAccepted = { status: STEER_ACCEPTED, turn_id: turnId, replayed: false, disposition: STEER_DISPOSITION.STARTED, folded_into_turn_id: null };
  let handled = false;
  const matcher = (url: URL) => isSteerMessagesPathname(url.pathname, workspaceId, fleetId);
  await page.route(matcher, async (route) => {
    if (handled || route.request().method() !== "POST") return route.fallback();
    handled = true;
    const origin = route.request().headers()["origin"];
    await route.fulfill({
      status: HTTP_ACCEPTED,
      json: receipt,
      ...(origin ? { headers: { "access-control-allow-origin": origin } } : {}),
    });
    admitted.resolve();
  });
  try {
    const composer = page.getByLabel(COMPOSER_LABEL);
    await composer.getByRole("textbox").fill(text);
    await composer.getByRole("button", { name: SEND_LABEL, exact: true }).click();
    await admitted.promise;
  } finally {
    await page.unroute(matcher);
  }
  // The transcript alone: the composer mirrors its draft into its own text.
  const transcript = page.getByLabel(CHAT_LABEL, { exact: true }).getByRole("log", { name: TRANSCRIPT_LABEL });
  await expect(transcript.getByText(text, { exact: true })).toBeVisible();
}
