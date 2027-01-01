import { currentDurableTaskRef } from "@/components/domain/tasks/task-references";
import { afterEach, expect, it, vi } from "vitest";
import { loadDurableTaskDetails } from "@/components/domain/tasks/task-detail-reader";
import { detail, summary, DURABLE_TASK_IDS } from "./helpers/task-reads";
afterEach(() => {vi.unstubAllGlobals(); vi.useRealTimers(); vi.restoreAllMocks();});

const taskId = (index: number) => `019a42b0-0000-7000-8000-${String(index).padStart(12, "0")}`;
const largeFleet = () => Array.from({length: 300}, (_, index) => summary(taskId(index)));

it("recovers the first dropped detail before the queue drains without taking a fourth slot", async () => {
  vi.useFakeTimers(); vi.setSystemTime(0);
  vi.spyOn(Math, "random").mockReturnValue(0);
  const tasks = largeFleet();
  const records = new Map(tasks.map(task => [task.id, detail(task)]));
  const attempts: number[] = [];
  const ready = new Set<string>();
  let active = 0;
  let peak = 0;
  const first = taskId(0);
  const network = vi.fn(async (path: string) => {
    const id = path.slice(path.lastIndexOf("/") + 1);
    if (id === first) attempts.push(Date.now());
    peak = Math.max(peak, ++active);
    await new Promise(resolve => setTimeout(resolve, 100));
    active--;
    if (id === first && attempts.length === 1) throw new TypeError("Connection dropped");
    return Response.json(records.get(id));
  });
  vi.stubGlobal("fetch", network);
  const loading = loadDurableTaskDetails("workspace", "fleet", tasks.map(currentDurableTaskRef), new AbortController().signal,
    (task, result) => {if (result.kind === "ready") ready.add(task.id);});
  await vi.advanceTimersByTimeAsync(700);
  expect(attempts).toEqual([0, 600]);
  expect(ready.has(first)).toBe(true);
  expect(ready.size).toBe(20);
  await vi.runAllTimersAsync();
  await loading;
  expect({peak, ready: ready.size, calls: network.mock.calls.length}).toEqual({peak: 3, ready: 300, calls: 301});
});

it("shares freed slots between new tasks and due retries while the service is unavailable", async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, "random").mockReturnValue(0);
  const tasks = largeFleet();
  const requests: number[] = [];
  vi.stubGlobal("fetch", async (path: string) => {
    requests.push(Number(path.slice(-12)));
    await new Promise(resolve => setTimeout(resolve, 600));
    return new Response(null, {status: 503});
  });
  const controller = new AbortController();
  const observe = vi.fn();
  const loading = loadDurableTaskDetails("workspace", "fleet", tasks.map(currentDurableTaskRef), controller.signal, observe);
  await vi.advanceTimersByTimeAsync(1_200);
  expect(requests).toEqual([0, 1, 2, 3, 4, 5, 0, 6, 1]);
  await vi.advanceTimersByTimeAsync(120_000);
  expect(new Set(requests).size).toBe(tasks.length);
  const started = requests.length;
  controller.abort();
  await vi.runAllTimersAsync();
  await loading;
  expect(requests).toHaveLength(started);
  expect(observe).toHaveBeenCalledTimes(started - 3);
});

it("lets a retry run while another parallel read remains unanswered", async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, "random").mockReturnValue(0);
  const slow = Promise.withResolvers<Response>();
  const network = vi.fn<typeof fetch>().mockResolvedValueOnce(new Response(null, {status: 503}))
    .mockReturnValueOnce(slow.promise).mockResolvedValueOnce(Response.json(detail()));
  vi.stubGlobal("fetch", network);
  const controller = new AbortController();
  const observe = vi.fn();
  const refs = DURABLE_TASK_IDS.slice(0, 2).map(id => currentDurableTaskRef(summary(id)));
  const loading = loadDurableTaskDetails("workspace", "fleet", refs, controller.signal, observe);
  await vi.advanceTimersByTimeAsync(500);
  expect(observe).toHaveBeenLastCalledWith(refs[0], {kind: "ready", value: detail()});
  controller.abort();
  slow.resolve(Response.json(detail(summary(DURABLE_TASK_IDS[1]))));
  await loading;
  expect(observe).toHaveBeenCalledTimes(2);
});

