import { afterEach, expect, it, vi } from "vitest";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { GET } from "../app/live/v1/workspaces/[workspaceId]/fleets/[fleetId]/turns/[turnId]/uploads/[uploadId]/download/route";
import { MessageUploadAttachments } from "@/components/domain/conversation/composer/UploadAttachments";
import { ReplyFile, ReplyFiles } from "@/components/domain/shared/chat/ReplyFiles";
import { FleetScopeProvider } from "@/components/domain/conversation/stream/FleetScope";

const token = vi.hoisted(() => vi.fn());
vi.mock("@/lib/auth/credential", () => ({credential: token}));
vi.mock("@/lib/api/client", () => ({API_ORIGIN: "https://api.example.test"}));

const scope = {workspaceId: "019a0000-0000-7000-8000-000000000001", fleetId: "019a0000-0000-7000-8000-000000000002"};
const turnId = "019a0000-0000-7000-8000-000000000003";
const uploadId = "019a0000-0000-7000-8000-000000000004";
const route = `/v1/workspaces/${scope.workspaceId}/fleets/${scope.fleetId}/turns/${turnId}/uploads/${uploadId}/download`;
const params = {...scope, turnId, uploadId};
const request = new Request("https://dashboard.example.test/live" + route + "?token=untrusted");
const get = (overrides = {}) => GET(request, {params: Promise.resolve({...params, ...overrides})});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  token.mockReset();
});

it("links only confirmed sent uploads, preserving the filename as text", () => {
  const uploads = [{id: uploadId, name: "Q3 東京.pdf", size_bytes: 42, media_type: "application/pdf"}];
  const chat = (turn: string | null) => <FleetScopeProvider {...scope}>
    <MessageUploadAttachments uploads={uploads} turnId={turn} />
  </FleetScopeProvider>;
  const view = render(chat(null));
  expect(screen.queryByRole("link")).toBeNull();
  view.rerender(chat(turnId));
  const link = screen.getByRole("link", {name: "Save as… Q3 東京.pdf"});
  expect(link.getAttribute("href")).toBe("/live" + route);
  expect(link.hasAttribute("download")).toBe(true);
  expect(link.textContent).toContain("Save as…");
});

it("links late files independently of invalid or missing bindings", () => {
  const files = Array.from({length: 300}, (_, i) => ({
    id: `019a0000-0000-7000-8000-${String(i).padStart(12, "0")}`,
    reference: `/workspace/${i}.csv`, available: true, size_bytes: 12, sha256: "0".repeat(64),
  }));
  render(<FleetScopeProvider {...scope}>
    <ReplyFiles turnId={turnId} files={[...files, {id: "bad", reference: "/workspace/private"}]}>
      <ReplyFile href="/workspace/0.csv">First</ReplyFile>
      <ReplyFile href="/workspace/299.csv">Last</ReplyFile>
      <ReplyFile href="/workspace/private">Private</ReplyFile>
    </ReplyFiles>
  </FleetScopeProvider>);
  expect(screen.getAllByRole("link")).toHaveLength(2);
  expect(screen.getByRole("link", {name: "Save as… 299.csv"}).getAttribute("href"))
    .toContain(`/turns/${turnId}/artifacts/${files[299]?.id}/download`);
  expect(screen.getByText("Private").closest("a")).toBeNull();
});

it("matches Markdown-encoded Unicode filenames without decoding path separators", () => {
  const file = {id: uploadId, reference: "/workspace/東京 notes.csv", available: true, size_bytes: 12, sha256: "0".repeat(64)};
  render(<FleetScopeProvider {...scope}>
    <ReplyFiles turnId={turnId} files={[file]}>
      <ReplyFile href="/workspace/%E6%9D%B1%E4%BA%AC%20notes.csv">Report</ReplyFile>
      <ReplyFile href="/workspace%2F東京%20notes.csv">Encoded separator</ReplyFile>
      <ReplyFile href="/workspace/%FF">Malformed</ReplyFile>
    </ReplyFiles>
  </FleetScopeProvider>);
  expect(screen.getAllByRole("link")).toHaveLength(1);
  expect(screen.getByRole("link", {name: "Save as… 東京 notes.csv"}).getAttribute("href"))
    .toContain(`/turns/${turnId}/artifacts/${uploadId}/download`);
});

