import { describe, test, expect } from "bun:test";

import { runCli } from "../src/cli.ts";
import { loadWorkspaces } from "../src/lib/state.ts";
import { bufferStream, withAuthedStateDir, cliEnv } from "./helpers-cli-state.ts";
import { withMockApi, jsonResponse, type MockRoutes } from "./helpers-mock-api.ts";

const OWN_WS = "01900000-0000-7000-8000-0000000c0a01";
const JOINED_WS = "01900000-0000-7000-8000-0000000c0a02";
const OWN_TENANT = "01900000-0000-7000-8000-0000000c0b01";
const JOINED_TENANT = "01900000-0000-7000-8000-0000000c0b02";
const ANA_ID = "01900000-0000-7000-8000-0000000c0c01";
const BOB_ID = "01900000-0000-7000-8000-0000000c0c02";
const INVITE_ID = "01900000-0000-7000-8000-0000000c0d01";
const MEMBERS = "GET /v1/tenants/me/members";

const MEMBER_ROWS = [
  { user_id: ANA_ID, email: "ana@example.com", display_name: "Ana", role: "owner", joined_at: "2026-11-01T00:00:00Z" },
  { user_id: BOB_ID, email: "bob@example.com", display_name: null, role: "member", joined_at: "2026-12-01T00:00:00Z" },
];
const membersRoute = (): MockRoutes => ({
  [MEMBERS]: () => jsonResponse(200, { items: MEMBER_ROWS, total: null, next_cursor: null }),
});

const problem = (status: number, code: string, userMessage: string) =>
  jsonResponse(status, { type: "about:blank", title: "refused", status, code, detail: code, user_message: userMessage });

const authed = <T>(fn: () => Promise<T>): Promise<T> =>
  withAuthedStateDir({ workspaceId: OWN_WS, sessionId: "sess_members" }, fn);

const run = async (apiUrl: string, args: string[]) => {
  const out = bufferStream();
  const err = bufferStream();
  const code = await runCli(args, {
    stdout: out.stream,
    stderr: err.stream,
    env: cliEnv({ AGENTSFLEET_API_URL: apiUrl }),
  });
  return { code, out: out.read(), err: err.read() };
};

const said = (calls: { method: string; path: string }[]) => calls.map((c) => `${c.method} ${c.path}`);

describe("members list and show", () => {
  test("members_list_prints_each_member_and_their_role", async () => {
    await authed(() =>
      withMockApi(membersRoute(), async (apiUrl) => {
        const text = await run(apiUrl, ["members", "list"]);
        expect(text.code).toBe(0);
        for (const expected of ["ana@example.com", "bob@example.com", "owner", "member"]) {
          expect(text.out).toContain(expected);
        }
        const json = await run(apiUrl, ["members", "list", "--json"]);
        expect(json.code).toBe(0);
        expect(JSON.parse(json.out).items).toEqual(MEMBER_ROWS);
      }),
    );
  });

  test("members_show_finds_a_member_by_email_or_user_id", async () => {
    await authed(() =>
      withMockApi(membersRoute(), async (apiUrl) => {
        const byEmail = await run(apiUrl, ["members", "show", " Bob@Example.com ", "--json"]);
        const byId = await run(apiUrl, ["members", "show", BOB_ID, "--json"]);
        expect(byEmail.code).toBe(0);
        expect(byId.code).toBe(0);
        expect(JSON.parse(byEmail.out).user_id).toBe(BOB_ID);
        expect(JSON.parse(byId.out)).toEqual(JSON.parse(byEmail.out));
      }),
    );
  });

  test("members_show_and_delete_refuse_an_unknown_member_without_a_write", async () => {
    await authed(() =>
      withMockApi(membersRoute(), async (apiUrl, calls) => {
        for (const verb of ["show", "delete"]) {
          const refused = await run(apiUrl, ["members", verb, "nobody@example.com"]);
          expect(refused.code).toBe(4);
          expect(refused.err).toContain("agentsfleet members list");
        }
        expect(said(calls)).toEqual([MEMBERS, MEMBERS]);
      }),
    );
  });

  test("members_show_prints_one_member_and_an_empty_account_says_so", async () => {
    await authed(() =>
      withMockApi(membersRoute(), async (apiUrl) => {
        const shown = await run(apiUrl, ["members", "show", "ana@example.com"]);
        expect(shown.code).toBe(0);
        for (const expected of ["ana@example.com", "Ana", "owner", ANA_ID]) {
          expect(shown.out).toContain(expected);
        }
      }),
    );
    await authed(() =>
      withMockApi({ [MEMBERS]: () => jsonResponse(200, { items: [] }) }, async (apiUrl) => {
        const empty = await run(apiUrl, ["members", "list"]);
        expect(empty.code).toBe(0);
        expect(empty.out + empty.err).toContain("no members found");
      }),
    );
  });

  test("a_blank_member_or_email_is_refused_without_a_request", async () => {
    await authed(() =>
      withMockApi(membersRoute(), async (apiUrl, calls) => {
        for (const args of [["members", "show", "  "], ["members", "delete", " "], ["members", "invite", " "]]) {
          const refused = await run(apiUrl, args);
          expect(refused.code).toBe(4);
        }
        expect(calls).toEqual([]);
      }),
    );
  });

  test("members_list_as_a_member_reads_the_callers_own_account", async () => {
    // The current workspace is one in an account the caller joined; the list
    // still asks for the caller's own account, which `tenants/me` resolves.
    await withAuthedStateDir({ workspaceId: JOINED_WS, sessionId: "sess_members" }, () =>
      withMockApi(membersRoute(), async (apiUrl, calls) => {
        const listed = await run(apiUrl, ["members", "list"]);
        expect(listed.code).toBe(0);
        expect(said(calls)).toEqual([MEMBERS]);
      }),
    );
  });
});

