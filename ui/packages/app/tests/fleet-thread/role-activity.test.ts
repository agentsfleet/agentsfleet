import { ev, mockStream, renderThread } from "./harness";
import { DURABLE_TASK_IDS } from "../helpers/task-reads";
import { describe, expect, it } from "vitest";
import { act, fireEvent, screen, within } from "@testing-library/react";
import { OUTCOME, RUNNER_REFUSAL_SENTENCE } from "@/lib/turns/turn-summary";

describe("FleetThread — role rendering: activity groups and traces", () => {
  it("shows the received Slack message instead of raw event JSON", () => {
    mockStream([ev({role: "system", actor: "slack:member", text: "Message received", reply: "", status: "received",
      custom: {requestJson: JSON.stringify({message: "Diagnose the title regression", channel_id: "private-channel"})}})]);
    const {container} = renderThread();
    expect(screen.getByText("Slack")).toBeTruthy();
    expect(screen.queryByRole("button", {name: "View message"})).toBeNull();
    expect(screen.getByText("Diagnose the title regression")).toBeTruthy();
    expect(screen.queryByText("private-channel")).toBeNull();
    expect(container.querySelector("pre")).toBeNull();
  });

  it("shows a recorded gate response inline with its continuation and keeps the responding actor unattributed", () => {
    const parent = "0199a801-1000-7000-8000-000000000008";
    const actor = `continuation:${parent}`;
    const text = "Keep the colon in the title.";
    mockStream([ev({role: "system", actor, text: "continuation received", status: "processed", reply: "Checking punctuation.",
      custom: {requestJson: JSON.stringify({message: text, asked_turn_id: parent})}})]);
    renderThread();
    expect(screen.getByText(text)).toBeTruthy();
    expect(screen.getByText("Checking punctuation.")).toBeTruthy();
    expect(screen.getByText("Response recorded")).toBeTruthy();
    expect(screen.queryByText(/continuation received/i)).toBeNull();
    expect(screen.queryByText(parent)).toBeNull();
    expect(screen.queryByText("You")).toBeNull();
  });

  it("shows a neutral receipt while waiting for the saved answer", () => {
    const parent = "0199a801-1000-7000-8000-000000000008";
    mockStream([ev({role: "system", actor: `continuation:${parent}`, text: "Run resumed", status: "received", reply: ""})]);
    renderThread();
    expect(screen.getByText("Run resumed")).toBeTruthy();
    expect(screen.queryByText("Response recorded")).toBeNull();
    expect(screen.queryByText("Continuation")).toBeNull();
  });

  it("keeps an unrelated parent’s payload in details", () => {
    const text = "Different request";
    mockStream([ev({role: "system", actor: "continuation:older", text: "continuation received", status: "processed", reply: "",
      custom: {requestJson: JSON.stringify({message: text, asked_turn_id: "different"})}})]);
    renderThread();
    expect(screen.queryByText(text)).toBeNull();
    expect(screen.getByRole("button", {name: "Recorded event data"})).toBeTruthy();
  });

  it("keeps adjacent runs for one task in transcript order with their own status and progress", () => {
    const [task, other] = DURABLE_TASK_IDS;
    const assistant = ev({ role: "assistant", actor: "fleet" });
    const lint = { ...assistant, durableTaskId: task, durableTaskTitle: "Lint" };
    mockStream([
      { ...lint, id: "first", reply: "Waiting for checks.", durableTaskState: "waiting" },
      { ...lint, id: "second", reply: "Checks passed.", durableTaskState: "done" },
      { ...assistant, id: "chat", reply: "Both updates are visible." },
      { ...assistant, id: "third", reply: "Starting tests.", durableTaskId: other, durableTaskTitle: "Test" },
    ]);
    renderThread();
    const blocks = screen.getAllByTestId("task-run-block");
    expect(blocks.map(block => block.dataset.durableTaskId)).toEqual([task, task, other]);
    expect(blocks.map(block => block.getAttribute("aria-label"))).toEqual(["Lint · Waiting", "Lint · Done", "Test"]);
    const progress = blocks.map(block => within(block).getByRole("region", { name: "Run progress" }));
    expect(progress[0]?.textContent).toContain("Not run yet");
    expect(progress[1]?.textContent).toContain("Passed");
    expect(screen.getByText("Waiting for checks.").closest("section[data-durable-task-id]")).toBe(blocks[0]);
    expect(screen.getByText("Checks passed.").closest("section[data-durable-task-id]")).toBe(blocks[1]);
    expect(screen.getByText("Both updates are visible.").closest("section[data-durable-task-id]")).toBeNull();
  });

  it("keeps distinct task reports and gate responses out of repeated receipt groups", () => {
    const parent = "0199a801-1000-7000-8000-000000000008";
    const replies = ["Use ISO dates.", "Keep the title punctuation."];
    const reports = ["**Build passed.**", "**Scan passed.**"];
    mockStream([
      ...replies.map((message, index) => ev({id: `response-${index}`, role: "system", actor: `continuation:${parent}`,
        text: "Run resumed", status: "processed", reply: "", custom: {requestJson: JSON.stringify({message, asked_turn_id: parent})}})),
      ...reports.map((summary, index) => ev({id: `report-${index}`, role: "system", actor: `durable_task_report:${parent}`,
        text: "Verify the release · Done", status: "processed", reply: "", custom: {requestJson: JSON.stringify({
          kind: "durable_task_report", durable_task_id: parent, title: "Verify the release", state: "done", summary,
        })}})),
    ]);
    renderThread();
    expect(screen.queryByTestId("group-count")).toBeNull();
    for (const message of [...replies, "Build passed.", "Scan passed."]) expect(screen.getByText(message)).toBeTruthy();
  });

  it("keeps grouped Slack messages readable without exposing their envelopes", async () => {
    mockStream(["one", "two"].map(id => ev({id, role: "system", actor: "slack:member", text: "Message received", reply: "", status: "processed",
      custom: {requestJson: JSON.stringify({message: `Inspect ${id}`, channel_id: "private-channel"})}})));
    const {container} = renderThread();
    await act(async () => {fireEvent.click(screen.getByRole("button", {name: /×2/, expanded: false}));});
    expect(screen.queryByRole("button", {name: "View message"})).toBeNull();
    expect(screen.getByText("Inspect one")).toBeTruthy();
    expect(screen.getByText("Inspect two")).toBeTruthy();
    expect(screen.queryByText("private-channel")).toBeNull();
    expect(container.querySelector("pre")).toBeNull();
  });

  it("omits the disclosure for a live empty request placeholder", () => {
    mockStream([ev({role: "system", actor: "slack:member", text: "Message received", reply: "", status: "received", custom: {requestJson: "{}"}})]);
    renderThread();
    expect(screen.getByText("Message received")).toBeTruthy();
    expect(screen.queryByRole("button", {name: "Recorded event data"})).toBeNull();
  });
  it("collapses a run of identical deliveries into one row that opens on demand", async () => {
    const burst = Array.from({ length: 15 }, (_, i) =>
      ev({
        id: `burst_${i}`,
        role: "system",
        actor: "webhook:github",
        text: "edited · agentsfleet/agentsfleet#541",
        reply: "",
        status: "fleet_error",
        outcome: "Failed a startup safety check — no instructions configured",
        failureLabel: "startup_posture",
      }),
    );
    mockStream(burst);
    const { container } = renderThread();

    // Fifteen deliveries, one row — and the count is stated, not implied.
    expect(screen.getByTestId("group-count").textContent).toBe("×15");
    expect(container.querySelectorAll('[data-compact="true"]')).toHaveLength(0);

    // The count is a summary the operator can always check.
    const toggle = within(screen.getByRole("log", { name: "Chat" })).getByRole("button", { expanded: false });
    await act(async () => {
      fireEvent.click(toggle);
    });
    expect(container.querySelectorAll('[data-compact="true"]')).toHaveLength(
      15,
    );
    expect(screen.queryByTestId("failure-guidance")).toBeNull();
  });

  it("keeps each grouped delivery's payload reachable after expansion", async () => {
    const payload =
      '{"action":"opened","repo":"agentsfleet/agentsfleet","number":541}';
    mockStream([
      ev({
        id: "payload_1",
        role: "system",
        actor: "webhook:github",
        text: "opened · agentsfleet/agentsfleet#541",
        reply: "",
        status: "processed",
        custom: { requestJson: payload },
      }),
      ev({
        id: "payload_2",
        role: "system",
        actor: "webhook:github",
        text: "opened · agentsfleet/agentsfleet#541",
        reply: "",
        status: "processed",
        custom: { requestJson: payload },
      }),
    ]);
    renderThread();

    await act(async () => {
      fireEvent.click(within(screen.getByRole("log", { name: "Chat" })).getByRole("button", { expanded: false }));
    });
    expect(screen.getAllByText("Recorded event data")).toHaveLength(2);
  });

  it("keeps reply-bearing activity as separate conversation turns", async () => {
    // Reply-bearing turns are not grouped: each trigger and response needs
    // its own assistant-ui root, even when the trigger text is identical.
    const member = (id: string, reply: string, requestJson?: string) =>
      ev({
        id,
        role: "system",
        actor: "webhook:github",
        text: "edited #541",
        reply,
        status: "processed",
        outcome: OUTCOME.COMPLETED,
        ...(requestJson ? { custom: { requestJson } } : {}),
      });
    mockStream([
      member("g1", "", '{"action":"opened","repo":"o/r","number":1}'),
      member("g2", "reviewed it", undefined),
      member("g3", "reviewed it", undefined),
    ]);
    const { container } = renderThread();

    expect(screen.queryByTestId("group-count")).toBeNull();
    expect(container.querySelectorAll('[data-compact="true"]')).toHaveLength(3);
    expect(container.querySelectorAll('[data-role="assistant"]')).toHaveLength(
      2,
    );
    fireEvent.click(screen.getByRole("button", { name: "Recorded event data" }));
    expect(screen.getByText(/"repo":\s*"o\/r"/)).toBeTruthy();
  });

  it("links out from an activity delivery that carries only a run URL", () => {
    // A completed-run payload has a link but no repository reference, so the
    // annotation renders a generic source action.
    mockStream([
      ev({
        id: "run1",
        role: "system",
        actor: "webhook:github",
        text: "ci finished",
        reply: "",
        status: "processed",
        outcome: OUTCOME.COMPLETED,
        custom: {
          requestJson:
            '{"workflow_name":"ci","conclusion":"success","repo":"o/r","run_url":"https://ci.example.test/1"}',
        },
      }),
    ]);
    const { container } = renderThread();
    const link = container.querySelector('a[href^="https://ci.example.test"]');
    expect(link).toBeTruthy();
    expect(container.querySelector('[data-slot="badge"]')).toBeNull();
  });

  it("shows a startup failure without duplicating the operator payload", () => {
    // One durable turn: the operator steered, the run failed a startup check.
    // The reply states the outcome and points at the fix.
    mockStream([
      ev({
        id: "steer_fail",
        role: "user",
        actor: "steer:user_abc",
        text: "deploy the review guidelines",
        reply: "",
        status: "fleet_error",
        outcome: "Failed a startup safety check",
        failureLabel: "startup_posture",
        custom: { requestJson: '{"message":"deploy the review guidelines"}' },
      }),
    ]);
    renderThread();
    expect(screen.queryByText("Details")).toBeNull();
    const alert = screen.getByRole("alert", {name: "Couldn’t complete this request"});
    expect(alert.textContent).toContain(RUNNER_REFUSAL_SENTENCE);
    expect(alert.textContent).toContain("Couldn’t complete this request");
    expect(screen.getAllByText("deploy the review guidelines", {exact: true})).toHaveLength(1);
    expect(screen.getByRole("button", {name: "View details"})).toBeTruthy();
    expect(screen.queryByTestId("failure-guidance")).toBeNull();
  });

  it("streams a fleet reply that has begun but not finished", () => {
    // A reply mid-stream: status received, partial text already accumulated.
    // The reply body shows with the streaming cursor, not the working dots.
    mockStream([
      ev({
        id: "sr",
        role: "assistant",
        actor: "fleet",
        text: "",
        reply: "Half a thought",
        status: "received",
        outcome: OUTCOME.WORKING,
      }),
    ]);
    renderThread();
    expect(screen.getByText(/Half a thought/)).toBeTruthy();
    expect(screen.getByLabelText("streaming")).toBeTruthy();
  });

  it("breaks a group when the operator speaks mid-burst", () => {
    const activity = (id: string) =>
      ev({
        id,
        role: "system",
        actor: "webhook:github",
        text: "edited #541",
        reply: "",
        status: "fleet_error",
      });
    mockStream([
      activity("a1"),
      activity("a2"),
      ev({ role: "user", actor: "steer:user_abc", text: "what is going on?" }),
      activity("b1"),
      activity("b2"),
    ]);
    const { container } = renderThread();

    // Two groups, and the operator's question still reads as their own row.
    expect(container.querySelectorAll('[data-group="true"]')).toHaveLength(2);
    expect(screen.getByText("what is going on?")).toBeTruthy();
  });

  it("renders an integration delivery as a flat trace with reachable payload", () => {
    mockStream([
      ev({
        role: "system",
        actor: "webhook:github",
        text: "opened · agentsfleet/agentsfleet#541 — Fix routing",
        reply: "",
        status: "processed",
        outcome: OUTCOME.COMPLETED,
        custom: {
          requestJson:
            '{"action":"opened","repo":"agentsfleet/agentsfleet","number":541}',
        },
      }),
    ]);
    const { container } = renderThread();

    // One integration record, not a duplicated source row plus outcome row.
    const tick = container.querySelector('[data-compact="true"]');
    expect(tick).toBeTruthy();
    expect(container.querySelectorAll('[data-role="system"]')).toHaveLength(1);
    expect(tick?.textContent).toContain("agentsfleet/agentsfleet#541");
    // The outcome is readable beneath the source context, not another row.
    expect(screen.getByText(OUTCOME.COMPLETED).className).toMatch(
      /text-muted-foreground/,
    );
    // Disclosure remains reachable beside the source evidence.
    expect(screen.getByText("Recorded event data")).toBeTruthy();
  });

  it("keeps conversation rows distinct without sender chrome", () => {
    mockStream([
      ev({
        role: "user",
        actor: "steer:user_abc",
        text: "deploy staging",
        reply: "",
      }),
      ev({ role: "assistant", actor: "fleet", text: "", reply: "Deployed." }),
    ]);
    const { container } = renderThread();

    expect(container.querySelector('[data-compact="true"]')).toBeNull();
    expect(container.querySelectorAll("[data-chip]")).toHaveLength(0);
    expect(screen.getByText("deploy staging")).toBeTruthy();
    expect(screen.getByText("Deployed.")).toBeTruthy();
  });
});