it("rejects path substitution and signed-out sessions before fetching", async () => {
  const upstream = vi.fn();
  vi.stubGlobal("fetch", upstream);
  for (const key of Object.keys(params)) expect((await get({[key]: ".."})).status).toBe(400);
  expect(token).not.toHaveBeenCalled();
  token.mockResolvedValue(null);
  expect((await get()).status).toBe(401);
  expect(upstream).not.toHaveBeenCalled();
});

it("preserves exact attachment bytes and checks access again after revocation", async () => {
  const data = new Uint8Array([0, 255, 1, 2]);
  const disposition = 'attachment; filename="q3.pdf"';
  token.mockResolvedValueOnce("first").mockResolvedValueOnce("revoked");
  const upstream = vi.fn().mockResolvedValueOnce(new Response(data, {headers: {
    "Content-Disposition": disposition, "Content-Type": "text/html", "Content-Length": "4", "Set-Cookie": "private",
  }})).mockResolvedValueOnce(new Response("private upstream message", {status: 404}));
  vi.stubGlobal("fetch", upstream);
  const saved = await get();
  expect(upstream).toHaveBeenCalledWith("https://api.example.test" + route, expect.objectContaining({
    headers: {Authorization: "Bearer first"}, cache: "no-store", redirect: "error",
  }));
  expect(saved.headers.get("content-disposition")).toBe(disposition);
  expect(saved.headers.get("content-type")).toBe("application/octet-stream");
  expect(saved.headers.get("cache-control")).toBe("private, no-store");
  expect(saved.headers.get("x-content-type-options")).toBe("nosniff");
  expect(saved.headers.has("set-cookie")).toBe(false);
  expect(new Uint8Array(await saved.arrayBuffer())).toEqual(data);
  const revoked = await get();
  expect(revoked.status).toBe(404);
  expect(await revoked.text()).toBe("");
  expect(token).toHaveBeenCalledTimes(2);
});

it("refuses redirects, inline content and upstream failures", async () => {
  token.mockResolvedValue("current");
  vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(Response.redirect("https://bucket.example.test"))
    .mockResolvedValueOnce(new Response("unsafe")).mockRejectedValueOnce(new Error("offline")));
  for (let i = 0; i < 3; i++) expect((await get()).status).toBe(502);
});

it("forwards one range to the generated version with fresh session authorization", async () => {
  const {GET: generated} = await import("../app/live/v1/workspaces/[workspaceId]/fleets/[fleetId]/turns/[turnId]/artifacts/[artifactId]/download/route");
  token.mockResolvedValue("session");
  const upstream = vi.fn().mockResolvedValueOnce(new Response("ab", {status: 206, headers: {
    "Content-Disposition": 'attachment; filename="report.csv"', "Content-Range": "bytes 0-1/5", "Accept-Ranges": "bytes",
  }}));
  vi.stubGlobal("fetch", upstream);
  const part = await generated(new Request(request, {headers: {Range: "bytes=0-1"}}), {
    params: Promise.resolve({...scope, turnId, artifactId: uploadId}),
  });
  expect(part.status).toBe(206);
  expect(part.headers.get("Content-Range")).toBe("bytes 0-1/5");
  expect(await part.text()).toBe("ab");
  expect(upstream).toHaveBeenCalledWith("https://api.example.test" + route.replace("/uploads/", "/artifacts/"),
    expect.objectContaining({headers: {Authorization: "Bearer session", Range: "bytes=0-1"}}));
});

