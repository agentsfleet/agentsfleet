import { MessageNotSentError, type AppendMessage } from "@assistant-ui/react";
import type { Effort, WorkspaceModel } from "@/lib/api/workspace-models";
import { act, cleanup, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { renderToStaticMarkup } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { TooltipProvider } from "@agentsfleet/design-system";
import { EFFORT_MODEL, FLEET_DETAIL, FLEET_ID, MODEL, TURN_ID, WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import { SEND_LABEL, UUID_V7 } from "@/tests/fleet-thread/steer-copy";
import starters from "@/public/fleet-starters.json" with { type: "json" };
import { DIRECT_FILES_UNAVAILABLE } from "@/lib/api/message-files";
import { registerBrowserTokenSource, reloadBrowserApiConfig } from "@/lib/auth/browser-api";
import * as fleetClient from "@/lib/api/fleet-client";
import { NewFleetChat } from "./NewFleetChat";
import { draftKey, newFleetDrafts, NewFleetDraftStore } from "./new-fleet-drafts";
import { useFleetCreation, type FleetCreation, type FleetCreationOptions } from "./useFleetCreation";
import { useNewFleetModels } from "./use-new-fleet-models";

const viewer = vi.hoisted(() => ({isLoaded: true, isSignedIn: true, userId: "alice"}));
vi.mock("@/lib/auth/client", () => ({useCurrentUser: () => viewer}));
const owned = (workspace: string) => draftKey("account", "alice", workspace);
const navigation = vi.hoisted(() => ({replace: vi.fn()}));
vi.mock("next/navigation", () => ({useRouter: () => navigation, usePathname: () => "/w/workspace/fleets/new"}));
const mint = vi.hoisted(() => ({fail: false}));
vi.mock("@/lib/streaming/operation-id", async original => {
  const actual = await original<typeof import("@/lib/streaming/operation-id")>();
  return {...actual, mintOperationId: () => {if (mint.fail) throw new actual.MintUnavailable(); return actual.mintOperationId();}};
});

const MODEL_LIST = `/live/v1/workspaces/${WORKSPACE}/models`;
const DEFAULT_MODEL = {...MODEL, ref: "platform-default", label: "Default runtime model", is_default: true};
const SHARED_EFFORT = {...EFFORT_MODEL, ref: DEFAULT_MODEL.ref, is_default: true};
const MESSAGE = "Watch checkout errors and tell me when the null-cart bug comes back 🦉";
const CREATED = () => response({fleet: FLEET_DETAIL, accepted: {turn_id: TURN_ID, disposition: "queued"}, replayed: false}, 201);
const REFUSED = () => response({user_message: "No model is available to this workspace. Choose one in Models.", error_code: "UZ-FLEET-005"}, 409);
let models: readonly WorkspaceModel[];
let modelReads: string[];
let modelAnswers: (() => Response | Promise<Response>)[];
let githubAnswers: (() => Response | Promise<Response>)[];
let answers: (() => Response | Promise<Response>)[];
let posts: {message: string; operation_id: string; model_ref?: string; reasoning_effort?: Effort; repositories?: unknown[]}[];
let uploads: FormData[];

beforeEach(() => {
  Object.assign(viewer, {isLoaded: true, isSignedIn: true, userId: "alice"});
  newFleetDrafts.reset();
  models = [MODEL, DEFAULT_MODEL]; modelReads = []; modelAnswers = [];
  githubAnswers = [];
  answers = []; posts = []; uploads = []; mint.fail = false; navigation.replace.mockReset();
  vi.stubGlobal("fetch", vi.fn(async (path: string, init: RequestInit) => {
    if (path.startsWith("/live/v1/tenants/me/apps/github/")) {
      const next = githubAnswers.shift();
      return next ? next() : response({connected: true, items: [], next_cursor: null});
    }
    if (path.endsWith("/models") && init.method === "GET") {
      modelReads.push(path);
      return modelAnswers.shift()?.() ?? response({items: models, next_cursor: null}, 200);
    }
    if (init.body instanceof FormData) {uploads.push(init.body); throw new TypeError("Failed to fetch");}
    if (!path.endsWith("/fleets") || init.method !== "POST") return response({}, 599);
    if (typeof init.body === "string") posts.push(JSON.parse(init.body));
    const next = answers.shift();
    return next ? next() : CREATED();
  }));
});
afterEach(() => {cleanup(); vi.unstubAllGlobals(); vi.unstubAllEnvs(); registerBrowserTokenSource(null); reloadBrowserApiConfig();});

function mount() {
  return render(<TooltipProvider><NewFleetChat account="account" workspace={WORKSPACE} /></TooltipProvider>);
}
function composer(): HTMLTextAreaElement {return screen.getByRole("textbox", {name: "What would you like your fleet to do?"});}
async function send(text: string) {
  fireEvent.change(composer(), {target: {value: text}});
  await act(async () => {fireEvent.click(screen.getByRole("button", {name: SEND_LABEL}));});
}

describe("New fleet", () => {
  it("shows Default model and sends before the catalogue finishes loading", async () => {
    const held = Promise.withResolvers<Response>();
    modelAnswers.push(() => held.promise);
    mount();
    expect(screen.getByRole("heading", {name: "New fleet"})).toBeTruthy();
    const picker = screen.getByRole("combobox", {name: "Fleet model"});
    expect(picker.textContent).toBe("Default model");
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

  it("keeps a restored preference while the workspace default is loading", async () => {
    const held = Promise.withResolvers<Response>();
    modelAnswers.push(() => held.promise);
    newFleetDrafts.setText(owned(WORKSPACE), MESSAGE);
    newFleetDrafts.setEffort(owned(WORKSPACE), {modelRef: DEFAULT_MODEL.ref, level: "medium"});
    mount();
    expect(composer().disabled).toBe(true);
    expect(posts).toHaveLength(0);
    await act(async () => held.resolve(response({items: [SHARED_EFFORT], next_cursor: null})));
    await send(MESSAGE);
    expect(posts[0]).toMatchObject({model_ref: DEFAULT_MODEL.ref, reasoning_effort: "medium"});
    expect(modelReads).toEqual([MODEL_LIST]);
  });

  it("pins the effective level over a stale preference and can return to workspace inheritance", async () => {
    models = [MODEL, SHARED_EFFORT];
    newFleetDrafts.setEffort(owned(WORKSPACE), {modelRef: DEFAULT_MODEL.ref, level: "medium"});
    mount();
    const picker = await screen.findByRole("combobox", {name: "Reasoning effort"});
    fireEvent.click(picker);
    fireEvent.click(await screen.findByRole("option", {name: "Max"}));
    expect(picker.textContent).toBe("Max");
    expect(newFleetDrafts.read(owned(WORKSPACE)).effort).toEqual({modelRef: DEFAULT_MODEL.ref, level: "max"});
    fireEvent.click(picker);
    fireEvent.click(await screen.findByRole("option", {name: "Use model default · Max"}));
    expect(picker.textContent).toBe("Max · Default");
    expect(newFleetDrafts.read(owned(WORKSPACE)).effort).toBeUndefined();
    await send(MESSAGE);
    expect(posts).toEqual([{message: MESSAGE, operation_id: expect.stringMatching(UUID_V7)}]);
    expect(modelReads).toEqual([MODEL_LIST]);
  });

  it("sends a saved effort for the same model even when the level is no longer listed", async () => {
    models = [MODEL, SHARED_EFFORT];
    newFleetDrafts.setEffort(owned(WORKSPACE), {modelRef: DEFAULT_MODEL.ref, level: "medium"});
    mount();
    expect((await screen.findByRole("combobox", {name: "Reasoning effort"})).textContent).toBe("Max · Default");
    await send(MESSAGE);
    expect(posts).toEqual([{message: MESSAGE, operation_id: expect.stringMatching(UUID_V7),
      model_ref: DEFAULT_MODEL.ref, reasoning_effort: "medium"}]);
    expect(modelReads).toEqual([MODEL_LIST]);
    expect(navigation.replace).toHaveBeenCalledOnce();
  });

  it("lets the daemon resolve a saved effort when a model loses its profile", async () => {
    newFleetDrafts.setEffort(owned(WORKSPACE), {modelRef: DEFAULT_MODEL.ref, level: "max"});
    mount();
    await screen.findByRole("button", {name: "Use model default"});
    await send(MESSAGE);
    expect(posts[0]).toMatchObject({model_ref: DEFAULT_MODEL.ref, reasoning_effort: "max", message: MESSAGE});
    expect(modelReads).toEqual([MODEL_LIST]);
    expect(navigation.replace).toHaveBeenCalledOnce();
  });

  it("refreshes the catalogue and holds a refused draft when the model itself is unavailable", async () => {
    models = [MODEL, SHARED_EFFORT];
    answers.push(() => {
      models = [MODEL, {...DEFAULT_MODEL, eligibility: {runtime: false}}];
      return response({detail: "The selected model changed.", error_code: "UZ-REQ-001"}, 400);
    });
    mount();
    expect((await screen.findByRole("combobox", {name: "Reasoning effort"})).textContent).toBe("Max · Default");
    await send(MESSAGE);
    expect(await screen.findByText("The selected model is unavailable. Choose another model.")).toBeTruthy();
    expect(posts).toEqual([{message: MESSAGE, operation_id: expect.stringMatching(UUID_V7)}]);
    expect(composer().value).toBe(MESSAGE);
    const resend = screen.getByRole("button", {name: "Resend"});
    await act(async () => {fireEvent.click(resend);});
    expect(posts).toHaveLength(1);
    expect(within(screen.getByRole("list", {name: "Unsent messages"})).getByText(MESSAGE)).toBeTruthy();
    fireEvent.click(screen.getByRole("combobox", {name: "Fleet model"}));
    fireEvent.click(await screen.findByRole("option", {name: MODEL.label}));
    expect(modelReads).toEqual([MODEL_LIST, MODEL_LIST]);
    await act(async () => {fireEvent.click(resend);});
    expect(posts[1]).toEqual({message: MESSAGE, operation_id: expect.stringMatching(UUID_V7), model_ref: MODEL.ref});
  });

  it.each([
    {scenario: "missing default", items: []},
    {scenario: "changed default", items: [{...SHARED_EFFORT, ref: "new-default"}]},
  ])("does not pin a previous model or its effort when a restored draft has a $scenario", async ({items}) => {
    models = items;
    const storage = new NewFleetDraftStore();
    storage.setText(owned(WORKSPACE), MESSAGE);
    storage.setEffort(owned(WORKSPACE), {modelRef: DEFAULT_MODEL.ref, level: "max"});
    expect(new NewFleetDraftStore().read(owned(WORKSPACE)).effort).toEqual({modelRef: DEFAULT_MODEL.ref, level: "max"});
    mount();
    await waitFor(() => expect(composer().disabled).toBe(false));
    if (items.length) {
      expect((await screen.findByRole("combobox", {name: "Reasoning effort"})).textContent).toBe("Max · Default");
    }
    await send(MESSAGE);
    expect(posts).toEqual([{message: MESSAGE, operation_id: expect.stringMatching(UUID_V7)}]);
    expect(navigation.replace).toHaveBeenCalledOnce();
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
    expect(await screen.findByRole("option", {name: `Default model · ${DEFAULT_MODEL.label}`})).toBeTruthy();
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

  it("clears the model override when switching back to Default model", async () => {
    mount();
    const picker = screen.getByRole("combobox", {name: "Fleet model"});
    fireEvent.click(picker);
    fireEvent.click(await screen.findByRole("option", {name: MODEL.label}));
    fireEvent.click(picker);
    fireEvent.click(await screen.findByRole("option", {name: `Default model · ${DEFAULT_MODEL.label}`}));
    expect(picker.textContent).toBe("Default model");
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

  it("allows only an unchanged replay after the catalogue marks the model unavailable", async () => {
    answers.push(() => {throw new TypeError("connection reset");});
    const {result, rerender} = renderHook(
      (options: FleetCreationOptions) => useFleetCreation(WORKSPACE, MODEL.ref, options),
      {initialProps: {effort: "max"}},
    );
    await act(async () => {await result.current.onNew(appended(MESSAGE)).catch(() => undefined);});
    expect(result.current.pending[0]?.state).toBe("unknown");
    rerender({effort: "max", modelUnavailable: true});
    await act(async () => {
      await expect(result.current.onNew(appended("Use the new plan."))).rejects.toBeInstanceOf(MessageNotSentError);
    });
    expect(posts).toHaveLength(1);
    expect(result.current.pending[0]?.operationId).toBe(posts[0]?.operation_id);
    await act(async () => {await result.current.onNew(appended(MESSAGE));});
    expect(posts).toHaveLength(2);
    expect(posts[0]?.reasoning_effort).toBe("max");
    expect(posts[1]).toEqual(posts[0]);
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
      const {result, rerender} = renderHook<FleetCreation, {model: string; modelUnavailable: boolean}>(
        ({model, modelUnavailable}) =>
          useFleetCreation(WORKSPACE, model, {effort: "max", modelUnavailable}),
        {initialProps: {model: MODEL.ref, modelUnavailable: false}},
      );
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
      rerender({model: DEFAULT_MODEL.ref, modelUnavailable: true});
      await act(async () => {result.current.resend(result.current.pending[0]?.operationId ?? "");});
      expect(create).toHaveBeenCalledTimes(2);
      expect(create.mock.calls[0]?.[1].reasoning_effort).toBe("max");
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

  it("picks repositories, configures branches, carries them into fleet creation, and isolates drafts across workspaces", async () => {
    const OTHER_WORKSPACE = "0199a801-1000-7000-8000-000000000099";
    githubAnswers.push(
      () => response({
        connected: true,
        items: [
          {full_name: "acme/alpha", default_branch: "main", private: false},
          {full_name: "acme/beta", default_branch: "main", private: true},
        ],
        next_cursor: null,
      }),
      () => response({default_branch: "main", items: [{name: "main"}, {name: "develop"}], next_cursor: null}),
      () => response({default_branch: "main", items: [{name: "main"}], next_cursor: null}),
    );

    const view = mount();
    const picker = screen.getByRole("button", {name: "Choose repositories"});
    await waitFor(() => expect(picker.hasAttribute("disabled")).toBe(false));
    fireEvent.click(picker);
    fireEvent.click(await screen.findByLabelText("acme/alpha"));
    fireEvent.click(screen.getByLabelText("acme/beta"));
    fireEvent.click(screen.getByRole("button", {name: "Done"}));

    const chooseBtn = await screen.findByRole("button", {name: /Choose repositories, selected acme\/alpha, acme\/beta/});
    expect(chooseBtn.textContent).toContain("acme/alpha");
    expect(chooseBtn.textContent).toContain("+1");

    fireEvent.click(screen.getByRole("button", {name: "Configure branches"}));
    await waitFor(() => expect(screen.getByRole("combobox", {name: "Base branch for acme/alpha"})).toBeTruthy());
    fireEvent.click(screen.getByRole("combobox", {name: "Base branch for acme/alpha"}));
    fireEvent.click(await screen.findByRole("option", {name: "develop"}));
    fireEvent.click(screen.getByRole("button", {name: "Done"}));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    // Switch workspace with an existing saved draft in the target workspace:
    // the previous workspace's prompt must never overwrite the target workspace's draft.
    newFleetDrafts.setText(owned(OTHER_WORKSPACE), "Existing target prompt");
    fireEvent.click(screen.getByRole("button", {name: "Attach files"}));
    const savedFile = new File(["notes"], "brief.txt", {type: "text/plain"});
    const fileInput = document.querySelector('input[type="file"]');
    if (!fileInput) throw new Error("Expected file input");
    await act(async () => {fireEvent.change(fileInput, {target: {files: [savedFile]}});});
    expect(screen.getByTitle("brief.txt")).toBeTruthy();
    fireEvent.change(composer(), {target: {value: "Deploy acme"}});
    view.rerender(<TooltipProvider><NewFleetChat account="account" workspace={OTHER_WORKSPACE} /></TooltipProvider>);
    await waitFor(() => expect(composer().value).toBe("Existing target prompt"));
    expect(newFleetDrafts.read(owned(OTHER_WORKSPACE)).text).toBe("Existing target prompt");
    expect(newFleetDrafts.read(owned(WORKSPACE)).text).toBe("Deploy acme");
    await waitFor(() => expect(screen.queryByTitle("brief.txt")).toBeNull());
    expect((await screen.findByRole("link", {name: "Manage repository access"})).getAttribute("href"))
      .toBe("/settings/apps?workspace_id=" + OTHER_WORKSPACE);

    view.rerender(<TooltipProvider><NewFleetChat account="account" workspace={WORKSPACE} /></TooltipProvider>);
    await waitFor(() => expect(composer().value).toBe("Deploy acme"));
    expect(newFleetDrafts.read(owned(OTHER_WORKSPACE)).text).toBe("Existing target prompt");
    await waitFor(() => expect(screen.getByTitle("brief.txt")).toBeTruthy());
    // Remove the file so the create submits over the JSON proxy path and includes repositories.
    fireEvent.click(screen.getByRole("button", {name: "Remove attachment"}));
    await waitFor(() => expect(screen.queryByTitle("brief.txt")).toBeNull());
    await act(async () => {fireEvent.click(screen.getByRole("button", {name: SEND_LABEL}));});
    await waitFor(() => expect(navigation.replace).toHaveBeenCalledWith(`/w/${WORKSPACE}/fleets/${FLEET_ID}`));
    expect(posts[0]?.repositories).toEqual([
      {provider: "github", repository: "acme/alpha", base_branch: "develop"},
      {provider: "github", repository: "acme/beta"},
    ]);
    // Draft clears on success.
    expect(newFleetDrafts.read(owned(WORKSPACE))).toEqual({text: "", files: [], model: null, repositories: []});
  });

  it("refuses sending and resending when GitHub is disconnected with selected repositories", async () => {
    newFleetDrafts.setRepositories(owned(WORKSPACE), [{provider: "github", repository: "acme/alpha", base_branch: null}]);
    githubAnswers.push(() => response({connected: false, items: [], next_cursor: null}));
    mount();
    fireEvent.click(screen.getByRole("button", {name: /Choose repositories/}));
    await screen.findByRole("link", {name: "Connect a repository provider"});
    expect(screen.getByLabelText("acme/alpha").getAttribute("aria-checked")).toBe("true");
    fireEvent.keyDown(document.activeElement!, {key: "Escape"});
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

    await send("Start with repos");
    expect(await screen.findByText("Reconnect the repository provider to start a fleet with these repositories.")).toBeTruthy();
    expect(screen.getByRole("link", {name: "Connect a repository provider"}).getAttribute("href")).toBe(`/settings/apps?workspace_id=${WORKSPACE}`);
    expect(posts).toEqual([]);

    // Also cover hook-level resend refusal when GitHub disconnects after an initial refusal
    // and sameRepositories comparison on an UNKNOWN (503) create retry.
    const repoA = [{provider: "github" as const, repository: "acme/alpha", base_branch: null as string | null}];
    const repoB = [{provider: "github" as const, repository: "acme/beta", base_branch: "main" as string | null}];
    answers.push(() => response({user_message: "Temporarily unavailable"}, 503));
    const {result, rerender} = renderHook(
      ({disconnected, repos}) => useFleetCreation(WORKSPACE, null, {githubDisconnected: disconnected, repositories: repos}),
      {initialProps: {disconnected: false, repos: repoA}},
    );
    await act(async () => {await result.current.onNew(appended("Retry me")).catch(() => undefined);});
    const opId = result.current.pending[0]?.operationId ?? "";
    rerender({disconnected: true, repos: repoA});
    act(() => {result.current.resend(opId);});
    expect(result.current.error).toBe("Reconnect the repository provider to start a fleet with these repositories.");
    rerender({disconnected: false, repos: repoB});
    answers.push(CREATED);
    await act(async () => {result.current.resend(opId);});
    expect(posts.at(-1)?.repositories).toEqual([{provider: "github", repository: "acme/beta", base_branch: "main"}]);
    expect(posts.at(-1)?.operation_id).not.toBe(opId);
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

  it("renders SSR with EMPTY_DRAFT and handles workspace-switch file restore cancellation and failure", async () => {
    newFleetDrafts.setText(owned(WORKSPACE), "persisted");
    const html = renderToStaticMarkup(<TooltipProvider><NewFleetChat account="account" workspace={WORKSPACE} /></TooltipProvider>);
    expect(html).toContain("Choose repositories");

    const fileA = new File(["a"], "a.txt", { type: "text/plain" });
    const fileB = new File(["b"], "b.txt", { type: "text/plain" });
    newFleetDrafts.setFiles(owned(WORKSPACE), [fileA, fileB]);
    mount();
    await waitFor(() => expect(screen.getByTitle("a.txt")).toBeTruthy());

    // Switching workspaces mid-create aborts the old workspace request cleanly without leaking state.
    const heldCreate = Promise.withResolvers<Response>();
    answers.push(() => heldCreate.promise);
    const { result, rerender } = renderHook(
      ({ ws }: { ws: string }) => useFleetCreation(ws, null),
      { initialProps: { ws: WORKSPACE } },
    );
    let pendingPromise: Promise<void> | undefined;
    act(() => {
      pendingPromise = result.current.onNew({
        createdAt: new Date("2026-11-25T10:00:00Z"),
        role: "user",
        parentId: null,
        sourceId: null,
        content: [{ type: "text", text: MESSAGE }],
        attachments: [],
        runConfig: {},
        metadata: { custom: {} },
      });
    });
    rerender({ ws: "0199a801-1000-7000-8000-000000000099" });
    await expect(pendingPromise).rejects.toThrow();
    expect(result.current.error).toBeNull();
    expect(result.current.pending).toEqual([]);
    expect(result.current.creating).toBe(false);

    // If createFleet already resolved on the same tick a workspace switch/unmount aborts it,
    // clear the draft via onCreated without navigating away from the active page.
    const onCreated = vi.fn();
    const createSpy = vi
      .spyOn(fleetClient, "createFleet")
      .mockResolvedValueOnce({ fleetId: FLEET_ID, turnId: TURN_ID, replayed: false });
    try {
      const { result: raced, unmount: unmountRaced } = renderHook(() =>
        useFleetCreation(WORKSPACE, null, { onCreated }),
      );
      let racedPromise: Promise<void> | undefined;
      act(() => {
        racedPromise = raced.current.onNew({
          createdAt: new Date("2026-11-25T10:00:00Z"),
          role: "user",
          parentId: null,
          sourceId: null,
          content: [{ type: "text", text: MESSAGE }],
          attachments: [],
          runConfig: {},
          metadata: { custom: {} },
        });
        unmountRaced();
      });
      await expect(racedPromise).rejects.toThrow();
      expect(onCreated).toHaveBeenCalledWith(WORKSPACE);
      expect(navigation.replace).not.toHaveBeenCalled();
    } finally {
      createSpy.mockRestore();
    }
  });
});

it("isolates same-tab drafts across identity hydration, sign-out and changes of account", async () => {
  const alice = owned(WORKSPACE);
  const legacy = "af:new-fleet-draft:" + WORKSPACE;
  sessionStorage.setItem(legacy, JSON.stringify({text: "unowned draft", model: null, repositories: []}));
  try {
    newFleetDrafts.setText(alice, "Private draft");
    newFleetDrafts.setModel(alice, MODEL.ref);
    newFleetDrafts.setRepositories(alice, [{provider: "github", repository: "private/app", base_branch: "dev"}]);
    newFleetDrafts.setFiles(alice, [new File(["private"], "private.txt")]);
    viewer.isLoaded = false;
    const view = mount();
    const update = (account = "account") => view.rerender(<TooltipProvider><NewFleetChat account={account} workspace={WORKSPACE} /></TooltipProvider>);
    expect(screen.queryByRole("textbox")).toBeNull();
    viewer.isLoaded = true;
    update();
    await waitFor(() => expect(composer().value).toBe("Private draft"));
    expect(await screen.findByTitle("private.txt")).toBeTruthy();
    viewer.isSignedIn = false;
    update();
    expect(screen.queryByRole("textbox")).toBeNull();
    viewer.isSignedIn = true;
    viewer.userId = "";
    update();
    expect(screen.queryByRole("textbox")).toBeNull();
    viewer.userId = "bob";
    update();
    expect(composer().value).toBe("");
    expect(screen.queryByTitle("private.txt")).toBeNull();
    expect(screen.queryByText("private/app")).toBeNull();
    expect(screen.getByRole("combobox", {name: "Fleet model"}).textContent).toBe("Default model");
    fireEvent.change(composer(), {target: {value: "Bob’s message"}});
    update("another");
    expect(composer().value).toBe("");
    const restored = new NewFleetDraftStore();
    expect(restored.read(draftKey("account", "bob", WORKSPACE)).text).toBe("Bob’s message");
    expect(restored.read(alice)).toMatchObject({text: "Private draft", model: MODEL.ref, repositories: [{repository: "private/app"}]});
  } finally {
    sessionStorage.removeItem(legacy);
  }
});
