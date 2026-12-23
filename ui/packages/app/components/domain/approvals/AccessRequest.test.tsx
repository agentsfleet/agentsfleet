import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it } from "vitest";
import { FLEET_ID, WORKSPACE } from "@/tests/helpers/fleet-fixtures";
import { AccessRequest } from "./AccessRequest";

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

afterEach(cleanup);

function card(evidence: Record<string, unknown> | undefined) {
  return render(<AccessRequest gate={{...GATE, evidence}} />);
}
const field = (term: string) => screen.getByText(term).nextElementSibling?.textContent;

it("names a workspace app or secret restore request directly", () => {
  card({service: "sentry", namespace: "vault", kind: "secret"});
  expect(field("Access")).toBe("sentry");
  expect(screen.queryByText("Signs in to")).toBeNull();
  expect(screen.queryByText("Repositories")).toBeNull();
});

it("shows nothing for a card that names no service", () => {
  const view = card({image: "runner:release"});
  expect(view.container.textContent).toBe("");
});

it("shows where a host-bound secret signs in", () => {
  card({service: "grafana", namespace: "vault", kind: "secret", hosts: ["randy.grafana.net"]});
  expect(field("Access")).toBe("grafana");
  expect(field("Signs in to")).toBe("randy.grafana.net");
});
