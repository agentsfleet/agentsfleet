// Runner enrollment: private records, lost replies and repeated pages.

import { describe, expect, spyOn, test } from "bun:test";
import { chmod, stat, symlink, writeFile } from "node:fs/promises";
import { enroll, privateFile } from "./bootstrap";
import { DECISION_ID, fakeFetch, fakeRequest, installHooks, LOCAL_API, root } from "./bootstrap.fixture";

installHooks();

describe("runner enrollment", () => {
  test("runner records must be private owned regular files", async () => {
    const file = `${root}/runner.json`;
    const link = `${file}.link`;
    await writeFile(file, "{}", { mode: 0o600 });
    await privateFile(file);
    await symlink(file, link);
    await expect(privateFile(link)).rejects.toThrow(/private, owned/);
    await chmod(file, 0o644);
    await expect(privateFile(file)).rejects.toThrow(/private, owned/);
    await expect(privateFile(root)).rejects.toThrow(/private, owned/);
  });

  test("runner response loss and older enrollment never create duplicates", async () => {
    const file = `${root}/runner.json`;
    const namespace = "wt_1234abcd";
    let writes = 0;
    await expect(enroll(fakeRequest((method) => {
      if (method === "GET") return { items: [], next_cursor: null };
      writes++;
      throw new Error("reply lost");
    }), LOCAL_API, namespace, file, DECISION_ID)).rejects.toThrow(/reply lost/);
    expect(await Bun.file(file).exists()).toBe(false);
    await expect(enroll(fakeRequest(() => expect.unreachable("ambiguous enrollment must not repeat")),
      LOCAL_API, namespace, file, DECISION_ID)).rejects.toThrow(/unfinished/);
    expect(writes).toBe(1);
    const pages: string[] = [];
    await expect(enroll(fakeRequest((method, path) => {
      expect(method).toBe("GET");
      pages.push(path);
      return pages.length === 1 ? { items: [{ host_id: "another-host" }], next_cursor: "older/page" }
        : { items: [{ host_id: `local-acceptance-${namespace}` }], next_cursor: null };
    }), LOCAL_API, namespace, `${file}.orphan`, DECISION_ID)).rejects.toThrow(/already registered/);
    expect(pages).toEqual(["/v1/admin/runners", "/v1/admin/runners?starting_after=older%2Fpage"]);
    expect(await Bun.file(`${file}.orphan`).exists()).toBe(false);
  });

  test("untrusted or repeated runner pages refuse before enrollment", async () => {
    const file = `${root}/runner.json`;
    for (const page of [{ items: [] }, { items: [{ host_id: null }], next_cursor: null }, { items: [], next_cursor: "" }]) {
      const attempt = enroll(fakeRequest((method) => {
        expect(method).toBe("GET");
        return page;
      }), LOCAL_API, "wt_test", file, DECISION_ID);
      await expect(attempt).rejects.toBeInstanceOf(Error);
      await expect(attempt).rejects.toMatchObject({ name: "ZodError" });
      expect(await Bun.file(`${file}.enrolling`).exists()).toBe(false);
      expect(await Bun.file(file).exists()).toBe(false);
    }
    await expect(enroll(fakeRequest((method) => {
      expect(method).toBe("GET");
      return { items: [], next_cursor: "repeated" };
    }), LOCAL_API, "wt_test", file, DECISION_ID)).rejects.toThrow(/repeated a cursor/);
    expect(await Bun.file(`${file}.enrolling`).exists()).toBe(false);
    expect(await Bun.file(file).exists()).toBe(false);
  });

  test("runner record is atomic private and reused", async () => {
    const file = `${root}/runner.json`;
    const registration = { runner_id: "01900000-0000-7000-8000-000000000001", runner_token: "agt_r_test_only" };
    let writes = 0;
    const request = fakeRequest(async (method, _path, body) => {
      expect(await Bun.file(file).exists()).toBe(false);
      if (method === "GET") return { items: [], next_cursor: null };
      expect(await Bun.file(`${file}.enrolling`).exists()).toBe(true);
      // The task goal check runs only for a runner that names a decision model,
      // and the daemon refuses any tier but the engine's the runner boots.
      expect(body).toMatchObject({ assigned_policy: { decision_model_id: DECISION_ID, sandbox_tier: "firecracker", network_policy: "allow_all" } });
      writes++;
      return registration;
    });
    await enroll(request, LOCAL_API, "wt_1234abcd", file, DECISION_ID);
    expect(await Bun.file(file).json()).toEqual(registration);
    expect((await stat(file)).mode & 0o777).toBe(0o600);
    expect(await Bun.file(`${file}.enrolling`).exists()).toBe(false);
    expect(await Bun.file(`${file}.new`).exists()).toBe(false);
    let policy: Record<string, string> = { decision_model_id: DECISION_ID };
    const verify = spyOn(globalThis, "fetch").mockImplementation(fakeFetch(async (url) => {
      expect(url).toBe(`${LOCAL_API}/v1/runners/me`);
      return Response.json({ assigned_policy: policy });
    }));
    const reuse = () => enroll(fakeRequest(() => expect.unreachable("existing runner must not enroll again")),
      LOCAL_API, "wt_1234abcd", file, DECISION_ID);
    await reuse();
    expect(verify).toHaveBeenCalledTimes(1);
    expect(writes).toBe(1);
    // A runner enrolled before the goal check, or with another model, is refused rather than reported ready.
    policy = {};
    await expect(reuse()).rejects.toThrow(/task goal check/);
    policy = { decision_model_id: "01900000-0000-7000-8000-0000000000ff" };
    await expect(reuse()).rejects.toThrow(/task goal check/);
  });
});
