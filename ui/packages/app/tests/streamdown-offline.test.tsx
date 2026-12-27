import {act, cleanup, render, screen} from "@testing-library/react";
import {afterEach, expect, it, vi} from "vitest";
import {FleetReplyMarkdown} from "@/components/domain/shared/chat/FleetMarkdown";

vi.mock("streamdown/core", () => {throw new Error("Chat chunk unavailable");});
afterEach(cleanup);

it("keeps live and settled replies readable if the streaming renderer fails to load", async () => {
  const message = (text: string, running: boolean) =>
    <FleetReplyMarkdown text={text} turnId="reply" running={running} streaming={running} />;
  const view = render(message("First paragraph", false));
  await act(async () => {view.rerender(message("First paragraph\n\n**Still here**", true));});
  expect(screen.getByText("Still here").tagName).toBe("STRONG");
  view.rerender(message("First paragraph\n\n[Report](/workspace/private) and `done`", false));
  expect(screen.getByText("Report").closest("a")).toBeNull();
  expect(screen.getByText("done").tagName).toBe("CODE");
});
