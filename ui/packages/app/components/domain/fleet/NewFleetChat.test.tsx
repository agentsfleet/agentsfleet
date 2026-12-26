import type { AppendMessage } from "@assistant-ui/react";
import type { WorkspaceModel } from "@/lib/api/workspace-models";
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@agentsfleet/design-system";
import { FLEET_DETAIL, FLEET_ID, MODEL, TURN_ID, WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import { SEND_LABEL, UUID_V7 } from "@/tests/fleet-thread/steer-copy";
import starters from "@/public/fleet-starters.json" with { type: "json" };
import { DIRECT_FILES_UNAVAILABLE } from "@/lib/api/message-files";
import { registerBrowserTokenSource, reloadBrowserApiConfig } from "@/lib/auth/browser-api";
import * as fleetClient from "@/lib/api/fleet-client";
import { NewFleetChat } from "./NewFleetChat";
import { useFleetCreation } from "./useFleetCreation";
import { useNewFleetModels } from "./use-new-fleet-models";

const navigation = vi.hoisted(() => ({replace: vi.fn()}));
vi.mock("next/navigation", () => ({useRouter: () => navigation, usePathname: () => "/w/workspace/fleets/new"}));
const mint = vi.hoisted(() => ({fail: false}));
vi.mock("@/lib/streaming/operation-id", async original => {
  const actual = await original<typeof import("@/lib/streaming/operation-id")>();
  return {...actual, mintOperationId: () => {if (mint.fail) throw new actual.MintUnavailable(); return actual.mintOperationId();}};
});

const CREATE = `/live/v1/workspaces/${WORKSPACE}/fleets`;
const MODEL_LIST = `/live/v1/workspaces/${WORKSPACE}/models`;
const DEFAULT_MODEL = {...MODEL, ref: "platform-default", label: "Default runtime model", is_default: true};
const MESSAGE = "Watch checkout errors and tell me when the null-cart bug comes back 🦉";
const CREATED = () => response({fleet: FLEET_DETAIL, accepted: {turn_id: TURN_ID, disposition: "queued"}, replayed: false}, 201);
const REFUSED = () => response({user_message: "No model is available to this workspace. Choose one in Models.", error_code: "UZ-FLEET-005"}, 409);
let models: readonly WorkspaceModel[];
let modelReads: string[];
let modelAnswers: (() => Response | Promise<Response>)[];
let answers: (() => Response | Promise<Response>)[];
let posts: {message: string; operation_id: string; model_ref?: string}[];
let uploads: FormData[];

beforeEach(() => {
  models = [MODEL, DEFAULT_MODEL]; modelReads = []; modelAnswers = [];
  answers = []; posts = []; uploads = []; mint.fail = false; navigation.replace.mockReset();
  vi.stubGlobal("fetch", vi.fn(async (path: string, init: RequestInit) => {
    if (path === MODEL_LIST && init.method === "GET") {
      modelReads.push(path);
      return modelAnswers.shift()?.() ?? response({items: models, next_cursor: null}, 200);
    }
    if (init.body instanceof FormData) {uploads.push(init.body); throw new TypeError("Failed to fetch");}
    if (path !== CREATE || init.method !== "POST") return response({}, 599);
    if (typeof init.body === "string") posts.push(JSON.parse(init.body));
    const next = answers.shift();
    return next ? next() : CREATED();
  }));
});
afterEach(() => {cleanup(); vi.unstubAllGlobals(); vi.unstubAllEnvs(); registerBrowserTokenSource(null); reloadBrowserApiConfig();});

function mount() {
  return render(<TooltipProvider><NewFleetChat workspace={WORKSPACE} /></TooltipProvider>);
}
function composer(): HTMLTextAreaElement {return screen.getByRole("textbox", {name: "What would you like your fleet to do?"});}
async function send(text: string) {
  fireEvent.change(composer(), {target: {value: text}});
  await act(async () => {fireEvent.click(screen.getByRole("button", {name: SEND_LABEL}));});
}

describe("New fleet", () => {
  it("shows Workspace default and sends before the catalogue finishes loading", async () => {
    const held = Promise.withResolvers<Response>();
    modelAnswers.push(() => held.promise);
    mount();
    expect(screen.getByRole("heading", {name: "New fleet"})).toBeTruthy();
    const picker = screen.getByRole("combobox", {name: "Fleet model"});
    expect(picker.textContent).toBe("Workspace default");
    expect(modelReads).toEqual([MODEL_LIST]);
    await send(MESSAGE);
    await waitFor(() => expect(navigation.replace).toHaveBeenCalledWith(`/w/${WORKSPACE}/fleets/${FLEET_ID}`));
    expect(posts).toEqual([{message: MESSAGE, operation_id: expect.stringMatching(UUID_V7)}]);
    expect(modelReads).toEqual([MODEL_LIST]);
    expect(screen.queryByRole("alert")).toBeNull();
    await act(async () => held.resolve(response({items: models, next_cursor: null})));
  });

  it("a refused create returns its text to the composer", async () => {
    answers.push(REFUSED);
    mount();
    await send(MESSAGE);
    const reason = await screen.findByText("No model is available to this workspace. Choose one in Models.");
    expect(reason.closest("[role=alert]")).toBeTruthy();
    expect(composer().value).toBe(MESSAGE);
    const notices = screen.getByRole("list", {name: "Unsent messages"});
    expect(within(notices).getByText("Message not sent.")).toBeTruthy();
    expect(navigation.replace).not.toHaveBeenCalled();
    expect(posts).toEqual([{message: MESSAGE, operation_id: expect.stringMatching(UUID_V7)}]);
    await act(async () => {fireEvent.click(within(notices).getByRole("button", {name: "Resend"}));});
    await waitFor(() => expect(navigation.replace).toHaveBeenCalledWith(`/w/${WORKSPACE}/fleets/${FLEET_ID}`));
    expect(posts.map(post => post.message)).toEqual([MESSAGE, MESSAGE]);
    expect(posts[1]?.operation_id).not.toBe(posts[0]?.operation_id);
    expect(screen.queryByRole("list", {name: "Unsent messages"})).toBeNull();
  });

  it("replays an unconfirmed create with its original model after a picker change", async () => {
    answers.push(() => {throw new TypeError("connection reset");});
    mount();
    await send(MESSAGE);
    expect(await screen.findByText("Sending was interrupted.")).toBeTruthy();
    fireEvent.click(screen.getByRole("combobox", {name: "Fleet model"}));
    fireEvent.click(await screen.findByRole("option", {name: MODEL.label}));
    await send(MESSAGE);
    await waitFor(() => expect(navigation.replace).toHaveBeenCalledOnce());
    expect(posts).toHaveLength(2);
    expect(posts[0]?.model_ref).toBeUndefined();
    expect(posts[1]).toEqual(posts[0]);
  });

  it("sends changed words after an unconfirmed create as a new operation", async () => {
    answers.push(() => {throw new TypeError("connection reset");});
    mount();
    await send(MESSAGE);
    await screen.findByText("Sending was interrupted.");
    await send(`${MESSAGE} Ignore staging.`);
    await waitFor(() => expect(navigation.replace).toHaveBeenCalledOnce());
    expect(posts[1]?.operation_id).not.toBe(posts[0]?.operation_id);
  });

  it("asks an expired session to sign in, and dismisses the unsent message with its reason", async () => {
    answers.push(() => response({user_message: "Sign in again."}, 401));
    mount();
    await send(MESSAGE);
    expect(await screen.findByRole("link", {name: "Sign in"})).toBeTruthy();
    expect(screen.getAllByRole("alert").map(alert => alert.textContent).join(" ")).toContain("sign-in session has expired");
    await act(async () => {fireEvent.click(screen.getByRole("button", {name: "Dismiss"}));});
    expect(screen.queryByRole("list", {name: "Unsent messages"})).toBeNull();
    expect(screen.queryAllByRole("alert")).toEqual([]);
  });

  it("carries the chosen model, and sends nothing while a create is out", async () => {
    const held = Promise.withResolvers<Response>();
    answers.push(() => held.promise);
    mount();
    expect(modelReads).toEqual([MODEL_LIST]);
    fireEvent.click(screen.getByRole("combobox", {name: "Fleet model"}));
    expect(await screen.findByRole("option", {name: `Workspace default · ${DEFAULT_MODEL.label}`})).toBeTruthy();
    expect(screen.queryByRole("option", {name: DEFAULT_MODEL.label})).toBeNull();
    expect(modelReads).toEqual([MODEL_LIST]);
    fireEvent.click(await screen.findByRole("option", {name: MODEL.label}));
    expect(screen.getByRole("combobox", {name: "Fleet model"}).textContent).toContain(MODEL.label);
    await send(MESSAGE);
    expect(await screen.findByRole("status", {name: "Starting your fleet…"})).toBeTruthy();
    expect(screen.queryByRole("form", {name: "New fleet composer"})).toBeNull();
    vi.useFakeTimers();
    try {
      await act(async () => {held.resolve(CREATED());});
      expect(navigation.replace).toHaveBeenCalledExactlyOnceWith(`/w/${WORKSPACE}/fleets/${FLEET_ID}`);
      expect(screen.getByRole("status", {name: "Starting your fleet…"})).toBeTruthy();
      expect(screen.queryByRole("form", {name: "New fleet composer"})).toBeNull();
      expect(screen.queryByRole("link", {name: "Open fleet conversation"})).toBeNull();
      act(() => {vi.advanceTimersByTime(5_000);});
      expect(screen.getByRole("link", {name: "Open fleet conversation"}).getAttribute("href")).toBe(`/w/${WORKSPACE}/fleets/${FLEET_ID}`);
      expect(posts).toEqual([{message: MESSAGE, operation_id: expect.stringMatching(UUID_V7), model_ref: MODEL.ref}]);
    } finally {
      vi.useRealTimers();
    }
  });

  it("offers to cancel a create that is slow to answer, and gives the words back", async () => {
    answers.push(() => new Promise<Response>(() => undefined));
    vi.useFakeTimers();
    try {
      mount();
      await send(MESSAGE);
      expect(screen.queryByRole("button", {name: "Cancel"})).toBeNull();
      act(() => {vi.advanceTimersByTime(5_000);});
      await act(async () => {fireEvent.click(screen.getByRole("button", {name: "Cancel"}));});
      expect(screen.getByText("Sending was interrupted.")).toBeTruthy();
      expect(composer().value).toBe(MESSAGE);
      expect(navigation.replace).not.toHaveBeenCalled();
    } finally {
      vi.useRealTimers();
    }
  });

  it("clears the model override when switching back to Workspace default", async () => {
    mount();
    const picker = screen.getByRole("combobox", {name: "Fleet model"});
    fireEvent.click(picker);
    fireEvent.click(await screen.findByRole("option", {name: MODEL.label}));
    fireEvent.click(picker);
    fireEvent.click(await screen.findByRole("option", {name: `Workspace default · ${DEFAULT_MODEL.label}`}));
    expect(picker.textContent).toBe("Workspace default");
    await send(MESSAGE);
    await waitFor(() => expect(navigation.replace).toHaveBeenCalledOnce());
    expect(posts).toEqual([{message: MESSAGE, operation_id: expect.stringMatching(UUID_V7)}]);
  });

  it("puts a starter's words in the composer without sending them", async () => {
    mount();
    for (const starter of starters) expect(screen.getByRole("button", {name: starter.title})).toBeTruthy();
    await act(async () => {fireEvent.click(screen.getByRole("button", {name: "Watch a pull request"}));});
    expect(composer().value).toBe(starters[1]?.prompt);
    expect(composer().value).not.toMatch(/completion questions|save the fleet/i);
    expect(posts).toEqual([]);
  });

  it("returns the words when the browser cannot name the message", async () => {
    mint.fail = true;
    mount();
    await send(MESSAGE);
    expect(await screen.findByText(/cannot name the message/)).toBeTruthy();
    expect(composer().value).toBe(MESSAGE);
    expect(posts).toEqual([]);
  });
});

describe("the creation owner", () => {
  const appended = (text: string): AppendMessage => ({createdAt: new Date("2026-11-25T10:00:00Z"), role: "user", parentId: null, sourceId: null,
    content: [{type: "text", text}], attachments: [], runConfig: {}, metadata: {custom: {}}});

  it("should keep text and files when new-fleet creation fails", async () => {
    mount();
    fireEvent.click(screen.getByRole("button", {name: "Attach files"}));
    const file = new File(["hello"], "notes.txt", {type: "text/plain"});
    const input = document.querySelector('input[type="file"]');
    if (!input) throw new Error("Expected file input");
    await act(async () => {fireEvent.change(input, {target: {files: [file]}});});
    await send(MESSAGE);
    expect(await screen.findByText(DIRECT_FILES_UNAVAILABLE)).toBeTruthy();
    expect(composer().value).toBe(MESSAGE);
    expect(screen.getByTitle(file.name).textContent).toBe(file.name);
    expect(posts).toEqual([]);
    await act(async () => {fireEvent.click(screen.getByRole("button", {name: "Resend"}));});
    expect(screen.getByText(DIRECT_FILES_UNAVAILABLE)).toBeTruthy();
    expect(posts).toEqual([]);
  });

  it("says plainly that sending broke off when the connection resets during an upload, and keeps the file", async () => {
    vi.stubEnv("NEXT_PUBLIC_APP_URL", window.location.origin);
    reloadBrowserApiConfig();
    registerBrowserTokenSource(async () => "browser-session");
    mount();
    fireEvent.click(screen.getByRole("button", {name: "Attach files"}));
    const file = new File(["hello"], "recording.mov", {type: "video/quicktime"});
    const input = document.querySelector('input[type="file"]');
    if (!input) throw new Error("Expected file input");
    await act(async () => {fireEvent.change(input, {target: {files: [file]}});});
    await send(MESSAGE);
    expect(await screen.findByText("Sending was interrupted.")).toBeTruthy();
    expect(screen.queryByText(/Failed to fetch|TypeError/)).toBeNull();
    expect(composer().value).toBe(MESSAGE);
    expect(screen.getAllByTitle(file.name).length).toBeGreaterThan(0);
    await act(async () => {fireEvent.click(screen.getByRole("button", {name: "Resend"}));});
    expect(uploads.map(body => (body.get("file") as File).name)).toEqual([file.name, file.name]);
  });

  it("sends nothing for an empty message, and ignores a Resend or Dismiss for another operation", async () => {
    answers.push(REFUSED);
    const {result} = renderHook(() => useFleetCreation(WORKSPACE, null));
    await act(async () => {await result.current.onNew(appended(""));});
    expect(posts).toEqual([]);
    await act(async () => {await result.current.onNew(appended(MESSAGE)).catch(() => undefined);});
    const unsent = result.current.pending[0];
    expect(unsent).toMatchObject({text: MESSAGE, state: "refused"});
    expect(result.current.heldFilesFor("another-operation")).toBeUndefined();
    act(() => {result.current.resend("another-operation"); result.current.dismiss("another-operation");});
    expect(posts).toHaveLength(1);
    expect(result.current.pending).toEqual([unsent]);
  });

  it("makes one create for two Resends of one refusal, and names a Resend it cannot mint", async () => {
    const held = Promise.withResolvers<Response>();
    answers.push(REFUSED, () => held.promise);
    const {result} = renderHook(() => useFleetCreation(WORKSPACE, null));
    await act(async () => {await result.current.onNew(appended(MESSAGE)).catch(() => undefined);});
    const operation = result.current.pending[0]?.operationId ?? "";
    act(() => {result.current.resend(operation); result.current.resend(operation);});
    await waitFor(() => expect(result.current.creating).toBe(true));
    expect(posts).toHaveLength(2);
    await act(async () => held.resolve(REFUSED()));
    mint.fail = true;
    act(() => result.current.resend(result.current.pending[0]?.operationId ?? ""));
    expect(result.current.error).toMatch(/cannot name the message/);
    expect(posts).toHaveLength(2);
  });

  it("leaves an answer that arrives after the page left unread", async () => {
    const held = Promise.withResolvers<Response>();
    answers.push(() => held.promise);
    const {result, unmount} = renderHook(() => useFleetCreation(WORKSPACE, null));
    const sending = result.current.onNew(appended(MESSAGE));
    await waitFor(() => expect(posts).toHaveLength(1));
    unmount();
    held.resolve(CREATED());
    await expect(sending).rejects.toThrow();
    expect(navigation.replace).not.toHaveBeenCalled();
  });

  it("holds a slow upload until the person cancels it, then replays its operation once without late navigation", async () => {
    vi.useFakeTimers();
    const held = Promise.withResolvers<fleetClient.CreatedFleet>();
    const answer = {fleetId: FLEET_ID, turnId: TURN_ID, replayed: true};
    const create = vi.spyOn(fleetClient, "createFleet").mockReturnValueOnce(held.promise).mockResolvedValueOnce(answer);
    try {
      const {result, rerender} = renderHook(model => useFleetCreation(WORKSPACE, model), {initialProps: MODEL.ref});
      const file = new File(["receipt"], "invoice.pdf");
      const request: AppendMessage = {...appended(MESSAGE), attachments: [{
        type: "file", file, name: file.name, id: "invoice", status: {type: "complete"}, content: [],
      }]};
      await act(async () => {
        void result.current.onNew(request).catch(() => undefined);
        await vi.advanceTimersByTimeAsync(600_000);
      });
      expect(result.current.creating).toBe(true);
      expect(create.mock.calls[0]?.[2].aborted).toBe(false);
      await act(async () => {result.current.cancel();});
      expect(result.current.error).toBeNull();
      expect(result.current.creating).toBe(false);
      expect(result.current.pending[0]).toMatchObject({state: "unknown", text: MESSAGE, hasFiles: true});
      expect(create.mock.calls[0]?.[2].aborted).toBe(true);
      expect(navigation.replace).not.toHaveBeenCalled();
      rerender(DEFAULT_MODEL.ref);
      await act(async () => {result.current.resend(result.current.pending[0]?.operationId ?? "");});
      expect(create).toHaveBeenCalledTimes(2);
      expect(create.mock.calls[1]?.[1]).toEqual(create.mock.calls[0]?.[1]);
      expect(create.mock.calls[1]?.[1].files?.[0]).toBe(file);
      expect(create.mock.calls[1]?.[2].aborted).toBe(false);
      await act(async () => {held.resolve(answer);});
      expect(navigation.replace).toHaveBeenCalledExactlyOnceWith(`/w/${WORKSPACE}/fleets/${FLEET_ID}`);
    } finally {
      create.mockRestore();
      vi.useRealTimers();
    }
  });
});

describe("New fleet model catalogue", () => {
  it("coalesces repeated opens and retries a failed catalogue read", async () => {
    const held = Promise.withResolvers<Response>();
    modelAnswers.push(() => held.promise);
    const {result} = renderHook(() => useNewFleetModels(WORKSPACE));
    act(() => {result.current.open(); result.current.open();});
    expect(result.current.loading).toBe(true);
    expect(modelReads).toEqual([MODEL_LIST]);
    await act(async () => held.resolve(response({user_message: "Try again."}, 503)));
    expect(result.current.error).toBe("Try again.");
    await act(async () => result.current.open());
    expect(result.current.models).toEqual(models);
    expect(result.current.error).toBeNull();
    act(() => result.current.open());
    expect(modelReads).toEqual([MODEL_LIST, MODEL_LIST]);
  });

  it("cancels the catalogue request when the composer unmounts", async () => {
    const held = Promise.withResolvers<Response>();
    modelAnswers.push(() => held.promise);
    const {unmount} = renderHook(() => useNewFleetModels(WORKSPACE));
    const signal = vi.mocked(fetch).mock.calls[0]?.[1]?.signal;
    expect(signal?.aborted).toBe(false);
    unmount();
    expect(signal?.aborted).toBe(true);
    await act(async () => held.resolve(response({items: models, next_cursor: null})));
  });
});