describe("members invite", () => {
  test("members_invite_prints_the_link_and_expiry", async () => {
    await authed(async () => {
      let posted: string | null = null;
      const routes: MockRoutes = {
        "POST /v1/tenants/me/invites": (_req, _url, body) => {
          posted = body;
          return jsonResponse(201, {
            id: INVITE_ID,
            email: "cy@example.com",
            role: "member",
            expires_at: "2026-12-11T00:00:00Z",
            created_at: "2026-12-04T00:00:00Z",
            link: `https://app.example.test/invites/${INVITE_ID}`,
            email_status: "sent",
            email_sent_at: "2026-12-04T00:00:05Z",
          });
        },
      };
      await withMockApi(routes, async (apiUrl) => {
        const invited = await run(apiUrl, ["members", "invite", "cy@example.com"]);
        expect(invited.code).toBe(0);
        expect(JSON.parse(posted ?? "{}")).toEqual({ email: "cy@example.com" });
        expect(invited.out).toContain(`/invites/${INVITE_ID}`);
        expect(invited.out).toContain("2026-12-11");
        const json = await run(apiUrl, ["members", "invite", "cy@example.com", "--json"]);
        expect(json.code).toBe(0);
        expect(JSON.parse(json.out).link).toBe(`https://app.example.test/invites/${INVITE_ID}`);
        expect(JSON.parse(json.out).email_sent_at).toBe("2026-12-04T00:00:05Z");
      });
    });
  });

  test("members_invite_shows_the_servers_refusal", async () => {
    for (const [status, code, message] of [
      [400, "UZ-REQ-001", "That address cannot receive an invite."],
      [409, "UZ-INV-003", "That person already has an invite or is a member."],
    ] as const) {
      await authed(() =>
        withMockApi({ "POST /v1/tenants/me/invites": () => problem(status, code, message) }, async (apiUrl) => {
          const refused = await run(apiUrl, ["members", "invite", "cy@example.com"]);
          expect(refused.code).toBe(3);
          expect(refused.err).toContain(message);
        }),
      );
    }
  });
});

describe("members delete", () => {
  test("members_delete_removes_by_email", async () => {
    await authed(() =>
      withMockApi(
        { ...membersRoute(), [`DELETE /v1/tenants/me/members/${BOB_ID}`]: () => new Response(null, { status: 204 }) },
        async (apiUrl, calls) => {
          const removed = await run(apiUrl, ["members", "delete", "bob@example.com"]);
          expect(removed.code).toBe(0);
          expect(said(calls)).toEqual([MEMBERS, `DELETE /v1/tenants/me/members/${BOB_ID}`]);
          expect(removed.out).toContain("bob@example.com removed from your account");
        },
      ),
    );
  });

  test("members_delete_shows_the_last_owner_refusal", async () => {
    const message = "You are the account's last owner.";
    await authed(() =>
      withMockApi(
        { ...membersRoute(), [`DELETE /v1/tenants/me/members/${ANA_ID}`]: () => problem(409, "UZ-INV-004", message) },
        async (apiUrl) => {
          const refused = await run(apiUrl, ["members", "delete", "ana@example.com"]);
          expect(refused.code).toBe(3);
          expect(refused.err).toContain(message);
        },
      ),
    );
  });
});

