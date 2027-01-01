import type {FleetToolCall} from "@/lib/streaming/fleet-stream-row";
import {cleanup, fireEvent, render, screen} from "@testing-library/react";
import {afterEach, beforeEach, describe, expect, it, vi} from "vitest";
import {recordedActivityTrace} from "@/components/domain/activity/replies/fleet-activity-trace";
import {urlArg} from "@/components/domain/activity/tools/presentation/tool-call-text";
import {ev} from "@/tests/fleet-thread/harness";
import {recordedRunResources} from "./recorded-run-resources";
import {readSavedTrace, readToolOutcome} from "@/lib/streaming/fleet-stream-tool-trace";
import {WorkSources} from "./WorkContextSections";
import {AttachedSources, PreviewOutputs, RunResources, WebSources} from "./RunResources";
import {FleetListsProvider} from "@/components/domain/fleet/FleetListsProvider";
import {assignmentPreview, titleReport} from "@/tests/helpers/subagent-title-comparison";
import {daemonLeftRunning, leftRunning} from "@/tests/helpers/background-process";

afterEach(() => {cleanup(); vi.unstubAllGlobals();});
const href = "https://preview.example.test/launch";
const call = (name: string, args: FleetToolCall["args"], outputHead?: string, extra?: Partial<FleetToolCall>): FleetToolCall =>
  ({name, args, done: true, startedAtMs: 1, ms: 1, status: "succeeded", outputHead, ...extra});
const spawn = (task?: string) => call("spawn", {task: task ?? ""}, '{"child_id":7}');
const wait = (outputHead: string) => call("wait_agent", {child_id: 7}, outputHead);
const preview = (detail: string) => call("run_command", {command_line: "bun run preview"}, detail, {outputTail: leftRunning(12)});
const status = (id: number, word: string, extra?: Partial<FleetToolCall>) =>
  call("manage_process", {action: "status", process_id: id}, JSON.stringify({process_id: id, status: word, output_tail: "Earlier output"}), extra);

describe("chat in browsers without URL.parse", () => {
  beforeEach(() => {
    vi.stubGlobal("URL", Object.defineProperty(class extends URL {}, "parse", {value: undefined}));
  });

  it("keeps the tool's page without its query", () => {
    expect(urlArg(href + "?secret=value")?.page).toBe(href);
    expect(urlArg("invalid")).toBeNull();
  });

  it("shows the GitHub route without its query", () => {
    const route = "https://api.github.com/repos/example/site";
    const tools = [call("http_request", {url: route + "?secret=value"})];
    expect(recordedActivityTrace(ev({actor: "operator", role: "user", tools}))[0]?.detail).toBe("GET " + route);
  });

  it("recognizes the preview printed by the server", () => {
    const turn = ev({actor: "operator", role: "user", reply: "[Launch preview](" + href + ")", tools: [preview(href)]});
    expect(recordedRunResources(turn).previews).toEqual([href]);
  });

  it("links only public web sources", () => {
    render(<WebSources pages={[{url: href}, {url: href + "?secret=value"}]} />);
    expect(screen.getByRole("link").getAttribute("href")).toBe(href);
    expect(document.body.textContent).not.toContain("secret=value");
  });
});

it("merges policy access into matching GitHub checkouts and keeps attachments", () => {
  vi.stubGlobal("fetch", vi.fn(async () => Response.json({items: [], next_cursor: null})));
  const attachedRepo = {
    id: "0199a801-1000-7000-8000-0000000000e9",
    provider: "github",
    repository: "Agentsfleet/Linkwarden",
    base_branch: "main",
    created_at: "2026-11-24T10:00:00Z",
  };
  const source = (repositories?: string[], files?: {id: string; name: string}[]) =>
    <FleetListsProvider workspace="workspace" fleet="fleet" initial={{repositories: [attachedRepo], access: [], schedules: [], triggers: []}}>
      <WorkSources sources={repositories ? {repositories, access: "read"} : undefined} files={files} />
    </FleetListsProvider>;
  const view = render(source(["agentsfleet/linkwarden", "agentsfleet/docs"]));
  expect(screen.queryByText("agentsfleet/linkwarden", {exact: true})).toBeNull();
  expect(screen.getByText("agentsfleet/docs", {exact: true})).toBeTruthy();
  view.rerender(source(["agentsfleet/linkwarden"]));
  fireEvent.click(screen.getByText("Agentsfleet/Linkwarden"));
  expect(screen.getByText("Read-only access")).toBeTruthy();
  expect(screen.getByText("main")).toBeTruthy();
  view.rerender(source(["agentsfleet/linkwarden"], [{id: "log", name: "check.log"}]));
  expect(screen.getByRole("region", {name: "Sources"})).toBeTruthy();
  expect(screen.getByText("1 attached file")).toBeTruthy();
  view.rerender(source());
  expect(screen.getByRole("link", {name: /Agentsfleet\/Linkwarden/})).toBeTruthy();
});

