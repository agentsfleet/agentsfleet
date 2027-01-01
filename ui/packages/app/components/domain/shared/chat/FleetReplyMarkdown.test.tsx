import {act, cleanup, fireEvent, render, screen, within} from "@testing-library/react";
import {afterEach, expect, it, vi} from "vitest";
import Markdown from "react-markdown";
import {FLEET_ID, TURN_ID, WORKSPACE} from "@/tests/helpers/fleet-fixtures";
import {FleetScopeProvider} from "@/components/domain/conversation/stream/FleetScope";
import {FleetMarkdown, FleetReplyMarkdown} from "./FleetMarkdown";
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

it.each(["saved reply", "task report", "settled stream"])("copies only complete code from a folded %s", async kind => {
  const first = "echo 'Starting…'\n";
  const second = "echo working\n".repeat(100) + "echo done\n";
  const text = ["```sh", first + "```", "", "Next step", "", "```sh", second + "```"].join("\n");
  const reply = (running: boolean) => <FleetReplyMarkdown text={text} turnId={TURN_ID} running={running} streaming={running} />;
  const view = render(kind === "task report" ? <FleetMarkdown expandable external>{text}</FleetMarkdown> : reply(kind === "settled stream"));
  if (kind === "settled stream") {
    await screen.findByText(/echo done/);
    view.rerender(reply(false));
    fireEvent.click(screen.getByRole("button", {name: "Show less"}));
  }
  const copy = {name: "Copy code"};
  expect(screen.queryByText(/echo done/)).toBeNull();
  expect(screen.getByText(/echo working/)).toBeTruthy();
  const write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
  try {
    await act(async () => fireEvent.click(screen.getByRole("button", copy)));
    expect(write).toHaveBeenCalledExactlyOnceWith(first);
    fireEvent.click(screen.getByRole("button", {name: "Show more"}));
    const code = screen.getByText(/echo done/).closest<HTMLElement>("[data-code-block]");
    if (!code) throw new Error("Missing expanded code block");
    await act(async () => fireEvent.click(within(code).getByRole("button", copy)));
    expect(write).toHaveBeenLastCalledWith(second);
  } finally {
    write.mockRestore();
  }
});

it.each([
  ["unfinished command", "echo start\necho load", "echo start\necho load"],
  ["received line break", "echo load\n", "echo load\n"],
  ["received blank line", "echo load\n\n", "echo load\n\n"],
  ["closed fence", "echo load\n```", "echo load\n"],
])("copies the received text of a live %s and keeps it on settlement", async (_, body, expected) => {
  const text = ["```sh", "echo ready", "```", "", "```sh", body].join("\n");
  const reply = (streaming: boolean) => <FleetReplyMarkdown text={text} turnId={TURN_ID} running={streaming} streaming={streaming} />;
  const view = render(reply(true));
  const write = vi.spyOn(navigator.clipboard, "writeText").mockResolvedValue();
  try {
    await vi.dynamicImportSettled();
    for (const command of [/echo ready/, /echo load/]) {
      const block = (await screen.findByText(command)).closest<HTMLElement>("[data-code-block]");
      if (!block) throw new Error("Missing live code block");
      await act(async () => fireEvent.click(within(block).getByRole("button", {name: "Copy code"})));
    }
    expect(write.mock.calls).toEqual([["echo ready\n"], [expected]]);
    view.rerender(reply(false));
    expect(screen.getByText(/echo load/).textContent).toBe(expected);
  } finally {
    write.mockRestore();
  }
});
