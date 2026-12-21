import { describe, expect, it } from "vitest";
import {
  ACTOR,
  TURN_STATUS,
  OUTCOME,
  SENDER,
  failurePresentationFor,
  failureSentenceFor,
  GUIDANCE,
  guidanceFor,
  isSteerBy,
  outcomeFor,
  outcomeForStatus,
  roleFor,
  senderLabelFor,
  THREAD_STATUS,
} from "./turn-summary";
import { ACCOUNT_ID, PLATFORM_IDENTITY, row } from "@/tests/helpers/turn-summary-fixtures";
import { isNamedTeammate, nameSender, senderNamesFrom } from "./sender-names";

const FLEET_NAME = "github-pr-reviewer";
const UNFINISHED_REPLY = "This fleet couldn’t complete the reply.";
const SENDER_FLEET_ID = "0199a801-1000-7000-8000-0000000000c0";

describe("roleFor", () => {
  it.each([
    [`${ACTOR.STEER_PREFIX}${ACCOUNT_ID}`, "user"],
    [ACTOR.FLEET, "assistant"],
    [PLATFORM_IDENTITY, "system"],
    ["", "system"],
    [`continuation:${ACTOR.STEER_PREFIX}${ACCOUNT_ID}`, "user"],
    [`continuation:${ACTOR.FLEET}`, "assistant"],
    [`continuation:${PLATFORM_IDENTITY}`, "system"],
    [`${ACTOR.FLEET_STEER_PREFIX}${SENDER_FLEET_ID}`, "user"],
    [`continuation:${ACTOR.FLEET_STEER_PREFIX}${SENDER_FLEET_ID}`, "user"],
  ] as const)("maps %j to %s", (actor, expected) => {
    expect(roleFor(actor)).toBe(expected);
  });
});

describe("isSteerBy", () => {
  const own = `${ACTOR.STEER_PREFIX}${ACCOUNT_ID}`;

  it.each([
    [own, ACCOUNT_ID, true],
    [ACTOR.PENDING_STEER, ACCOUNT_ID, true],
    [ACTOR.PENDING_STEER, null, true],
    [`${ACTOR.STEER_PREFIX}user_teammate`, ACCOUNT_ID, false],
    // A subject that is a prefix of another's must not claim theirs.
    [`${own}x`, ACCOUNT_ID, false],
    [ACTOR.API_STEER, ACCOUNT_ID, false],
    [PLATFORM_IDENTITY, ACCOUNT_ID, false],
    [own, null, false],
  ] as const)("isSteerBy(%j, %j) -> %s", (actor, subject, expected) => {
    expect(isSteerBy(actor, subject)).toBe(expected);
  });
});

describe("senderLabelFor", () => {
  const fleetSteer = `${ACTOR.FLEET_STEER_PREFIX}${SENDER_FLEET_ID}`;

  it.each([
    [`${ACTOR.STEER_PREFIX}${ACCOUNT_ID}`, undefined, SENDER.OPERATOR],
    [`continuation:${ACTOR.STEER_PREFIX}${ACCOUNT_ID}`, undefined, SENDER.OPERATOR],
    [ACTOR.API_STEER, undefined, SENDER.API],
    [ACTOR.FLEET, FLEET_NAME, FLEET_NAME],
    [ACTOR.FLEET, undefined, SENDER.FLEET_FALLBACK],
    [ACTOR.FLEET, "", SENDER.FLEET_FALLBACK],
    [`${ACTOR.WEBHOOK_PREFIX}slack`, undefined, "Slack"],
    [ACTOR.CRON, undefined, SENDER.SCHEDULE],
    [`timer:${SENDER_FLEET_ID}`, undefined, "Timer"],
    [`subagent:${SENDER_FLEET_ID}`, undefined, "Subagent"],
    [`${ACTOR.CRON}:nightly`, undefined, SENDER.SCHEDULE],
    [ACTOR.CONTINUATION, undefined, SENDER.CONTINUATION],
    [ACTOR.CONFIG_RELOAD, undefined, SENDER.CONFIG_RELOAD],
    [ACTOR.GATE_BLOCKED, undefined, SENDER.APPROVAL_GATE],
    [PLATFORM_IDENTITY, undefined, SENDER.GITHUB_APP],
    ["", undefined, SENDER.UNKNOWN],
    // Never leaks an opaque account/session/member identifier (Invariant 2).
    [ACCOUNT_ID, undefined, SENDER.UNKNOWN],
    ["sess_3GkbgXzXU5iLaYCt", undefined, SENDER.UNKNOWN],
    ["slack:U08ABCXYZ", undefined, "Slack"],
    [fleetSteer, FLEET_NAME, SENDER.ANOTHER_FLEET],
    [`continuation:${fleetSteer}`, undefined, SENDER.ANOTHER_FLEET],
  ] as const)("labels %j (fleet=%j) as %j without leaking opaque ids", (actor, fleetName, expected) => {
    const label = senderLabelFor(actor, fleetName);
    expect(label).toBe(expected);
    expect(label).not.toContain(ACCOUNT_ID);
    expect(label).not.toContain("U08ABCXYZ");
    expect(label).not.toContain("sess_3GkbgXzXU5iLaYCt");
  });

  it("distinguishes another fleet's steer from teammates and own replies in sender-names", () => {
    const names = senderNamesFrom(ACCOUNT_ID, []);
    const person = `${ACTOR.STEER_PREFIX}user_teammate`;
    expect(nameSender(fleetSteer, FLEET_NAME, names)).toBe(SENDER.ANOTHER_FLEET);
    expect(isNamedTeammate(fleetSteer, names)).toBe(true);
    expect(isNamedTeammate(person, names)).toBe(false);
    expect(isNamedTeammate(ACTOR.FLEET, names)).toBe(false);
  });
});