it("tracks native subagent IDs, follow-ups and hand-backs under the same run", () => {
  const tools = [call("spawn_agent", {message: "Verify restored files"}, '{"agent_id":3}'),
    call("followup_task", {target: 3, message: "Check the current head"}, '{"accepted":true}'),
    call("wait_agent", {target: 3}, '{"status":"done","answer":"Verified"}'),
    call("close_agent", {target: 3}, '{"previous_status":"done"}')];
  expect(recordedRunResources(ev({actor: "operator", role: "user", tools})).rows).toMatchObject([
    {label: "Subagent 3", state: "Closed", detail: "Check the current head\n\nVerified"}]);
});

it("formats a native helper's assignment and title report while keeping command session output literal", () => {
  const tools = [
    call("spawn_agent", {message: assignmentPreview}, '{"agent_id":1}', {callId: "1:1"}),
    call("wait_agent", {target: 1}, JSON.stringify({status: "done", answer: titleReport}), {callId: "1:3"}),
    preview("**Terminal output**"),
  ];
  const {rows} = recordedRunResources(ev({actor: "operator", role: "user", tools}));
  render(<RunResources rows={rows} />);
  const helper = screen.getByRole("region", {name: "Subagents"});
  helper.querySelector("summary")!.click();
  expect(helper.querySelector("ol")?.children).toHaveLength(3);
  expect(helper.querySelector("ol strong")?.textContent).toBe("Byte-identical:");
  expect(helper.textContent).toContain(assignmentPreview);
  const session = screen.getByRole("region", {name: "Background processes"});
  session.querySelector("summary")!.click();
  expect(session.querySelector("pre")?.textContent).toContain("**Terminal output**");
  expect(session.querySelector("strong")).toBeNull();
});

it("keeps a newly listed child’s state truthful even without its original task text", () => {
  const listed = call("list_agents", undefined, undefined, {outputTail: '[{"agent_id":4,"status":"running"}]'});
  const current = ev({actor: "operator", role: "user", status: "received", tools: [listed]});
  expect(recordedRunResources(current).rows).toMatchObject([{label: "Subagent 4", state: "Running", detail: ""}]);
  expect(recordedRunResources({...current, status: "processed"}).rows[0]?.state).toBe("Last seen running");
  const historical = {...current, tools: [spawn("UI reviewer"), call("list_agents", {}, '[{"agent_id":7,"status":"closed"}]')]};
  expect(recordedRunResources(historical).rows).toMatchObject([{label: "UI reviewer", state: "Closed"}]);
});

it("correlates observed children and sessions with their own run, and links a preview reported in both places", () => {
  const event = ev({actor:"operator",role:"user",status: "received", reply: '[Launch preview](' + href + ')', tools: [
    spawn("UI reviewer"), wait('{"status":"done","answer":"Reviewed desktop and mobile"}'), preview(href),
  ]});
  const saved = recordedRunResources(event);
  expect(recordedRunResources(event)).toBe(saved);
  expect(saved.previews).toEqual([href]);
  expect(saved.rows.map(row => [row.label, row.state])).toEqual([["UI reviewer", "Done"], ["Preview server", "Running"]]);
  const view = render(<><RunResources rows={saved.rows} /><PreviewOutputs links={saved.previews} /><AttachedSources files={[{id:"brief",name:"brief.md"},{id:"ref",name:"mobile.png"}]} /></>);
  expect(screen.getByRole("link", {name:"Launch preview"}).getAttribute("href")).toBe(href);
  for (const label of ["UI reviewer","Preview server","2 attached files"]) screen.getByText(label).closest("summary")!.click();
  expect(screen.getByText("Reviewed desktop and mobile")).toBeTruthy();
  expect(screen.getByText("mobile.png")).toBeTruthy();
  view.rerender(<><RunResources rows={[]} /><PreviewOutputs links={[]} /><WebSources pages={[]} /><AttachedSources files={[{id:"one",name:"brief.md"}]} /></>);
  expect(screen.getByText("1 attached file")).toBeTruthy();
  expect(screen.queryByRole("region",{name:"Subagents"})).toBeNull();
  expect(screen.queryByRole("region",{name:"Background processes"})).toBeNull();
  expect(recordedRunResources(ev({actor:"operator",role:"user",tools:[wait('{"status":"done","answer":"Unrelated"}')]})).rows).toEqual([]);
});