it("stops queued work and pending retries when the detail observer throws", async () => {
  vi.useFakeTimers();
  const network = vi.fn<typeof fetch>().mockResolvedValueOnce(new Response(null, {status: 503}))
    .mockImplementation(async () => {
      await new Promise(resolve => setTimeout(resolve, 100));
      return new Response(null, {status: 404});
    });
  vi.stubGlobal("fetch", network);
  const failure = new Error("Observer failed");
  const observe = vi.fn().mockImplementationOnce(() => {}).mockImplementation(() => {throw failure;});
  const controller = new AbortController();
  const refs = largeFleet().map(currentDurableTaskRef);
  const failed = expect(loadDurableTaskDetails("workspace", "fleet", refs, controller.signal, observe)).rejects.toBe(failure);
  await vi.runAllTimersAsync();
  await failed;
  expect(controller.signal.aborted).toBe(false);
  expect(network).toHaveBeenCalledTimes(4);
  expect(observe).toHaveBeenCalledTimes(2);
  for (const [, init] of network.mock.calls) expect(init?.signal?.aborted).toBe(true);
});

it("bounds requests, shares each requested identity once, and aborts remaining work", async () => {
  const tasks = [...DURABLE_TASK_IDS.map(id => summary(id)), summary("019a42b0-0000-7000-8000-000000000126")];
  const requests = tasks.map(() => Promise.withResolvers<Response>());
  const network = vi.fn<typeof fetch>().mockImplementation(() => requests[network.mock.calls.length - 1]!.promise);
  vi.stubGlobal("fetch", network);
  const controller = new AbortController();
  const observe = vi.fn();
  const loading = loadDurableTaskDetails("workspace", "fleet", tasks.map(currentDurableTaskRef), controller.signal, observe);
  expect(network).toHaveBeenCalledTimes(3);
  requests[0]!.resolve(Response.json(detail(tasks[0])));
  await vi.waitFor(() => expect(network).toHaveBeenCalledTimes(4));
  expect(observe).toHaveBeenCalledWith(currentDurableTaskRef(tasks[0]!), {kind: "ready", value: detail(tasks[0])});
  controller.abort();
  requests.slice(1).forEach((request, index) => request.resolve(Response.json(detail(tasks[index + 1]))));
  await loading;
  expect(observe).toHaveBeenCalledTimes(1);
  for (const [, init] of network.mock.calls) expect(init?.signal?.aborted).toBe(true);
  await loadDurableTaskDetails("workspace", "fleet", tasks.map(currentDurableTaskRef), controller.signal, observe);
  expect(network).toHaveBeenCalledTimes(4);
});

it("refuses mismatched task identity and older versions, then recovers transient responses automatically", async () => {
  vi.useFakeTimers();
  vi.spyOn(Math, "random").mockReturnValue(0);
  const task = summary(DURABLE_TASK_IDS[0], "running", 2);
  const network = vi.fn<typeof fetch>().mockResolvedValueOnce(Response.json(detail(summary(DURABLE_TASK_IDS[1], "running", 2))))
    .mockResolvedValueOnce(Response.json(detail(summary(DURABLE_TASK_IDS[0], "running", 1))))
    .mockResolvedValueOnce(new Response(null, {status: 503})).mockResolvedValueOnce(Response.json(detail(task)));
  vi.stubGlobal("fetch", network);
  const observe = vi.fn();
  const controller = new AbortController();
  const loading = loadDurableTaskDetails("workspace", "fleet", [currentDurableTaskRef(task)], controller.signal, observe);
  await vi.advanceTimersByTimeAsync(0);
  expect(observe).toHaveBeenLastCalledWith(currentDurableTaskRef(task), {kind: "failed", reason: "invalid"});
  await vi.advanceTimersByTimeAsync(500);
  expect(observe).toHaveBeenLastCalledWith(currentDurableTaskRef(task), {kind: "failed", reason: "invalid"});
  await vi.advanceTimersByTimeAsync(1000);
  expect(observe).toHaveBeenLastCalledWith(currentDurableTaskRef(task), {kind: "failed", reason: "unreachable"});
  await vi.advanceTimersByTimeAsync(2000);
  await loading;
  expect(observe).toHaveBeenLastCalledWith(currentDurableTaskRef(task), {kind: "ready", value: detail(task)});
  expect(network).toHaveBeenCalledTimes(4);
});

