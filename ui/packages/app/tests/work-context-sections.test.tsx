import { recordedChanges } from "@/components/domain/conversation/summary/recorded-changes";
import type { FleetToolCall } from "@/lib/streaming/fleet-stream-row";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { fleetSources } from "@/lib/fleet-sources";
import { WorkApprovals, WorkChanges, WorkOutputs, WorkSources } from "@/components/domain/conversation/summary/WorkContextSections";
import { evt } from "./helpers/fleet-stream-fixtures";
import { detail, DURABLE_TASK_IDS } from "./helpers/task-reads";
afterEach(cleanup);

it("projects only explicitly saved repository policy and rejects malformed repository links", () => {
  for (const config of [null, [], "bad", {}, {repositories: true}]) expect(fleetSources(config)).toEqual({repositories: [], access: null, publication: null});
  const saved = fleetSources({repositories: ["agentsfleet/agentsfleet", "agentsfleet/agentsfleet", "a/b", "../bad", "a/..", "https://evil.test", "a/b/c", 9],
    access: "write", publication: "existing_pr", installation_token: "secret", webhook_ingress: ["other/repo"]});
  expect(saved).toEqual({repositories: ["agentsfleet/agentsfleet", "a/b"], access: "write", publication: "existing_pr"});
  expect(fleetSources({access: "read", publication: "event_draft"})).toEqual({repositories: [], access: "read", publication: "event_draft"});
  expect(fleetSources({access: "admin", publication: "push"})).toEqual({repositories: [], access: null, publication: null});
});

it("labels sources as saved policy without claiming fresh connected permissions", () => {
  const view = render(<WorkSources />);
  expect(screen.getByText("No sources configured.")).toBeTruthy();
  view.rerender(<WorkSources sources={fleetSources({repositories: ["a/b"]})} />);
  const disclosure = screen.getByRole("region", {name: "Sources"}).querySelector("summary")!;
  expect(disclosure.closest("details")?.open).toBe(false);
  fireEvent.click(disclosure);
  const link = screen.getByRole("link", {name: "Open a/b on GitHub"});
  expect(link.textContent).toBe("Open on GitHub");
  expect(link.getAttribute("href")).toBe("https://github.com/a/b");
  expect(screen.getAllByText("a/b")).toHaveLength(1);
  expect(screen.getByText("Repository permissions are unspecified.")).toBeTruthy();
  const policies = [
    ["read", "existing_pr", "Set up for read-only access."],
    ["write", null, "Set up for write access."],
    ["write", "existing_pr", "Set up to update existing pull requests."],
    ["write", "event_draft", "Set up to open draft pull requests from events."],
    [null, "existing_pr", "Changes target existing pull requests."],
    [null, "event_draft", "Events target draft pull requests."],
  ] as const;
  for (const [access, publication, label] of policies) {
    view.rerender(<WorkSources sources={fleetSources({repositories: ["a/b"], access, publication})} />);
    expect(screen.getByText(label)).toBeTruthy();
  }
});

function tool(over: Partial<FleetToolCall>): FleetToolCall {
  return {name: "file_write", args: {path: "src/repair.ts"}, startedAtMs: 0, ms: 1, done: true, status: "succeeded", ...over};
}
it("changes contain recorded writes, exclude reads and failed or unconfirmed mutations, and never render a diff", () => {
  const ignored = [tool({name: "file_read"}), tool({status: "failed"}), tool({status: "interrupted"}), tool({status: undefined}), tool({args: {path: 42}}), tool({args: {path: " "}}), tool({args: undefined})];
  expect(recordedChanges([evt(), evt({tools: ignored})])).toEqual([]);
  const turns = [evt({tools: [tool({}), tool({name: "file_edit", args: {path: "src/test.ts"}, done: false, status: undefined}), tool({})]})];
  expect(recordedChanges(turns)).toEqual([{path: "src/repair.ts", running: false, lines: {kind: "unknown"}}, {path: "src/test.ts", running: true, lines: {kind: "unknown"}}]);
  const view = render(<WorkChanges turns={[]} />);
  expect(screen.queryByRole("region", {name: "Changes"})).toBeNull();
  view.rerender(<WorkChanges turns={turns} />);
  fireEvent.click(screen.getByText("2 files"));
  const changes = within(screen.getByRole("dialog", {name: "Recorded changes"}));
  expect(changes.getByText("Write in progress")).toBeTruthy();
  expect(changes.getByText("src/repair.ts")).toBeTruthy();
  expect(changes.getByText("src/test.ts")).toBeTruthy();
  expect(changes.getByText(/Counts describe recorded edits; repository diffs and publication may differ/)).toBeTruthy();
  expect(changes.getAllByText("Line totals unavailable")).toHaveLength(3);
  expect(screen.queryByRole("link")).toBeNull();
  view.rerender(<WorkChanges turns={[evt({tools: [tool({})]})]} />);
  expect(screen.getByText("1 file")).toBeTruthy();
});