it("groups interleaved session and child receipts by kind, preserving order and hiding each empty group", () => {
  const tools = [
    call("run_command", {command_line: "worker"}, leftRunning(7)),
    spawn("worker"),
    preview("Ready"),
    call("spawn", {task: "Second helper"}, '{"child_id":12}'),
    call("run_command", {command_line: "one-shot check"}, "ok", {exitCode: 0}),
  ];
  const {rows} = recordedRunResources(ev({actor: "operator", role: "user", tools}));
  const view = render(<RunResources rows={rows} />);
  expect(screen.getAllByRole("heading").map(node => node.textContent)).toEqual(["Subagents2", "Background processes2"]);
  const labels = (name: string) => Array.from(screen.getByRole("region", {name}).querySelectorAll("summary [title]"), node => node.getAttribute("title"));
  expect(labels("Subagents")).toEqual(["worker", "Second helper"]);
  expect(labels("Background processes")).toEqual(["worker", "Preview server"]);
  view.rerender(<RunResources rows={rows.filter(row => row.kind === "process")} />);
  expect(screen.queryByRole("region", {name: "Subagents"})).toBeNull();
  expect(labels("Background processes")).toEqual(["worker", "Preview server"]);
  view.rerender(<RunResources rows={rows.filter(row => row.kind === "agent")} />);
  expect(screen.queryByRole("region", {name: "Background processes"})).toBeNull();
  expect(labels("Subagents")).toEqual(["worker", "Second helper"]);
});

it("preserves unknown states, ignores malformed results, and distinguishes terminal results from the last running observation", () => {
  const tools = [
    call("unrelated", {}), call("spawn", {}, "", {status: "failed"}), call("spawn", {}, undefined),
    ...['null','[]','{','2','{"child_id":-1}','{}'].map(output => call("spawn", {}, output)),
    spawn(), wait('{"status":false}'), wait('{"status":"new-status"}'), wait('{"status":"running"}'),
    call("run_command", {}, leftRunning(1)), call("run_command",{command_line: ""},leftRunning(4)),
    call("run_command",{command_line: "task\nsecond"},leftRunning(2)), call("manage_process",{process_id:3},""),
    status(2,"running"), call("manage_process",{},""), call("manage_process",undefined,""), call("manage_process",{process_id:"2"},"",{exitCode:0}), call("manage_process",{process_id:2},"",{status:"interrupted"}), status(2,"exited",{exitCode:1}),
    preview("Ready"), status(12,"exited",{exitCode:0}),
  ];
  expect(recordedRunResources(ev({actor:"operator",role:"user",})).rows).toEqual([]);
  const event=ev({actor:"operator",role:"user",status:"processed",tools});
  const rows=recordedRunResources(event).rows;
  expect(rows.map(row=>[row.label,row.state])).toEqual([["Agent 7","Last seen running"],["Command","Last seen running"],["task","Failed"],["Preview server","Done"]]);
  const view=render(<RunResources rows={rows} />);
  expect(view.getByText("Unconfirmed")).toBeTruthy();
  expect(recordedRunResources({...event,tools:[spawn("Check"),wait('{"status":"failed","detail":"Stopped"}')]}).rows[0]).toMatchObject({state:"Failed",detail:"Stopped"});
  expect(recordedRunResources({...event,tools:[spawn("Check"),wait('{"status":"interrupted"}')]}).rows[0]).toMatchObject({state:"Interrupted",detail:"Check"});
  expect(recordedRunResources({...event,tools:[call("spawn",{},"{\"child_id\":2}")]}).rows[0]?.label).toBe("Agent 2");
});

