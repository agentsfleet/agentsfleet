import { BASE, WEBHOOK, GITHUB, SENTRY, PIN, identity, router, calls, detail, serve, lists, page, section, rowLabel } from "@/tests/helpers/fleet-lists-fixture";
import { StrictMode } from "react";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { z } from "zod";
import { TooltipProvider } from "@agentsfleet/design-system";
import { FLEET_DETAIL, FLEET_ID, GRANT_ID, TRIGGER_ID, MODEL, SCHEDULE, WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import { FleetListSections } from "./FleetListSections";
import { FleetListsProvider, useFleetLists, useReloadListsAfter } from "./FleetListsProvider";
import { FleetWorkspace } from "./FleetWorkspace";
import { FleetNetworkSection } from "../network/FleetNetworkSection";
import { FleetModelSelect } from "../models/FleetModelSelect";

describe("the lists' owner", () => {
  it("cancels a revoke and schedule retry when their viewer unmounts", async () => {
    lists();
    const remote = Promise.withResolvers<void>();
    const completed = Promise.withResolvers<(string | null)[]>();
    const signals: (AbortSignal | null | undefined)[] = [];
    serve("POST", `${BASE}/schedules/${SCHEDULE.schedule_id}/sync`, async init => {signals.push(init.signal); await remote.promise; return response(SCHEDULE);});
    serve("DELETE", `${BASE}/integration-grants/${GRANT_ID}`, async init => {signals.push(init.signal); await remote.promise; return response(null, 204);});
    function Actions() {
      const lists = useFleetLists();
      return <button onClick={() => {if (lists) completed.resolve(Promise.all([lists.retrySchedule(SCHEDULE), lists.remove({kind: "grant", grant: GITHUB})]));}}>Update</button>;
    }
    const view = render(<FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={detail}><Actions /></FleetListsProvider>);
    fireEvent.click(screen.getByRole("button", {name: "Update"}));
    expect(signals.map(signal => signal?.aborted)).toEqual([false, false]);
    view.unmount();
    expect(signals.map(signal => signal?.aborted)).toEqual([true, true]);
    remote.resolve();
    expect(await completed.promise).toEqual([expect.any(String), expect.any(String)]);
  });

  it("keeps a confirmed revoke and schedule retry when earlier GETs finish after both writes", async () => {
    const failed = {...SCHEDULE, sync: "failed", last_error: "Scheduler unavailable."};
    lists({schedules: [failed]});
    const writes = Promise.withResolvers<void>();
    const reads = Promise.withResolvers<void>();
    serve("POST", `${BASE}/schedules/${SCHEDULE.schedule_id}/sync`, async () => {await writes.promise; return response(SCHEDULE);});
    serve("DELETE", `${BASE}/integration-grants/${GRANT_ID}`, async () => {await writes.promise; return response(null, 204);});
    serve("GET", `${BASE}/schedules`, async () => {await reads.promise; return response({schedules: [failed]});});
    serve("GET", `${BASE}/integration-grants`, async () => {await reads.promise; return response({items: [GITHUB, SENTRY]});});
    function Content({settled}: {settled: number}) {useReloadListsAfter(settled); return <FleetListSections />;}
    const tree = (settled: number) => <TooltipProvider><FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={detail}>
      <Content settled={settled} />
    </FleetListsProvider></TooltipProvider>;
    const view = render(tree(0));
    fireEvent.click(screen.getByText("Registration failed").closest("summary")!);
    fireEvent.click(screen.getByRole("button", {name: "Retry registration"}));
    fireEvent.click(screen.getByRole("button", {name: "Revoke access: github"}));
    fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Revoke access"}));
    view.rerender(tree(1));
    view.rerender(tree(2));
    expect(calls.filter(call => call.path === `${BASE}/integration-grants`)).toHaveLength(2);
    await act(async () => writes.resolve());
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(screen.queryByText("Registration failed")).toBeNull();
    expect(screen.queryByRole("button", {name: "Revoke access: github"})).toBeNull();
    await act(async () => reads.resolve());
    expect(await screen.findByRole("button", {name: "Revoke access: sentry"})).toBeTruthy();
    expect(screen.queryByRole("button", {name: "Revoke access: github"})).toBeNull();
    expect(screen.queryByText("Registration failed")).toBeNull();
    expect(screen.getByText(SCHEDULE.description)).toBeTruthy();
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
    await waitFor(() => expect(calls).toHaveLength(4));
    expect(await act(async () => remove?.remove({kind: "trigger", trigger: {...WEBHOOK, events: null, repositories: null, channel: null}}))).toBeNull();
    expect(seen.at(-1)).toEqual({kind: "loading"});
    view.unmount();
    await act(async () => late.resolve(response({items: [WEBHOOK]})));
    expect(seen.at(-1)).toEqual({kind: "loading"});
  });

  it("reads the lists again only when another turn settles", async () => {
    lists({schedules: [], triggers: [], grants: []});
    function Turns({settled}: {settled: number}) {useReloadListsAfter(settled); return null;}
    const tree = (settled: number) => <TooltipProvider><FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={detail}>
      <Turns settled={settled} /><FleetListSections />
    </FleetListsProvider></TooltipProvider>;
    const view = render(tree(2));
    expect(screen.getByText("Messages only")).toBeTruthy();
    await screen.findByText(PIN.content, rowLabel);
    view.rerender(tree(2));
    view.rerender(tree(1));
    expect(calls).toHaveLength(1);
    serve("GET", `${BASE}/schedules`, () => response({schedules: [SCHEDULE]}));
    serve("GET", `${BASE}/triggers`, () => response({items: [WEBHOOK]}));
    serve("GET", `${BASE}/integration-grants`, () => response({items: [SENTRY]}));
    view.rerender(tree(3));
    expect(await screen.findByText(SCHEDULE.description)).toBeTruthy();
    expect(await screen.findByText("Webhook · sentry")).toBeTruthy();
    expect(await screen.findByRole("button", {name: "Revoke access: sentry"})).toBeTruthy();
    render(<Turns settled={1} />).rerender(<Turns settled={5} />);
    expect(calls).toHaveLength(5);
  });

  it("discards the previous viewer's fleet detail and late reads on an identity change", async () => {
    lists();
    const oldMemory = Promise.withResolvers<Response>();
    serve("GET", `${BASE}/memories?limit=100`, () => oldMemory.promise);
    const tree = (viewer: string) => <StrictMode><TooltipProvider><FleetWorkspace account="account" workspace={WORKSPACE} fleet={detail} models={[MODEL]} viewer={viewer}>
      <p>{viewer}'s conversation</p><FleetListSections />
    </FleetWorkspace></TooltipProvider></StrictMode>;
    const view = render(tree("person"));
    const initialReads = calls.length;
    expect(screen.getByRole("button", {name: "Revoke access: github"})).toBeTruthy();
    identity.userId = "another person";
    view.rerender(tree("person"));
    view.rerender(tree("person"));
    expect(router.refresh).toHaveBeenCalledTimes(1);
    expect(calls).toHaveLength(initialReads);
    expect(screen.getByLabelText("Loading page")).toBeTruthy();
    expect(screen.queryByText("person's conversation")).toBeNull();
    expect(screen.queryByText(SCHEDULE.description)).toBeNull();
    expect(screen.queryByText("Webhook · sentry")).toBeNull();
    expect(screen.queryByRole("button", {name: "Revoke access: github"})).toBeNull();
    lists({schedules: [], triggers: [], grants: [SENTRY], pinned: []});
    view.rerender(tree("another person"));
    expect(screen.getByText("another person's conversation")).toBeTruthy();
    expect(await screen.findByRole("button", {name: "Revoke access: sentry"})).toBeTruthy();
    await act(async () => oldMemory.resolve(response({items: [PIN], total: 1, next_cursor: null})));
    expect(screen.queryByText(PIN.content)).toBeNull();
    expect(calls.map(call => call.path)).toEqual(Array.from({length: initialReads * 2}, () => `${BASE}/memories?limit=100`));
  });

  it("checks each unseeded list on mount and shows the endpoint's refusal again after refresh", async () => {
    lists();
    const denied = () => response({user_message: "Missing scope."}, 403);
    serve("GET", `${BASE}/schedules`, denied);
    serve("GET", `${BASE}/integration-grants`, denied);
    const fleet = {...detail, schedules: undefined, grants: undefined};
    render(<TooltipProvider><FleetWorkspace account="account" workspace={WORKSPACE} fleet={fleet} models={[MODEL]} viewer="person">
      <FleetListSections />
    </FleetWorkspace></TooltipProvider>);
    expect(screen.queryByText(SCHEDULE.description)).toBeNull();
    expect(screen.queryByRole("button", {name: "Revoke access: github"})).toBeNull();
    expect(await within(section("Can access")).findByText(/doesn’t have access here/)).toBeTruthy();
    expect(await within(section("Wakes on")).findByText(/doesn’t have access here/)).toBeTruthy();
    expect(calls.map(call => call.path).sort()).toEqual([`${BASE}/integration-grants`, `${BASE}/memories?limit=100`, `${BASE}/schedules`]);
    fireEvent.click(within(section("Can access")).getByText("Access list unavailable").closest("summary")!);
    fireEvent.click(within(section("Can access")).getByRole("button", {name: "Try again"}));
    await waitFor(() => expect(calls).toHaveLength(7));
    expect(within(section("Can access")).getByText(/doesn’t have access here/)).toBeTruthy();
    expect(screen.queryByRole("button", {name: "Revoke access: github"})).toBeNull();
  });
});

describe("the fleet's own fields", () => {
  it("explains the two network controls without changing their settings", async () => {
    lists();
    page();
    const network = section("Network");
    const allow = within(network).getByRole("switch", {name: "Allow all public internet access"});
    expect(within(network).getByText("Public internet").closest("label")?.htmlFor).toBe(allow.id);
    fireEvent.click(within(network).getByRole("button", {name: "About package downloads"}));
    const help = await screen.findByRole("dialog", {name: "Package downloads"});
    expect(help.textContent).toContain("Public internet access includes package downloads.");
    fireEvent.click(within(help).getByRole("button", {name: "Done"}));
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
