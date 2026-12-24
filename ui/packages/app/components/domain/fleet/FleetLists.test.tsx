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
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import { REPOSITORY_ID, RESTRICTION_ID, SCHEDULE, TRIGGER_ID, WORKSPACE, response } from "@/tests/helpers/fleet-fixtures";
import { FleetListSections } from "./FleetListSections";
import { useFleetLists } from "./FleetListsProvider";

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
    expect(access.getByRole("link", {name: "Manage in Apps & tools"}).getAttribute("href")).toBe(`/w/${WORKSPACE}/integrations`);
    await screen.findByText(PIN.content, rowLabel);
  });

  it("renders the seeded lists immediately and reads only pinned memory", async () => {
    lists();
    page();
    expect(screen.getByText(SCHEDULE.description)).toBeTruthy();
    expect(screen.getByText("Webhook · sentry")).toBeTruthy();
    expect(screen.getByRole("button", {name: "Restrict access: GitHub"})).toBeTruthy();
    expect(screen.getByRole("button", {name: "Allow access: grafana"})).toBeTruthy();
    expect(screen.getByRole("link", {name: "org/app"}).getAttribute("href")).toBe("https://github.com/org/app");
    await screen.findByText(PIN.content, rowLabel);
    expect(calls.map(call => `${call.method} ${call.path}`)).toEqual([`GET ${BASE}/memories?limit=100`]);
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
    expect(labels(wakes)).toEqual([
      SCHEDULE.description, "Every hour at :07Paused",
      "Webhook · sentry", "GitHub · org/app", "GitHub · every repository",
      "linear · Issue, Comment", "jira · every event", "Support desk · Ticket_Add",
      "Slack · C42", "Slack · any channel", "email · inbox"]);
    expect(screen.getByRole("button", {name: "Delete trigger: Support desk · Ticket_Add"})).toBeTruthy();
    expect(within(wakes).getByText(WEBHOOK.url).closest("details")?.open).toBe(false);
    expect(within(wakes).getByText("check_suite").closest("details")?.open).toBe(false);
    const access = await screen.findByRole("list", {name: "Can access"});
    expect(within(access).getAllByRole("listitem")).toHaveLength(5);
    const toggle = within(section("Can access")).getByRole("button", {name: "View all 6 access entries"});
    expect(within(access).queryByText("Linear server")).toBeNull();
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("true");
    expect(within(access).getAllByRole("listitem")).toHaveLength(6);
    expect(within(access).getByRole("button", {name: "Restrict access: Linear server"})).toBeTruthy();
    fireEvent.click(toggle);
    expect(toggle.getAttribute("aria-expanded")).toBe("false");
    expect(within(access).getAllByRole("listitem")).toHaveLength(5);
    expect(within(access).getByText("GitHub")).toBeTruthy();
    expect(within(access).getByText("Sends to sentry.io")).toBeTruthy();
    expect(within(access).getByText("Restore requested")).toBeTruthy();
    expect(within(access).getByText("Notion")).toBeTruthy();
    const repos = await screen.findByRole("list", {name: "Repositories"});
    expect(within(repos).getByRole("link", {name: "org/app"}).getAttribute("href")).toBe("https://github.com/org/app");
    expect(within(repos).getByRole("link", {name: "group/sub/project"}).getAttribute("href")).toBe("https://gitlab.com/group/sub/project");
    expect(within(await screen.findByRole("list", {name: "Remembers"})).getByText(PIN.content, rowLabel)).toBeTruthy();
    expect(screen.getByRole("button", {name: `Delete schedule: ${SCHEDULE.description}`})).toBeTruthy();
    expect(screen.getByRole("button", {name: "Delete trigger: Webhook · sentry"})).toBeTruthy();
    expect(screen.getByRole("button", {name: "Restrict access: sentry"})).toBeTruthy();
    expect(screen.getByRole("button", {name: "Remove repository: org/app"})).toBeTruthy();
    expect(screen.getByRole("button", {name: "Remove pinned memory: evidence"})).toBeTruthy();
  });

  it("shows a saved non-repository path without turning it into a link", () => {
    lists({repositories: [{...REPO, repository: "../untrusted"}]});
    page();
    const repos = within(section("Repositories"));
    expect(repos.getByText("../untrusted")).toBeTruthy();
    expect(repos.queryAllByRole("link")).toHaveLength(0);
  });

  it("says what each empty list means and hides Repositories when empty", async () => {
    lists({schedules: [], triggers: [], access: [], repositories: [], pinned: []});
    page();
    expect(await screen.findByText("Messages only")).toBeTruthy();
    expect(await screen.findByText("No workspace access configured")).toBeTruthy();
    expect(screen.queryByRole("region", {name: "Repositories"})).toBeNull();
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

  it("restricts an allowed resource, restores a restricted resource, and removes triggers and repositories", async () => {
    const newRestrictionId = "0199a801-1000-7000-8000-0000000000f1";
    lists();
    serve("DELETE", `${BASE}/triggers/${TRIGGER_ID}`, () => response(null, 204));
    serve("POST", `${BASE}/access-restrictions`, () => response({id: newRestrictionId, namespace: "vault", name: "github", created_at: "2026-11-24T10:00:00Z"}, 201));
    serve("DELETE", `${BASE}/access-restrictions/${RESTRICTION_ID}`, () => response(null, 204));
    serve("DELETE", `${BASE}/repositories/${REPOSITORY_ID}`, () => response(null, 204));
    page();
    fireEvent.click(await screen.findByRole("button", {name: "Delete trigger: Webhook · sentry"}));
    fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Delete trigger"}));
    await waitFor(() => expect(screen.queryByText("Webhook · sentry")).toBeNull());

    fireEvent.click(screen.getByRole("button", {name: "Restrict access: GitHub"}));
    fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Restrict access"}));
    await waitFor(() => expect(screen.getByRole("button", {name: "Allow access: GitHub"})).toBeTruthy());

    fireEvent.click(screen.getByRole("button", {name: "Allow access: grafana"}));
    fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Allow access"}));
    await waitFor(() => expect(screen.getByRole("button", {name: "Restrict access: grafana"})).toBeTruthy());

    fireEvent.click(screen.getByRole("button", {name: "Remove repository: org/app"}));
    fireEvent.click(within(await screen.findByRole("alertdialog")).getByRole("button", {name: "Remove repository"}));
    await waitFor(() => expect(screen.queryByRole("region", {name: "Repositories"})).toBeNull());

    expect(calls.filter(call => call.method !== "GET").map(call => [call.method, call.path])).toEqual([
      ["DELETE", `${BASE}/triggers/${TRIGGER_ID}`],
      ["POST", `${BASE}/access-restrictions`],
      ["DELETE", `${BASE}/access-restrictions/${RESTRICTION_ID}`],
      ["DELETE", `${BASE}/repositories/${REPOSITORY_ID}`],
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

  it("keeps a row and its dialog when the restriction is refused, and cancels without a write", async () => {
    lists();
    serve("POST", `${BASE}/access-restrictions`, () => response({user_message: "Only a signed-in person can restrict access."}, 403));
    page();
    fireEvent.click(await screen.findByRole("button", {name: "Restrict access: GitHub"}));
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.click(within(dialog).getByRole("button", {name: "Restrict access"}));
    expect(await within(dialog).findByText(/doesn’t have access here/)).toBeTruthy();
    expect(screen.getByRole("button", {name: "Restrict access: GitHub", hidden: true})).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", {name: "Cancel"}));
    await waitFor(() => expect(screen.queryByRole("alertdialog")).toBeNull());
    fireEvent.click(screen.getByRole("button", {name: "Restrict access: GitHub"}));
    expect(within(await screen.findByRole("alertdialog")).queryByText(/doesn’t have access here/)).toBeNull();
  });

  it("refuses restoring access when the restricted entry carries no restriction id", async () => {
    lists({access: [{...RESTRICTED_GRAFANA, restriction_id: null}]});
    page();
    fireEvent.click(await screen.findByRole("button", {name: "Allow access: grafana"}));
    const dialog = await screen.findByRole("alertdialog");
    fireEvent.click(within(dialog).getByRole("button", {name: "Allow access"}));
    expect(await within(dialog).findByText("This resource is not restricted.")).toBeTruthy();
  });

  it("stops a stale Allow confirmation when a pending request arrives", async () => {
    lists();
    page();
    fireEvent.click(await screen.findByRole("button", {name: "Allow access: grafana"}));
    const dialog = await screen.findByRole("alertdialog");
    const pending = {...RESTRICTED_GRAFANA, pending_gate_id: "0199a801-1000-7000-8000-0000000000e8"};
    serve("GET", `${BASE}/access`, () => response({items: [pending]}));
    fireEvent.click(within(dialog).getByRole("button", {name: "Allow access"}));
    expect(await within(dialog).findByText(/review the updated list/)).toBeTruthy();
    fireEvent.click(within(dialog).getByRole("button", {name: "Cancel"}));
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
    fireEvent.click(await screen.findByRole("button", {name: "Allow access: grafana"}));
    const confirmation = await screen.findByRole("alertdialog");
    expect(confirmation.textContent).toContain("grafana, KB Shared");
    fireEvent.click(within(confirmation).getByRole("button", {name: "Allow access"}));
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
  fireEvent.click(await screen.findByRole("button", {name: "Allow access: grafana"}));
  const dialog = await screen.findByRole("alertdialog");
  serve("GET", `${BASE}/access`, () => response({items: [WITH_REQUEST]}));
  await act(async () => commands?.reloadAccess());
  await screen.findByRole("button", {name: "Review access: grafana", hidden: true});
  fireEvent.click(within(dialog).getByRole("button", {name: "Allow access"}));
  expect(await within(dialog).findByText(/review the current request/)).toBeTruthy();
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
  const dialog = await screen.findByRole("alertdialog");
  expect(dialog.textContent).toContain("Remove the restriction affecting Notion.");
  fireEvent.click(within(dialog).getByRole("button", {name: "Allow access"}));
  expect(await within(dialog).findByText(/unavailable|try again/i)).toBeTruthy();
  expect(calls.some(call => call.method === "DELETE")).toBe(false);
});
