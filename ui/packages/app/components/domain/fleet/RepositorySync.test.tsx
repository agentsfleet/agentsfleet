import { act } from "@testing-library/react";
import { expect, it } from "vitest";
import { BASE, calls, lists, page, REPO, serve } from "@/tests/helpers/fleet-lists-fixture";
import { response } from "@/tests/helpers/fleet-fixtures";
import { useFleetLists } from "./FleetListsProvider";

const path = BASE + "/repositories";
const second = {...REPO, id: "0199a801-1000-7000-8000-0000000000f9", repository: "org/web"};
const third = {...REPO, id: "0199a801-1000-7000-8000-0000000000fa", repository: "org/docs"};
const draft = (repository: string, base_branch: string | null = "main") => ({provider: "github" as const, repository, base_branch});

function reader() {
  let current!: NonNullable<ReturnType<typeof useFleetLists>>;
  function Capture() {
    current = useFleetLists()!;
    return null;
  }
  const view = page(<Capture />);
  return {
    begin: (...next: ReturnType<typeof draft>[]) => current.syncRepositories(next),
    save: async (...next: ReturnType<typeof draft>[]) => {
      let result: string | null = null;
      await act(async () => {result = await current.syncRepositories(next);});
      return result;
    },
    rows: () => current.repositories,
    reload: () => current.reload(),
    writes: () => calls.filter(call => call.path.startsWith(path) && call.method !== "GET").map(call => call.method),
    unmount: view.unmount,
  };
}

it.each([403, 409, 422, 503])("a %i adding the replacement never removes the prior checkout", async status => {
  lists();
  serve("DELETE", path + "/" + REPO.id, () => response(null, 204));
  serve("POST", path, () => response({user_message:"Not authorized"}, status));
  const r = reader();
  expect(await r.save(draft(second.repository))).toBeTruthy();
  expect(r.writes()).toEqual(["POST"]);
  expect(r.rows()).toMatchObject({kind:"ready", items:[REPO]});
});

it("finishes all additions and branch changes before removal, retaining other providers", async () => {
  const gitlab = {...third, provider:"gitlab"};
  const old = {...second, id: "0199a801-1000-7000-8000-0000000000fb", repository:"org/old"};
  lists({repositories:[REPO, old, gitlab]});
  serve("POST", path, () => response(second, 201));
  serve("PATCH", path + "/" + REPO.id, () => response({...REPO, base_branch:null}));
  serve("DELETE", path + "/" + old.id, () => response(null, 204));
  const r = reader();
  expect(await r.save(draft("ORG/App", null), draft(second.repository))).toBeNull();
  expect(r.writes()).toEqual(["POST", "PATCH", "DELETE"]);
  expect(r.rows()).toMatchObject({kind:"ready", items:[{...REPO, base_branch:null}, gitlab, second]});
});

it("refreshes after a partially accepted batch and retries only the outstanding work", async () => {
  lists();
  let count = 0;
  serve("POST", path, () => ++count === 1 ? response(second, 201) : response({user_message:"Refused"}, 422));
  let reads = 0;
  serve("GET", path, () => response({items:++reads === 1 ? [REPO] : [REPO, second]}));
  serve("DELETE", path + "/" + REPO.id, () => response(null, 204));
  const r = reader();
  expect(await r.save(draft(second.repository), draft(third.repository))).toContain("Refused");
  expect(r.writes()).toEqual(["POST", "POST"]);
  expect(r.rows()).toMatchObject({kind:"ready", items:[REPO, second]});
  serve("POST", path, () => response(third, 201));
  expect(await r.save(draft(second.repository), draft(third.repository))).toBeNull();
  expect(r.writes()).toEqual(["POST", "POST", "POST", "DELETE"]);
});

it("reads back a lost response without repeating the successful add", async () => {
  lists();
  serve("POST", path, () => { throw new Error("lost response"); });
  let reads = 0;
  serve("GET", path, () => response({items:++reads === 1 ? [REPO] : [REPO, second]}));
  const r = reader();
  expect(await r.save(draft(REPO.repository), draft(second.repository))).toBeTruthy();
  expect(r.rows()).toMatchObject({kind:"ready", items:[REPO, second]});
  expect(await r.save(draft(REPO.repository), draft(second.repository))).toBeNull();
  expect(r.writes()).toEqual(["POST"]);
});

it("leaves the unchecked repo intact if a retained branch fails to update", async () => {
  lists({repositories:[REPO, second]});
  serve("PATCH", path + "/" + REPO.id, () => response({user_message:"Unknown branch"}, 422));
  const r = reader();
  expect(await r.save(draft(REPO.repository, "missing"))).toContain("Unknown branch");
  expect(r.writes()).toEqual(["PATCH"]);
  expect(r.rows()).toMatchObject({kind:"ready", items:[REPO, second]});
});

