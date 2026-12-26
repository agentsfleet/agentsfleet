import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { evt } from "@/tests/helpers/fleet-stream-fixtures";
import { FleetDurableTaskProvider } from "../../tasks/FleetTaskProvider";
import { RunResources } from "./RunResources";
import { recordedChanges } from "./recorded-changes";
import { ChangesSummary, WorkSources } from "./WorkContextSections";

const NOTE = "From the messages shown";
const TURNS = [evt({tools: [
  {name: "file_edit", args: {path: "a.ts"}, changes: [{path: "a.ts", added: 1, removed: 0}], done: true, startedAtMs: 0, ms: 1, status: "succeeded",
    sources: [{url: "https://example.com/docs", title: "Docs"}]},
]})];

beforeEach(() => vi.stubGlobal("fetch", vi.fn(async () => Response.json({items: [], next_cursor: null}))));
afterEach(() => {cleanup(); vi.unstubAllGlobals();});

function sections(hasEarlier: boolean) {
  return <FleetDurableTaskProvider workspaceId="workspace" fleetId="fleet" subject="user" revision={0} turns={TURNS} hasEarlier={hasEarlier}>
    <ChangesSummary changes={recordedChanges(TURNS)} />
    <WorkSources turns={TURNS} />
    <RunResources rows={[{key: "p", kind: "process", label: "bun run dev", state: "Running", detail: ""}]} />
  </FleetDurableTaskProvider>;
}

it("says a list comes from the messages shown only while older messages are not loaded", () => {
  const view = render(sections(true));
  for (const name of ["Changes", "Sources", "Background processes"])
    expect(screen.getByRole("region", {name}).textContent).toContain(NOTE);
  view.rerender(sections(false));
  expect(screen.getByRole("region", {name: "Changes"})).toBeTruthy();
  expect(screen.queryByText(NOTE)).toBeNull();
});

it("leaves configured sources unmarked, for they do not come from messages", () => {
  render(<FleetDurableTaskProvider workspaceId="workspace" fleetId="fleet" subject="user" revision={0} hasEarlier>
    <WorkSources sources={{access: "read", repositories: ["agentsfleet/docs"]}} />
  </FleetDurableTaskProvider>);
  expect(screen.getByRole("region", {name: "Sources"}).textContent).not.toContain(NOTE);
});