it("related pull requests use saved target links without claiming they were published outputs", () => {
  const value = detail();
  const view = render(<WorkOutputs details={new Map([["task", {kind: "ready", value}]])} />);
  expect(screen.getByText("No outputs yet.")).toBeTruthy();
  const target = {kind: "existing_pr" as const, repository: "a/b", number: 123, branch: "repair", head: "a".repeat(40), tree: "b".repeat(40), url: "https://github.com/a/b/pull/123"};
  const saved = {...value, context: {...value.context, target}};
  view.rerender(<WorkOutputs details={new Map([["task", {kind: "ready", value: saved}], ["same-pr", {kind: "ready", value: saved}]])} />);
  expect(within(screen.getByRole("region", {name: "Pull requests"})).getByRole("link").getAttribute("href")).toBe(target.url);
  expect(screen.queryByRole("region", {name: "Output"})).toBeNull();
  expect(screen.getAllByRole("link")).toHaveLength(1);
  expect(screen.queryByText(/last confirmed/)).toBeNull();
  view.rerender(<WorkOutputs details={new Map([["task", {kind: "failed", reason: "unreachable", previous: saved}]])} />);
  expect(screen.getByRole("link", {name: "Pull request #123 · a/b Last confirmed"})).toBeTruthy();
  view.rerender(<WorkOutputs details={new Map([["task", {kind: "failed", reason: "access", previous: null}]])} />);
  expect(screen.queryByRole("link")).toBeNull();
});

it("lists a confirmed publication only as an output while retaining other related pull requests", () => {
  const task = detail();
  const target = {kind: "existing_pr" as const, repository: "a/b", number: 123, branch: "repair", head: "a".repeat(40), tree: "b".repeat(40), url: "https://github.com/a/b/pull/123"};
  const related = {...task, context: {...task.context, target}};
  const published = {...related, publication: {effect_id: DURABLE_TASK_IDS[0], ordinal: 1, state: "confirmed" as const,
    expected_head: target.head, tested_tree: target.tree, commit: "c".repeat(40), pull_request_url: target.url}};
  const other = {...related, context: {...related.context, target: {...target, number: 124, url: "https://github.com/a/b/pull/124"}}};
  render(<WorkOutputs details={new Map([
    ["published", {kind: "ready", value: published}], ["earlier", {kind: "ready", value: related}], ["other", {kind: "ready", value: other}],
  ])} />);
  expect(within(screen.getByRole("region", {name: "Output"})).getByRole("link", {name: /^Pull request #123/})).toBeTruthy();
  expect(within(screen.getByRole("region", {name: "Pull requests"})).getByRole("link", {name: /^Pull request #124/})).toBeTruthy();
  expect(screen.getAllByRole("link")).toHaveLength(2);
});


it("distinguishes outputs still loading from unavailable and confirmed empty targets", () => {
  const view = render(<WorkOutputs details={new Map()} expectedDetails={1} />);
  expect(screen.getByText("Loading outputs…")).toBeTruthy();
  view.rerender(<WorkOutputs details={new Map([["task", {kind: "loading", previous: null}]])} />);
  expect(screen.getByText("Loading outputs…")).toBeTruthy();
  view.rerender(<WorkOutputs details={new Map([["task", {kind: "failed", reason: "unreachable", previous: null}]])} />);
  expect(screen.getByText("Outputs unavailable.")).toBeTruthy();
  view.rerender(<WorkOutputs details={new Map([["task", {kind: "ready", value: detail()}]])} />);
  expect(screen.getByText("No outputs yet.")).toBeTruthy();
});

it("keeps multiple configured repositories behind one closed disclosure", () => {
  render(<WorkSources sources={fleetSources({repositories: ["a/b", "c/d"]})} />);
  const disclosure = screen.getByText("2 repositories").closest("summary");
  expect(disclosure?.parentElement?.getAttribute("open")).toBeNull();
  fireEvent.click(disclosure!);
  expect(screen.getByRole("link", {name: "c/d"}).getAttribute("href")).toBe("https://github.com/c/d");
});

it("retains attached source names without implying a configured repository", () => {
  render(<WorkSources files={[{id: "brief", name: "launch-brief.md"}]} turns={[evt(), evt({tools: [tool({})]})]} />);
  fireEvent.click(screen.getByText("1 attached file"));
  expect(screen.getByText("launch-brief.md")).toBeTruthy();
  expect(screen.queryByText("No sources configured.")).toBeNull();
  expect(screen.queryByRole("link")).toBeNull();
});

it("omits empty approval guidance and names the total when linking to the fleet", () => {
  const view = render(<WorkApprovals />);
  expect(screen.queryByRole("region")).toBeNull();
  view.rerender(<WorkApprovals approvals={{count: 2, href: "/review"}} />);
  expect(screen.getByRole("link", {name: "Open fleet with 2 pending approvals"}).getAttribute("href")).toBe("/review");
});