it("shows the recorded process outcome and its corresponding status color", () => {
  const states = [
    ["Running", "Running", "text-info"], ["Done", "Done", "text-success"], ["Failed", "Failed", "text-fleet-failure"],
    ["Interrupted", "Interrupted", "text-attention"], ["Last seen running", "Unconfirmed", "text-muted-foreground"],
    ["Closed", "Stopped", "text-muted-foreground"],
  ] as const;
  render(<RunResources rows={states.map(([state]) => ({key: state, kind: "process", label: "Preview server", state, detail: ""}))} />);
  expect(screen.getAllByText("Preview server")).toHaveLength(3);
  const toggle = screen.getByRole("button", {name: "View all 6 background processes"});
  fireEvent.click(toggle);
  expect(screen.getAllByText("Preview server")).toHaveLength(6);
  for (const [, label, tone] of states) {
    expect(screen.getByText(label, {selector: "summary span"}).classList.contains(tone)).toBe(true);
  }
  fireEvent.click(screen.getByRole("button", {name: "Show fewer background processes"}));
  expect(screen.getAllByText("Preview server")).toHaveLength(3);
});

it("rejects uncorroborated URLs, malformed hosts and credentials", () => {
  const urls=["https://[","https://name@preview.example.test","https://:password@preview.example.test","http://localhost:4173","http://127.0.0.1","https://unconfirmed.example.test"];
  const event=ev({actor:"operator",role:"user",status:"processed",reply:urls.map(url=>'[Open preview]('+url+')').join('\n'),tools:[preview(urls.slice(0,-1).join('\n'))]});
  expect(recordedRunResources(event).previews).toEqual([]);
});

it("keeps a preview link of any length", () => {
  const signed = `https://preview.example.com/?signature=${"a".repeat(6_000)}`;
  const run = ev({actor: "operator", role: "user", reply: `[Launch preview](${signed})`});
  expect(recordedRunResources({...run, tools: [preview(`Ready\n${signed}\n`)]}).previews).toEqual([signed]);
});

it("accepts a preview URL printed by a later poll of the same session", () => {
  const run = ev({actor: "operator", role: "user", reply: "[Launch preview](" + href + ")"});
  // The status quotes the command's own output, so the address stands between escapes.
  const poll = (id: number) => call("manage_process", {action: "status", process_id: id},
    JSON.stringify({process_id: id, status: "running", output_tail: `Ready\n${href}\n`}));
  expect(recordedRunResources({...run, tools: [preview("Starting"), poll(6)]}).previews).toEqual([]);
  expect(recordedRunResources({...run, tools: [preview("Starting"), poll(12), poll(12)]}).previews).toEqual([href]);
  // The command line names the address too, in both ends of an answer a little over what the runner saves.
  const named = (output_tail: string) => JSON.stringify({process_id: 12, status: "running", command_line: `bun run preview --base ${href}`, output_tail});
  const ends = (answer: string) => {
    const cut = answer.length > 1024;
    return call("manage_process", {action: "status", process_id: 12}, cut ? `${answer.slice(0, 1000)}…` : answer,
      cut ? {outputTail: `…${answer.slice(-1000)}`} : {});
  };
  for (const [output, found] of [["Ready", []], ["x".repeat(940), []], ["Ready\n" + href, [href]]] as const)
    expect(recordedRunResources({...run, tools: [preview("Starting"), ends(named(output))]}).previews).toEqual(found);
});

it("recognizes the leading native status when a child's long answer is clipped across output edges", () => {
  for (const [status, field, state] of [["done", "answer", "Done"], ["failed", "detail", "Failed"]] as const) {
    const raw = JSON.stringify({status, [field]: "Evidence ".repeat(300)});
    const poll = {...wait(`${raw.slice(0, 1000)}…`), outputTail: `…${raw.slice(-1000)}`};
    const run = ev({actor: "operator", role: "user", tools: [spawn("UI reviewer"), poll]});
    expect(recordedRunResources(run).rows[0]).toMatchObject({state, detail: expect.stringContaining("shortened")});
    for (const broken of [undefined, '{"answer":"user supplied status']) {
      expect(recordedRunResources({...run, tools: [spawn("UI reviewer"), {...poll, outputHead: broken}]}).rows[0]?.state).toBe("Last seen running");
    }
  }
});