describe("failurePresentationFor / failureSentenceFor / guidanceFor", () => {
  it.each([
    ["startup_posture", "Failed a startup safety check", "startup", GUIDANCE.STARTUP],
    ["run_expired", "The run expired", null, null],
    ["policy_deny", "Blocked by fleet policy", null, null],
    ["oom_kill", "Ran out of memory", null, null],
    ["frame_too_large", "Too large for a run to carry", null, null],
    ["brand_new_class", "brand_new_class", null, null],
  ] as const)("presents %s with sentence and guidance", (tag, label, guidance, guidanceText) => {
    expect(failureSentenceFor(tag)).toBe(label);
    expect(failurePresentationFor(tag)).toEqual({ label, guidance });
    expect(guidanceFor(tag)).toBe(guidanceText);
  });

  it.each([null, undefined, ""] as const)("guidanceFor(%j) returns null", (tag) => {
    expect(guidanceFor(tag)).toBeNull();
  });
});

describe("outcomeFor / outcomeForStatus", () => {
  it.each([
    ["received", { status: TURN_STATUS.RECEIVED }, OUTCOME.WORKING],
    ["queued", { status: THREAD_STATUS.QUEUED }, OUTCOME.WORKING],
    ["gate_blocked", { status: TURN_STATUS.GATE_BLOCKED }, OUTCOME.WAITING_APPROVAL],
    ["fleet_error", { status: TURN_STATUS.FLEET_ERROR }, OUTCOME.FAILED],
    ["processed", { status: TURN_STATUS.PROCESSED }, OUTCOME.COMPLETED],
    ["waiting", { status: TURN_STATUS.WAITING }, "Waiting for reply."],
    ["sleeping", { status: TURN_STATUS.SLEEPING }, "Sleeping until scheduled wake."],
    ["recorded", { status: TURN_STATUS.RECORDED }, "Recorded."],
    ["cancelled", { status: TURN_STATUS.CANCELLED }, OUTCOME.STOPPED],
    ["failure sentence overrides generic failed", { status: TURN_STATUS.FLEET_ERROR, failure_label: "timeout_kill" }, "Timed out"],
    ["runner_crash hides NoResponseContent", { status: TURN_STATUS.FLEET_ERROR, failure_label: "runner_crash", failure_detail: "NoResponseContent" }, UNFINISHED_REPLY],
    ["runner_crash hides compound detail", { status: TURN_STATUS.FLEET_ERROR, failure_label: "runner_crash", failure_detail: "NoResponseContent: empty after retry" }, UNFINISHED_REPLY],
    ["runner_crash hides SegmentationFault", { status: TURN_STATUS.FLEET_ERROR, failure_label: "runner_crash", failure_detail: "SegmentationFault" }, UNFINISHED_REPLY],
    ["appends distinct cause line", { status: TURN_STATUS.FLEET_ERROR, failure_label: "startup_posture", failure_detail: "fleet has no instructions configured" }, "Failed a startup safety check — fleet has no instructions configured"],
    ["omits cause that restates sentence", { status: TURN_STATUS.FLEET_ERROR, failure_label: "startup_posture", failure_detail: "Failed a startup safety check" }, "Failed a startup safety check"],
  ] as const)("outcomeFor: %s", (_label, overrides, expected) => {
    expect(outcomeFor(row(overrides))).toBe(expected);
  });

  it("outcomeForStatus never returns an empty string for any status", () => {
    for (const status of ["received", "processed", "fleet_error", "gate_blocked", "invented"]) {
      expect(outcomeForStatus(status).length).toBeGreaterThan(0);
    }
  });
});
