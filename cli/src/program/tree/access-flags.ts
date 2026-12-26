// Flags and positional arguments for `fleet access` and `fleet repos`.

import { Argument, Flag } from "effect/cli";
import { ACCESS_NAMESPACES } from "../../commands/access/access.ts";
import { REPOSITORY_PROVIDERS } from "../../commands/access/repos.ts";
import { idArgument, METAVAR, textFlag } from "./flags.ts";

export const restrictionIdArgument = idArgument(
  "restriction_id",
  "Restriction ID from `agentsfleet fleet access list`",
);
export const accessResourceNameArgument = Argument.String("name").pipe(
  Argument.withDescription("Workspace app, secret, or MCP server slug to restrict"),
);
export const accessNamespaceFlag = Flag.Literals("namespace", ACCESS_NAMESPACES).pipe(
  Flag.withDescription("Resource namespace: vault (connected apps and secrets) or mcp (MCP servers)"),
  Flag.withMetavar("<vault|mcp>"),
  Flag.optional,
);
export const repositoryIdArgument = idArgument(
  "repository_id",
  "Repository ID from `agentsfleet fleet repos list`",
);
export const repositoryPathArgument = Argument.String("repository").pipe(
  Argument.withDescription("Repository path, such as owner/name"),
);
export const repositoryProviderFlag = Flag.Literals("provider", REPOSITORY_PROVIDERS).pipe(
  Flag.withDescription("Git provider (default: github)"),
  Flag.withMetavar("<github|gitlab>"),
  Flag.optional,
);
export const repositoryBaseFlag = textFlag(
  "base",
  "Base branch to check out (default: repository default branch)",
  METAVAR.name,
);
export const repositoryClearBaseFlag = Flag.Boolean("clear-base").pipe(
  Flag.withDescription("Clear the pinned base branch so future runs use the repository default"),
  Flag.withDefault(false),
);
