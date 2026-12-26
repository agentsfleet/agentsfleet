import { cleanup, fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { ChangesStrip } from "./ChangesStrip";
import type { FleetDurableTaskProps } from "../../tasks/FleetTaskProvider";
import { evt } from "@/tests/helpers/fleet-stream-fixtures";
import { ChangesSummary, WorkOutputs } from "./WorkContextSections";
import { RecordedChangeCounts, RecordedChangeRows } from "./RecordedChangeRows";
import { CurrentWorkSummaryContext } from "@/components/domain/shared/summary/FleetWorkSidebar";
import { launchReviewTurn, LAUNCH_REVIEW_ID } from "@/tests/e2e/fixtures/launch-review-activity";
import { launchChangeRepositories } from "@/tests/e2e/fixtures/launch-review-changes";

const state = vi.hoisted(() => ({view: null as Pick<FleetDurableTaskProps, "subject" | "turns" | "changeRepositories"> | null}));
vi.mock("../../tasks/FleetTaskProvider", () => ({useFleetDurableTaskView: () => state.view, useMessagesShownNote: () => undefined}));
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
  const {container} = render(<><ChangesStrip /><WorkOutputs details={new Map()} hideEmpty turns={turns} repositories={repositories} /></>);
  const strip = container.querySelector("[data-changes-strip]");
  if (!(strip instanceof HTMLElement)) throw new Error("Expected the changes flap");
  const flap = within(strip);
  expect(flap.getByText("6 files changed")).toBeTruthy();
  expect(flap.getByText("+271")).toBeTruthy();
  expect(flap.getByText("−3")).toBeTruthy();
  expect(flap.queryByRole("button")).toBeNull();
  const summary = within(screen.getByRole("region", {name: "Changes"}));
  expect(summary.getByText("web").parentElement?.textContent).toBe("web · 4 files changed+248 −3");
  expect(summary.getAllByRole("listitem")).toHaveLength(3);
  expect(summary.queryByText("docs")).toBeNull();
  fireEvent.click(summary.getByRole("button", {name: "View all 6 files"}));
  expect(summary.getByText("reference/docs").parentElement?.textContent).toBe("reference/docs · 2 files changed+23");
  for (const {path} of repositories) expect(summary.getByText(path)).toBeTruthy();
  expect(summary.getByText("+124").className).toContain("text-success");
});

it("previews three paths across repositories and opens all 32", () => {
  const changes = Array.from({length: 32}, (_, i) => ({path: `src/${i}/index.ts`, running: false,
    repository: {id: i < 16 ? "a" : "b", label: i < 16 ? "one" : "two", fullName: i < 16 ? "org/one" : "org/two"},
    lines: {kind: "unknown" as const}}));
  render(<ChangesSummary changes={changes} />);
  const preview = screen.getAllByRole("listitem");
  expect(preview).toHaveLength(3);
  fireEvent.click(screen.getByRole("button", {name: "View all 32 files"}));
  const list = within(screen.getByRole("region", {name: "Changed file paths"}));
  expect(list.getAllByRole("listitem")).toHaveLength(32);
  for (const change of changes) expect(list.getByText(change.path)).toBeTruthy();
  const toggle = screen.getByRole("button", {name: "Show fewer files"});
  expect(toggle.getAttribute("aria-expanded")).toBe("true");
  fireEvent.click(toggle);
  expect(toggle.getAttribute("aria-expanded")).toBe("false");
  expect(list.getAllByRole("listitem")).toHaveLength(3);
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
  render(<><ChangesStrip /><WorkOutputs details={new Map()} hideEmpty turns={turns} /></>);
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
  render(<><ChangesStrip /><WorkOutputs details={new Map()} hideEmpty turns={turns} /></>);
  const summary = within(screen.getByRole("region", {name: "Changes"}));
  expect(summary.getByText("src/moved.ts")).toBeTruthy();
  expect(summary.getAllByText("+248")).toHaveLength(2);
  expect(screen.queryByText("src/old.ts")).toBeNull();
});

it("shows unfinished writes inline without claiming a completed file count", () => {
  render(<ChangesSummary changes={[
    {path: "pending.ts", running: true, lines: {kind: "unknown"}},
    {path: "confirmed.ts", running: false, lines: {kind: "unknown"}},
  ]} />);
  expect(screen.getByText("Write in progress")).toBeTruthy();
  expect(screen.getByText("confirmed.ts")).toBeTruthy();
});

it("keeps a pending write separate from confirmed counts in the full list", () => {
  const repository = {id: "web", label: "web", fullName: "org/web"};
  const changes = Array.from({length: 6}, (_, index) => ({path: `file-${index}.ts`, running: index === 1,
    repository: index < 3 ? repository : undefined, lines: {kind: "unknown" as const}}));
  render(<ChangesSummary changes={changes} />);
  fireEvent.click(screen.getByRole("button", {name: "View all 6 files"}));
  const list = within(screen.getByRole("region", {name: "Changed file paths"}));
  expect(list.getByText("org/web").parentElement?.textContent).toBe("org/web · 3 files");
  expect(list.getByText("Write in progress")).toBeTruthy();
  expect(list.getByText("file-4.ts")).toBeTruthy();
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

it("shows missing line counts on only the affected row in a mixed list", () => {
  const list = render(<RecordedChangeRows changes={[]} />);
  expect(screen.queryByText("Line totals unavailable")).toBeNull();
  list.rerender(<RecordedChangeRows changes={[
    {path: "src/known.ts", running: false, lines: {kind: "complete", added: 3, removed: 1}},
    {path: "src/unknown.ts", running: false, lines: {kind: "unknown"}},
  ]} />);
  const [known, unknown] = screen.getAllByRole("listitem");
  expect(within(known!).getByText("+3")).toBeTruthy();
  expect(within(known!).queryByText("Line totals unavailable")).toBeNull();
  expect(within(unknown!).getByText("Line totals unavailable")).toBeTruthy();
});

it("keeps a root filename readable without a redundant path disclosure in compact Summary", () => {
  const name = "workspace-restoration-verification-report.md";
  render(<CurrentWorkSummaryContext value><RecordedChangeRows preview changes={[
    {path: name, running: false, lines: {kind: "complete", added: 6, removed: 0}},
    {path: "tests/restore.test.ts", running: false, lines: {kind: "unknown"}},
  ]} /></CurrentWorkSummaryContext>);
  expect(screen.getByTitle(name).textContent).toBe(name);
  expect(screen.queryByRole("button", {name})).toBeNull();
  const path = screen.getByRole("button", {name: "tests/restore.test.ts"});
  fireEvent.click(path);
  expect(path.getAttribute("aria-expanded")).toBe("true");
});