it("reads how a background command ended from its status, from a kill and from its own event", () => {
  const run = ev({actor: "operator", role: "user", status: "received"});
  const kill = call("manage_process", {action: "kill", process_id: 12}, "Killed process 12");
  const states = (last: FleetToolCall) => recordedRunResources({...run, tools: [preview("Starting"), last]}).rows[0]?.state;
  expect([status(12, "running"), status(12, "killed", {exitCode: 137}), status(12, "migrated", {exitCode: 137}), status(12, "exited"), kill].map(states))
    .toEqual(["Running", "Closed", "Interrupted", "Interrupted", "Closed"]);
  expect(states({...kill, status: "failed", outputHead: "process 12 was not found"})).toBe("Running");
  const ended = (word: string, exitCode?: number) => recordedRunResources({...run, tools: [preview("Starting")], processes: [
    {processId: "12", parentLaneId: "fleet", daemon: false, role: "root", workspaceMode: "root", status: word, exitCode},
    {processId: "99", parentLaneId: "fleet", daemon: false, role: "root", workspaceMode: "root", status: "exited", exitCode: 1},
  ]}).rows.map(row => row.state);
  // A card can keep the exit code of an earlier process of the same number.
  expect(ended("running", 0)).toEqual(["Running"]);
  expect([ended("running"), ended("exited", 0), ended("exited", 2), ended("killed", 137)]).toEqual([["Running"], ["Done"], ["Failed"], ["Closed"]]);
});

it("lists a daemon by its command and leaves the runner's advice to the model out of its detail", () => {
  const run = ev({actor: "operator", role: "user", status: "received", tools: [call("run_command", {command_line: "npm run dev", daemon: true}, `Listening\n${daemonLeftRunning(3)}`)]});
  expect(recordedRunResources(run).rows).toMatchObject([{label: "npm run dev", state: "Running", detail: "npm run dev\nListening"}]);
});

it("the run summary links only web sources", () => {
  const sources = [{url: "https://docs.example.test/page", title: "Guide"}, {url: "http://support.example.test/"}, {url: "javascript:alert(1)"}, {url: "https://support.example.test/private?sig=hidden", title: "sensitive title"}];
  const complete = {name: "web_search", call_id: "1:1", status: "succeeded", duration_ms: 3, sources};
  const read = {name: "web_fetch", call_id: "1:2", status: "succeeded", duration_ms: 1, sources: [{url: "https://docs.example.test/page"}]};
  const reloaded = readSavedTrace(JSON.parse(JSON.stringify({calls: [complete, read]})), 0);
  expect(reloaded?.calls[0]?.sources).toEqual(readToolOutcome(complete)?.sources);
  const turn = ev({actor: "operator", role: "user", tools: reloaded?.calls});
  const {rerender} = render(<WorkSources turns={[turn]} />);
  const links = screen.getAllByRole("link");
  expect(screen.getByRole("link", {name: "Guide"}).getAttribute("href")).toBe("https://docs.example.test/page");
  expect(links.map(link => link.getAttribute("href"))).toEqual(sources.slice(0, 2).map(source => source.url));
  expect(links.every(link => link.getAttribute("rel") === "noopener noreferrer")).toBe(true);
  const unsafe = screen.getByTitle("javascript:alert(1)");
  expect(unsafe.closest("a")).toBeNull();
  expect(screen.queryByText("sensitive title")).toBeNull();
  expect(screen.queryByTitle("https://support.example.test")).toBeNull();
  fireEvent.click(screen.getByRole("button", {name: "View all 4 sources"}));
  const redacted = screen.getByTitle("https://support.example.test");
  const disclosure = redacted.closest("summary");
  expect(disclosure?.parentElement).toHaveProperty("open", false);
  disclosure?.click();
  expect(disclosure?.parentElement?.querySelector("p")?.textContent).toBe("https://support.example.test");
  expect(document.body.textContent).not.toContain("sig=hidden");
  expect(readToolOutcome({...complete, status: "failed"})?.sources).toBeUndefined();
  const older = readSavedTrace({calls: [{name: "web_fetch", call_id: "1:2", status: "succeeded", duration_ms: 1}]}, 0);
  rerender(<WorkSources turns={[{...turn, tools: older?.calls}]} />);
  expect(screen.queryAllByRole("link")).toHaveLength(0);
});
