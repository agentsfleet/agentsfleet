import {AssistantRuntimeProvider, useExternalStoreRuntime, type ThreadMessageLike} from "@assistant-ui/react";
import {cleanup, fireEvent, render} from "@testing-library/react";
import {afterEach, expect, it, vi} from "vitest";
import {CONNECTION_STATUS} from "../stream/useFleetTurnStream";
import {FleetThreadViewport} from "./FleetThreadViewport";

const RECEIPT = {fleetId: "fleet-b", fleetName: "gtm-lead", turnId: "turn-b"};
const NO_MESSAGES: ThreadMessageLike[] = [];
const noop = () => {};

afterEach(cleanup);

function View({open}: {open?: (id: string) => void}) {
  const runtime = useExternalStoreRuntime({messages: NO_MESSAGES,
    convertMessage: (message: ThreadMessageLike) => message, onNew: async () => {}});
  return <AssistantRuntimeProvider runtime={runtime}>
    <FleetThreadViewport turnsCount={0} connectionStatus={CONNECTION_STATUS.LIVE} pending={[]}
      onRetry={noop} onResend={noop} onDismiss={noop} onRestored={noop} onDraft={noop}
      forwarded={RECEIPT} onOpenAddressedChat={open} />
  </AssistantRuntimeProvider>;
}

it("announces the recipient and opens its chat only from the receipt action", () => {
  const open = vi.fn();
  const view = render(<View open={open} />);
  const receipt = view.getByText("Sent to @gtm-lead").closest("output");
  expect(view.getAllByRole("status")).toContain(receipt);
  expect(receipt?.textContent).toBe("Sent to @gtm-lead Replies will wake this fleet.");
  expect(open).not.toHaveBeenCalled();
  fireEvent.click(view.getByRole("button", {name: "Open chat"}));
  expect(open).toHaveBeenCalledExactlyOnceWith(RECEIPT.fleetId);
  view.rerender(<View />);
  expect(view.queryByText("Sent to @gtm-lead")).toBeNull();
  expect(view.queryByText("Replies will wake this fleet.")).toBeNull();
});
