import { ev, mockStream, renderThread, threadElement, useFleetTurnStreamMock } from "./fleet-thread/harness";
import { describe, expect, it, vi } from "vitest";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { convertTurn, CONNECTION_STATUS, type FleetTurn } from "@/components/domain/conversation/stream/useFleetTurnStream";
import { ApprovalActivityElement } from "@/components/domain/activity/messages/FleetActivityElements";
import { FleetChatElementView } from "@/components/domain/activity/messages/FleetChatElements";
import { GROUP_META } from "@/components/domain/conversation/thread/useFleetThreadEntries";
import { ACTOR, OUTCOME } from "@/lib/turns/turn-summary";
import type { ActivityElementData } from "@/components/domain/activity/messages/fleet-chat-elements";
import { ACTIVITY_KIND, FLEET_ACTIVITY } from "@/lib/turns/fleet-activity";
import { AGENTSFLEET_TURN_STATUS } from "@/lib/streaming/fleet-stream-row";
import { SCHEDULE_SNAPSHOT } from "./helpers/schedule-activity";

const APPROVAL: ActivityElementData = {
  turnId: "access-request", actor: ACTOR.GATE_BLOCKED, status: "gate_blocked",
  createdAt: new Date("2026-11-11T09:00:00Z"), headline: "Slack access needs approval",
  outcome: OUTCOME.WAITING_APPROVAL, failed: false, details: {kind: "none"}, source: null,
};

