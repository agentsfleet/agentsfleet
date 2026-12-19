import type { ReactNode } from "react";
import type { ThreadMessageLike } from "@assistant-ui/react";
import { AssistantRuntimeProvider, useExternalStoreRuntime } from "@assistant-ui/react";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { FleetConversationLayout } from "../../shared/summary/FleetWorkSidebar";
import { ChangedFilesFlap } from "./ChangesStrip";
import { ChangesSummary } from "./WorkContextSections";
import { ChatThread } from "../../shared/chat/ChatThread";

const NO_MESSAGES: ThreadMessageLike[] = [];

afterEach(cleanup);

it("keeps Summary inline and preserves the composer while recorded work changes", () => {
  const workspace = (status: string) => <Conversation work={<p>{status}</p>} />;
  const view = render(workspace("Running checks"));
  const draft = screen.getByRole("textbox", {name: "Draft"});
  draft.focus();
  fireEvent.change(draft, {target: {value: "Keep my exact direction"}});
  expect(screen.getByRole("complementary", {name: "Summary"}).textContent).toContain("Running checks");
  expect(screen.queryByRole("heading", {name: "Summary"})).toBeNull();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect(screen.getByRole("button", {name: "Jump to latest"})).toBeTruthy();
  const [toggle, jump] = screen.getAllByRole("button", {name: "Summary"});
  if (!toggle || !jump) throw new Error("Missing Summary controls");
  fireEvent.click(toggle);
  expect(screen.queryByRole("complementary")).toBeNull();
  fireEvent.click(toggle);
  fireEvent.click(jump);
  expect(document.activeElement).toBe(screen.getByRole("complementary"));
  fireEvent.click(screen.getByRole("button", {name: "Back to chat"}));
  expect(document.activeElement).toBe(document.querySelector(".fleet-thread-log"));
  draft.focus();
  view.rerender(workspace("Checks passed"));
  expect(screen.getAllByRole("complementary")).toHaveLength(1);
  expect(screen.getByRole("textbox")).toBe(draft);
  expect(draft).toHaveProperty("value", "Keep my exact direction");
  expect(document.activeElement).toBe(draft);
});

it("returns to the saved reading position once, then to the last message after a manual scroll", () => {
  render(<Conversation work={<p>Summary details</p>} />);
  const viewport = document.querySelector<HTMLElement>(".fleet-thread-viewport");
  const log = document.querySelector<HTMLElement>(".fleet-thread-log");
  const [, jump] = screen.getAllByRole("button", {name: "Summary"});
  if (!viewport || !log || !jump) throw new Error("Missing chat navigation");
  const restore = vi.spyOn(viewport, "scrollTo");
  Object.defineProperty(viewport, "scrollHeight", {value: 800});
  Object.defineProperty(log, "offsetTop", {value: 100, configurable: true});
  viewport.scrollTop = 125;
  fireEvent.click(jump);
  viewport.scrollTop = 0;
  fireEvent.click(jump);
  Object.defineProperty(log, "offsetTop", {value: 316});
  const back = screen.getByRole("button", {name: "Back to chat"});
  fireEvent.click(back);
  expect(restore).toHaveBeenCalledWith({top: 341, behavior: "instant"});
  fireEvent.click(back);
  expect(restore).toHaveBeenLastCalledWith({top: 800, behavior: "instant"});
  expect(document.activeElement).toBe(log);
});

it("opens the changed paths from a hidden Summary and falls back to the panel while work loads", () => {
  const changes = [{path: "web/src/lib/long/escaped-title.ts", running: false, lines: {kind: "complete" as const, added: 6, removed: 1}}];
  const footer = <ChangedFilesFlap changes={changes} />;
  const view = render(<Conversation work={<ChangesSummary changes={changes} />} footer={footer} />);
  const flap = screen.getByRole("button", {name: /1 file changed/});
  const [toggle] = screen.getAllByRole("button", {name: "Summary"});
  if (!toggle) throw new Error("Missing Summary toggle");
  fireEvent.click(toggle);
  expect(screen.queryByRole("complementary")).toBeNull();
  fireEvent.click(flap);
  expect(document.activeElement).toBe(screen.getByRole("region", {name: "Changed file paths"}));
  const path = screen.getByRole("button", {name: /escaped-title/});
  fireEvent.click(path);
  expect(path.getAttribute("aria-expanded")).toBe("true");
  fireEvent.click(path);
  expect(path.getAttribute("aria-expanded")).toBe("false");
  view.rerender(<Conversation work={<p>Loading work</p>} footer={footer} />);
  fireEvent.click(flap);
  expect(document.activeElement).toBe(screen.getByRole("complementary"));
});

it("omits an absent work reader without hiding the conversation", () => {
  render(<Conversation />);
  expect(screen.queryByRole("complementary")).toBeNull();
  expect(screen.getByRole("textbox")).toBeTruthy();
});

it.each([
  ["pending", "Show plan 1 of 2 steps"],
  ["in_progress", "Verify 1 of 2 steps · Show plan"],
])("names the %s plan with its visible progress and focuses it without submitting", (status, name) => {
  const messages: ThreadMessageLike[] = [{role:"assistant", content:[{
    type:"tool-call", toolName:"update_plan", toolCallId:"plan", args:{plan:[
      {step:"Review", status:"completed"}, {step:"Verify", status},
    ]}, result:{status:"succeeded", outputHead:"Updated"},
  }]}];
  render(<Conversation work={<textarea aria-label="Edit completion check" />} messages={messages} question />);
  const plan = screen.getByRole("button", {name});
  expect(plan.textContent).toContain("1 of 2 steps");
  fireEvent.click(plan);
  expect(document.activeElement?.textContent).toBe("Steps");
  screen.getByText("Steps").parentElement?.remove();
  fireEvent.click(plan);
  fireEvent.click(screen.getByRole("button", {name:"Review question"}));
  expect(document.activeElement).toBe(screen.getByRole("textbox", {name: "Draft"}));
});

function Conversation({work, messages = NO_MESSAGES, question, footer}: {work?: ReactNode; footer?: ReactNode; messages?: ThreadMessageLike[]; question?: boolean}) {
  const runtime = useExternalStoreRuntime({messages, isRunning: false, convertMessage: (message: ThreadMessageLike) => message, onNew: async () => {}});
  return <AssistantRuntimeProvider runtime={runtime}><FleetConversationLayout work={work}>
    <ChatThread question={question} label="Conversation" footer={footer ?? <textarea aria-label="Draft" defaultValue="Keep my draft" />}><p>Conversation history</p><details data-run-plan><summary>Steps</summary></details><div id="fleet-approvals" /></ChatThread>
  </FleetConversationLayout></AssistantRuntimeProvider>;
}
