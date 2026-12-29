import { cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { detail, summary } from "@/tests/helpers/task-reads";
import { FleetDurableTaskProvider, useFleetTask } from "./FleetTaskProvider";

afterEach(() => {cleanup(); vi.unstubAllGlobals();});

it("refreshes linked replies without rendering unrelated history, even after a reply loses its task", async () => {
  let current = summary();
  vi.stubGlobal("fetch", async (input: RequestInfo) => Response.json(typeof input === "string" && input.endsWith("/durable_tasks")
    ? {items: [current], next_cursor: null} : detail(current), {headers: {etag: `"${"a".repeat(64)}"`}}));
  const unlinked = vi.fn();
  function Reply({taskId}: {taskId?: string}) {
    const {task} = useFleetTask(taskId);
    if (!taskId) unlinked();
    return <span>{task?.title}</span>;
  }
  const saved = <Reply />;
  const linked = <Reply taskId={current.id} />;
  const thread = (attach: boolean, subject: string | null = "owner") => (
    <FleetDurableTaskProvider workspaceId="work" fleetId="fleet" subject={subject} revision={current.resource_version}>
      {attach ? linked : saved}{linked}
    </FleetDurableTaskProvider>
  );
  const view = render(thread(false));
  await screen.findByText(current.title);
  expect(unlinked).toHaveBeenCalledTimes(1);
  view.rerender(thread(true));
  expect(screen.getAllByText(current.title)).toHaveLength(2);
  view.rerender(thread(false));
  unlinked.mockClear();
  current = {...summary(current.id, "running", 2), title: "Recheck the release"};
  view.rerender(thread(false));
  await screen.findByText(current.title);
  view.rerender(thread(false, null));
  expect(screen.queryByText(current.title)).toBeNull();
  expect(unlinked).not.toHaveBeenCalled();
});