it("reconciles a refused removal after adding a replacement", async () => {
  lists();
  serve("POST", path, () => response(second, 201));
  serve("DELETE", path + "/" + REPO.id, () => response({user_message:"Removal refused"}, 409));
  let reads = 0;
  serve("GET", path, () => response({items:++reads === 1 ? [REPO] : [REPO, second]}));
  const r = reader();
  expect(await r.save(draft(second.repository))).toContain("Removal refused");
  expect(r.writes()).toEqual(["POST", "DELETE"]);
  expect(r.rows()).toMatchObject({kind:"ready", items:[REPO, second]});
});

it("protects checkouts during a case-insensitive folder swap", async () => {
  lists();
  const r = reader();
  expect(await r.save(draft("other/APP"))).toContain("folder");
  expect(r.writes()).toEqual([]);
});

it("accepts more than 50 repositories across providers and permits an explicit removal", async () => {
  const others = Array.from({length: 49}, (_, i) => ({
    ...REPO, id: "0199a801-1000-7000-8000-" + String(i + 100).padStart(12, "0"),
    provider: "gitlab", repository: "team/r" + i,
  }));
  let serverRows = [REPO, ...others];
  lists({repositories: serverRows});
  serve("GET", path, () => response({items: serverRows}));
  serve("POST", path, () => {
    serverRows = [...serverRows, second];
    return response(second, 201);
  });
  serve("DELETE", path + "/" + REPO.id, () => {
    serverRows = serverRows.filter(row => row.id !== REPO.id);
    return response(null, 204);
  });
  serve("DELETE", path + "/" + second.id, () => {
    serverRows = serverRows.filter(row => row.id !== second.id);
    return response(null, 204);
  });
  const r = reader();
  expect(await r.save(draft(REPO.repository), draft(second.repository))).toBeNull();
  expect(r.writes()).toEqual(["POST"]);
  expect(await r.save()).toBeNull();
  expect(r.writes()).toEqual(["POST", "DELETE", "DELETE"]);
  expect(r.rows()).toMatchObject({kind: "ready", items: others});
});

it.each([[second], [{...REPO, base_branch: "hotfix"}], [REPO, second], []])(
  "stops a stale save when the server list changes (%#)", async (...items) => {
    lists();
    serve("GET", path, () => response({items}));
    const r = reader();
    expect(await r.save(draft(third.repository))).toContain("Repositories changed");
    expect(r.writes()).toEqual([]);
    expect(r.rows()).toMatchObject({kind: "ready", items});
  },
);

it("reports accepted branch changes and reconciles the remaining branches", async () => {
  lists({repositories: [REPO, second, third]});
  const updated = {...REPO, base_branch: "next"};
  serve("PATCH", path + "/" + REPO.id, () => {
    serve("GET", path, () => response({items: [third, updated, second]}));
    return response(updated);
  });
  serve("PATCH", path + "/" + second.id, () => response({user_message: "Missing branch"}, 422));
  const r = reader();
  expect(await r.save(draft(REPO.repository, "next"), draft(second.repository, "gone")))
    .toBe("Updated org/app. Missing branch");
  expect(r.writes()).toEqual(["PATCH", "PATCH"]);
  expect(r.rows()).toMatchObject({kind: "ready", items: [third, updated, second]});
});

it("requires a reload after an ambiguous write and failed reconciliation", async () => {
  lists();
  serve("POST", path, () => {
    serve("GET", path, () => response({user_message: "Offline"}, 503));
    return response({user_message: "Timed out"}, 408);
  });
  const r = reader();
  expect(await r.save(draft(second.repository))).toContain("Timed out");
  expect(r.rows()).toMatchObject({kind: "failed", message: "Offline"});
  expect(await r.save()).toContain("Reload repositories");
  expect(r.writes()).toEqual(["POST"]);
});

it("blocks overlapping saves and stops issuing writes when unmounted", async () => {
  lists();
  const pending = Promise.withResolvers<Response>();
  const start = Promise.withResolvers<void>();
  serve("POST", path, () => {start.resolve(); return pending.promise;});
  const r = reader();
  const inFlight = r.begin(draft(second.repository));
  await start.promise;
  expect(await r.save()).toContain("already in progress");
  r.unmount();
  pending.resolve(response(second, 201));
  expect(await inFlight).toBeTruthy();
  expect(r.writes()).toEqual(["POST"]);
});


it("does not duplicate an add already present in an overlapping list refresh", async () => {
  lists();
  const pending = Promise.withResolvers<Response>();
  const start = Promise.withResolvers<void>();
  serve("POST", path, () => {start.resolve(); return pending.promise;});
  const r = reader();
  const refresh = Promise.withResolvers<Response>();
  const saving = r.begin(draft(REPO.repository), draft(second.repository));
  await start.promise;
  serve("GET", path, () => refresh.promise);
  await act(async () => { r.reload(); });
  await act(async () => {
    pending.resolve(response(second, 201));
    expect(await saving).toBeNull();
  });
  await act(async () => { refresh.resolve(response({items: [REPO, second]})); });
  expect(r.rows()).toMatchObject({kind: "ready", items: [REPO, second]});
  expect(r.writes()).toEqual(["POST"]);
});
