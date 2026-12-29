import {cleanup, render, screen} from "@testing-library/react";
import {afterEach, expect, it, vi} from "vitest";
import Markdown from "react-markdown";
import {FLEET_ID, TURN_ID, WORKSPACE} from "@/tests/helpers/fleet-fixtures";
import {FleetScopeProvider} from "@/components/domain/conversation/stream/FleetScope";
import {FleetReplyMarkdown} from "./FleetMarkdown";
import {ReplyFiles} from "./ReplyFiles";

vi.mock("react-markdown", {spy: true});
afterEach(() => {cleanup(); vi.clearAllMocks();});

it("keeps saved Markdown parsed while its file becomes available and then loses access", () => {
  const file = {id: "019a0000-0000-7000-8000-000000000004", reference: "/workspace/report.csv",
    available: true, size_bytes: 42, sha256: "0".repeat(64)};
  const reply = (available: boolean, text = "[Report](/workspace/report.csv)") =>
    <FleetScopeProvider workspaceId={WORKSPACE} fleetId={FLEET_ID}>
      <ReplyFiles turnId={TURN_ID} files={available ? [file] : []}>
        <FleetReplyMarkdown text={text} turnId={TURN_ID} running={false} streaming={false} />
      </ReplyFiles>
    </FleetScopeProvider>;
  const view = render(reply(false));
  expect(screen.queryByRole("link")).toBeNull();
  view.rerender(reply(true));
  expect(screen.getByRole("link", {name: "Save as… report.csv"}).getAttribute("href")).toContain(file.id);
  view.rerender(reply(false));
  expect(screen.getByText("Report").closest("a")).toBeNull();
  expect(Markdown).toHaveBeenCalledTimes(1);
  view.rerender(reply(false, "**Updated** report"));
  expect(screen.getByText("Updated").tagName).toBe("STRONG");
});

it("applies streaming and settlement changes when the text itself stays the same", async () => {
  const reply = (streaming: boolean) =>
    <FleetReplyMarkdown text="**Partial" turnId={TURN_ID} running={streaming} streaming={streaming} />;
  const view = render(reply(true));
  await screen.findByText("Partial", {selector: "strong"});
  view.rerender(reply(false));
  await screen.findByText("**Partial");
  expect(view.container.querySelector("strong")).toBeNull();
});
