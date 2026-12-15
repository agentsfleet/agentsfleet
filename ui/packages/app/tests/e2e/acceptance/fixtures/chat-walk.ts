/**
 * chat-walk.ts — messaging a fleet from its own composer, and waiting out the
 * answer.
 *
 * One turn is four things a walk must not conflate: the operator's send, the
 * daemon's acknowledgement of it, the runner running and finishing the work,
 * and the reply appearing on screen. Each is a different
 * failure with a different owner, so each is its own bounded step here and the
 * verdicts come from `execution.ts`'s classifiers rather than from a timeout.
 *
 * The acknowledgement step is the one that looks redundant and is not: the
 * optimistic row renders whether or not the request survives. A walk that clicks Send and navigates away in the same beat
 * can abort the delivery it is about to wait for.
 */
import { expect, type Page } from "@playwright/test";
import { z } from "zod";
import { isSteerMessagesPathname } from "@/lib/api/fleets-types";
import type { TurnDetail } from "@/lib/api/turns";
import { FIXTURE_KEY } from "./constants";
import {
  anyRunnerLive,
  classifyReportMissing,
  classifyStillRunning,
  classifyIdle,
  failWith,
  findRunFor,
  JOURNEY_LEG,
  runIsSettled,
  readTerminalTurn,
  TURN_KIND_CHAT,
  type RunLocation,
  type TurnSelection,
} from "./execution";
import { workspaceHref } from "./nav";
import { observed, pollFor } from "./observation";

const RENDER_TIMEOUT_MS = 15_000;
// Delivery → run is the queue plus the runner heartbeat cadence.
const RUN_TIMEOUT_MS = 120_000;
// Run → terminal row includes one provider round trip. Sized for a slow
// model minute, not a stalled one.
const EXECUTION_TIMEOUT_MS = 150_000;
// How long the walk waits for the daemon to acknowledge a send before it trusts
// the page enough to navigate away from it.
const SEND_ACK_TIMEOUT_MS = 30_000;
/** The daemon's 202 acknowledgement of a steer message. */
export const Accepted = z.object({status: z.literal("accepted"), turn_id: z.string().min(1), folded_into_turn_id: z.string().nullish()});

const CHAT_LABEL = "Fleet chat";
const COMPOSER_LABEL = "Chat composer";
const ASSISTANT_TURN = '[data-role="assistant"]';

/** Send from the composer and follow the turn the daemon acknowledged, even when another fleet replies concurrently. */
export async function messageFleet(
  page: Page,
  workspaceId: string,
  fleetId: string,
  body: string,
): Promise<z.infer<typeof Accepted>> {
  await page.goto(workspaceHref(workspaceId, `fleets/${fleetId}`));
  const composer = page.getByLabel(COMPOSER_LABEL);
  await expect(composer).toBeVisible({ timeout: RENDER_TIMEOUT_MS });
  await composer.getByPlaceholder(/message your fleet/i).fill(body);
  const [response] = await Promise.all([
    page.waitForResponse(
      reply => reply.request().method() === "POST" && isSteerMessagesPathname(new URL(reply.url()).pathname, workspaceId, fleetId),
      {timeout: SEND_ACK_TIMEOUT_MS},
    ),
    composer.getByRole("button", { name: /send/i }).click(),
  ]);
  expect(response.status(), "the fleet accepted the composer's message").toBe(202);
  return Accepted.parse(await response.json());
}

/**
 * Wait out the delivery and answer with its terminal row: a chat turn, or the
 * `continuation` turn a person's answer on a card wrote, whose run resumes the
 * turn that asked.
 *
 * Never returns for a delivery that did not finish: each way of not finishing
 * has its own verdict, because "no run at all", "a run that settled with no
 * report" and "a run still running" have three different owners.
 */
export async function awaitTerminalTurn(
  workspaceId: string,
  fleetId: string,
  selection?: TurnSelection,
  kind: string = TURN_KIND_CHAT,
): Promise<TurnDetail> {
  const run = await pollFor<RunLocation>(
    () => observed(JOURNEY_LEG.run, () => findRunFor(fleetId, selection)),
    RUN_TIMEOUT_MS,
  );
  if (run === null) failWith(classifyIdle(await anyRunnerLive()));
  const terminal = await pollFor<TurnDetail>(
    () =>
      observed(JOURNEY_LEG.execute, () =>
        readTerminalTurn(FIXTURE_KEY.regular, workspaceId, fleetId, selection, kind),
      ),
    EXECUTION_TIMEOUT_MS,
  );
  if (terminal !== null) return terminal;
  const settled = await observed(JOURNEY_LEG.execute, () => findRunFor(fleetId, selection));
  if (settled !== null && runIsSettled(settled.outcome)) {
    failWith(classifyReportMissing(settled.outcome));
  }
  if (settled !== null) failWith(classifyStillRunning(settled.outcome));
  failWith(classifyIdle(await anyRunnerLive()));
}
