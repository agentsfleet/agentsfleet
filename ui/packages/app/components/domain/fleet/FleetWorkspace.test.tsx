import type { TurnRow } from "@/lib/api/turns";
import { BASE, GITHUB_ACCESS, PIN, PINNED_PATH, REPO, RESTRICTED_GRAFANA, SENTRY_ACCESS, WEBHOOK, calls, detail, identity, lists, page, router, rowLabel, section, serve } from "@/tests/helpers/fleet-lists-fixture";
import { StrictMode } from "react";
import { act, fireEvent, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { z } from "zod";
import { TooltipProvider } from "@agentsfleet/design-system";
import { EFFORT_MODEL, FLEET_DETAIL, FLEET_ID, MODEL, RESTRICTION_ID, SCHEDULE, TRIGGER_ID, WORKSPACE, pageOf, response } from "@/tests/helpers/fleet-fixtures";
import { FleetListSections } from "./FleetListSections";
import { rowToTurn } from "@/lib/streaming/fleet-stream-row";
import { row } from "@/tests/helpers/fleet-stream-fixtures";
import { useFleetHistory } from "../conversation/thread/useFleetHistory";
import { useFleetListRefresh } from "../conversation/thread/use-fleet-list-refresh";
import { FleetListsProvider, useFleetLists } from "./FleetListsProvider";
import { FleetWorkspace } from "./FleetWorkspace";
import { FleetNetworkSection } from "../network/FleetNetworkSection";
import { FleetModelSelect } from "../models/FleetModelSelect";

const DIRECTORY = `/live/v1/tenants/me/apps/github/repositories?workspace_id=${WORKSPACE}`;
function serveDirectory() {
  serve("GET", DIRECTORY, () => response({connected: false, items: [], next_cursor: null}));
}

function useSettledTurns(count: number) {
  const initial = Array.from({length: count}, (_, index) => row({turn_id: String(index)}));
  useFleetListRefresh(initial.map(rowToTurn), initial, vi.fn());
}

describe("the lists' owner", () => {
  it("cancels an allow and schedule delete when their viewer unmounts", async () => {
    lists();
    const remote = Promise.withResolvers<void>();
    const completed = Promise.withResolvers<(string | null)[]>();
    const signals: (AbortSignal | null | undefined)[] = [];
    serve("DELETE", `${BASE}/schedules/${SCHEDULE.schedule_id}`, async init => {signals.push(init.signal); await remote.promise; return response(null, 204);});
    serve("DELETE", `${BASE}/access-restrictions/${RESTRICTION_ID}`, async init => {signals.push(init.signal); await remote.promise; return response(null, 204);});
    function Actions() {
      const lists = useFleetLists();
      return <button onClick={() => {if (lists) completed.resolve(Promise.all([lists.remove({kind: "schedule", schedule: SCHEDULE}), lists.toggleAccess({kind: "allow", entry: RESTRICTED_GRAFANA})]));}}>Update</button>;
    }
    const view = render(<FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={detail}><Actions /></FleetListsProvider>);
    fireEvent.click(screen.getByRole("button", {name: "Update"}));
    await waitFor(() => expect(signals.map(signal => signal?.aborted)).toEqual([false, false]));
    view.unmount();
    expect(signals.map(signal => signal?.aborted)).toEqual([true, true]);
    remote.resolve();
    expect(await completed.promise).toEqual([expect.any(String), expect.any(String)]);
  });

  it("keeps a confirmed allow and schedule delete when earlier GETs finish after both writes", async () => {
    lists({schedules: [SCHEDULE]});
    const writes = Promise.withResolvers<void>();
    const reads = Promise.withResolvers<void>();
    serve("DELETE", `${BASE}/schedules/${SCHEDULE.schedule_id}`, async () => {await writes.promise; return response(null, 204);});
    serve("DELETE", `${BASE}/access-restrictions/${RESTRICTION_ID}`, async () => {await writes.promise; return response(null, 204);});
    serve("GET", `${BASE}/schedules`, async () => {await reads.promise; return response(pageOf([SCHEDULE]));});
    serve("GET", `${BASE}/access`, async () => {await reads.promise; return response({items: [GITHUB_ACCESS, RESTRICTED_GRAFANA]});});
    function Content({settled}: {settled: number}) {useSettledTurns(settled); return <FleetListSections />;}
    const tree = (settled: number) => <TooltipProvider><FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={detail}>
      <Content settled={settled} />
    </FleetListsProvider></TooltipProvider>;
    const view = render(tree(0));
    fireEvent.click(screen.getByRole("button", {name: `Delete schedule: ${SCHEDULE.description}`}));
    fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Delete schedule"}));
    view.rerender(tree(1));
    view.rerender(tree(2));
    expect(calls.filter(call => call.path === `${BASE}/schedules`)).toHaveLength(2);
    await act(async () => writes.resolve());
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(screen.queryByText(SCHEDULE.description)).toBeNull();
    await act(async () => reads.resolve());
    expect(screen.queryByText(SCHEDULE.description)).toBeNull();
    expect(screen.getByText(PIN.content, rowLabel)).toBeTruthy();
  });

  it("leaves a list that is still loading alone when a removal lands, and drops late reads after unmount", async () => {
    const late = Promise.withResolvers<Response>();
    lists();
    serve("GET", `${BASE}/triggers`, () => late.promise);
    serve("DELETE", `${BASE}/triggers/${TRIGGER_ID}`, () => response(null, 204));
    const seen: {kind: string}[] = [];
    let remove: ReturnType<typeof useFleetLists> = null;
    function Probe() {
      const owner = useFleetLists();
      remove = owner;
      if (owner) seen.push(owner.triggers);
      return null;
    }
    const view = render(<FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID}><Probe /></FleetListsProvider>);
    await waitFor(() => expect(calls).toHaveLength(5));
    expect(await act(async () => remove?.remove({kind: "trigger", trigger: {...WEBHOOK, events: null, repositories: null, channel: null}}))).toBeNull();
    expect(seen.at(-1)).toEqual({kind: "loading"});
    view.unmount();
    await act(async () => late.resolve(response({items: [WEBHOOK]})));
    expect(seen.at(-1)).toEqual({kind: "loading"});
  });

  it("reads the lists again only when another turn settles", async () => {
    lists({schedules: [], triggers: [], access: [], repositories: []});
    serveDirectory();
    function Turns({settled}: {settled: number}) {useSettledTurns(settled); return null;}
    const tree = (settled: number) => <TooltipProvider><FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={detail}>
      <Turns settled={settled} /><FleetListSections />
    </FleetListsProvider></TooltipProvider>;
    const view = render(tree(2));
    expect(screen.getByText("Messages only")).toBeTruthy();
    await screen.findByText(PIN.content, rowLabel);
    view.rerender(tree(2));
    view.rerender(tree(1));
    expect(calls.map(call => call.path).sort()).toEqual([PINNED_PATH, DIRECTORY].sort());
    serve("GET", `${BASE}/schedules`, () => response(pageOf([SCHEDULE])));
    serve("GET", `${BASE}/triggers`, () => response({items: [WEBHOOK]}));
    serve("GET", `${BASE}/access`, () => response({items: [SENTRY_ACCESS]}));
    serve("GET", `${BASE}/repositories`, () => response({items: [REPO]}));
    view.rerender(tree(3));
    expect(await screen.findByText(SCHEDULE.description)).toBeTruthy();
    expect(await screen.findByText("Webhook · sentry")).toBeTruthy();
    expect(await screen.findByRole("button", {name: "Restrict access: sentry"})).toBeTruthy();
    render(<Turns settled={1} />).rerender(<Turns settled={5} />);
    expect(calls.filter(call => call.path === DIRECTORY)).toHaveLength(1);
    expect(calls).toHaveLength(7);
  });

  it("skips list reads for hydration and earlier pages but refreshes for live and recovered completions", async () => {
    lists();
    const saved = (id: string, status = "processed") => row({workspace_id: WORKSPACE, fleet_id: FLEET_ID, turn_id: id, status});
    const initial = [saved("last"), saved("active", "received")];
    const rows = new Map<string, TurnRow>();
    const merge = (items: TurnRow[]) => {for (const item of items) rows.set(item.turn_id, item);};
    const snapshot = () => [...rows.values()].map(rowToTurn);
    const first = `${BASE}/messages?starting_after=first`;
    const second = `${BASE}/messages?starting_after=second`;
    serve("GET", first, () => response({items: [saved("old"), saved("last")], next_cursor: "second"}));
    serve("GET", second, () => response({items: [saved("older")], next_cursor: null}));
    const {result, rerender} = renderHook((turns: ReturnType<typeof snapshot>) => {
      const mergeHistory = useFleetListRefresh(turns, initial, merge);
      return useFleetHistory(WORKSPACE, FLEET_ID, "first", mergeHistory, true);
    }, {initialProps: snapshot(), wrapper: ({children}) =>
      <FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={detail}>{children}</FleetListsProvider>});
    merge(initial);
    rerender(snapshot());
    await act(() => result.current.load());
    rerender(snapshot());
    await act(() => result.current.load());
    rerender(snapshot());
    expect(rows.size).toBe(4);
    expect(calls.map(call => call.path)).toEqual([PINNED_PATH, first, second]);
    merge([saved("active")]);
    await act(async () => rerender(snapshot()));
    expect(calls).toHaveLength(8);
    merge([saved("missed")]);
    await act(async () => rerender(snapshot()));
    rerender(snapshot());
    expect(calls).toHaveLength(13);
  });

  it("discards the previous viewer's fleet detail and late reads on an identity change", async () => {
    lists();
    const oldMemory = Promise.withResolvers<Response>();
    serve("GET", PINNED_PATH, () => oldMemory.promise);
    const tree = (viewer: string) => <StrictMode><TooltipProvider><FleetWorkspace account="account" workspace={WORKSPACE} fleet={detail} models={[MODEL]} viewer={viewer}>
      <p>{viewer}'s conversation</p><FleetListSections />
    </FleetWorkspace></TooltipProvider></StrictMode>;
    const view = render(tree("person"));
    const initialReads = calls.length;
    expect(screen.getByRole("button", {name: "Restrict access: GitHub"})).toBeTruthy();
    identity.userId = "another person";
    view.rerender(tree("person"));
    view.rerender(tree("person"));
    expect(router.refresh).toHaveBeenCalledTimes(1);
    expect(calls).toHaveLength(initialReads);
    expect(screen.getByLabelText("Loading page")).toBeTruthy();
    expect(screen.queryByText("person's conversation")).toBeNull();
    expect(screen.queryByText(SCHEDULE.description)).toBeNull();
    expect(screen.queryByText("Webhook · sentry")).toBeNull();
    expect(screen.queryByRole("button", {name: "Restrict access: GitHub"})).toBeNull();
    lists({schedules: [], triggers: [], access: [SENTRY_ACCESS], repositories: [], pinned: []});
    serveDirectory();
    view.rerender(tree("another person"));
    expect(screen.getByText("another person's conversation")).toBeTruthy();
    expect(await screen.findByRole("button", {name: "Restrict access: sentry"})).toBeTruthy();
    await act(async () => oldMemory.resolve(response({items: [PIN], total: 1, next_cursor: null})));
    expect(screen.queryByText(PIN.content)).toBeNull();
    expect(calls.slice(0, initialReads).map(call => call.path)).toEqual(Array.from({length: initialReads}, () => PINNED_PATH));
    const next = calls.slice(initialReads).map(call => call.path);
    expect(next.filter(path => path === DIRECTORY)).toHaveLength(initialReads);
    expect(next.filter(path => path !== DIRECTORY)).toEqual(Array.from({length: initialReads}, () => PINNED_PATH));
  });

  it("checks each unseeded list on mount and shows the endpoint's refusal again after refresh", async () => {
    lists();
    const denied = () => response({user_message: "Missing scope."}, 403);
    serve("GET", `${BASE}/schedules`, denied);
    serve("GET", `${BASE}/access`, denied);
    const fleet = {...detail, schedules: undefined, access: undefined};
    render(<TooltipProvider><FleetWorkspace account="account" workspace={WORKSPACE} fleet={fleet} models={[MODEL]} viewer="person">
      <FleetListSections />
    </FleetWorkspace></TooltipProvider>);
    expect(screen.queryByText(SCHEDULE.description)).toBeNull();
    expect(screen.queryByRole("button", {name: "Restrict access: GitHub"})).toBeNull();
    expect(await within(section("Can access")).findByText(/doesn’t have access here/)).toBeTruthy();
    expect(await within(section("Wakes on")).findByText(/doesn’t have access here/)).toBeTruthy();
    expect(calls.map(call => call.path).sort()).toEqual([`${BASE}/access`, PINNED_PATH, `${BASE}/schedules`]);
    fireEvent.click(within(section("Can access")).getByText("Access list unavailable").closest("summary")!);
    fireEvent.click(within(section("Can access")).getByRole("button", {name: "Try again"}));
    await waitFor(() => expect(calls).toHaveLength(4));
    expect(calls.at(-1)?.path).toBe(`${BASE}/access`);
    expect(within(section("Can access")).getByText(/doesn’t have access here/)).toBeTruthy();
    expect(screen.queryByRole("button", {name: "Restrict access: GitHub"})).toBeNull();
  });
});