it("makes retry and save actions distinct for image, archive and code downloads", () => {
  const files = ["diagram.png", "reports.zip", "chart.py"].map((name, i) => ({
    id: `019a0000-0000-7000-8000-00000000000${i}`, reference: `/workspace/${name}`,
    progress: {state: i > 0 ? "ready" : "interrupted", received_bytes: 0}, available: i > 0, size_bytes: 1, sha256: "0".repeat(64),
  }));
  render(<FleetScopeProvider {...scope}>
    <ReplyFiles turnId={turnId} files={files}>
      {files.map(file => <ReplyFile key={file.id} href={file.reference}>{file.reference}</ReplyFile>)}
    </ReplyFiles>
  </FleetScopeProvider>);
  expect(screen.getByRole("button", {name: "Retry delivery of diagram.png"}).textContent).toContain("Retry");
  expect(screen.getByRole("link", {name: "Save as… reports.zip"}).hasAttribute("download")).toBe(true);
  expect(screen.getByRole("link", {name: "Save as… chart.py"}).hasAttribute("download")).toBe(true);
});

it("previews a saved image only on request and keeps the download after a failed preview", async () => {
  const file = {id: uploadId, reference: "/workspace/screenshot.png", available: true, size_bytes: 12, sha256: "0".repeat(64)};
  render(<FleetScopeProvider {...scope}>
    <ReplyFiles turnId={turnId} files={[file]}>
      <ReplyFile href={file.reference}>Page capture</ReplyFile>
    </ReplyFiles>
  </FleetScopeProvider>);
  const link = screen.getByRole("link", {name: "Save as… screenshot.png"});
  const toggle = screen.getByRole("button", {name: "Preview screenshot.png"});
  expect(screen.queryByRole("img")).toBeNull();
  fireEvent.click(toggle);
  expect(screen.getByText("Loading preview…")).toBeTruthy();
  const preview = screen.getByRole("img");
  if (!(preview instanceof HTMLImageElement && link instanceof HTMLAnchorElement)) throw new Error("Missing preview or download");
  expect(preview.src).toBe(link.href);
  await act(async () => {fireEvent.load(preview);});
  expect(screen.queryByText("Loading preview…")).toBeNull();
  fireEvent.click(toggle);
  expect(screen.queryByRole("img")).toBeNull();
  fireEvent.click(toggle);
  fireEvent.error(screen.getByRole("img"));
  expect(screen.getByText("Preview unavailable. Try downloading the file.")).toBeTruthy();
  expect(screen.getByRole("link")).toBe(link);
});

it("rejects invalid artifact ids and preserves the upstream unsatisfied byte range", async () => {
  const {GET: generated} = await import("../app/live/v1/workspaces/[workspaceId]/fleets/[fleetId]/turns/[turnId]/artifacts/[artifactId]/download/route");
  const download = (artifactId: string) => generated(new Request(request, {headers: {Range: "bytes=9-"}}),
    {params: Promise.resolve({...scope, turnId, artifactId})});
  expect((await download("../wrong")).status).toBe(400);
  expect(token).not.toHaveBeenCalled();
  token.mockResolvedValue("session");
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response("private", {status: 416, headers: {"Content-Range": "bytes */5"}})));
  const result = await download(uploadId);
  expect(result.status).toBe(416);
  expect(result.headers.get("Content-Range")).toBe("bytes */5");
  expect(await result.text()).toBe("");
});

const file = {id: uploadId, reference: "/workspace/test-logs.zip", available: false, size_bytes: 10,
  sha256: "1".repeat(64), progress: {state: "uploading", received_bytes: 6}};
const transfer = (state = "uploading", archived = false) => <FleetScopeProvider {...scope} archived={archived}>
  <ReplyFiles turnId={turnId} files={[{...file, progress: {...file.progress, state}}]}>
    <ReplyFile href={file.reference}>Logs</ReplyFile>
  </ReplyFiles>
</FleetScopeProvider>;

