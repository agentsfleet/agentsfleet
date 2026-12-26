import { recordedChanges } from "@/components/domain/conversation/summary/recorded-changes";
import type { FleetToolCall } from "@/lib/streaming/fleet-stream-row";
import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { fleetSources } from "@/lib/fleet-sources";
import { WorkApprovals, WorkOutputs, WorkSources } from "@/components/domain/conversation/summary/WorkContextSections";
import { FleetListsProvider } from "@/components/domain/fleet/FleetListsProvider";
import { evt } from "./helpers/fleet-stream-fixtures";
import { detail, DURABLE_TASK_IDS } from "./helpers/task-reads";
afterEach(cleanup);

it("projects only explicitly saved repository policy and rejects malformed repository links", () => {
  for (const config of [null, [], "bad", {}, {repositories: true}]) expect(fleetSources(config)).toEqual({repositories: [], access: null});
  const saved = fleetSources({repositories: ["agentsfleet/agentsfleet", "agentsfleet/agentsfleet", "a/b", "../bad", "a/..", "https://evil.test", "a/b/c", 9],
    access: "write", installation_token: "secret", webhook_ingress: ["other/repo"]});
  expect(saved).toEqual({repositories: ["agentsfleet/agentsfleet", "a/b"], access: "write"});
  expect(fleetSources({access: "read"})).toEqual({repositories: [], access: "read"});
  expect(fleetSources({access: "admin"})).toEqual({repositories: [], access: null});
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
    ["read", "Set up for read-only access."],
    ["write", "Set up for write access."],
    [null, "Repository permissions are unspecified."],
  ] as const;
  for (const [access, label] of policies) {
    view.rerender(<WorkSources sources={fleetSources({repositories: ["a/b"], access})} />);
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
  const view = render(<WorkOutputs details={new Map()} hideEmpty turns={[]} />);
  expect(screen.queryByRole("region", {name: "Changes"})).toBeNull();
  view.rerender(<WorkOutputs details={new Map()} hideEmpty turns={turns} />);
  expect(screen.queryByRole("button", {name: "2 files"})).toBeNull();
  const changes = within(screen.getByRole("region", {name: "Changes"}));
  expect(changes.getByText("Write in progress")).toBeTruthy();
  expect(changes.getByText("src/repair.ts")).toBeTruthy();
  expect(changes.getByText("src/test.ts")).toBeTruthy();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(changes.getAllByText("Line totals unavailable")).toHaveLength(1);
  expect(screen.queryByRole("link")).toBeNull();
  view.rerender(<WorkOutputs details={new Map()} hideEmpty turns={[evt({tools: [tool({})]})]} />);
  expect(screen.getByText("src/repair.ts")).toBeTruthy();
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

it.each([1, 3, 4, 6, 32])("previews %i unique web sources independently of uploads and repositories", count => {
  const sources = Array.from({length: count}, (_, index) => ({title: `Article ${index + 1}`, url: `https://example.com/${index + 1}`}));
  const turns = [evt({tools: [tool({sources}), tool({sources: [{url: "https://example.com/1"}]})]})];
  render(<WorkSources turns={turns} files={[{id: "file", name: "brief.md"}]} sources={fleetSources({repositories: ["a/b"]})} />);
  const section = within(screen.getByRole("region", {name: "Sources"}));
  expect(section.getAllByRole("link", {name: /^Article /})).toHaveLength(Math.min(3, count));
  expect(section.getByRole("link", {name: "Article 1"})).toBeTruthy();
  const toggle = section.queryByRole("button", {name: `View all ${count} sources`});
  if (count <= 3) return expect(toggle).toBeNull();
  if (!toggle) throw new Error("Missing source list toggle");
  fireEvent.click(toggle);
  expect(section.getAllByRole("link", {name: /^Article /})).toHaveLength(count);
  expect(section.getByRole("link", {name: `Article ${count}`})).toBeTruthy();
  expect(section.getByRole("region", {name: "Web sources"}).tabIndex).toBe(0);
  fireEvent.click(section.getByText("1 attached file"));
  fireEvent.click(section.getByText("a/b"));
  fireEvent.click(section.getByRole("button", {name: "Show fewer sources"}));
  expect(section.getAllByRole("link", {name: /^Article /})).toHaveLength(3);
  expect(section.getByText("brief.md")).toBeTruthy();
  expect(section.getByRole("link", {name: "Open a/b on GitHub"})).toBeTruthy();
  expect(section.getByRole("region", {name: "Web sources"}).tabIndex).toBe(-1);
});

it("previews more than three configured repositories, pluralizes files/links, and falls back for non-GitHub providers", () => {
  const repos = [
    {id: "0199a801-1000-7000-8000-000000000001", provider: "github", repository: "acme/one", base_branch: "main", created_at: "2026-11-24T10:00:00Z"},
    {id: "0199a801-1000-7000-8000-000000000002", provider: "github", repository: "acme/two", base_branch: null, created_at: "2026-11-24T10:00:00Z"},
    {id: "0199a801-1000-7000-8000-000000000003", provider: "custom", repository: "acme/three", base_branch: "dev", created_at: "2026-11-24T10:00:00Z"},
    {id: "0199a801-1000-7000-8000-000000000004", provider: "github", repository: "acme/four", base_branch: "release", created_at: "2026-11-24T10:00:00Z"},
  ];
  const turns = [evt({tools: [tool({sources: [{title: "Doc 1", url: "https://example.com/1"}, {title: "Doc 2", url: "https://example.com/2"}]})]})];
  const files = [{id: "f1", name: "a.md"}, {id: "f2", name: "b.md"}];
  const view = render(
    <FleetListsProvider workspace="0199a801-1000-7000-8000-00000000000a" fleet="0199a801-1000-7000-8000-00000000000b"
      initial={{schedules: [], triggers: [], access: [], repositories: repos}}>
      <WorkSources sources={fleetSources({repositories: ["acme/one", "acme/two"], access: "read"})} files={files} turns={turns} />
    </FleetListsProvider>,
  );
  const section = within(screen.getByRole("region", {name: "Sources"}));
  expect(section.getByText("2 files · 2 links")).toBeTruthy();
  expect(section.getByText("acme/three")).toBeTruthy();
  fireEvent.click(section.getByRole("button", {name: "View all 4 repositories"}));
  expect(section.getByRole("link", {name: /acme\/four/})).toBeTruthy();
  view.rerender(
    <FleetListsProvider workspace="0199a801-1000-7000-8000-00000000000a" fleet="0199a801-1000-7000-8000-00000000000b"
      initial={{schedules: [], triggers: [], access: [], repositories: repos}}>
      <WorkSources sources={fleetSources({repositories: ["acme/one"], access: "write"})} turns={[evt({tools: [tool({sources: [{title: "Doc 1", url: "https://example.com/1"}]})]})]} />
    </FleetListsProvider>,
  );
  expect(within(screen.getByRole("region", {name: "Sources"})).getByText("1 link")).toBeTruthy();
});
