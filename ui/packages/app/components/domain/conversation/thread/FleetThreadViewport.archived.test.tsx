import { AssistantRuntimeProvider, useExternalStoreRuntime, type ThreadMessageLike } from "@assistant-ui/react";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { CONNECTION_STATUS, type ConnectionStatus } from "../stream/useFleetTurnStream";
import { FleetThreadViewport } from "./FleetThreadViewport";

const NO_MESSAGES: ThreadMessageLike[] = [];
const noop = () => {};

afterEach(() => {
  cleanup();
  vi.useRealTimers();
});

function ArchivedView({
  turnsCount = 0,
  connectionStatus = CONNECTION_STATUS.CONNECTING,
  loadHistory,
}: {
  turnsCount?: number;
  connectionStatus?: ConnectionStatus;
  loadHistory?: () => Promise<void>;
}) {
  const runtime = useExternalStoreRuntime<ThreadMessageLike>({
    messages: NO_MESSAGES,
    isDisabled: true,
    hasEarlier: Boolean(loadHistory),
    onLoadEarlier: loadHistory,
    convertMessage: (message) => message,
    onNew: async () => {},
  });
  return (
    <AssistantRuntimeProvider runtime={runtime}>
      <FleetThreadViewport
        archived
        turnsCount={turnsCount}
        connectionStatus={connectionStatus}
        onRetry={noop}
        pending={[]}
        onResend={noop}
        onDismiss={noop}
        onRestored={noop}
        onDraft={noop}
      />
    </AssistantRuntimeProvider>
  );
}

describe("FleetThreadViewport archived state", () => {
  it("never shows the connecting indicator or active empty hint on an empty archived fleet", () => {
    vi.useFakeTimers();
    const view = render(<ArchivedView connectionStatus={CONNECTION_STATUS.CONNECTING} />);
    act(() => {
      vi.advanceTimersByTime(1_000);
    });
    expect(screen.queryByTestId("fleet-chat-header")).toBeNull();
    expect(screen.queryByText("Loading conversation…")).toBeNull();
    expect(screen.getByText("Archived · Permanently stopped. History is read-only.")).toBeTruthy();

    view.rerender(<ArchivedView connectionStatus={CONNECTION_STATUS.LIVE} />);
    expect(screen.queryByText(/Message this fleet or wait for its next trigger/i)).toBeNull();
  });

  it("keeps loading earlier messages available on an archived fleet", async () => {
    const loadHistory = vi.fn(async () => {});
    render(<ArchivedView loadHistory={loadHistory} />);
    await act(async () => {
      fireEvent.click(screen.getByRole("button", { name: "Load earlier messages" }));
    });
    expect(loadHistory).toHaveBeenCalledTimes(1);
  });
});
