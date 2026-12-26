// `agentsfleet mcp list|add|enable|disable|remove|probe` — organization remote
// HTTPS MCP servers.

import { Effect } from "effect";
import { HTTP_METHOD } from "../../constants/http-method.ts";
import { ValidationError, type CliError } from "../../errors/index.ts";
import {
  HEADER_IF_MATCH,
  tenantMcpServerPath,
  tenantMcpServerProbePath,
  tenantMcpServersPath,
} from "../../lib/api-paths.ts";
import { isValidId } from "../../lib/id.ts";
import { STATUS_TONES } from "../../output/format.ts";
import { CliConfig } from "../../services/config.ts";
import { Credentials } from "../../services/credentials.ts";
import { HttpClient } from "../../services/http-client.ts";
import { OUTPUT_FORMAT, Output } from "../../services/output.ts";
import { Stdin } from "../../services/stdin.ts";
import { Workspaces } from "../../services/workspaces.ts";
import {
  resolveAuthToken,
  resolveWorkspaceId,
  WORKSPACE_FLAG,
} from "../workspace/guards.ts";

export type McpServerRow = {
  readonly id: string;
  readonly slug: string;
  readonly display_name: string;
  readonly endpoint_url: string;
  readonly auth_kind: string;
  readonly has_token: boolean;
  readonly auth_header: string | null;
  readonly enabled: boolean;
  readonly cached_tool_count: number;
  readonly last_probed_at: string | null;
  readonly last_probe_error: string | null;
  readonly etag: string;
  readonly created_at: string;
  readonly updated_at: string;
};

interface McpServersListResponse {
  readonly items?: ReadonlyArray<McpServerRow>;
}

export type McpProbeToolRow = {
  readonly name: string;
  readonly description: string;
};

export type McpProbeResult = {
  readonly ok: boolean;
  readonly tool_count: number;
  readonly tools: ReadonlyArray<McpProbeToolRow>;
  readonly latency_ms: number;
  readonly error: string | null;
};

export interface McpAddInput {
  readonly slug: string;
  readonly url: string;
  readonly displayName?: string | undefined;
  readonly authKind?: string | undefined;
  readonly token?: string | undefined;
  readonly header?: string | undefined;
  readonly disabled?: boolean | undefined;
  readonly workspace?: string | undefined;
}

// The characters of a slug. How long one may be is the daemon's to say.
const SLUG_RE = /^[a-z0-9-]+$/;
const AUTH_KINDS = new Set(["none", "bearer_secret", "header_secret"]);
const STDIN_SENTINEL = "@-";

type McpDeps = CliConfig | Credentials | HttpClient | Output | Workspaces;
type McpAddDeps = McpDeps | Stdin;

const optionalWorkspaceId = (
  workspace: string | undefined,
): Effect.Effect<string | undefined, CliError, CliConfig | Credentials | HttpClient | Workspaces> =>
  workspace
    ? resolveWorkspaceId(workspace, WORKSPACE_FLAG)
    : Effect.succeed(undefined);

const resolveServer = (
  wsId: string | undefined,
  slugOrId: string,
): Effect.Effect<McpServerRow, CliError, CliConfig | Credentials | HttpClient> =>
  Effect.gen(function* () {
    const http = yield* HttpClient;
    const token = yield* resolveAuthToken;
    const target = slugOrId.trim();
    if (!target) {
      return yield* Effect.fail(
        new ValidationError({
          detail: "MCP server slug or id is required",
          suggestion: "run `agentsfleet mcp list` to see configured servers",
        }),
      );
    }
    if (isValidId(target)) {
      return yield* http.request<McpServerRow>({
        path: tenantMcpServerPath(target, wsId),
        token,
      });
    }
    const res = yield* http.request<McpServersListResponse>({
      path: tenantMcpServersPath(wsId),
      token,
    });
    const items = Array.isArray(res.items) ? res.items : [];
    const found = items.find((item) => item.slug === target);
    if (!found) {
      return yield* Effect.fail(
        new ValidationError({
          detail: `MCP server "${target}" was not found in this organization`,
          suggestion: "run `agentsfleet mcp list` to see configured servers",
        }),
      );
    }
    return found;
  });

export const mcpListEffect = (
  workspace?: string,
): Effect.Effect<void, CliError, McpDeps> =>
  Effect.gen(function* () {
    const output = yield* Output;
    const http = yield* HttpClient;
    const token = yield* resolveAuthToken;
    const wsId = yield* optionalWorkspaceId(workspace);
    const res = yield* http.request<McpServersListResponse>({
      path: tenantMcpServersPath(wsId),
      token,
    });
    const items = Array.isArray(res.items) ? res.items : [];
    if (output.format !== OUTPUT_FORMAT.text) {
      yield* output.success("MCP servers", items);
      return;
    }
    if (items.length === 0) {
      yield* output.info("no MCP servers configured");
      return;
    }
    yield* output.printEntityTable(
      {
        name: { key: "display_name", label: "NAME" },
        id: { key: "slug" },
        domain: [
          { key: "state", label: "STATE", tones: STATUS_TONES },
          { key: "tools", label: "TOOLS" },
          { key: "endpoint_url", label: "ENDPOINT" },
        ],
        ageKey: "updated_at",
      },
      items.map((item) => ({
        display_name: item.display_name,
        slug: item.slug,
        state: item.enabled ? "enabled" : "disabled",
        tools: String(item.cached_tool_count),
        endpoint_url: item.endpoint_url,
        updated_at: item.updated_at,
      })),
    );
  });