it("does not retry access or missing responses and cancels pending recovery on scope disposal", async () => {
  vi.useFakeTimers();
  const network = vi.fn<typeof fetch>().mockResolvedValueOnce(new Response(null, {status: 403}))
    .mockResolvedValueOnce(new Response(null, {status: 404})).mockResolvedValueOnce(new Response(null, {status: 503}));
  vi.stubGlobal("fetch", network);
  const controller = new AbortController();
  const observe = vi.fn();
  await loadDurableTaskDetails("workspace", "fleet", DURABLE_TASK_IDS.slice(0, 2).map(id => currentDurableTaskRef(summary(id))), controller.signal, observe);
  expect(observe).toHaveBeenCalledWith(currentDurableTaskRef(summary(DURABLE_TASK_IDS[0])), {kind: "failed", reason: "access"});
  expect(observe).toHaveBeenCalledWith(currentDurableTaskRef(summary(DURABLE_TASK_IDS[1])), {kind: "failed", reason: "missing"});
  const pending = loadDurableTaskDetails("workspace", "fleet", [currentDurableTaskRef(summary())], controller.signal, observe);
  await vi.advanceTimersByTimeAsync(0);
  controller.abort();
  await pending;
  await vi.advanceTimersByTimeAsync(5000);
  expect(network).toHaveBeenCalledTimes(3);
});

it("asks again for each failed detail until it answers, without repeating successful peers", async () => {
  vi.useFakeTimers(); vi.setSystemTime(0); vi.spyOn(Math, "random").mockReturnValue(0);
  const attempts: number[] = [];
  const network = vi.fn<typeof fetch>().mockImplementation(async input => {
    const path = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
    if (path.endsWith(DURABLE_TASK_IDS[1])) return Response.json(detail(summary(DURABLE_TASK_IDS[1])));
    attempts.push(Date.now());
    return attempts.length <= 8 ? new Response(null, {status: 503}) : Response.json(detail(summary()));
  });
  vi.stubGlobal("fetch", network);
  const observe = vi.fn();
  const pending = loadDurableTaskDetails("workspace", "fleet", DURABLE_TASK_IDS.slice(0, 2).map(id => currentDurableTaskRef(summary(id))), new AbortController().signal, observe);
  await vi.advanceTimersByTimeAsync(82_499);
  expect(observe).toHaveBeenLastCalledWith(currentDurableTaskRef(summary()), {kind: "failed", reason: "unreachable"});
  await vi.advanceTimersByTimeAsync(1); await pending;
  expect(attempts).toEqual([0, 500, 1500, 3500, 7500, 15_000, 22_500, 52_500, 82_500]);
  expect(network).toHaveBeenCalledTimes(10);
  expect(observe).toHaveBeenLastCalledWith(currentDurableTaskRef(summary()), {kind: "ready", value: detail(summary())});
  expect(observe).toHaveBeenCalledWith(currentDurableTaskRef(summary(DURABLE_TASK_IDS[1])), {kind: "ready", value: detail(summary(DURABLE_TASK_IDS[1]))});
});