it("cancels pending files inline without activating a download", async () => {
  const upstream = vi.fn().mockResolvedValueOnce(new Response(null, {status: 204}));
  vi.stubGlobal("fetch", upstream);
  render(transfer());
  expect(screen.getByText("60%")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", {name: "Cancel delivery of test-logs.zip"}));
  expect(await screen.findByText("Cancelled")).toBeTruthy();
  expect(screen.queryByRole("link")).toBeNull();
  expect(upstream).toHaveBeenCalledWith("/live" + route.replace("/uploads/", "/artifacts/"),
    expect.objectContaining({method: "PATCH", body: JSON.stringify("cancel")}));
});

it("only offers controls to an editable conversation and handles expiry", () => {
  const view = render(transfer("interrupted", true));
  expect(screen.queryByRole("button")).toBeNull();
  view.rerender(transfer("expired"));
  expect(screen.getByText("Expired. Ask for a new copy.")).toBeTruthy();
  expect(screen.queryByRole("button")).toBeNull();
});

it("keeps failed actions local and polls once for a resumed reply until ready", async () => {
  const upstream = vi.fn().mockRejectedValueOnce(new Error("offline"))
    .mockResolvedValueOnce(new Response(null, {status: 204}))
    .mockResolvedValueOnce(Response.json({turn_id: turnId, status:"processed", artifacts:[{...file,available:true,
      progress:{state:"ready",received_bytes:10}}]}));
  vi.stubGlobal("fetch", upstream);
  render(transfer("interrupted"));
  await act(async () => { fireEvent.click(screen.getByRole("button")); });
  expect((await screen.findByText("Request unconfirmed")).classList.contains("text-attention")).toBe(true);
  await act(async () => { fireEvent.click(screen.getByRole("button")); });
  await screen.findByText("60%");
  expect(await screen.findByRole("link",{name:"Save as… test-logs.zip"},{timeout:3500})).toBeTruthy();
  expect(upstream).toHaveBeenCalledTimes(3);
});

it("clears inaccessible bindings and stops status reads after access loss", async () => {
  vi.useFakeTimers();
  try {
    const upstream = vi.fn().mockResolvedValueOnce(new Response(null,{status:503}))
      .mockResolvedValueOnce(new Response(null,{status:403}));
    vi.stubGlobal("fetch",upstream);
    render(transfer());
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    await act(async () => { await vi.advanceTimersByTimeAsync(10000); });
    expect(screen.queryByRole("button")).toBeNull();
    expect(screen.queryByRole("link")).toBeNull();
    expect(upstream).toHaveBeenCalledTimes(2);
  } finally {vi.useRealTimers();}
});

it("slows the status reads down while they fail, and never stops", async () => {
  vi.useFakeTimers();
  const random = vi.spyOn(Math, "random").mockReturnValue(1);
  try {
    const upstream = vi.fn(async () => new Response(null, {status: 503}));
    vi.stubGlobal("fetch", upstream);
    render(transfer());
    // The first read, five fast tries that back off, then one every half minute.
    for (const [read, waitMs] of [1_000, 2_000, 4_000, 8_000, 15_000, 15_000, 30_000, 30_000].entries()) {
      await act(async () => { await vi.advanceTimersByTimeAsync(waitMs - 1); });
      expect(upstream).toHaveBeenCalledTimes(read);
      await act(async () => { await vi.advanceTimersByTimeAsync(1); });
      expect(upstream).toHaveBeenCalledTimes(read + 1);
    }
  } finally {random.mockRestore(); vi.useRealTimers();}
});

it("drops an unanswered request at the next press and on leaving, but not when the file moves on", async () => {
  const signals: AbortSignal[] = [];
  vi.stubGlobal("fetch", vi.fn((_url: string, {signal}: {signal: AbortSignal}) => {
    signals.push(signal);
    return new Promise<Response>((_resolve, reject) => { signal.addEventListener("abort", () => reject(signal.reason)); });
  }));
  const press = () => act(async () => { fireEvent.click(screen.getByRole("button", {name: "Cancel delivery of test-logs.zip"})); });
  const view = render(transfer("preparing"));
  await press();
  view.rerender(transfer("uploading"));
  expect(signals.map(signal => signal.aborted)).toEqual([false]);
  await press();
  expect(signals.map(signal => signal.aborted)).toEqual([true, false]);
  expect(screen.queryByText("Request unconfirmed")).toBeNull();
  view.unmount();
  expect(signals.map(signal => signal.aborted)).toEqual([true, true]);
});

it.each([408, 429, 503])("keeps a timeout, rate limit, or server error unconfirmed after HTTP %s", async (status) => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValueOnce(new Response(null, {status})));
  render(transfer("interrupted"));
  fireEvent.click(screen.getByRole("button", {name: "Retry delivery of test-logs.zip"}));
  expect((await screen.findByText("Request unconfirmed")).classList.contains("text-attention")).toBe(true);
});

