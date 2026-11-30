import type { DurableTaskActivity } from "@/lib/task-activity";
import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { FleetWorkSidebar } from "@/components/domain/shared/summary/FleetWorkSidebar";
import { workActivity } from "@/components/domain/conversation/summary/WorkActivity";
import { DurableTaskNextStep } from "@/components/domain/tasks/TaskNextStep";
import { evt } from "./helpers/fleet-stream-fixtures";
import { detail, DURABLE_TASK_IDS } from "./helpers/task-reads";
afterEach(() => {cleanup(); vi.restoreAllMocks();});

it("shows Summary inline on mobile without touching the conversation draft", () => {
  render(<><textarea aria-label="Draft" defaultValue="Keep my exact draft" /><FleetWorkSidebar><p>PR 123 evidence</p></FleetWorkSidebar></>);
  expect(screen.getByRole("complementary", {name: "Summary"}).textContent).toContain("PR 123 evidence");
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByRole("textbox", {name: "Draft", hidden: true})).toHaveProperty("value", "Keep my exact draft");
});

it("mounts one desktop sidebar, and no work surface when no child exists", () => {
  const original = window.matchMedia;
  vi.spyOn(window, "matchMedia").mockImplementation(query => ({...original(query), matches: true}));
  const view = render(<FleetWorkSidebar><p>PR 123 evidence</p></FleetWorkSidebar>);
  expect(screen.getByRole("complementary", {name: "Summary"}).textContent).toContain("PR 123 evidence");
  expect(screen.queryByRole("button", {name: "Work context"})).toBeNull();
  view.rerender(<FleetWorkSidebar>{null}</FleetWorkSidebar>);
  expect(screen.queryByText("PR 123 evidence")).toBeNull();
});

it("attributes actions only to explicit task identities and retains recorded provenance", () => {
  const item: DurableTaskActivity = {kind: "durable_task_transfer_progress", progress: {activity_id: DURABLE_TASK_IDS[0], durable_task_id: DURABLE_TASK_IDS[0],
    source_turn_id: null, operation: "capture", phase: "uploading", provider: null, model: null, completed: 1, total: 2}};
  const turns = [evt(), evt({durableTaskActivity: {items: [item, {...item, progress: {...item.progress, durable_task_id: null}}]}})];
  const history = workActivity(turns, DURABLE_TASK_IDS[0]);
  expect(history.items).toEqual([item]);
  const recent = {...item, progress: {...item.progress, sequence: 1, phase: "saved" as const}};
  expect(workActivity([...turns, evt({durableTaskActivity: {items: [recent]}})], DURABLE_TASK_IDS[0]).items).toEqual([recent]);
  expect(workActivity(turns, DURABLE_TASK_IDS[1])).toEqual({items: []});

});

it("explains saved dependencies without inventing a next action from status", () => {
  const value = detail();
  const view = render(<DurableTaskNextStep detail={value} />);
  expect(screen.getByText(value.context.objective)).toBeTruthy();
  expect(screen.queryByText(/Waiting for/)).toBeNull();
  const dependency = {active: true, head: "a".repeat(40), updated_at: "2026-11-03T10:00:00Z", checks: []};
  view.rerender(<DurableTaskNextStep detail={{...value, dependency}} />);
  expect(screen.getByText("Waiting for the fleet to confirm the checks.")).toBeTruthy();
  const check = {id: 42, name: "check-42", app: "github-actions", status: "queued", conclusion: null};
  view.rerender(<DurableTaskNextStep detail={{...value, dependency: {...dependency, checks: [check]}}} />);
  expect(screen.getByText("Waiting for check-42.")).toBeTruthy();
  const vercel = {id: 43, name: "Vercel – agentsfleet-app", app: "vercel", status: "in_progress", conclusion: null};
  view.rerender(<DurableTaskNextStep detail={{...value, dependency: {...dependency, checks: [check, vercel]}}} />);
  expect(screen.getByText("Waiting for check-42, Vercel – agentsfleet-app.")).toBeTruthy();
});

it("hydrates the server-rendered Summary without mounting another reader", async () => {
  const {renderToString} = await import("react-dom/server");
  const original = window.matchMedia;
  vi.spyOn(window, "matchMedia").mockImplementation(query => ({...original(query), matches: true}));
  const element = <FleetWorkSidebar><p>Confirmed repair evidence</p></FleetWorkSidebar>;
  const container = document.createElement("div");
  container.innerHTML = renderToString(element);
  document.body.append(container);
  expect(container.textContent).toContain("Summary");
  expect(container.textContent).toContain("Confirmed repair evidence");
  render(element, {container, hydrate: true});
  expect(await screen.findByRole("complementary", {name: "Summary"})).toBeTruthy();
  expect(screen.getAllByText("Confirmed repair evidence")).toHaveLength(1);
  expect(screen.queryByRole("button", {name: "Work context"})).toBeNull();
});
