import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { ChangesStrip } from "./ChangesStrip";
import type { FleetDurableTaskProps } from "../../tasks/FleetTaskProvider";
import { evt } from "@/tests/helpers/fleet-stream-fixtures";
import { ChangesSummary, WorkChanges } from "./WorkContextSections";
import { RecordedChangeCounts } from "./RecordedChangeRows";
import { launchReviewTurn, LAUNCH_REVIEW_ID } from "@/tests/e2e/fixtures/launch-review-activity";
import { launchChangeRepositories } from "@/tests/e2e/fixtures/launch-review-changes";

const state = vi.hoisted(() => ({view: null as Pick<FleetDurableTaskProps, "subject" | "turns" | "changeRepositories"> | null}));
vi.mock("../../tasks/FleetTaskProvider", () => ({useFleetDurableTaskView: () => state.view}));
afterEach(() => {cleanup(); state.view = null;});

it("shows no change claim without an identity or confirmed writes", () => {
  const view = render(<ChangesStrip />);
  state.view = {subject: "operator"};
  view.rerender(<ChangesStrip />);
  expect(screen.queryByRole("button")).toBeNull();
  state.view = {subject: "operator", turns: [evt({tools: [
    {name: "file_write", args: {path: "pending.ts"}, done: false, startedAtMs: 0, ms: null},
    {name: "file_write", args: {path: "failed.ts"}, done: true, startedAtMs: 0, ms: 1, status: "failed"},
  ]})]};
  view.rerender(<ChangesStrip />);
  expect(screen.queryByRole("button")).toBeNull();
});

it("counts confirmed writes in the read-only flap and opens repository files inline", () => {
  const turns = [launchReviewTurn(0)];
  const repositories = launchChangeRepositories(LAUNCH_REVIEW_ID);
  state.view = {subject: "operator", turns, changeRepositories: repositories};
  const {container} = render(<><ChangesStrip /><WorkChanges turns={turns} repositories={repositories} /></>);
  const strip = container.querySelector("[data-changes-strip]");
  if (!(strip instanceof HTMLElement)) throw new Error("Expected the changes flap");
  const flap = within(strip);
  expect(flap.getByText("6 files changed")).toBeTruthy();
  expect(flap.getByText("+271")).toBeTruthy();
  expect(flap.getByText("−3")).toBeTruthy();
  expect(flap.queryByRole("button")).toBeNull();
  const summary = within(screen.getByRole("region", {name: "Changes"}));
  const web = summary.getByRole("button", {name: /web · 4 files changed/});
  const docs = summary.getByRole("button", {name: /docs · 2 files changed/});
  expect(web.textContent).toBe("web · 4 files changed+248−3");
  expect(docs.textContent).toBe("docs · 2 files changed+23");
  for (const {path} of repositories) expect(summary.queryByText(path)).toBeNull();
  fireEvent.click(web);
  fireEvent.click(docs);
  for (const {path} of repositories) expect(summary.getByText(path)).toBeTruthy();
  expect(summary.getByText("+124").className).toContain("text-success");
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("identifies same-name repositories without adding a file disclosure", () => {
  const changes = ["acme", "beta"].map(id => ({
    path: "notes.md", running: false, lines: {kind: "unknown" as const},
    repository: {id, label: "web", fullName: `${id}/web`},
  }));
  render(<ChangesSummary changes={changes} />);
  expect(screen.getByText("acme/web")).toBeTruthy();
  expect(screen.getByText("beta/web")).toBeTruthy();
  expect(screen.getAllByText("notes.md")).toHaveLength(2);
  expect(screen.queryByRole("button")).toBeNull();
});

it("keeps a one-file receipt compact when line totals are unavailable", () => {
  const turns = [evt({tools: [{name: "file_write", args: {path: "web/record.md"}, done: true, status: "succeeded", startedAtMs: 0, ms: 1}]})];
  state.view = {subject: "operator", turns};
  render(<><ChangesStrip /><WorkChanges turns={turns} /></>);
  expect(screen.getByText("1 file changed")).toBeTruthy();
  expect(screen.getByText("web/record.md")).toBeTruthy();
  expect(screen.getAllByText("Line totals unavailable")).toHaveLength(1);
  expect(screen.queryByRole("button")).toBeNull();
});

it("shows the confirmed native patch destination and totals in Summary", () => {
  const turns = [evt({tools: [{name: "apply_patch", done: true, status: "succeeded", startedAtMs: 0, ms: 1,
    args: {patch: ("*** Begin Patch\n*** Update File: src/old.ts\n" + "x".repeat(256)).slice(0, 256)},
    outputHead: "Success. Updated the following files:\nM src/moved.ts\n+248 −3", outputLineCount: 3,
  }]})];
  state.view = {subject: "operator", turns};
  render(<><ChangesStrip /><WorkChanges turns={turns} /></>);
  const summary = within(screen.getByRole("region", {name: "Changes"}));
  expect(summary.getByText("src/moved.ts")).toBeTruthy();
  expect(summary.getByText("+248")).toBeTruthy();
  expect(screen.queryByText("src/old.ts")).toBeNull();
});

it("shows unfinished writes inline without claiming a completed file count", () => {
  render(<ChangesSummary changes={[
    {path: "pending.ts", running: true, lines: {kind: "unknown"}},
    {path: "confirmed.ts", running: false, lines: {kind: "unknown"}},
  ]} />);
  const files = screen.getByRole("button", {name: "2 files"});
  expect(screen.queryByText("pending.ts")).toBeNull();
  fireEvent.click(files);
  expect(screen.getByText("Write in progress")).toBeTruthy();
  expect(screen.getByText("confirmed.ts")).toBeTruthy();
});

it("preserves partial counts and distinguishes a known zero from unknown totals", () => {
  render(<><RecordedChangeCounts lines={{kind: "partial", added: 2, removed: 0}} />
    <RecordedChangeCounts lines={{kind: "complete", added: 0, removed: 3}} />
    <RecordedChangeCounts lines={{kind: "complete", added: 0, removed: 0}} /></>);
  expect(screen.getByText("At least")).toBeTruthy();
  expect(screen.getByText("+2")).toBeTruthy();
  expect(screen.getByText("−3")).toBeTruthy();
  expect(screen.getByText("+0")).toBeTruthy();
  expect(screen.queryByText("−0")).toBeNull();
  expect(screen.queryByText("Line totals unavailable")).toBeNull();
});

it("counts deduplicated confirmed paths and clears the flap when identity is lost", () => {
  const write = (path: string) => ({name: "file_write", args: {path}, done: true, startedAtMs: 0, ms: 1, status: "succeeded" as const});
  state.view = {subject: "operator", turns: [evt({tools: [write("src/one.ts"), write("src/one.ts"),
    {name: "file_write", args: {path: "src/one.ts"}, done: false, startedAtMs: 1, ms: null},
  ]})]};
  const view = render(<ChangesStrip />);
  expect(screen.getByText("1 file changed")).toBeTruthy();
  state.view = {subject: "operator", turns: [evt({tools: [write("src/one.ts"), write("src/two.ts")]})]};
  view.rerender(<ChangesStrip />);
  expect(screen.getByText("2 files changed")).toBeTruthy();
  expect(screen.queryByRole("link")).toBeNull();
  state.view = {subject: null, turns: state.view.turns};
  view.rerender(<ChangesStrip />);
  expect(screen.queryByText("2 files changed")).toBeNull();
});