it("rechecks the saved file after a retry races another tab", async () => {
  vi.useFakeTimers();
  try {
    const upstream = vi.fn().mockResolvedValueOnce(new Response(null, {status:404}))
      .mockResolvedValueOnce(Response.json({turn_id:turnId, status:"processed", artifacts:[{...file,available:true}]}));
    vi.stubGlobal("fetch", upstream);
    const view = render(transfer("interrupted"));
    await act(async () => { fireEvent.click(screen.getByRole("button")); });
    expect(screen.getByText("Request failed").classList.contains("text-fleet-failure")).toBe(true);
    await act(async () => { await vi.advanceTimersByTimeAsync(1000); });
    expect(screen.getByRole("link", {name:"Save as… test-logs.zip"})).toBeTruthy();
    view.rerender(transfer("expired"));
    expect(screen.queryByRole("link")).toBeNull();
    expect(upstream).toHaveBeenCalledTimes(2);
  } finally {vi.useRealTimers();}
});

it("asks the hosting platform for its longest response on both download routes", async () => {
  const uploads = await import("../app/live/v1/workspaces/[workspaceId]/fleets/[fleetId]/turns/[turnId]/uploads/[uploadId]/download/route");
  const artifacts = await import("../app/live/v1/workspaces/[workspaceId]/fleets/[fleetId]/turns/[turnId]/artifacts/[artifactId]/download/route");
  expect([uploads.maxDuration, artifacts.maxDuration]).toEqual([800, 800]);
});

it("waits for a slow download to start, and drops it when the browser leaves", async () => {
  vi.useFakeTimers();
  try {
    token.mockResolvedValue("current");
    const slow = Promise.withResolvers<Response>();
    const upstream = vi.fn((_url, {signal}) => new Promise<Response>((resolve, reject) => {
      signal.addEventListener("abort", () => reject(signal.reason));
      void slow.promise.then(resolve);
    }));
    vi.stubGlobal("fetch", upstream);
    const pending = get();
    await vi.advanceTimersByTimeAsync(120_000);
    expect(upstream.mock.calls[0]?.[1].signal.aborted).toBe(false);
    slow.resolve(new Response("abc", {headers:{"content-disposition":"attachment; filename=test"}}));
    expect(await (await pending).text()).toBe("abc");
  } finally {vi.useRealTimers();}
});

it("allows cancelling a file before its first progress update", async () => {
  vi.stubGlobal("fetch", vi.fn().mockResolvedValue(new Response(null, {status:204})));
  render(<FleetScopeProvider {...scope}>
    <ReplyFiles turnId={turnId} files={[{...file,progress:undefined}]}>
      <ReplyFile href={file.reference}>Logs</ReplyFile>
    </ReplyFiles>
  </FleetScopeProvider>);
  expect(screen.getByText("Preparing…")).toBeTruthy();
  await act(async () => {fireEvent.click(screen.getByRole("button"));});
  expect(screen.getByText("Cancelled")).toBeTruthy();
});

it("abandons an outstanding status read on leaving a conversation", async () => {
  vi.useFakeTimers();
  try {
    const pending = Promise.withResolvers<Response>();
    const upstream = vi.fn().mockReturnValue(pending.promise);
    vi.stubGlobal("fetch",upstream);
    const view = render(transfer("preparing"));
    await act(async () => {await vi.advanceTimersByTimeAsync(1000);});
    view.unmount();
    expect(upstream.mock.calls[0]?.[1].signal.aborted).toBe(true);
    pending.resolve(new Response(null,{status:503}));
    await vi.advanceTimersByTimeAsync(30000);
    expect(upstream).toHaveBeenCalledOnce();
  } finally {vi.useRealTimers();}
});
