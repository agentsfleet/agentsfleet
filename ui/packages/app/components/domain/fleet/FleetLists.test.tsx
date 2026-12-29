import {
  BASE,
  GITHUB_ACCESS,
  NOTION_MCP,
  PIN,
  REPO,
  RESTRICTED_GRAFANA,
  SENTRY_ACCESS,
  WEBHOOK,
  calls,
  lists,
  page,
  rowLabel,
  section,
  serve,
} from "@/tests/helpers/fleet-lists-fixture";
import { act, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { FLEET_ID, REPOSITORY_ID, RESTRICTION_ID, SCHEDULE, TRIGGER_ID, WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import { FleetDurableTaskProvider } from "../tasks/FleetTaskProvider";
import { FleetListSections } from "./FleetListSections";
import { FleetListsProvider, useFleetLists } from "./FleetListsProvider";

const readRequest = vi.hoisted(() => vi.fn());
vi.mock("@/lib/actions/fleet-approvals", () => ({readApprovalAction: readRequest}));

const APP_EVENT = {id: "0199a801-1000-7000-8000-0000000000c1", kind: "app_event", source: "github", repositories: ["org/app"], events: ["check_suite"], created_at: "2026-11-24T10:00:00Z"};
const APP_EVENT_ANY = {...APP_EVENT, id: "0199a801-1000-7000-8000-0000000000c2", repositories: null, events: null};
const LINEAR_EVENT = {...APP_EVENT, id: "0199a801-1000-7000-8000-0000000000c6", source: "linear", repositories: null, events: ["Issue", "Comment"]};
const JIRA_EVENT = {...APP_EVENT, id: "0199a801-1000-7000-8000-0000000000c7", source: "jira", repositories: null, events: null};
const ZOHO_EVENT = {...APP_EVENT, id: "0199a801-1000-7000-8000-0000000000c8", source: "zoho", repositories: null, events: ["Ticket_Add"]};
const MENTION = {id: "0199a801-1000-7000-8000-0000000000c3", kind: "mention", source: "slack", channel: "C42", created_at: "2026-11-24T10:00:00Z"};
const MENTION_ANY = {...MENTION, id: "0199a801-1000-7000-8000-0000000000c4", channel: null};
const FUTURE = {id: "0199a801-1000-7000-8000-0000000000c5", kind: "email", source: "inbox", created_at: "2026-11-24T10:00:00Z"};
const GITLAB_REPO = {id: "0199a801-1000-7000-8000-0000000000d2", provider: "gitlab", repository: "group/sub/project", base_branch: null, created_at: "2026-11-24T10:00:00Z"};

describe("the fleet page's lists", () => {
  it("shows one editable wakeup alongside triggers in the dashboard Summary", async () => {
    lists();
    page(<FleetListSections workspace={WORKSPACE} />);
    const wakes = within(section("Wakes on"));
    expect(await wakes.findByRole("button", {name: "Edit wake-up"})).toBeTruthy();
    expect(wakes.getByText("Webhook · sentry")).toBeTruthy();
    expect(wakes.queryByRole("button", {name: `Delete schedule: ${SCHEDULE.description}`})).toBeNull();
    await screen.findByText(PIN.content, rowLabel);
  });

  it("shows enabled MCP servers with Restrict and Manage in Apps & tools link", async () => {
    lists({access: [NOTION_MCP], repositories: []});
    page(<FleetListSections workspace={WORKSPACE} />);
    const access = within(section("Can access"));
    expect(access.getByText("Notion")).toBeTruthy();
    expect(access.getByText("MCP")).toBeTruthy();
    expect(access.getByRole("button", {name: "Restrict access: Notion"})).toBeTruthy();
    expect(access.queryByRole("button", {name: /^View all/})).toBeNull();
    expect(access.getByRole("link", {name: "Manage in Apps & tools"}).getAttribute("href")).toBe(`/settings/apps?workspace_id=${WORKSPACE}`);
    await screen.findByText(PIN.content, rowLabel);
  });

  it("folds four checkouts, keeps write access in the row and includes other providers in the picker", async () => {
    lists({repositories: [REPO, GITLAB_REPO, ...["jobs", "events"].map((name, index) => ({
      ...REPO, repository: "org/" + name, id: "0199a801-1000-7000-8000-0000000000e" + index}))]});
    serve("GET", `${BASE}/durable_tasks`, () => response({items: [], next_cursor: null}));
    serve("GET", `/live/v1/tenants/me/apps/github/repositories?workspace_id=${WORKSPACE}`, () =>
      response({connected: true, items: [{full_name:"org/project", default_branch:"main", private:false}], next_cursor:null}));
    page(<FleetDurableTaskProvider workspaceId={WORKSPACE} fleetId={FLEET_ID} subject="person" revision={0}
      sources={{repositories:["org/app"], access:"write"}}><FleetListSections /></FleetDurableTaskProvider>);
    const sources = within(section("Sources"));
    expect(sources.getAllByRole("listitem")).toHaveLength(3);
    fireEvent.click(sources.getByRole("button", {name: "View all 4 repositories"}));
    expect(sources.getAllByRole("listitem")).toHaveLength(4);
    fireEvent.click(sources.getByText("org/app"));
    expect(await sources.findByText("Write access")).toBeTruthy();
    fireEvent.click(sources.getByRole("button", {name: "Manage repositories and branches"}));
    fireEvent.click(await screen.findByLabelText("org/project"));
    expect(screen.getByRole("alert").textContent).toContain("folder");
  });

  it("renders the seeded lists immediately and reads only pinned memory", async () => {
    lists();
    page();
    expect(screen.getByText(SCHEDULE.description)).toBeTruthy();
    expect(screen.getByText("Webhook · sentry")).toBeTruthy();
    expect(screen.getByRole("button", {name: "Restrict access: GitHub"})).toBeTruthy();
    expect(screen.getByRole("button", {name: "Allow access: grafana"})).toBeTruthy();
    fireEvent.click(within(section("Sources")).getByText("org/app"));
    expect(screen.getByRole("link", {name: /org\/app/}).getAttribute("href")).toBe("https://github.com/org/app");
    await screen.findByText(PIN.content, rowLabel);
    expect(calls.map(call => `${call.method} ${call.path}`)).toEqual([`GET ${BASE}/memories?category=core`]);
  });

  it("lists wakes, effective workspace access, repositories and memories with actions", async () => {
    lists({
      triggers: [WEBHOOK, APP_EVENT, APP_EVENT_ANY, LINEAR_EVENT, JIRA_EVENT, ZOHO_EVENT, MENTION, MENTION_ANY, FUTURE],
      access: [GITHUB_ACCESS, SENTRY_ACCESS, {...RESTRICTED_GRAFANA, pending_gate_id: "0199a801-1000-7000-8000-0000000000e8"}, NOTION_MCP,
        {...GITHUB_ACCESS, name: "zoho", label: "Support desk"}, {...NOTION_MCP, name: "linear", label: "Linear server"}],
      repositories: [REPO, GITLAB_REPO],
      schedules: [SCHEDULE, {...SCHEDULE, schedule_id: "0199a801-1000-7000-8000-0000000000e1", description: "Every hour at :07", status: "paused"}],
    });
    page();
    const wakes = await screen.findByRole("list", {name: "Wakes on"});
    const labels = (list: HTMLElement) => within(list).getAllByRole("listitem").map(row =>
      row.querySelector("summary")?.textContent);
    expect(labels(wakes)).toHaveLength(3);
    fireEvent.click(screen.getByRole("button", {name: "View all 11 wake-ups"}));
    expect(labels(wakes)).toEqual([
      SCHEDULE.description, "Every hour at :07Paused",
      "Webhook · sentry", "GitHub · org/app", "GitHub · every repository",
      "linear · Issue, Comment", "jira · every event", "Support desk · Ticket_Add",
      "Slack · C42", "Slack · any channel", "email · inbox"]);
    expect(screen.getByRole("button", {name: "Delete trigger: Support desk · Ticket_Add"})).toBeTruthy();
    expect(within(wakes).getByText(WEBHOOK.url).closest("details")?.open).toBe(false);
    expect(within(wakes).getByText("check_suite").closest("details")?.open).toBe(false);
    const access = await screen.findByRole("list", {name: "Can access"});
    const toggle = within(section("Can access")).getByRole("button", {name: "View all 6 access entries"});
    expect(within(access).queryByText("Linear server")).toBeNull();
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(within(access).getAllByRole("listitem")).toHaveLength(6);
    expect(within(access).getByRole("button", {name: "Restrict access: Linear server"})).toBeTruthy();
    expect(within(access).getByText("Notion")).toBeTruthy();
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(within(access).getAllByRole("listitem")).toHaveLength(3);
    expect(within(access).getByText("GitHub")).toBeTruthy();
    expect(within(access).getByText("Sends to sentry.io")).toBeTruthy();
    expect(within(access).getByText("Restore requested")).toBeTruthy();
    const repos = await screen.findByRole("list", {name: "Repositories"});
    fireEvent.click(within(repos).getByText("org/app"));
    fireEvent.click(within(repos).getByText("group/sub/project"));
    expect(within(repos).getByRole("link", {name: /org\/app/}).getAttribute("href")).toBe("https://github.com/org/app");
    expect(within(repos).getByRole("link", {name: /group\/sub\/project/}).getAttribute("href")).toBe("https://gitlab.com/group/sub/project");
    expect(within(await screen.findByRole("list", {name: "Remembers"})).getByText(PIN.content, rowLabel)).toBeTruthy();
    expect(screen.getByRole("button", {name: `Delete schedule: ${SCHEDULE.description}`})).toBeTruthy();
    expect(screen.getByRole("button", {name: "Delete trigger: Webhook · sentry"})).toBeTruthy();
    expect(screen.getByRole("button", {name: "Restrict access: sentry"})).toBeTruthy();
    expect(within(section("Sources")).getByRole("button", {name: "Manage repositories and branches"})).toBeTruthy();
    expect(within(section("Sources")).queryByRole("button", {name: "Configure branches"})).toBeNull();
    expect(screen.getByRole("button", {name: "Remove pinned memory: evidence"})).toBeTruthy();
  });

  it("shows a saved non-repository path without turning it into a link", () => {
    lists({repositories: [{...REPO, repository: "../untrusted"}]});
    page();
    const repos = within(section("Sources"));
    expect(repos.getByText("../untrusted")).toBeTruthy();
    expect(repos.queryAllByRole("link")).toHaveLength(0);
  });

  it("says what each empty list means including Sources", async () => {
    lists({schedules: [], triggers: [], access: [], repositories: [], pinned: []});
    serve("GET", "/live/v1/tenants/me/apps/github/repositories?workspace_id=" + WORKSPACE, () =>
      response({connected: false, items: [], next_cursor: null}));
    page();
    expect(await screen.findByText("Messages only")).toBeTruthy();
    expect(await screen.findByText("No workspace access configured")).toBeTruthy();
    const repos = within(section("Sources"));
    expect(repos.getByText("No sources configured.")).toBeTruthy();
    const setup = await repos.findByRole("link", {name: "Connect a repository provider"});
    expect(setup.getAttribute("href")).toBe("/settings/apps?workspace_id=" + WORKSPACE);
    expect(repos.queryByRole("button", {name: "Add repositories"})).toBeNull();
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
  });

  it("shows a list that could not be read with a retry, and reads all lists again", async () => {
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
    expect(calls.filter(call => call.path === `${BASE}/access`)).toHaveLength(2);
    expect(calls.filter(call => call.path === `${BASE}/repositories`)).toHaveLength(2);
  });

  it("keeps a pinned memory after a refused removal and deletes it on retry", async () => {
    lists();
    let retry = false;
    const deletion = `${BASE}/memories/evidence`;
    serve("DELETE", deletion, () => retry ? response(null, 204) : response({user_message: "Memory is unavailable right now."}, 503));
    page();
    const remove = await screen.findByRole("button", {name: "Remove pinned memory: evidence"});
    fireEvent.click(remove);
    const dialog = within(await screen.findByRole("alertdialog"));
    expect(calls.some(call => call.method === "DELETE")).toBe(false);
    fireEvent.click(dialog.getByRole("button", {name: "Remove"}));
    expect(await dialog.findByText("Memory is unavailable right now.")).toBeTruthy();
    fireEvent.click(dialog.getByRole("button", {name: "Cancel"}));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    expect(screen.getByText(PIN.content, rowLabel)).toBeTruthy();
    retry = true;
    fireEvent.click(remove);
    fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Remove"}));
    expect(await screen.findByText("No pinned memories")).toBeTruthy();
    expect(calls.filter(call => call.method === "DELETE").map(call => call.path)).toEqual([deletion, deletion]);
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it("restricts an allowed resource, restores a restricted resource, and removes triggers", async () => {
    const newRestrictionId = "0199a801-1000-7000-8000-0000000000f1";
    lists();
    serve("DELETE", `${BASE}/triggers/${TRIGGER_ID}`, () => response(null, 204));
    serve("POST", `${BASE}/access-restrictions`, () => response({id: newRestrictionId, namespace: "vault", name: "github", created_at: "2026-11-24T10:00:00Z"}, 201));
    serve("DELETE", `${BASE}/access-restrictions/${RESTRICTION_ID}`, () => response(null, 204));
    page();
    fireEvent.click(await screen.findByRole("button", {name: "Delete trigger: Webhook · sentry"}));
    fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Delete trigger"}));
    await waitFor(() => expect(screen.queryByText("Webhook · sentry")).toBeNull());

    fireEvent.click(screen.getByRole("button", {name: "Restrict access: GitHub"}));
    await waitFor(() => expect(screen.getByRole("button", {name: "Allow access: GitHub"})).toBeTruthy());
    expect(within(section("Sources")).getByText(/GitHub is restricted for this fleet/)).toBeTruthy();

    fireEvent.click(screen.getByRole("button", {name: "Allow access: grafana"}));
    await waitFor(() => expect(screen.getByRole("button", {name: "Restrict access: grafana"})).toBeTruthy());

    expect(calls.filter(call => call.method !== "GET").map(call => [call.method, call.path])).toEqual([
      ["DELETE", `${BASE}/triggers/${TRIGGER_ID}`],
      ["POST", `${BASE}/access-restrictions`],
      ["DELETE", `${BASE}/access-restrictions/${RESTRICTION_ID}`],
    ]);
  });

  it.each([
    [response({...SCHEDULE, status: "deleting"}), "Removal requested"],
    [response(null, 204), null],
  ] as const)("drops a deleted schedule on 204 and reflects a returned row if any", async (answer, left) => {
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

  it("keeps an access write inline, blocks duplicate clicks and leaves refused access available to retry", async () => {
    lists();
    const result = Promise.withResolvers<Response>();
    serve("POST", `${BASE}/access-restrictions`, () => result.promise);
    page();
    const restrict = await screen.findByRole("button", {name: "Restrict access: GitHub"});
    fireEvent.click(restrict);
    expect(restrict.getAttribute("aria-busy")).toBe("true");
    expect(screen.queryByRole("alertdialog")).toBeNull();
    fireEvent.click(restrict);
    fireEvent.click(screen.getByRole("button", {name: "Allow access: grafana"}));
    result.resolve(response({user_message: "Only a signed-in person can restrict access."}, 403));
    expect((await within(section("Can access")).findByRole("alert")).textContent).toMatch(/doesn’t have access here/);
    expect(restrict.getAttribute("aria-busy")).toBeNull();
    expect(calls.filter(call => call.method === "POST")).toHaveLength(1);
    expect(calls.some(call => call.method === "DELETE")).toBe(false);
  });

  it("refuses restoring access when the restricted entry carries no restriction id", async () => {
    lists({access: [{...RESTRICTED_GRAFANA, restriction_id: null}]});
    page();
    fireEvent.click(await screen.findByRole("button", {name: "Allow access: grafana"}));
    expect((await within(section("Can access")).findByRole("alert")).textContent).toMatch("This resource is not restricted.");
  });

  it("shows Review when a pending request arrives before Allow completes its access check", async () => {
    lists();
    page();
    const pending = {...RESTRICTED_GRAFANA, pending_gate_id: "0199a801-1000-7000-8000-0000000000e8"};
    serve("GET", `${BASE}/access`, () => response({items: [pending]}));
    fireEvent.click(await screen.findByRole("button", {name: "Allow access: grafana"}));
    expect((await within(section("Can access")).findByRole("alert")).textContent).toMatch(/review the updated list/i);
    expect(await screen.findByRole("button", {name: "Review access: grafana"})).toBeTruthy();
    expect(calls.some(call => call.method === "DELETE")).toBe(false);
  });

  it("restores sibling MCP rows sharing the same backing secret restriction id", async () => {
    const sharedMcp = {
      ...NOTION_MCP,
      name: "kb-shared",
      label: "KB Shared",
      status: "restricted" as const,
      restriction_id: RESTRICTION_ID,
      restricted_at: "2026-11-24T10:00:00Z",
    };
    lists({access: [RESTRICTED_GRAFANA, sharedMcp]});
    let restored = false;
    serve("GET", `${BASE}/access`, () => response({items: restored ? [
      {...SENTRY_ACCESS, name: "grafana", label: "grafana"}, {...NOTION_MCP, name: "kb-shared", label: "KB Shared"},
    ] : [RESTRICTED_GRAFANA, sharedMcp]}));
    serve("DELETE", `${BASE}/access-restrictions/${RESTRICTION_ID}`, () => {restored = true; return response(null, 204);});
    page();
    expect(within(section("Can access")).getByText("Restricted · Allow also affects KB Shared")).toBeTruthy();
    fireEvent.click(await screen.findByRole("button", {name: "Allow access: grafana"}));
    await waitFor(() => {
      expect(calls.filter(call => call.path === `${BASE}/access`)).toHaveLength(2);
      expect(screen.getByRole("button", {name: "Restrict access: grafana"})).toBeTruthy();
      expect(screen.getByRole("button", {name: "Restrict access: KB Shared"})).toBeTruthy();
    });
  });
});

const PENDING_GATE = "0199a801-1000-7000-8000-0000000000e8";
const WITH_REQUEST = {...RESTRICTED_GRAFANA, pending_gate_id: PENDING_GATE};
it.each(["details", "div"] as const)("opens the existing %s approval when Review points to it", async Tag => {
  lists({access: [WITH_REQUEST, {...GITHUB_ACCESS, host: "api.github.com"}]});
  page(<><FleetListSections /><div id="fleet-approvals"><Tag data-approval-gate={PENDING_GATE} tabIndex={-1}>Existing request</Tag></div></>);
  const card = screen.getByText("Existing request");
  const scroll = vi.fn();
  card.scrollIntoView = scroll;
  expect(screen.getByText("Primary destination api.github.com")).toBeTruthy();
  fireEvent.click(await screen.findByRole("button", {name: "Review access: grafana"}));
  if (Tag === "details") expect(card.hasAttribute("open")).toBe(true);
  expect(document.activeElement).toBe(card);
  expect(scroll).toHaveBeenCalledOnce();
  expect(screen.queryByRole("dialog")).toBeNull();
});

it("reads a different pending request and refreshes only access when it becomes unavailable", async () => {
  lists({access: [WITH_REQUEST]});
  readRequest.mockResolvedValueOnce({ok: false, error: "Unavailable"});
  page(<><FleetListSections /><div id="fleet-approvals"><div data-approval-gate="another" /></div></>);
  fireEvent.click(await screen.findByRole("button", {name: "Review access: grafana"}));
  expect(readRequest).toHaveBeenLastCalledWith(WORKSPACE, expect.any(String));
  expect(await screen.findByRole("dialog", {name: "Review access request"})).toBeTruthy();
  fireEvent.click(await screen.findByRole("button", {name: "Refresh access"}));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(calls.filter(call => call.path === `${BASE}/access`)).toHaveLength(1);
  expect(calls.some(call => call.method === "DELETE")).toBe(false);
});

it("refuses a stale restore after the access state changes and skips reloads after unmount", async () => {
  let commands: ReturnType<typeof useFleetLists> = null;
  function Capture() {commands = useFleetLists(); return null;}
  lists({access: [RESTRICTED_GRAFANA]});
  const view = page(<><FleetListSections /><Capture /></>);
  serve("GET", `${BASE}/access`, () => response({items: [WITH_REQUEST]}));
  await act(async () => commands?.reloadAccess());
  await screen.findByRole("button", {name: "Review access: grafana"});
  const tryStaleRestore = () => commands?.toggleAccess({kind: "allow", entry: RESTRICTED_GRAFANA});
  expect(await tryStaleRestore()).toBe("Access changed. Review the current access or request.");
  expect(calls.some(call => call.method === "DELETE")).toBe(false);
  const before = calls.length;
  view.unmount();
  const skipLateReload = () => commands?.reloadAccess();
  skipLateReload();
  expect(calls).toHaveLength(before);
});

it("keeps a single MCP restriction in place when its final access read fails", async () => {
  lists({access: [{...NOTION_MCP, restriction_id: RESTRICTION_ID, status: "restricted", restricted_at: "2026-11-24T10:00:00Z"}]});
  serve("GET", `${BASE}/access`, () => response({user_message: "Temporarily unavailable"}, 503));
  page();
  fireEvent.click(await screen.findByRole("button", {name: "Allow access: Notion"}));
  expect((await within(section("Can access")).findByRole("alert")).textContent).toMatch(/unavailable|try again/i);
  expect(calls.some(call => call.method === "DELETE")).toBe(false);
});

it("manages repositories and branches in place and surfaces GitHub restriction or disconnect notices", async () => {
  const ADDED_ID = "0199a801-1000-7000-8000-0000000000f9";
  lists({
    access: [{...GITHUB_ACCESS, status: "restricted", restriction_id: RESTRICTION_ID, restricted_at: "2026-11-24T10:00:00Z"}],
    repositories: [REPO],
  });
  serve("GET", `/live/v1/tenants/me/apps/github/repositories?workspace_id=${WORKSPACE}`, () =>
    response({
      connected: true,
      items: [
        {full_name: "org/app", default_branch: "main", private: false},
        {full_name: "org/web", default_branch: "main", private: true},
      ],
      next_cursor: null,
    }),
  );
  serve("POST", `${BASE}/repositories`, () =>
    response({id: ADDED_ID, provider: "github", repository: "org/web", base_branch: null, created_at: "2026-11-24T10:00:00Z"}, 201),
  );
  serve("DELETE", `${BASE}/repositories/${REPOSITORY_ID}`, () => response(null, 204));
  serve("GET", `/live/v1/tenants/me/apps/github/repositories/org/web/branches?workspace_id=${WORKSPACE}`, () =>
    response({default_branch: "main", items: [{name: "main"}, {name: "develop"}], next_cursor: null}),
  );
  serve("PATCH", `${BASE}/repositories/${ADDED_ID}`, () =>
    response({id: ADDED_ID, provider: "github", repository: "org/web", base_branch: "develop", created_at: "2026-11-24T10:00:00Z"}),
  );

  let commands: ReturnType<typeof useFleetLists> = null;
  function Capture() {commands = useFleetLists(); return null;}
  const getCommands = () => commands;
  const view = page(<><FleetListSections /><Capture /></>);
  expect(within(section("Sources")).getByText("GitHub is restricted for this fleet.")).toBeTruthy();

  // Open Manage dialog: add org/web and uncheck org/app -> confirm removal.
  fireEvent.click(within(section("Sources")).getByRole("button", {name: "Manage repositories and branches"}));
  fireEvent.click(await screen.findByLabelText("org/web"));
  fireEvent.click(screen.getByLabelText("org/app"));
  fireEvent.click(screen.getByRole("button", {name: "Done"}));
  fireEvent.click(screen.getByRole("button", {name: "Confirm removal"}));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  fireEvent.click(within(section("Sources")).getByText("org/web"));
  expect(within(section("Sources")).getByRole("link", {name: /org\/web/})).toBeTruthy();

  const saved = {...REPO, id: ADDED_ID, repository: "org/web", base_branch: null as string | null};
  serve("GET", BASE + "/repositories", () => response({items: [saved]}));
  // Trigger a dialog-level commit refusal for Manage repositories.
  serve("POST", `${BASE}/repositories`, () => response({user_message: "Repo refused"}, 422));
  fireEvent.click(within(section("Sources")).getByRole("button", {name: "Manage repositories and branches"}));
  fireEvent.click(await screen.findByLabelText("org/app"));
  fireEvent.click(screen.getByRole("button", {name: "Done"}));
  expect(await screen.findByText("Repo refused")).toBeTruthy();
  fireEvent.keyDown(document.activeElement!, {key: "Escape"});
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());

  // Configure branches for org/web -> refusal first, then succeed setting develop.
  serve("PATCH", `${BASE}/repositories/${ADDED_ID}`, () => response({user_message: "Invalid branch"}, 422));
  fireEvent.click(within(section("Sources")).getByRole("button", {name: "Manage repositories and branches"}));
  fireEvent.click(await screen.findByRole("button", {name: "Configure branches"}));
  await waitFor(() => expect(screen.getByRole("combobox", {name: "Base branch for org/web"})).toBeTruthy());
  fireEvent.click(screen.getByRole("combobox", {name: "Base branch for org/web"}));
  fireEvent.click(await screen.findByRole("option", {name: "develop"}));
  fireEvent.click(screen.getByRole("button", {name: "Done"}));
  await waitFor(() => expect(screen.queryByRole("combobox")).toBeNull());
  fireEvent.click(screen.getByRole("button", {name: "Done"}));
  expect(await screen.findByText("Invalid branch")).toBeTruthy();

  serve("PATCH", `${BASE}/repositories/${ADDED_ID}`, () =>
    response({id: ADDED_ID, provider: "github", repository: "org/web", base_branch: "develop", created_at: "2026-11-24T10:00:00Z"}),
  );
  fireEvent.click(screen.getByRole("button", {name: "Done"}));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(within(section("Sources")).getByText("develop")).toBeTruthy();

  saved.base_branch = "develop";
  expect(await getCommands()?.syncRepositories([
    {provider: "github", repository: "org/web", base_branch: "develop"},
  ])).toBeNull();
  serve("PATCH", `${BASE}/repositories/${ADDED_ID}`, () => response({user_message: "Invalid branch"}, 422));
  expect(await getCommands()?.syncRepositories([
    {provider: "github", repository: "org/web", base_branch: null},
  ])).toBe("Invalid branch");

  serve("POST", `${BASE}/repositories`, () => response({user_message: "Not authorized"}, 422));
  expect(await getCommands()?.syncRepositories([
    {provider: "github", repository: "org/web", base_branch: "develop"},
    {provider: "github", repository: "org/private", base_branch: "release"},
  ])).toBe("Not authorized");

  view.unmount();

  // Missing GitHub access while repos exist shows connect link.
  const GITLAB_REPO = {id: "01950000-0000-7000-8000-000000000099", provider: "gitlab", repository: "group/gl", base_branch: null, created_at: "2026-11-23T10:00:00Z"};
  lists({access: [SENTRY_ACCESS], repositories: [REPO, GITLAB_REPO]});
  const missingView = page(<FleetListSections />);
  expect(within(section("Sources")).getByRole("link", {name: "Connect a repository provider"}).getAttribute("href")).toBe(`/settings/apps?workspace_id=${WORKSPACE}`);
  fireEvent.click(within(section("Sources")).getByRole("button", {name: "Manage repositories and branches"}));
  expect(await screen.findByRole("dialog")).toBeTruthy();
  missingView.unmount();

  // Loading & failed repository states (unseeded FleetListsProvider) + unready commands.
  const heldRepos = Promise.withResolvers<Response>();
  lists({access: [GITHUB_ACCESS], repositories: []});
  serve("GET", `${BASE}/repositories`, () => heldRepos.promise);
  let unreadyCommands: ReturnType<typeof useFleetLists> = null;
  function CaptureUnready() {unreadyCommands = useFleetLists(); return null;}
  const getUnready = () => unreadyCommands;
  render(
    <FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={{schedules: [], triggers: [], access: [GITHUB_ACCESS]}}>
      <FleetListSections />
      <CaptureUnready />
    </FleetListsProvider>,
  );
  expect(within(section("Sources")).getByRole("status").textContent).toContain("Loading…");
  await act(async () => {heldRepos.resolve(response({user_message: "Repos unavailable now"}, 503));});
  const reposFail = await within(section("Sources")).findByText("Repositories unavailable");
  fireEvent.click(reposFail.closest("summary")!);
  expect(await getUnready()?.syncRepositories([{provider: "github", repository: "org/web", base_branch: null}]))
    .toBe("Reload repositories before saving.");

  // Confirmed durable-task view supplies files/sources/turns into FleetSources.
  lists({access: [GITHUB_ACCESS], repositories: [REPO]});
  serve("GET", `${BASE}/durable_tasks`, () => response({items: [], next_cursor: null}));
  const confirmedView = render(
    <FleetListsProvider workspace={WORKSPACE} fleet={FLEET_ID} initial={{schedules: [], triggers: [], access: [GITHUB_ACCESS], repositories: [REPO]}}>
      <FleetDurableTaskProvider workspaceId={WORKSPACE} fleetId={FLEET_ID} subject="user_1" revision={1}
        files={[{id: "f-confirmed", name: "confirmed.md"}]}>
        <FleetListSections />
      </FleetDurableTaskProvider>
    </FleetListsProvider>,
  );
  expect(await confirmedView.findByText("1 attached file")).toBeTruthy();
  confirmedView.unmount();
});
