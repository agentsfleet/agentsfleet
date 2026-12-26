import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { DurableTaskRepositoryProgress } from "@/components/domain/tasks/TaskRepositoryProgress";
import { detail, INSTANT, DURABLE_TASK_IDS } from "./helpers/task-reads";

const HEAD = "a".repeat(40);
const PUBLISHED = "b".repeat(40);

afterEach(cleanup);

it("distinguishes active dependency, consumed check evidence, and confirmed publication", () => {
  const task = detail();
  task.context.target = {kind: "existing_pr", repository: "agentsfleet/agentsfleet", number: 803,
    branch: "feat/m236-durable-tasks", head: HEAD, tree: HEAD, url: "https://github.com/agentsfleet/agentsfleet/pull/803"};
  task.dependency = {active: true, head: HEAD, updated_at: INSTANT, checks: [{id: 1, name: "check-1", app: "github-actions", status: "completed", conclusion: "success"}]};
  task.publication = {effect_id: DURABLE_TASK_IDS[0], ordinal: 1, state: "unknown", expected_head: HEAD,
    tested_tree: HEAD, commit: PUBLISHED, pull_request_url: task.context.target.url};
  const {rerender} = render(<DurableTaskRepositoryProgress detail={task} />);
  expect(screen.getByText("Waiting for checks").getAttribute("data-chat-loading")).not.toBe("true");
  rerender(<DurableTaskRepositoryProgress detail={task} tracking />);
  expect(screen.getByText("Waiting for checks").getAttribute("data-chat-loading")).toBe("true");
  expect(screen.getByText("Publication hasn’t been confirmed.")).toBeTruthy();
  expect(screen.getByText("Repository details").closest("details")?.open).toBe(false);
  expect(screen.getByText(/Publication unknown · no confirmed published head/)).toBeTruthy();
  expect(screen.queryByText(PUBLISHED)).toBeNull();
  rerender(<DurableTaskRepositoryProgress tracking detail={{...task, dependency: {...task.dependency, active: false},
    publication: {...task.publication, state: "confirmed"}}} />);
  expect(screen.queryByText("Waiting for checks")).toBeNull();
  expect(screen.getByText("Saved check results")).toBeTruthy();
  expect(screen.getByText("Saved check results").getAttribute("data-chat-loading")).not.toBe("true");
  expect(screen.getByText("Changes published")).toBeTruthy();
  expect(screen.getByText(PUBLISHED).closest("details")?.open).toBe(false);
  expect(screen.getByText(/completed · success/)).toBeTruthy();
  rerender(<DurableTaskRepositoryProgress detail={{...task, context: {...task.context, state: "done"},
    publication: {...task.publication, state: "confirmed", pull_request_url: "https://github.com/agentsfleet/agentsfleet/pull/804"}}} />);
  expect(screen.queryByText(PUBLISHED)).toBeNull();
  expect(screen.queryByText("Waiting for checks")).toBeNull();
  expect(screen.getByText("Saved check results")).toBeTruthy();
});

it("keeps absent and incomplete repository evidence explicit", () => {
  const task = detail();
  const view = render(<DurableTaskRepositoryProgress detail={task} />);
  expect(screen.queryByText(/Confirmed repository head/)).toBeNull();
  task.context.target = {kind: "api_only"};
  view.rerender(<DurableTaskRepositoryProgress detail={{...task}} />);
  expect(screen.queryByText(/Confirmed repository head/)).toBeNull();
  task.context.target = {kind: "existing_pr", repository: "a/b", number: 1, branch: "work", head: HEAD, tree: HEAD,
    url: "https://github.com/a/b/pull/1"};
  view.rerender(<DurableTaskRepositoryProgress detail={{...task}} />);
  expect(screen.getByText("No saved check dependency is recorded.")).toBeTruthy();
  task.dependency = {active: false, head: HEAD, updated_at: INSTANT, checks: [
    {id: 1, name: "check-1", app: "github-actions", status: "queued", conclusion: null},
    {id: 2, name: "check-2", app: "github-actions", status: "in_progress", conclusion: null},
    {id: 3, name: "check-3", app: "", status: "queued", conclusion: null},
  ]};
  task.publication = {effect_id: DURABLE_TASK_IDS[0], ordinal: 1, state: "confirmed", expected_head: HEAD,
    tested_tree: HEAD, commit: null, pull_request_url: task.context.target.url};
  view.rerender(<DurableTaskRepositoryProgress detail={{...task}} />);
  expect(screen.getByText(/Publication confirmed · no confirmed published head/)).toBeTruthy();
  expect(screen.getByText("check-1")).toBeTruthy();
  expect(screen.getAllByText(/github-actions/)).toHaveLength(2);
  expect(screen.getByText("check-3")).toBeTruthy();
  expect(screen.getAllByText(/no conclusion/)).toHaveLength(3);
});
