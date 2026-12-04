import { BASE, WEBHOOK, GITHUB, SENTRY, PENDING, PIN, calls, serve, lists, page, section, rowLabel } from "@/tests/helpers/fleet-lists-fixture";
import { fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { TooltipProvider } from "@agentsfleet/design-system";
import { FLEET_ID, GRANT_ID, TRIGGER_ID, SCHEDULE, WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import { FleetListSections } from "./FleetListSections";
import { FleetListsProvider, useFleetLists } from "./FleetListsProvider";

const APP_EVENT = {id: "0199a801-1000-7000-8000-0000000000c1", kind: "app_event", source: "github", repositories: ["org/app"], events: ["check_suite"], created_at: "2026-11-24T10:00:00Z"};
const APP_EVENT_ANY = {...APP_EVENT, id: "0199a801-1000-7000-8000-0000000000c2", repositories: null, events: null};
const MENTION = {id: "0199a801-1000-7000-8000-0000000000c3", kind: "mention", source: "slack", channel: "C42", created_at: "2026-11-24T10:00:00Z"};
const MENTION_ANY = {...MENTION, id: "0199a801-1000-7000-8000-0000000000c4", channel: null};
const FUTURE = {id: "0199a801-1000-7000-8000-0000000000c5", kind: "email", source: "inbox", created_at: "2026-11-24T10:00:00Z"};
const READ_ONLY = {...GITHUB, kind: undefined, id: "0199a801-1000-7000-8000-0000000000d2", name: "github", scope: {repositories: ["org/docs"], access: "read"}};

describe("the fleet page's lists", () => {
  it("renders the fleet detail's three lists immediately and reads only pinned memory", async () => {
    lists();
    page();
    expect(screen.getByText(SCHEDULE.description)).toBeTruthy();
    expect(screen.getByText("Webhook · sentry")).toBeTruthy();
    expect(screen.getByRole("button", {name: "Revoke access: github"})).toBeTruthy();
    await screen.findByText(PIN.content, rowLabel);
    expect(calls.map(call => `${call.method} ${call.path}`)).toEqual([`GET ${BASE}/memories?limit=100`]);
  });

  it("lists what wakes the fleet, what it can access and what it remembers, each with Remove", async () => {
    lists({triggers: [WEBHOOK, APP_EVENT, APP_EVENT_ANY, MENTION, MENTION_ANY, FUTURE], grants: [GITHUB, READ_ONLY, SENTRY, PENDING],
      schedules: [SCHEDULE, {...SCHEDULE, schedule_id: "0199a801-1000-7000-8000-0000000000e1", description: "Every hour at :07", sync: "failed"}]});
    page();
    const wakes = await screen.findByRole("list", {name: "Wakes on"});
    const labels = (list: HTMLElement) => within(list).getAllByRole("listitem").map(row =>
      row.querySelector("summary")?.textContent);
    expect(labels(wakes)).toEqual([
      SCHEDULE.description, "Every hour at :07Registration failed",
      "Webhook · sentry", "GitHub · org/app", "GitHub · every repository", "Slack · C42", "Slack · any channel", "email · inbox"]);
    expect(within(wakes).getByText(WEBHOOK.url).closest("details")?.open).toBe(false);
    expect(within(wakes).getByText("check_suite").closest("details")?.open).toBe(false);
    const access = await screen.findByRole("list", {name: "Can access"});
    expect(within(access).getAllByRole("listitem")).toHaveLength(3);
    for (const scope of ["org/app, org/web · Read and write", "org/docs · Read only"]) {
      const label = within(access).getByTitle(scope, {exact: true});
      expect(label.closest("details")).toBeNull();
      expect(label.textContent).toBe(scope);
    }
    expect(within(access).getByRole("link", {name: "org/app"}).getAttribute("href")).toBe("https://github.com/org/app");
    expect(within(access).queryByText("grafana")).toBeNull();
    expect(within(await screen.findByRole("list", {name: "Remembers"})).getByText(PIN.content, rowLabel)).toBeTruthy();
    expect(screen.getByRole("button", {name: `Delete schedule: ${SCHEDULE.description}`})).toBeTruthy();
    expect(screen.getByRole("button", {name: "Delete trigger: Webhook · sentry"})).toBeTruthy();
    expect(screen.getByRole("button", {name: "Revoke access: sentry"})).toBeTruthy();
    expect(screen.getByRole("button", {name: "Remove pinned memory: evidence"})).toBeTruthy();
  });

  it("shows a saved non-repository scope string without turning it into a link", () => {
    const repositories = ["org/app", "../untrusted", "org/app"];
    lists({grants: [{...GITHUB, scope: {repositories, access: "read"}}]});
    page();
    const access = within(section("Can access"));
    expect(access.getByTitle("org/app, ../untrusted · Read only").textContent).toBe("org/app, ../untrusted · Read only");
    expect(access.getAllByRole("link")).toHaveLength(1);
  });

  it("revokes an approved web host independently of a credential with the same name", async () => {
    const name = "support.vendor.example";
    const host = {...GITHUB, kind: "host", name};
    lists({grants: [host, {...SENTRY, name}, {...PENDING, kind: "host", name: "denied.vendor.example", status: "revoked"}]});
    serve("DELETE", `${BASE}/integration-grants/${host.id}`, () => new Response(null, {status: 204}));
    page();
    const access = await screen.findByRole("list", {name: "Can access"});
    expect(within(access).getAllByText(name, rowLabel)).toHaveLength(2);
    expect(within(access).getByText("Web host for future runs")).toBeTruthy();
    expect(within(access).queryByText("denied.vendor.example")).toBeNull();
    fireEvent.click(within(access).getByRole("button", {name: `Revoke web access: ${name}`}));
    fireEvent.click(screen.getByRole("button", {name: "Revoke access"}));
    await waitFor(() => expect(within(access).getAllByText(name, rowLabel)).toHaveLength(1));
    expect(within(access).getByRole("button", {name: `Revoke access: ${name}`})).toBeTruthy();
  });

  it("says what each empty list means", async () => {
    lists({schedules: [], triggers: [], grants: [PENDING], pinned: []});
    page();
    expect(await screen.findByText("Messages only")).toBeTruthy();
    expect(await screen.findByText("No approved access")).toBeTruthy();
    expect(await screen.findByText("No pinned memories")).toBeTruthy();
  });

  it("keeps a webhook's URL and event filter together behind its name", () => {
    lists({triggers: [{...WEBHOOK, events: ["issue.opened", "issue.closed"]}]});
    page();
    const name = within(section("Wakes on")).getByText("Webhook · sentry");
    const details = name.closest("details")!;
    expect(details.open).toBe(false);
    fireEvent.click(name.closest("summary")!);
    expect(details.open).toBe(true);
    expect(details.textContent).toContain(`${WEBHOOK.url}\nissue.opened, issue.closed`);
    expect(within(section("Wakes on")).getByRole("button", {name: "Delete trigger: Webhook · sentry"})).toBeTruthy();
  });

  it("shows a list that could not be read with a retry, and reads all four again", async () => {
    lists();
    serve("GET", `${BASE}/triggers`, () => response({user_message: "Triggers are unavailable right now."}, 503));
    function Reload() {const lists = useFleetLists(); return <button onClick={lists?.reload}>Refresh</button>;}
    page(<><FleetListSections /><Reload /></>);
    fireEvent.click(screen.getByRole("button", {name: "Refresh"}));
    const wakes = section("Wakes on");
    const failure = await within(wakes).findByText("Wake-ups unavailable");
    expect(failure.closest("details")?.open).toBe(false);
    fireEvent.click(failure.closest("summary")!);
    expect(within(wakes).getByText("Triggers are unavailable right now.")).toBeTruthy();
    expect(within(section("Can access")).getByRole("list")).toBeTruthy();
    serve("GET", `${BASE}/triggers`, () => response({items: [WEBHOOK]}));
    serve("GET", `${BASE}/schedules`, () => response({user_message: "Schedules are unavailable right now."}, 503));
    fireEvent.click(within(wakes).getByRole("button", {name: "Try again"}));
    expect(await within(wakes).findByText("Schedules are unavailable right now.")).toBeTruthy();
    expect(calls.filter(call => call.path === `${BASE}/integration-grants`)).toHaveLength(2);
  });

  it("keeps schedule recovery reachable when the other wake-ups cannot be read", async () => {
    const failed = {...SCHEDULE, sync: "failed", last_error: "The scheduler is unavailable."};
    lists({schedules: [failed]});
    serve("GET", `${BASE}/triggers`, () => response({user_message: "Triggers are unavailable."}, 503));
    serve("POST", `${BASE}/schedules/${failed.schedule_id}/sync`, () => response(SCHEDULE));
    render(<TooltipProvider><FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={{schedules: [failed]}}>
      <FleetListSections />
    </FleetListsProvider></TooltipProvider>);
    const wakes = section("Wakes on");
    await within(wakes).findByText("Wake-ups unavailable");
    const notice = within(wakes).getByText("Schedule needs attention");
    expect(notice.closest("details")?.open).toBe(false);
    fireEvent.click(notice.closest("summary")!);
    expect(within(wakes).getByText("The scheduler is unavailable.")).toBeTruthy();
    fireEvent.click(within(wakes).getByRole("button", {name: "Retry registration"}));
    await waitFor(() => expect(within(wakes).queryByText("Schedule needs attention")).toBeNull());
    expect(within(wakes).getByText("Wake-ups unavailable")).toBeTruthy();
  });

  it("removing a pinned memory deletes it", async () => {
    lists();
    serve("DELETE", `${BASE}/memories/evidence`, () => response(null, 204));
    page();
    fireEvent.click(await screen.findByRole("button", {name: "Remove pinned memory: evidence"}));
    const dialog = await screen.findByRole("alertdialog");
    expect(calls.some(call => call.method === "DELETE")).toBe(false);
    fireEvent.click(within(dialog).getByRole("button", {name: "Remove"}));
    await waitFor(() => expect(screen.queryByText("Always link the evidence.")).toBeNull());
    expect(calls.filter(call => call.method === "DELETE").map(call => call.path)).toEqual([`${BASE}/memories/evidence`]);
    expect(screen.queryByRole("alertdialog")).toBeNull();
    expect(await screen.findByText("No pinned memories")).toBeTruthy();
  });

  it("removes a trigger and an approved grant with one delete each", async () => {
    lists();
    serve("DELETE", `${BASE}/triggers/${TRIGGER_ID}`, () => response(null, 204));
    serve("DELETE", `${BASE}/integration-grants/${GRANT_ID}`, () => response(null, 204));
    page();
    fireEvent.click(await screen.findByRole("button", {name: "Delete trigger: Webhook · sentry"}));
    fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Delete trigger"}));
    await waitFor(() => expect(screen.queryByText("Webhook · sentry")).toBeNull());
    fireEvent.click(screen.getByRole("button", {name: "Revoke access: github"}));
    fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Revoke access"}));
    await waitFor(() => expect(screen.queryByRole("button", {name: "Revoke access: github"})).toBeNull());
    expect(calls.filter(call => call.method === "DELETE").map(call => call.path)).toEqual([`${BASE}/triggers/${TRIGGER_ID}`, `${BASE}/integration-grants/${GRANT_ID}`]);
  });

  it.each([
    [response({...SCHEDULE, status: "deleting", sync: "syncing"}), "Removal requested"],
    [response(null, 204), null],
  ] as const)("keeps a schedule the scheduler has yet to drop, and drops one it confirmed", async (answer, left) => {
    lists();
    serve("DELETE", `${BASE}/schedules/${SCHEDULE.schedule_id}`, () => answer.clone());
    page();
    fireEvent.click(await screen.findByRole("button", {name: `Delete schedule: ${SCHEDULE.description}`}));
    fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Delete schedule"}));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    const wakes = screen.getByRole("list", {name: "Wakes on"});
    if (left) expect(within(wakes).getByText(left)).toBeTruthy();
    else expect(within(wakes).queryByText(SCHEDULE.description)).toBeNull();
  });

  it("retries a schedule the scheduler never registered, and says why a retry was refused", async () => {
    const failed = {...SCHEDULE, schedule_id: "0199a801-1000-7000-8000-0000000000e2", description: "Every hour at :07", sync: "failed", last_error: "The scheduler refused the expression."};
    lists({schedules: [SCHEDULE, failed]});
    serve("POST", `${BASE}/schedules/${failed.schedule_id}/sync`, () => response({user_message: "The scheduler is unavailable."}, 503));
    page();
    const wakes = await screen.findByRole("list", {name: "Wakes on"});
    const failure = within(wakes).getByText("Registration failed").closest("summary")!;
    expect(failure.textContent).toContain("Every hour at :07");
    fireEvent.click(failure);
    const recovery = within(failure.closest("details")!).getByLabelText("Schedule recovery");
    expect(within(recovery).getByText("The scheduler refused the expression.")).toBeTruthy();
    fireEvent.click(within(recovery).getByRole("button", {name: "Retry registration"}));
    const notice = await within(section("Wakes on")).findByRole("alert");
    expect(notice.textContent).toBe("Schedule retry failed");
    fireEvent.click(notice.closest("summary")!);
    expect(within(section("Wakes on")).getByText("The scheduler is unavailable.")).toBeTruthy();
    serve("POST", `${BASE}/schedules/${failed.schedule_id}/sync`, () => response({...failed, sync: "synced", last_error: null}));
    fireEvent.click(within(recovery).getByRole("button", {name: "Retry registration"}));
    await waitFor(() => expect(within(wakes).queryByText("Registration failed")).toBeNull());
    expect(screen.queryByRole("button", {name: "Retry registration"})).toBeNull();
    expect(within(section("Wakes on")).queryByText("The scheduler is unavailable.")).toBeNull();
    expect(calls.filter(call => call.method === "POST").map(call => call.body)).toEqual([undefined, undefined]);
  });

  it("names one failed schedule's retry without repeating its name", async () => {
    lists({schedules: [{...SCHEDULE, sync: "syncing", last_error: null}]});
    page();
    const trigger = screen.getByText("Registration pending").closest("summary")!;
    fireEvent.click(trigger);
    const recovery = await screen.findByLabelText("Schedule recovery");
    expect(within(recovery).queryByText(SCHEDULE.description)).toBeNull();
    expect(within(recovery).getByRole("button", {name: "Retry registration"})).toBeTruthy();
  });

  it("keeps a row and its dialog when the removal is refused, and cancels without a write", async () => {
    lists();
    serve("DELETE", `${BASE}/integration-grants/${GRANT_ID}`, () => response({user_message: "Only a signed-in person can remove access."}, 403));
    page();
    fireEvent.click(await screen.findByRole("button", {name: "Revoke access: github"}));
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.click(within(dialog).getByRole("button", {name: "Revoke access"}));
    expect(await within(dialog).findByText(/doesn’t have access here/)).toBeTruthy();
    expect(screen.getByRole("button", {name: "Revoke access: github", hidden: true})).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", {name: "Cancel"}));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    fireEvent.click(screen.getByRole("button", {name: "Revoke access: github"}));
    expect(within(await screen.findByRole("alertdialog")).queryByText(/doesn’t have access here/)).toBeNull();
  });
});
