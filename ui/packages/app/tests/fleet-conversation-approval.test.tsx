import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { ACCESS, PROPS, mocks, page } from "./helpers/fleet-approval-fixtures";
import { FleetConversationApproval } from "@/components/domain/conversation/thread/FleetConversationApproval";
import { DurableTaskPanel } from "@/components/domain/tasks/TaskPanel";
import { FleetDurableTaskProvider } from "@/components/domain/tasks/FleetTaskProvider";

const scope = {...PROPS, subject: "operator", approvals: {count: 1, href: PROPS.href}};
afterEach(() => vi.unstubAllGlobals());
const readTasks = () => Response.json({items: [], next_cursor: null});

it("keeps one authenticated approval in chat and links to it from Summary", async () => {
  vi.stubGlobal("fetch", vi.fn(async () => readTasks()));
  mocks.list.mockResolvedValue(page([{...ACCESS, detail: "Required to check the latest release"}]));
  mocks.deny.mockResolvedValue({ok: true, data: {kind: "resolved", data: {
    gate_id: ACCESS.gate_id, action_id: "publish", outcome: "denied", resolved_at: "2026-11-12T10:00:00Z", resolved_by: "operator",
  }}});
  const room = (count: number) => <FleetDurableTaskProvider {...scope} approvals={{count, href: PROPS.href}} approvalRevision={7}>
    <FleetConversationApproval /><DurableTaskPanel {...scope} approvalsInChat />
  </FleetDurableTaskProvider>;
  const view = render(room(1));
  const summary = within(screen.getByRole("region", {name: "Needs a response"}));
  expect(summary.getByRole("link", {name: "Review in chat"}).getAttribute("href")).toBe("#fleet-approvals");
  const request = view.container.querySelector("#fleet-approvals");
  if (!(request instanceof HTMLElement)) throw new Error("Expected the active approval in chat");
  expect(request.classList.contains("ph-no-capture")).toBe(true);
  expect(request.classList.contains("ph-no-record")).toBe(true);
  const active = within(request);
  const approve = await active.findByRole("button", {name: "Approve"});
  expect(approve).toHaveProperty("disabled", false);
  expect(active.getByText("Required to check the latest release")).toBeTruthy();
  expect(active.queryByText("registry · publish")).toBeNull();
  expect(mocks.list).toHaveBeenCalledExactlyOnceWith("workspace", {fleetId: "fleet", status: "pending", limit: 1});
  fireEvent.click(active.getByRole("button", {name: "Deny"}));
  expect(await active.findByText("Request denied.")).toBeTruthy();
  expect(active.queryByRole("button", {name: "Approve"})).toBeNull();
  view.rerender(room(0));
  expect(screen.queryByRole("link", {name: "Review in chat"})).toBeNull();
});

it("does not request approvals outside a readable fleet conversation", async () => {
  const network = vi.fn(async () => readTasks());
  vi.stubGlobal("fetch", network);
  const view = render(<FleetConversationApproval />);
  expect(mocks.list).not.toHaveBeenCalled();
  view.rerender(<FleetDurableTaskProvider {...scope} subject={null}><FleetConversationApproval /></FleetDurableTaskProvider>);
  expect(mocks.list).not.toHaveBeenCalled();
  view.rerender(<FleetDurableTaskProvider {...scope} readOnly><FleetConversationApproval /></FleetDurableTaskProvider>);
  await waitFor(() => expect(network).toHaveBeenCalled());
  expect(mocks.list).not.toHaveBeenCalled();
  view.rerender(<FleetDurableTaskProvider {...scope} approvals={undefined}><FleetConversationApproval /></FleetDurableTaskProvider>);
  expect(mocks.list).not.toHaveBeenCalled();
});

it("removes the approval card when the fleet loses access", async () => {
  const network = vi.fn(async () => readTasks());
  vi.stubGlobal("fetch", network);
  const rendered = (revision: number) => <FleetDurableTaskProvider {...scope} revision={revision}>
    <FleetConversationApproval />
  </FleetDurableTaskProvider>;
  const view = render(rendered(0));
  expect(await screen.findByText("registry · publish")).toBeTruthy();
  network.mockResolvedValue(new Response(null, {status: 403}));
  view.rerender(rendered(1));
  await waitFor(() => expect(screen.queryByText("registry · publish")).toBeNull());
  expect(screen.queryByRole("button", {name: "Approve"})).toBeNull();
});