describe("the fleet's own fields", () => {
  it("explains the two network controls without changing their settings", async () => {
    lists();
    page();
    const network = section("Network");
    const allow = within(network).getByRole("switch", {name: "Allow all public internet access"});
    expect(within(network).getByText("Public internet").closest("label")?.htmlFor).toBe(allow.id);
    const trigger = within(network).getByRole("button", {name: "About package downloads"});
    trigger.focus();
    fireEvent.keyDown(trigger, {key: "Escape"});
    expect(trigger.getAttribute("aria-expanded")).toBe("false");
    fireEvent.click(trigger);
    fireEvent.keyDown(trigger, {key: "Tab"});
    const help = within(network).getByText(/Public internet already includes package downloads/);
    expect(trigger.getAttribute("aria-controls")).toBe(help.id);
    expect(trigger.getAttribute("aria-expanded")).toBe("true");
    expect(help.hidden).toBe(false);
    expect(screen.queryByRole("dialog")).toBeNull();
    fireEvent.keyDown(trigger, {key: "Escape"});
    expect(help.hidden).toBe(true);
    expect(document.activeElement).toBe(trigger);
    expect(calls.some(call => call.method === "PATCH")).toBe(false);
  });
  it("a refused network toggle stays off", async () => {
    lists();
    serve("PATCH", BASE, () => response({user_message: "Only a signed-in person can open a fleet's network."}, 403));
    page();
    const allowAll = screen.getByRole("switch", {name: "Allow all public internet access"});
    fireEvent.click(allowAll);
    expect(await screen.findByRole("alert")).toBeTruthy();
    const patches = calls.filter(call => call.method === "PATCH");
    expect(patches).toEqual([expect.objectContaining({path: BASE, body: {http_egress: "public"}, headers: expect.objectContaining({"If-Match": FLEET_DETAIL.etag})})]);
    expect(allowAll.getAttribute("aria-checked")).toBe("false");
    expect(allowAll).toHaveProperty("disabled", false);
    const failure = screen.getByRole("alert");
    expect(failure.textContent).toBe("Network change failed");
    fireEvent.click(failure.closest("summary")!);
    expect(screen.getByText(/doesn’t have access here/)).toBeTruthy();
    expect(screen.getByText("Use the switch to try again.")).toBeTruthy();
  });

  it("closes an open network with one patch", async () => {
    lists();
    serve("PATCH", BASE, () => response({...FLEET_DETAIL, http_egress: "restricted", etag: '"v2"'}));
    page(undefined, {...detail, http_egress: "public"});
    const allowAll = screen.getByRole("switch", {name: "Allow all public internet access"});
    expect(allowAll.getAttribute("aria-checked")).toBe("true");
    fireEvent.click(allowAll);
    await waitFor(() => expect(screen.getByRole("switch", {name: "Allow all public internet access"}).getAttribute("aria-checked")).toBe("false"));
    expect(calls.filter(call => call.method === "PATCH").map(call => call.body)).toEqual([{http_egress: "restricted"}]);
  });

  it("moves a switch once the daemon confirms it, and sends the next change with the version it answered", async () => {
    lists();
    let version = 1;
    serve("PATCH", BASE, init => {
      const change = z.record(z.string(), z.unknown()).parse(typeof init.body === "string" ? JSON.parse(init.body) : {});
      version += 1;
      return response({...FLEET_DETAIL, package_domains: true, ...change, etag: `"v${version}"`});
    });
    page();
    fireEvent.click(screen.getByRole("switch", {name: "Packages"}));
    await waitFor(() => expect(screen.getByRole("switch", {name: "Packages"}).getAttribute("aria-checked")).toBe("true"));
    fireEvent.click(screen.getByRole("switch", {name: "Allow all public internet access"}));
    await waitFor(() => expect(screen.getByRole("switch", {name: "Packages"})).toHaveProperty("disabled", true));
    const patches = calls.filter(call => call.method === "PATCH");
    expect(patches.map(call => [call.body, (call.headers as Record<string, string>)["If-Match"]])).toEqual([
      [{package_domains: true}, FLEET_DETAIL.etag], [{http_egress: "public"}, '"v2"']]);
  });

  it("names a stale version instead of retrying it, and sends one change at a time", async () => {
    lists();
    const held = Promise.withResolvers<Response>();
    serve("PATCH", BASE, () => held.promise);
    page();
    fireEvent.click(screen.getByRole("switch", {name: "Packages"}));
    await waitFor(() => expect(screen.getByRole("switch", {name: "Packages"})).toHaveProperty("disabled", true));
    fireEvent.click(screen.getByRole("combobox", {name: "Fleet model"}));
    fireEvent.click(await screen.findByRole("option", {name: "Other model"}));
    await act(async () => held.resolve(response({user_message: "Fleet changed."}, 412)));
    fireEvent.click((await screen.findByRole("alert")).closest("summary")!);
    expect(screen.getByText("Fleet changed.")).toBeTruthy();
    expect(calls.filter(call => call.method === "PATCH")).toHaveLength(1);
  });

  it("changes the model with one patch and shows the confirmed label, and ignores the model it already has", async () => {
    lists();
    serve("PATCH", BASE, () => response({...FLEET_DETAIL, model_ref: "model:other", etag: '"v2"'}));
    page();
    const picker = screen.getByRole("combobox", {name: "Fleet model"});
    expect(picker.textContent).toContain(MODEL.label);
    fireEvent.click(picker);
    fireEvent.click(await screen.findByRole("option", {name: MODEL.label}));
    expect(calls.some(call => call.method === "PATCH")).toBe(false);
    fireEvent.click(screen.getByRole("combobox", {name: "Fleet model"}));
    fireEvent.click(await screen.findByRole("option", {name: "Other model"}));
    await waitFor(() => expect(screen.getByRole("combobox", {name: "Fleet model"}).textContent).toContain("Other model"));
    expect(calls.filter(call => call.method === "PATCH").map(call => call.body)).toEqual([{model_ref: "model:other"}]);
  });

  it("keeps the model and says why when a change is refused", async () => {
    lists();
    const held = Promise.withResolvers<Response>();
    serve("PATCH", BASE, () => held.promise);
    page();
    fireEvent.click(screen.getByRole("combobox", {name: "Fleet model"}));
    fireEvent.click(await screen.findByRole("option", {name: "Other model"}));
    expect(await screen.findByText("Saving model…")).toBeTruthy();
    await act(async () => held.resolve(response({user_message: "That model is not available to this workspace.", error_code: "UZ-FLEET-005"}, 409)));
    expect(await screen.findByText("That model is not available to this workspace.")).toBeTruthy();
    expect(screen.getByRole("combobox", {name: "Fleet model"}).textContent).toContain(MODEL.label);
    expect(screen.queryByRole("alert", {name: /network/i})).toBeNull();
  });

  it("saves effort on confirmation and refreshes the choices after a refused reset", async () => {
    lists();
    const saved = Promise.withResolvers<Response>();
    serve("PATCH", BASE, () => saved.promise);
    render(<TooltipProvider><FleetWorkspace account="account" workspace={WORKSPACE} fleet={detail}
      models={[EFFORT_MODEL]} viewer="person">
      <FleetModelSelect label="Saved model" />
    </FleetWorkspace></TooltipProvider>);
    const effort = screen.getByRole("combobox", {name: "Reasoning effort"});
    fireEvent.click(effort);
    fireEvent.click(await screen.findByRole("option", {name: "Low"}));
    expect(await screen.findByText("Saving effort…")).toBeTruthy();
    await act(async () => saved.resolve(response({...FLEET_DETAIL, reasoning_effort: "low", etag: '"v2"'})));
    expect(effort.textContent).toBe("Low");
    expect(router.refresh).not.toHaveBeenCalled();

    serve("PATCH", BASE, () => response({detail: "The shared model changed.", error_code: "UZ-REQ-001"}, 400));
    fireEvent.click(effort);
    fireEvent.click(await screen.findByRole("option", {name: "Use model default · Max"}));
    expect(await screen.findByText("The shared model changed.")).toBeTruthy();
    expect(effort.textContent).toBe("Low");
    expect(router.refresh).toHaveBeenCalledOnce();
    expect(calls.filter(call => call.method === "PATCH").map(call => call.body)).toEqual([
      {reasoning_effort: "low"}, {reasoning_effort: "default"},
    ]);
  });

  it("names the stream's owner by the server's viewer until the client knows the person", async () => {
    identity.isLoaded = false;
    lists();
    page();
    expect(await screen.findByText(PIN.content, rowLabel)).toBeTruthy();
  });

  it("renders nothing for a signed-out person", () => {
    identity.userId = null;
    const view = page(<p>fleet</p>);
    expect(view.container.textContent).toBe("");
    expect(calls).toEqual([]);
  });

  it("offers no picker choices or switches outside a fleet", () => {
    render(<><FleetModelSelect label="Saved model" /><FleetNetworkSection /><FleetListSections /></>);
    expect(screen.getByText("Saved model")).toBeTruthy();
    expect(screen.queryByRole("switch")).toBeNull();
    expect(screen.queryByRole("region")).toBeNull();
  });
});
