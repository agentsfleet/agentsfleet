// Organization remote HTTPS MCP servers (`agentsfleet mcp ...`).

import { aiAppsEffect } from "../../commands/mcp/ai-apps.ts";
import { Argument, Command, Flag } from "effect/cli";
import {
  mcpAddEffect,
  mcpListEffect,
  mcpProbeEffect,
  mcpRemoveEffect,
  mcpSetEnabledEffect,
} from "../../commands/mcp/mcp.ts";
import { METAVAR, opt, VERB, workspaceFlag } from "./flags.ts";
import { guardedHandler } from "./guarded-handler.ts";

const mcpTargetArgument = Argument.String("server").pipe(
  Argument.withDescription("MCP server slug or ID"),
);

const mcpSlugArgument = Argument.String("slug").pipe(
  Argument.withDescription("1–64 lowercase letters, digits or hyphens. Start and end with a letter or digit."),
);

const mcpUrlFlag = Flag.String("url").pipe(
  Flag.withDescription("Public HTTPS endpoint URL for this MCP server"),
  Flag.withMetavar(METAVAR.url),
);

const mcpDisplayNameFlag = Flag.String("name").pipe(
  Flag.withDescription("Display name shown in the dashboard"),
  Flag.withMetavar(METAVAR.label),
  Flag.optional,
);

const mcpAuthKindFlag = Flag.String("auth-kind").pipe(
  Flag.withDescription("Authentication mode: none, bearer_secret, or header_secret"),
  Flag.withMetavar(METAVAR.name),
  Flag.optional,
);

const mcpCredentialFlag = Flag.String("credential").pipe(
  Flag.withDescription("Write-only bearer token or header value (pass @- to read from stdin)"),
  Flag.withMetavar(METAVAR.name),
  Flag.optional,
);

const mcpHeaderFlag = Flag.String("header").pipe(
  Flag.withDescription("Custom HTTP header name when --auth-kind is header_secret"),
  Flag.withMetavar(METAVAR.name),
  Flag.optional,
);

const mcpDisabledFlag = Flag.Boolean("disabled").pipe(
  Flag.withDescription("Register the MCP server disabled so fleets do not load it yet"),
  Flag.withDefault(false),
);

const mcpListCommand = Command.make(VERB.list, { workspace: workspaceFlag }).pipe(
  Command.withDescription("List remote MCP servers in this organization"),
  guardedHandler(({ workspace }) => mcpListEffect(opt(workspace))),
);

const mcpAddCommand = Command.make("add", {
  slug: mcpSlugArgument,
  url: mcpUrlFlag,
  name: mcpDisplayNameFlag,
  authKind: mcpAuthKindFlag,
  credential: mcpCredentialFlag,
  header: mcpHeaderFlag,
  disabled: mcpDisabledFlag,
  workspace: workspaceFlag,
}).pipe(
  Command.withDescription("Connect a remote HTTPS MCP server to this organization"),
  guardedHandler(({ slug, url, name, authKind, credential, header, disabled, workspace }) =>
    mcpAddEffect({
      slug,
      url,
      displayName: opt(name),
      authKind: opt(authKind),
      token: opt(credential),
      header: opt(header),
      disabled,
      workspace: opt(workspace),
    }),
  ),
);

const mcpEnableCommand = Command.make("enable", {
  server: mcpTargetArgument,
  workspace: workspaceFlag,
}).pipe(
  Command.withDescription("Enable an organization MCP server for all fleets"),
  guardedHandler(({ server, workspace }) => mcpSetEnabledEffect(server, true, opt(workspace))),
);

const mcpDisableCommand = Command.make("disable", {
  server: mcpTargetArgument,
  workspace: workspaceFlag,
}).pipe(
  Command.withDescription("Disable an organization MCP server without deleting it"),
  guardedHandler(({ server, workspace }) => mcpSetEnabledEffect(server, false, opt(workspace))),
);

const mcpRemoveCommand = Command.make("remove", {
  server: mcpTargetArgument,
  workspace: workspaceFlag,
}).pipe(
  Command.withDescription("Remove a remote MCP server from this organization"),
  guardedHandler(({ server, workspace }) => mcpRemoveEffect(server, opt(workspace))),
);

const mcpProbeCommand = Command.make("probe", {
  server: mcpTargetArgument,
  workspace: workspaceFlag,
}).pipe(
  Command.withDescription("Test connection and list advertised tools for an MCP server"),
  guardedHandler(({ server, workspace }) => mcpProbeEffect(server, opt(workspace))),
);

export const mcpCommand = () =>
  Command.make("mcp").pipe(
    Command.withDescription("Give your fleets tools from other MCP servers. To use your fleets in an AI app, run agentsfleet ai-apps."),
    Command.withSubcommands([
      mcpListCommand,
      mcpAddCommand,
      mcpEnableCommand,
      mcpDisableCommand,
      mcpRemoveCommand,
      mcpProbeCommand,
    ]),
  );

export const aiAppsCommand = () => Command.make("ai-apps", {
  app: Argument.String("app").pipe(
    Argument.withDescription("claude, claude-code, grok-build, chatgpt, vscode or other"),
    Argument.optional,
  ),
}).pipe(
  Command.withDescription("Use your fleets in an AI app. Print the server URL or setup for one app."),
  guardedHandler(({ app }) => aiAppsEffect(opt(app))),
);
