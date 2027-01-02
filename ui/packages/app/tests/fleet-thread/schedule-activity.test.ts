import { mockStream, renderThread, serverTurn, threadElement } from "./harness";
import { expect, it } from "vitest";
import { act, fireEvent, screen } from "@testing-library/react";
import { rowToTurn } from "@/lib/streaming/fleet-stream-row";
import { SCHEDULE_TURN, SCHEDULE_SNAPSHOT } from "../helpers/schedule-activity";

it("keeps schedule messages and confirmed outcomes readable through a queued-to-run update", () => {
  const queued = serverTurn({...SCHEDULE_TURN, status: "queued"});
  mockStream([rowToTurn(queued)]);
  const view = renderThread();
  const headline = "Scheduled wake-up: Review support failures — 東京 🦉";
  expect(screen.getByText(headline)).toBeTruthy();
  expect(screen.queryByRole("button", {name: "Run details"})).toBeNull();
  expect(screen.queryByRole("button", {name: "Recorded event data"})).toBeNull();
  mockStream([rowToTurn({...queued, status: "fleet_error", failure_label: "oom_kill", failure_detail: "Memory cap reached"})]);
  view.rerender(threadElement());
  expect(screen.getByText(headline)).toBeTruthy();
  expect(screen.getByText(/Ran out of memory/)).toBeTruthy();
  expect(screen.getByRole("button", {name: "Run details"})).toBeTruthy();
  expect(view.container.querySelectorAll('[data-compact="true"]')).toHaveLength(1);
  expect(view.container.querySelector("pre")).toBeNull();
});

it("retains native run identity for every expanded schedule fire in a burst", async () => {
  const first = rowToTurn(SCHEDULE_TURN);
  mockStream([first, {...first, id: "second-fire"}]);
  renderThread();
  expect(screen.queryByRole("button", {name: "Run details"})).toBeNull();
  await act(async () => {fireEvent.click(screen.getByRole("button", {name: /×2/, expanded: false}));});
  expect(screen.getAllByRole("button", {name: "Run details"})).toHaveLength(2);
  expect(screen.getAllByText("Completed.")).toHaveLength(3);
  expect(screen.queryByRole("button", {name: "Recorded event data"})).toBeNull();
});

it("shows a sync failure as a recorded fact without JSON, a run link, or an assistant reply", () => {
  const fact = {...SCHEDULE_SNAPSHOT, kind: "schedule_sync_failed", sync: "failed", last_error: "Scheduler refused.",
    url: "https://should-stay-private.test", diagnostic: "unapproved body"};
  mockStream([rowToTurn({...SCHEDULE_TURN, actor: "system", event_type: "activity", status: "recorded", request_json: JSON.stringify(fact)})]);
  const {container} = renderThread();
  expect(screen.getByText(/Scheduler refused. Will retry on the next sync./)).toBeTruthy();
  expect(screen.queryByText("unapproved body")).toBeNull();
  expect(screen.queryByRole("button", {name: "Run details"})).toBeNull();
  expect(screen.queryByRole("button", {name: "Recorded event data"})).toBeNull();
  expect(container.querySelector('[data-role="assistant"]')).toBeNull();
  expect(screen.queryByRole("link")).toBeNull();
  expect(container.querySelector("pre")).toBeNull();
});

it("keeps excluded payload fields hidden when repeated schedule receipts are expanded", async () => {
  const payload = JSON.stringify({...SCHEDULE_SNAPSHOT, kind: "schedule_sync_failed", sync: "failed",
    last_error: "Scheduler refused.", diagnostic: "private diagnostic", url: "https://private.test"});
  const first = rowToTurn({...SCHEDULE_TURN, actor: "system", event_type: "activity", status: "recorded", request_json: payload});
  mockStream([first, {...first, id: "repeated-sync-failure"}]);
  const {container} = renderThread();
  expect(screen.getByTestId("group-count").textContent).toBe("×2");
  await act(async () => {fireEvent.click(screen.getByRole("button", {name: /×2/, expanded: false}));});
  expect(screen.getAllByText(/Scheduler refused. Will retry on the next sync./)).toHaveLength(3);
  expect(screen.queryByRole("button", {name: "Recorded event data"})).toBeNull();
  expect(screen.queryByRole("button", {name: "Run details"})).toBeNull();
  expect(screen.queryByText("private diagnostic")).toBeNull();
  expect(container.querySelector("pre, a")).toBeNull();
});

it("names a durable task stop and discloses the recorded report separately", () => {
  const id = "019f0000-0000-7000-8000-000000000001";
  const markdown = "## Checks\n\n**No release found.**\n\n| Check | Result |\n| --- | --- |\n| Tag | Missing |\n\n```sh\ngit tag --list\n```";
  const payload = {kind: "durable_task_report", durable_task_id: id, title: "Check the release",
    state: "blocked", summary: markdown, reason: "Missing tag", generation: 2};
  const row = {...SCHEDULE_TURN, event_type: "chat", actor: "durable_task_report:" + id, request_json: JSON.stringify(payload)};
  mockStream([rowToTurn(row)]);
  const {container} = renderThread();
  expect(screen.getByText("Task report")).toBeTruthy();
  expect(screen.getByText("Check the release · Blocked")).toBeTruthy();
  expect(screen.getByRole("heading", {name: "Checks"})).toBeTruthy();
  expect(container.querySelector(".fleet-markdown strong")?.textContent).toBe("No release found.");
  expect(screen.getByRole("cell", {name: "Missing"})).toBeTruthy();
  expect(container.querySelector("[data-code-block] pre code")?.textContent).toBe("git tag --list\n");
  expect(screen.getByRole("button", {name: "Copy code"})).toBeTruthy();
  fireEvent.click(screen.getByRole("button", {name: "Report details"}));
  expect(screen.getByRole("button", {name: "Copy JSON"})).toBeTruthy();
  expect([...container.querySelectorAll("pre")].at(-1)?.textContent).toContain("Missing tag");
  expect(rowToTurn({...row, actor: "slack:member"}).text).toBe("Message received");
  expect(rowToTurn({...row, actor: "durable_task_report:other"}).text).toBe("Message received");
  const headline = (state: string, summary: string | null, reason: string | null) =>
    rowToTurn({...row, request_json: JSON.stringify({...payload, state, summary, reason})}).text;
  expect(headline("blocked", null, "Missing tag")).toBe("Check the release · Blocked");
  expect(headline("paused", null, "human_control")).toBe("Check the release · Paused");
  expect(headline("cancelled", null, "fleet_control")).toBe("Check the release · Canceled");
  const longSummary = "Review the result. ".repeat(24) + "✅";
  expect(headline("done", longSummary, null)).toBe("Check the release · Done");
});

it("shows a saved question report as history without requesting another reply", () => {
  const id = "019f0000-0000-7000-8000-000000000001";
  const payload = {kind: "durable_task_report", durable_task_id: id, title: "Check the release",
    state: "question", summary: "Which tag?", generation: 2};
  mockStream([rowToTurn({...SCHEDULE_TURN, event_type: "chat", actor: "durable_task_report:" + id,
    request_json: JSON.stringify(payload)})]);
  renderThread();
  expect(screen.getByText("Check the release · Reply requested")).toBeTruthy();
  expect(screen.getByText("Which tag?")).toBeTruthy();
  expect(screen.queryByText(/Needs a reply|Answered/)).toBeNull();
});
