import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { act, cleanup, render, screen } from "@testing-library/react";
import { FleetScopeProvider } from "@/components/domain/conversation/stream/FleetScope";
import { ReplyFile, ReplyFiles } from "./ReplyFiles";

const SCOPE = {
  workspaceId: "019a0000-0000-7000-8000-000000000001",
  fleetId: "019a0000-0000-7000-8000-000000000002",
};
const TURN_ID = "019a0000-0000-7000-8000-000000000003";
const ARTIFACT_ID = "019a0000-0000-7000-8000-000000000004";
const UPLOADING_FILE = {
  id: ARTIFACT_ID,
  reference: "/workspace/report.csv",
  available: false,
  size_bytes: 100,
  sha256: "a".repeat(64),
  progress: { state: "uploading" as const, received_bytes: 40 },
};

function renderUploading() {
  return render(
    <FleetScopeProvider {...SCOPE}>
      <ReplyFiles turnId={TURN_ID} files={[UPLOADING_FILE]}>
        <ReplyFile href={UPLOADING_FILE.reference}>Report</ReplyFile>
      </ReplyFiles>
    </FleetScopeProvider>,
  );
}

describe("ReplyFiles visibility-aware polling", () => {
  let visibilityState: DocumentVisibilityState = "visible";

  beforeEach(() => {
    vi.useFakeTimers();
    visibilityState = "visible";
    vi.spyOn(document, "visibilityState", "get").mockImplementation(() => visibilityState);
  });

  afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
    vi.useRealTimers();
  });

  it("fires zero poll requests over 60s while mounted hidden and resumes immediately on visible", async () => {
    visibilityState = "hidden";
    const fetchSpy = vi.fn(async () =>
      Response.json({
        turn_id: TURN_ID,
        status: "processed",
        artifacts: [{ ...UPLOADING_FILE, available: true, progress: { state: "ready", received_bytes: 100 } }],
      }),
    );
    vi.stubGlobal("fetch", fetchSpy);

    renderUploading();
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(fetchSpy).toHaveBeenCalledTimes(0);

    visibilityState = "visible";
    await act(async () => {
      document.dispatchEvent(new Event("visibilitychange"));
      await Promise.resolve();
    });
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    expect(screen.getByRole("link", { name: "Save as… report.csv" })).toBeTruthy();
  });

  it("cancels a pending poll timer when hidden, avoids duplicate fetches while in flight, and removes listeners on unmount", async () => {
    const pending = Promise.withResolvers<Response>();
    const fetchSpy = vi
      .fn<typeof fetch>()
      .mockReturnValueOnce(pending.promise)
      .mockResolvedValueOnce(
        Response.json({
          turn_id: TURN_ID,
          status: "processed",
          artifacts: [{ ...UPLOADING_FILE, available: true, progress: { state: "ready", received_bytes: 100 } }],
        }),
      );
    vi.stubGlobal("fetch", fetchSpy);

    const view = renderUploading();
    // Firing visibilitychange while already visible with a pending timer does not double-poll.
    document.dispatchEvent(new Event("visibilitychange"));
    expect(fetchSpy).toHaveBeenCalledTimes(0);

    // Hide before the 1s poll timer fires: zero requests over 60s.
    visibilityState = "hidden";
    document.dispatchEvent(new Event("visibilitychange"));
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(fetchSpy).toHaveBeenCalledTimes(0);

    // Returning to visible starts one in-flight request; toggling hidden/visible mid-flight does not duplicate it.
    visibilityState = "visible";
    document.dispatchEvent(new Event("visibilitychange"));
    expect(fetchSpy).toHaveBeenCalledTimes(1);
    visibilityState = "hidden";
    document.dispatchEvent(new Event("visibilitychange"));
    visibilityState = "visible";
    document.dispatchEvent(new Event("visibilitychange"));
    expect(fetchSpy).toHaveBeenCalledTimes(1);

    // A transient 503 while hidden pauses backoff until the tab returns.
    visibilityState = "hidden";
    await act(async () => {
      pending.resolve(new Response(null, { status: 503 }));
      await Promise.resolve();
    });
    await act(async () => {
      await vi.advanceTimersByTimeAsync(60_000);
    });
    expect(fetchSpy).toHaveBeenCalledTimes(1);

    // Unmounting removes the visibilitychange listener cleanly so later wakes do nothing.
    view.unmount();
    visibilityState = "visible";
    document.dispatchEvent(new Event("visibilitychange"));
    expect(fetchSpy).toHaveBeenCalledTimes(1);
  });
});