describe("registered fleet chat elements", () => {
  it("shows a send acknowledged by the active run under the operator message", () => {
    const followUp = ev({id: "follow-up", role: "user", actor: "steer:owner", text: "Include the CI status.", reply: "",
      status: AGENTSFLEET_TURN_STATUS.FOLDED, outcome: "Sent to the active run"});
    mockStream([followUp]);

    const {container, rerender} = renderThread();

    const receipt = screen.getByText("Sent to the active run", {exact: true});
    const row = screen.getByText("Include the CI status.").closest('[data-role="user"]');
    expect(row).not.toBeNull();
    expect(receipt.closest('[data-role="user"]')).toBe(row);
    expect(container.querySelector('[data-role="assistant"]')).toBeNull();

    mockStream([{...followUp, status: AGENTSFLEET_TURN_STATUS.PROCESSED, outcome: OUTCOME.COMPLETED, reply: "All checks passed."}]);
    rerender(threadElement());

    expect(screen.queryByText("Sent to the active run", {exact: true})).toBeNull();
    expect(container.querySelectorAll('[data-role="assistant"]')).toHaveLength(1);
    expect(screen.getByText("All checks passed.").closest('[data-role="assistant"]')).not.toBeNull();
  });

  it("shows saved names and sizes for a file-only turn", () => {
    const uploads = ["q3.pdf", null].map((name, index) => ({id: String(index), name, media_type: "application/pdf", size_bytes: 1024}));
    mockStream([ev({id: "files", role: "user", actor: "steer:owner", uploads})]);
    renderThread();
    expect(screen.getByText("q3.pdf")).toBeTruthy();
    expect(screen.getByText("Unnamed file")).toBeTruthy();
    expect(screen.getAllByTitle("1 KiB")).toHaveLength(2);
    expect(screen.queryByRole("link", {name: /Save as/})).toBeNull();
    expect(screen.queryByText("Content preview unavailable.")).toBeNull();
  });

  it("renders a recorded schedule creation with its message and cadence", () => {
    mockStream([ev({id: "schedule-created", role: "system", actor: "system", status: FLEET_ACTIVITY.status,
      custom: {requestJson: JSON.stringify({...SCHEDULE_SNAPSHOT, kind: ACTIVITY_KIND.scheduleChanged, change: "created"})}})]);
    renderThread();
    expect(screen.getByText("Scheduled wake-up")).toBeTruthy();
    expect(screen.getByText(`${SCHEDULE_SNAPSHOT.message} · ${SCHEDULE_SNAPSHOT.description}`)).toBeTruthy();
    expect(screen.queryByRole("button", {name: "Recorded event data"})).toBeNull();
  });
  it("renders mixed recorded outcomes through the real transcript", async () => {
    mockStream([
      ev({id: "operator", role: "user", actor: "steer:private-person", text: "Review the release", reply: "Checks are ready."}),
      ev({id: "slack", role: "system", actor: "slack:member", text: "Message received",
        custom: {requestJson: JSON.stringify({message: "Review 東京 🦉\n\n![Review image](https://example.test/picture.png) ![](https://example.test/empty.png)", channel_id: "private-channel"})}}),
      ev({id: "wakeup", role: "system", actor: "cron", text: "Scheduled wake-up"}),
      ev({id: "approval", role: "system", actor: ACTOR.GATE_BLOCKED, text: APPROVAL.headline, status: "gate_blocked",
        outcome: OUTCOME.WAITING_APPROVAL,
        custom: {requestJson: JSON.stringify({fleet_id: "forged-fleet", workspace_id: "forged-workspace", approval_id: "forged-approval"})}}),
      ...["first", "second"].map(id => ev({id, role: "system", actor: "webhook:github", text: "Release check received", status: "received"})),
    ]);
    const {container} = renderThread();
    expect(screen.getByText("Review the release")).toBeTruthy();
    expect(screen.getByText("Checks are ready.")).toBeTruthy();
    expect(container.querySelectorAll('[data-role="user"]')).toHaveLength(1);
    expect(container.querySelectorAll('[data-role="assistant"]')).toHaveLength(1);
    expect(screen.getByText("Scheduled wake-up")).toBeTruthy();
    expect(screen.getByRole("button", {name: "Run details"})).toBeTruthy();
    expect(screen.queryByRole("link", {name: "View current request"})).toBeNull();
    expect(container.textContent).not.toContain("private-person");
    expect(container.textContent).not.toContain("forged-approval");
    expect(screen.queryByRole("button", {name: "View message"})).toBeNull();
    expect(screen.getByText("Review 東京 🦉")).toBeTruthy();
    expect(container.textContent).not.toContain("private-channel");
    expect(container.querySelector("img, link[rel=preload][as=image]")).toBeNull();
    expect(screen.getByText("Review image", {exact: true})).toBeTruthy();
    expect(screen.getByText("Image", {exact: true})).toBeTruthy();
    await act(async () => { fireEvent.click(screen.getByRole("button", {name: /×2/, expanded: false})); });
    expect(screen.getAllByText("Release check received")).toHaveLength(3);
  });

  it.each([
    ["empty", []],
    ["non-array", {component: "RunCommand", command: "do-not-execute"}],
    ["incomplete member", [{id: "broken", text: "do-not-expose"}]],
    ["operator member", [ev({role: "user", actor: "steer:private-person", text: "do-not-expose"})]],
    ["invalid instant", [ev({role: "system", actor: "cron", createdAt: new Date(NaN)})]],
    ["duplicate identities", ["one", "two"].map(() => ev({id: "duplicate", role: "system", actor: "cron"}))],
  ])("keeps %s group metadata safe and visible", (_label, members) => {
    mockMalformedGroup(members);
    const {container} = renderThread();
    expect(screen.getByText("Invalid grouped activity")).toBeTruthy();
    expect(screen.getByText("Some activity details couldn’t be loaded.")).toBeTruthy();
    expect(container.querySelector('[data-group="true"]')).toBeNull();
    expect(container.querySelector("pre, script")).toBeNull();
    expect(container.textContent).not.toMatch(/do-not-execute|do-not-expose/);
  });

  it("retains the source reference in a collapsed activity group", () => {
    mockStream(["first", "second"].map(id => ev({id, role: "system", actor: "webhook:github",
      text: "opened · agentsfleet/release#42 — Review release",
      custom: {requestJson: JSON.stringify({repo: "agentsfleet/release", number: 42, url: "https://github.com/agentsfleet/release/pull/42"})},
    })));
    renderThread();
    expect(screen.getByRole("button", {name: /×2/, expanded: false}).textContent)
      .toContain("opened · agentsfleet/release#42 — Review release");
  });

  it("gives an empty malformed activity a readable default without exposing its metadata", () => {
    mockMalformedGroup([], ""); renderThread();
    expect(screen.getByText("Activity update")).toBeTruthy();
    expect(screen.getByText("Some activity details couldn’t be loaded.")).toBeTruthy();
  });

  it("keeps an approval without thread scope readable without offering a destination", () => {
    render(<ApprovalActivityElement data={APPROVAL} />);
    expect(screen.getByText(APPROVAL.headline)).toBeTruthy();
    expect(screen.queryByRole("link", {name: "View current request"})).toBeNull();
    expect(screen.queryByRole("button", {name: /approve|deny/i})).toBeNull();
  });

  it("shows recorded text and outcome with the default activity renderer", () => {
    const {container} = render(<FleetChatElementView element={{kind: "default-activity", data: {...APPROVAL, headline: "New integration update", notice: null}}} />);
    expect(screen.getByText("New integration update")).toBeTruthy();
    expect(screen.getByText(OUTCOME.WAITING_APPROVAL)).toBeTruthy();
    expect(screen.queryByText(/unsupported|not supported/i)).toBeNull();
    expect(container.querySelector("script, iframe, button")).toBeNull();
  });
});

function mockMalformedGroup(members: unknown, text = "Invalid grouped activity") {
  const turn = ev({id: "bad-group", role: "system", actor: "webhook:github", text});
  useFleetTurnStreamMock.mockReturnValue({
    turns: [turn], workTurns: [turn], connectionStatus: CONNECTION_STATUS.LIVE, isRunning: false,
    appendOptimistic: vi.fn(), reconcileOptimistic: vi.fn(), discardOptimistic: vi.fn(), retryConnection: vi.fn(),
    convertTurn: (record: FleetTurn) => ({
      ...convertTurn(record), metadata: {custom: {[GROUP_META.MEMBERS]: members}},
    }),
  });
}
