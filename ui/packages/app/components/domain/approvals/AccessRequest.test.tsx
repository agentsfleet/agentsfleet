import { cleanup, render, renderHook, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { FLEET_ID, WORKSPACE } from "@/tests/helpers/fleet-fixtures";
import { AccessRequest, useAccessTitle } from "./AccessRequest";

const context = vi.hoisted(() => ({current: undefined as {access: {kind: string; items: unknown[]}} | undefined}));
vi.mock("../fleet/FleetListsProvider", () => ({useFleetLists: () => context.current}));

const GATE = {
  gate_id: "gate-access",
  workspace_id: WORKSPACE,
  fleet_id: FLEET_ID,
  status: "pending" as const,
  gate_type: "access_restore",
  proposed_action: "restore access to github",
  tool_name: "request_access",
  action_name: "github",
  blast_radius: "",
};

afterEach(() => {cleanup(); context.current = undefined;});

function card(evidence: Record<string, unknown> | undefined) {
  return render(<AccessRequest gate={{...GATE, evidence}} />);
}
const title = (evidence?: Record<string, unknown>) => renderHook(() => useAccessTitle({...GATE, evidence})).result.current;
const field = (term: string) => screen.getByText(term).nextElementSibling?.textContent;

it("names a workspace app or secret restore request directly", () => {
  card({service: "sentry", namespace: "vault", kind: "secret"});
  expect(screen.getByText(/use this workspace secret again/)).toBeTruthy();
  expect(title({service: "sentry", kind: "secret"})).toBe("Restore sentry access?");
  expect(screen.queryByText("Signs in to")).toBeNull();
  expect(screen.queryByText("Repositories")).toBeNull();
});

it("shows nothing for a card that names no service", () => {
  const view = card({image: "runner:release"});
  expect(view.container.textContent).toBe("");
});

it("shows where a host-bound secret signs in", () => {
  card({service: "grafana", namespace: "vault", kind: "secret", hosts: ["randy.grafana.net"]});
  expect(screen.getByText(/use this workspace secret again/)).toBeTruthy();
  expect(field("Signs in to")).toBe("randy.grafana.net");
});

it("uses public connector labels and handles missing evidence", () => {
  expect(title({kind: "app", service: "github"})).toBe("Restore GitHub access?");
  expect(title({kind: "app", service: "unknown"})).toBe("Restore unknown access?");
  expect(title({service: 8})).toBeNull();
  expect(title({service: ""})).toBeNull();
  expect(title()).toBeNull();
  const view = card({kind: "app", service: "github", hosts: ["api.github.com", "", 8, "api.github.com"]});
  expect(screen.getByText("Future runs of this fleet can use this connected app again.")).toBeTruthy();
  expect(screen.getAllByText("api.github.com")).toHaveLength(1);
  view.rerender(<AccessRequest gate={{...GATE, blast_radius: "Only this fleet."}} />);
  expect(view.container.textContent).toBe("Only this fleet.");
});

it("names a hosted app the dashboard has no code for as the access list does", () => {
  const evidence = {kind: "mcp", namespace: "mcp", service: "harbor-mcp"};
  context.current = {access: {kind: "loading", items: []}};
  expect(title(evidence)).toBe("Restore harbor-mcp access?");
  context.current = {access: {kind: "ready", items: [
    {name: "harbor-mcp", namespace: "vault", label: "Another resource"}, {name: "harbor-mcp", namespace: "mcp", label: "Harbor"},
  ]}};
  expect(title(evidence)).toBe("Restore Harbor access?");
});

it("shows sibling resources under a shared restriction", () => {
  context.current = {access: {kind: "ready", items: [
    {name: "notion", label: "Notion", restriction_id: "restriction", pending_gate_id: GATE.gate_id},
    {name: "docs", label: "Docs server", restriction_id: "restriction"},
    {name: "other", label: "Other", restriction_id: "another"},
  ]}};
  card({kind: "mcp", service: "notion"});
  expect(screen.getByText("Future runs of this fleet can call this MCP server’s tools again.")).toBeTruthy();
  expect(screen.getByText("This restriction also affects Docs server.")).toBeTruthy();
});

it("preserves an unknown resource's supplied explanation and falls back if blank", () => {
  const view = card({service: "other"});
  expect(view.container.textContent).toBe("Future runs of this fleet can use this resource again.");
  view.rerender(<AccessRequest gate={{...GATE, evidence: {service: "other"}, blast_radius: "This fleet only."}} />);
  expect(view.container.textContent).toBe("This fleet only.");
});