describe("members accept", () => {
  const workspacePage = () =>
    jsonResponse(200, {
      tenant_id: OWN_TENANT,
      items: [
        { id: JOINED_WS, name: "theirs", created_at: "2026-11-01T00:00:00Z", account: { tenant_id: JOINED_TENANT } },
        { id: OWN_WS, name: "mine", created_at: "2026-12-01T00:00:00Z", account: { tenant_id: OWN_TENANT } },
      ],
      total: null,
      next_cursor: null,
    });
  const acceptRoutes = (): MockRoutes => ({
    [`POST /v1/users/me/invites/${INVITE_ID}/accept`]: () =>
      jsonResponse(200, { tenant_id: JOINED_TENANT, workspace_ids: [JOINED_WS] }),
    "GET /v1/tenants/me/workspaces": workspacePage,
  });

  test("members_accept_takes_a_link_or_id_and_refreshes_the_local_list", async () => {
    for (const invite of [`https://app-dev.agentsfleet.net/invites/${INVITE_ID}/`, `https://app.example.test/invites/${INVITE_ID}?from=mail#top`, INVITE_ID]) {
      await authed(() =>
        withMockApi(acceptRoutes(), async (apiUrl, calls) => {
          const accepted = await run(apiUrl, ["members", "accept", invite]);
          expect(accepted.code).toBe(0);
          expect(accepted.out).toContain(`agentsfleet workspace use ${JOINED_WS}`);
          expect(said(calls)).toEqual([
            `POST /v1/users/me/invites/${INVITE_ID}/accept`,
            "GET /v1/tenants/me/workspaces",
          ]);
          // The joined workspace sorts first; the person's own stays current.
          const saved = await loadWorkspaces(process.env);
          expect(saved.current_workspace_id).toBe(OWN_WS);
          expect(saved.items.map((item) => item.workspace_id)).toEqual([JOINED_WS, OWN_WS]);
          const used = await run(apiUrl, ["workspace", "use", JOINED_WS]);
          expect(used.code).toBe(0);
          const json = await run(apiUrl, ["members", "accept", invite, "--json"]);
          expect(json.code).toBe(0);
          expect(JSON.parse(json.out).workspace_ids).toEqual([JOINED_WS]);
        }),
      );
    }
  });

  test("members_accept_refuses_a_malformed_invite_without_a_request", async () => {
    await authed(() =>
      withMockApi(acceptRoutes(), async (apiUrl, calls) => {
        for (const invite of [
          "not-an-id",
          `https://x.example/fleets/${INVITE_ID}`,
          "https://x.example/invites/not-a-uuid",
          `https://x.example/invites/${INVITE_ID}/extra`,
        ]) {
          const refused = await run(apiUrl, ["members", "accept", invite]);
          expect(refused.code).toBe(4);
        }
        expect(calls).toEqual([]);
      }),
    );
  });

  test("members_accept_shows_a_mismatched_email_and_a_dead_invite", async () => {
    for (const [status, code, message] of [
      [403, "UZ-INV-002", "This invite was sent to another address."],
      [404, "UZ-INV-001", "This invite has expired or was revoked."],
    ] as const) {
      await authed(() =>
        withMockApi(
          { [`POST /v1/users/me/invites/${INVITE_ID}/accept`]: () => problem(status, code, message) },
          async (apiUrl) => {
            const refused = await run(apiUrl, ["members", "accept", INVITE_ID]);
            expect(refused.code).toBe(3);
            expect(refused.err).toContain(message);
          },
        ),
      );
    }
  });

  test("members_accept_names_itself_to_retry_a_failed_refresh", async () => {
    await authed(() =>
      withMockApi(
        {
          ...acceptRoutes(),
          "GET /v1/tenants/me/workspaces": () => problem(503, "UZ-INTERNAL-001", "The service is unavailable."),
        },
        async (apiUrl) => {
          const accepted = await run(apiUrl, ["members", "accept", INVITE_ID]);
          expect(accepted.code).toBe(0);
          expect(accepted.out).toContain("Joined.");
          expect(accepted.err).toContain(`agentsfleet members accept ${INVITE_ID}\` again to retry`);
        },
      ),
    );
  });
});

describe("a malformed server answer", () => {
  test("members_commands_refuse_a_malformed_server_answer", async () => {
    const cases: [string[], MockRoutes][] = [
      [["members", "list"], { [MEMBERS]: () => jsonResponse(200, { items: [{ email: "x@example.com" }] }) }],
      [["members", "invite", "cy@example.com"], { "POST /v1/tenants/me/invites": () => jsonResponse(201, { id: INVITE_ID }) }],
      [
        ["members", "invite", "cy@example.com"],
        {
          "POST /v1/tenants/me/invites": () =>
            jsonResponse(201, {
              id: INVITE_ID,
              email: "cy@example.com",
              role: "member",
              link: `https://app.example.test/invites/${INVITE_ID}`,
              expires_at: "2026-12-11T00:00:00Z",
              created_at: "2026-12-04T00:00:00Z",
              email_status: "sent",
              email_sent_at: "yesterday",
            }),
        },
      ],
      [
        ["members", "accept", INVITE_ID],
        { [`POST /v1/users/me/invites/${INVITE_ID}/accept`]: () => jsonResponse(200, { workspace_ids: [JOINED_WS] }) },
      ],
    ];
    for (const [args, routes] of cases) {
      await authed(() =>
        withMockApi(routes, async (apiUrl) => {
          const refused = await run(apiUrl, args);
          expect(refused.code).toBe(1);
          expect(refused.err).toContain("malformed");
        }),
      );
    }
  });
});
