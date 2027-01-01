import userEvent from "@testing-library/user-event";
import { afterEach, expect, it } from "vitest";
import { cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { DurableTaskActivityTimeline } from "./TaskActivityTimeline";

afterEach(cleanup);

const progress = {activity_id: "019f0000-0000-7000-8000-000000000001", durable_task_id: null, source_turn_id: null,
  operation: "capture", provider: null, model: null, completed: 1};

it("mounts the complete history only while technical details are open", async () => {
  const items = ["preparing", "scanning", "uploading", "verifying", "saved"].map((phase, index) => ({
    kind: "durable_task_transfer_progress", progress: {...progress, phase, total: index ? 1 : null,
      bytes: index ? {acknowledged: 24, missing: 0, reused: 3} : undefined},
  }));
  render(<DurableTaskActivityTimeline value={{items}} />);
  const activity = within(screen.getByRole("region", {name: "Task activity"}));
  const disclosure = activity.getByText("Technical details (5 entries)").closest("details");
  expect(disclosure?.open).toBe(false);
  if (!disclosure) throw new Error("Missing technical details");
  expect(disclosure.querySelector("li")).toBeNull();
  fireEvent.click(activity.getByText("Technical details (5 entries)"));
  await activity.findByText("Recovery point saved");
  expect(activity.getAllByRole("listitem")).toHaveLength(5);
  expect(activity.getAllByText("1 of 1 objects")).toHaveLength(4);
  expect(activity.getAllByText(/24 bytes acknowledged/)).toHaveLength(4);
  expect(activity.getByRole("button", {name: "Copy output"})).toBeTruthy();
  fireEvent.click(activity.getByText("Technical details (5 entries)"));
  await waitFor(() => expect(disclosure.querySelector("li")).toBeNull());
});

it("uses the singular entry label and omits an empty or invalid record", () => {
  const view = render(<DurableTaskActivityTimeline value={null} />);
  expect(screen.queryByRole("region")).toBeNull();
  view.rerender(<DurableTaskActivityTimeline value={{items: []}} />);
  expect(screen.queryByRole("region")).toBeNull();
  view.rerender(<DurableTaskActivityTimeline value={{items: [{kind: "durable_task_transfer_progress",
    progress: {...progress, phase: "uploading", total: null}}]}} />);
  expect(screen.getByText("Technical details (1 entry)")).toBeTruthy();
});

it("includes the last transfer and copies every entry in a long history", async () => {
  const items = Array.from({length: 110}, (_, i) => ({
    kind: "durable_task_transfer_progress", progress: {...progress, operation: "restore", phase: "restoring",
      activity_id: `019f0000-0000-7000-8000-${String(i).padStart(12, "0")}`, completed: i, total: 110},
  }));
  const user = userEvent.setup();
  render(<DurableTaskActivityTimeline value={{items}} />);
  expect(screen.queryByText("109 of 110 objects")).toBeNull();
  await user.click(screen.getByText("Technical details (110 entries)"));
  await user.click(await screen.findByRole("button", {name: "Copy output"}));
  expect(screen.getAllByRole("listitem")).toHaveLength(110);
  expect(await navigator.clipboard.readText()).toBe(items.map(({progress}) =>
    `Restoring saved progress\n${progress.completed} of 110 objects`).join("\n"));
});