export const mcpAddEffect = (
  input: McpAddInput,
): Effect.Effect<void, CliError, McpAddDeps> =>
  Effect.gen(function* () {
    const slug = input.slug.trim();
    if (!SLUG_RE.test(slug)) {
      return yield* Effect.fail(
        new ValidationError({
          detail: "slug must be lowercase letters, digits, or hyphens",
          suggestion: "usage: agentsfleet mcp add <slug> --url https://...",
        }),
      );
    }
    const endpointUrl = input.url.trim();
    if (!endpointUrl.startsWith("https://")) {
      return yield* Effect.fail(
        new ValidationError({
          detail: "MCP endpoint URL must start with https://",
          suggestion: "pass a public HTTPS MCP server URL with --url",
        }),
      );
    }
    const rawToken = input.token === STDIN_SENTINEL
      ? (yield* (yield* Stdin).readAll()).trim()
      : input.token?.trim();
    const authKind =
      input.authKind?.trim() ??
      (input.header ? "header_secret" : rawToken ? "bearer_secret" : "none");
    if (!AUTH_KINDS.has(authKind)) {
      return yield* Effect.fail(
        new ValidationError({
          detail: "auth-kind must be none, bearer_secret, or header_secret",
          suggestion: "omit --auth-kind or pass none, bearer_secret, or header_secret",
        }),
      );
    }
    if (authKind === "none" && rawToken) {
      return yield* Effect.fail(
        new ValidationError({
          detail: "auth-kind none cannot be combined with --credential",
          suggestion: "omit --credential or use --auth-kind bearer_secret / header_secret",
        }),
      );
    }
    if (authKind !== "none" && !rawToken) {
      return yield* Effect.fail(
        new ValidationError({
          detail: `${authKind} requires --credential <value> (or --credential=@- for stdin)`,
          suggestion: "pass the server token with --credential=@- piped from stdin",
        }),
      );
    }
    if (authKind === "header_secret" && !input.header?.trim()) {
      return yield* Effect.fail(
        new ValidationError({
          detail: "header_secret requires --header <header-name>",
          suggestion: "pass a custom header name such as --header X-API-Key",
        }),
      );
    }

    const output = yield* Output;
    const http = yield* HttpClient;
    const authToken = yield* resolveAuthToken;
    const wsId = yield* optionalWorkspaceId(input.workspace);
    const created = yield* http.request<McpServerRow>({
      method: HTTP_METHOD.post,
      path: tenantMcpServersPath(wsId),
      token: authToken,
      body: {
        slug,
        display_name: input.displayName?.trim() || slug,
        endpoint_url: endpointUrl,
        auth_kind: authKind,
        token: authKind === "none" ? null : (rawToken ?? null),
        auth_header: input.header?.trim() ?? null,
        enabled: !input.disabled,
      },
    });
    yield* output.success(`Added MCP server ${created.slug}`, created);
  });

export const mcpSetEnabledEffect = (
  slugOrId: string,
  enabled: boolean,
  workspace?: string,
): Effect.Effect<void, CliError, McpDeps> =>
  Effect.gen(function* () {
    const output = yield* Output;
    const http = yield* HttpClient;
    const token = yield* resolveAuthToken;
    const wsId = yield* optionalWorkspaceId(workspace);
    const current = yield* resolveServer(wsId, slugOrId);
    const updated = yield* http.request<McpServerRow>({
      method: HTTP_METHOD.patch,
      path: tenantMcpServerPath(current.id, wsId),
      token,
      headers: { [HEADER_IF_MATCH]: current.etag },
      body: { enabled },
    });
    const verb = enabled ? "Enabled" : "Disabled";
    yield* output.success(`${verb} MCP server ${updated.slug}`, updated);
  });

export const mcpRemoveEffect = (
  slugOrId: string,
  workspace?: string,
): Effect.Effect<void, CliError, McpDeps> =>
  Effect.gen(function* () {
    const output = yield* Output;
    const http = yield* HttpClient;
    const token = yield* resolveAuthToken;
    const wsId = yield* optionalWorkspaceId(workspace);
    const current = yield* resolveServer(wsId, slugOrId);
    yield* http.request<void>({
      method: HTTP_METHOD.delete,
      path: tenantMcpServerPath(current.id, wsId),
      token,
    });
    yield* output.success(`Removed MCP server ${current.slug}`, {
      id: current.id,
      slug: current.slug,
      removed: true,
    });
  });

export const mcpProbeEffect = (
  slugOrId: string,
  workspace?: string,
): Effect.Effect<void, CliError, McpDeps> =>
  Effect.gen(function* () {
    const output = yield* Output;
    const http = yield* HttpClient;
    const token = yield* resolveAuthToken;
    const wsId = yield* optionalWorkspaceId(workspace);
    const current = yield* resolveServer(wsId, slugOrId);
    const result = yield* http.request<McpProbeResult>({
      method: HTTP_METHOD.post,
      path: tenantMcpServerProbePath(current.id, wsId),
      token,
    });
    if (output.format !== OUTPUT_FORMAT.text) {
      yield* output.success(`Probed MCP server ${current.slug}`, result);
      return;
    }
    yield* output.success(
      `Probed ${current.slug}: ${result.tool_count} tool(s) in ${result.latency_ms}ms`,
      result,
    );
  });
