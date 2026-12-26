import type { AppendMessage, ThreadMessageLike } from "@assistant-ui/react";
import { useRef } from "react";
import { AssistantRuntimeProvider, ComposerPrimitive, useExternalStoreRuntime } from "@assistant-ui/react";
import { act, cleanup, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import { FleetMentionButton } from "./FleetMentionButton";
import { FleetAddressInput } from "./FleetAddressInput";
import { FLEET_DETAIL, WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import userEvent from "@testing-library/user-event";

const location = vi.hoisted(() => ({path: ""}));
vi.mock("next/navigation", () => ({usePathname: () => location.path}));
const OTHER = "0199a801-1000-7000-8000-000000000008";
const options = [
  {...FLEET_DETAIL, description: "Handoff", name: "bob", status: "active"},
  {...FLEET_DETAIL, description: "Handoff", id: OTHER, name: "bobby", status: "active"},
  {...FLEET_DETAIL, description: "Handoff", id: "0199a801-1000-7000-8000-000000000009", name: "bob-archived", status: "archived"},
];
const read = vi.fn();
const page = (items = options, cursor: string | null = null) => response({items, next_cursor: cursor, total: null});

function Harness({disabled = false, inline = false, answeringQuestion = false, onNew = async () => {}}: {disabled?: boolean; inline?: boolean; answeringQuestion?: boolean; onNew?: (message: AppendMessage) => Promise<void>}) {
  const runtime = useExternalStoreRuntime({messages: [], convertMessage: (message: ThreadMessageLike) => message, onNew});
  const ref = useRef<HTMLTextAreaElement>(null);
  return <AssistantRuntimeProvider runtime={runtime}><ComposerPrimitive.Root>
    <FleetMentionButton input={ref} disabled={disabled} inline={inline} />
    <FleetAddressInput inline={inline} answeringQuestion={answeringQuestion} inputRef={ref} placeholder="Message" disabled={disabled} />
  </ComposerPrimitive.Root></AssistantRuntimeProvider>;
}
function enter(text: string) {
  const input = screen.getByRole<HTMLTextAreaElement>("textbox", {name: "Message"});
  act(() => input.focus());
  fireEvent.change(input, {target: {value: text}});
  return input;
}
beforeEach(() => {
  location.path = `/w/${WORKSPACE}/fleets`;
  read.mockReset().mockImplementation(async () => page());
  vi.stubGlobal("fetch", read);
  vi.spyOn(HTMLElement.prototype, "scrollIntoView").mockImplementation(() => {});
});
afterEach(() => {cleanup(); vi.restoreAllMocks(); vi.unstubAllGlobals();});

it("sends a literal @ answer with Enter and keeps the field mounted when question mode changes", async () => {
  const send = vi.fn<(message: AppendMessage) => Promise<void>>(async () => {});
  const view = render(<Harness onNew={send} />);
  const input = enter("@bo");
  await screen.findByRole("listbox");
  view.rerender(<Harness onNew={send} answeringQuestion />);
  expect(screen.queryByRole("listbox")).toBeNull();
  expect(input.getAttribute("aria-autocomplete")).toBeNull();
  expect(document.activeElement).toBe(input);
  fireEvent.keyDown(input, {key: "Enter"});
  await waitFor(() => expect(send).toHaveBeenCalledWith(expect.objectContaining({content: [{type: "text", text: "@bo"}]})));
});

it("filters active workspace fleets locally and selects using arrow keys", async () => {
  render(<Harness />);
  const input = enter("@");
  await screen.findByRole("option", {name: "@bob"});
  enter("@bo");
  expect(screen.queryByText("@bob-archived")).toBeNull();
  expect(read).toHaveBeenCalledTimes(1);
  fireEvent.keyDown(input, {key: "ArrowUp"});
  fireEvent.keyDown(input, {key: "ArrowDown"});
  fireEvent.keyDown(input, {key: "ArrowDown"});
  fireEvent.keyDown(input, {key: "Enter", shiftKey: true});
  fireEvent.keyDown(input, {key: "Enter", isComposing: true});
  expect(input.value).toBe("@bo");
  fireEvent.keyDown(input, {key: "Enter"});
  expect(input.value).toBe("@bobby ");
  expect(screen.queryByRole("listbox")).toBeNull();
  input.setSelectionRange(2, 2);
  fireEvent.select(input);
  expect(screen.queryByRole("listbox")).toBeNull();
  enter("@bobby ask @bo");
  expect(screen.queryByRole("listbox")).toBeNull();
});

it("preserves words on both sides of a selected mention", async () => {
  render(<Harness />);
  const input = enter("Check @bo tomorrow");
  input.setSelectionRange(9, 9);
  fireEvent.select(input);
  const bob = await screen.findByRole("option", {name: "@bob"});
  await userEvent.click(bob);
  expect(input.value).toBe("@bob Check tomorrow");
  expect(document.activeElement).toBe(input);
  expect(screen.queryByRole("listbox")).toBeNull();
});

it("opens suggestions only for a caret and leaves a selected range intact", async () => {
  render(<Harness />);
  const input = enter("Ask @bo");
  await screen.findByRole("listbox");
  input.setSelectionRange(0, input.value.length);
  fireEvent.select(input);
  expect(screen.queryByRole("listbox")).toBeNull();
  expect(input.value).toBe("Ask @bo");
});

it("inserts the toolbar mention before an existing word without consuming it", async () => {
  render(<Harness />);
  const input = enter("Please check deployment");
  input.setSelectionRange(7, 7);
  fireEvent.select(input);
  await userEvent.click(screen.getByRole("button", {name: "Address a workspace fleet"}));
  await userEvent.click(await screen.findByRole("option", {name: "@bob"}));
  expect(input.value).toBe("@bob Please check deployment");
});

it("holds the draft when Enter has no recipient to select", async () => {
  const send = vi.fn<(message: AppendMessage) => Promise<void>>(async () => {});
  render(<Harness onNew={send} />);
  const input = enter("Ask @unknown");
  await screen.findByText("No matching fleets.");
  expect(fireEvent.keyDown(input, {key: "Enter"})).toBe(false);
  expect(send).not.toHaveBeenCalled();
  expect(input.value).toBe("Ask @unknown");
  expect(document.activeElement).toBe(input);
});

it("handles dismissal, empty results and retry inside the popup, and searches the pages it has not loaded", async () => {
  const older = Promise.withResolvers<Response>();
  read.mockImplementationOnce(async () => response({}, 503))
    .mockImplementationOnce(async () => page([], "older"))
    .mockImplementationOnce(() => older.promise);
  render(<Harness />);
  const input = enter("@bo");
  const retry = await screen.findByRole("button", {name: "Retry"});
  act(() => retry.focus());
  fireEvent.keyDown(retry, {key: "Enter"});
  fireEvent.click(retry);
  await screen.findByText("Searching more fleets…");
  expect(screen.queryByRole("button", {name: "Load more fleets"})).toBeNull();
  act(() => input.focus());
  fireEvent.keyDown(input, {key: "ArrowDown"});
  expect(input.value).toBe("@bo");
  await act(async () => older.resolve(page()));
  await screen.findByRole("option", {name: "@bob"});
  const list = screen.getByRole("listbox");
  fireEvent.click(list);
  fireEvent.change(list, {target: {value: "bob"}});
  expect(input.value).toBe("@bob ");
  enter("@nobody");
  await screen.findByText("No matching fleets.");
  fireEvent.keyDown(input, {key: "Escape"});
  expect(screen.queryByText("No matching fleets.")).toBeNull();
  enter("@b");
  await screen.findByRole("option", {name: "@bob"});
  act(() => input.blur());
  expect(screen.queryByRole("listbox")).toBeNull();
});

it("lists the first page for a bare @ and leaves the rest to the person", async () => {
  read.mockImplementationOnce(async () => page([], "older"));
  render(<Harness />);
  enter("@");
  await screen.findByText("No active fleets on this page.");
  expect(read).toHaveBeenCalledTimes(1);
  fireEvent.click(screen.getByRole("button", {name: "Load more fleets"}));
  await screen.findByRole("option", {name: "@bob"});
});

it("goes on from the page that failed while a name is being searched", async () => {
  read.mockImplementationOnce(async () => page([], "older")).mockImplementationOnce(async () => response({}, 503));
  render(<Harness />);
  enter("@bo");
  fireEvent.click(await screen.findByRole("button", {name: "Retry"}));
  await screen.findByRole("option", {name: "@bob"});
  expect(read.mock.calls.map(([url]) => url.split("?")[1])).toEqual([undefined, "starting_after=older", "starting_after=older"]);
});

it("never displays a late list from another workspace", async () => {
  const late = Promise.withResolvers<Response>();
  read.mockImplementationOnce(() => late.promise)
    .mockImplementationOnce(async () => page([{...options[0]!, name: "alice"}]));
  const view = render(<Harness />);
  const input = enter("@");
  await screen.findByText("Loading fleets…");
  location.path = `/w/${OTHER}/fleets`;
  view.rerender(<Harness />);
  await screen.findByRole("option", {name: "@alice"});
  await act(async () => late.resolve(page()));
  expect(screen.queryByText("@bob")).toBeNull();
  expect(read.mock.calls.map(([url]) => url)).toEqual([
    `/live/v1/workspaces/${WORKSPACE}/fleets`, `/live/v1/workspaces/${OTHER}/fleets`,
  ]);
  view.rerender(<Harness disabled />);
  expect(screen.queryByRole("listbox")).toBeNull();
  location.path = "/";
  view.rerender(<Harness />);
  fireEvent.keyDown(input, {key: "ArrowDown"});
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
});


it("keeps an inline mention inside a new fleet's first message", async () => {
  render(<Harness inline />);
  const input = enter("Ask @bo");
  await userEvent.click(await screen.findByRole("option", {name: "@bob"}));
  expect(input.value).toBe("Ask @bob ");
  enter("@bob Ask @bo");
  expect(await screen.findByRole("option", {name: "@bob"})).toBeTruthy();
});

it("leaves a mention already being typed alone, and replaces a selection with a new one", async () => {
  render(<Harness inline />);
  const input = enter("Ask @bo");
  input.setSelectionRange(input.value.length, input.value.length);
  await userEvent.click(screen.getByRole("button", {name: "Mention a fleet"}));
  expect(input.value).toBe("Ask @bo");
  input.setSelectionRange(0, 3);
  await userEvent.click(screen.getByRole("button", {name: "Mention a fleet"}));
  expect(input.value).toBe("@ @bo");
});

it("does nothing from a mention button with no composer field", async () => {
  function Detached() {
    const runtime = useExternalStoreRuntime({messages: [], convertMessage: (message: ThreadMessageLike) => message, onNew: async () => {}});
    const ref = useRef<HTMLTextAreaElement>(null);
    return <AssistantRuntimeProvider runtime={runtime}><FleetMentionButton input={ref} disabled={false} inline /></AssistantRuntimeProvider>;
  }
  render(<Detached />);
  await userEvent.click(screen.getByRole("button", {name: "Mention a fleet"}));
  expect(document.activeElement).toBe(screen.getByRole("button", {name: "Mention a fleet"}));
});

it("inserts an inline mention at the caret rather than jumping to a leading recipient", async () => {
  render(<Harness inline />);
  const input = enter("@bob Review");
  input.setSelectionRange(input.value.length, input.value.length);
  await userEvent.click(screen.getByRole("button", {name: "Mention a fleet"}));
  expect(input.value).toBe("@bob Review @");
});

it("opens the picker from its action and preserves an existing addressed message", async () => {
  render(<Harness />);
  const input = screen.getByRole<HTMLTextAreaElement>("textbox");
  const user = userEvent.setup();
  const button = screen.getByRole("button", {name: "Address a workspace fleet"});
  await user.click(button);
  expect(input.value).toBe("@");
  await user.click(await screen.findByRole("option", {name: "@bob"}));
  enter("@bob Review the update");
  await user.click(button);
  await screen.findByRole("option", {name: "@bob"});
  expect(input.value).toBe("@bob Review the update");
  expect(input.selectionEnd).toBe(4);
});
