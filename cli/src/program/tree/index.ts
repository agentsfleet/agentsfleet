// The command tree, composed per invocation.
//
// Each domain file exports a factory rather than a command value, and this is
// the only place they meet. Building the tree is cheap and pure, so the entry
// point builds it for each run instead of sharing one module-level value
// across runs.

import { Command } from "effect/cli";
import { globalFlags } from "./global-flags.ts";
import { authCommands } from "./auth.command.ts";
import { diagnosticsCommands } from "./diagnostics.command.ts";
import { workspaceCommand, usageCommand } from "./workspace.command.ts";
import { fleetCommand } from "./fleet.command.ts";
import { modelsCommand } from "./models.command.ts";
import { secretsCommand } from "./secrets.command.ts";
import { apiKeysCommand, appsCommand } from "./access.command.ts";
import { aiAppsCommand, mcpCommand } from "./mcp.command.ts";
import { membersCommand } from "./members.command.ts";
import { platformCommand } from "./platform.command.ts";
import { removedCommands } from "./removed.command.ts";
import { tenantRunnersCommand } from "./platform-runners.command.ts";
import { UNKNOWN_VISIBILITY, listedWhen, type Visibility } from "./visibility.ts";
import { CLI_NAME } from "../../constants/rejection.ts";

// `Unknown` is the fail-closed default: no operator family is advertised, and
// neither is the tenant's `runners`, which needs a scope a platform admin grants.
export const buildCommandTree = (visibility: Visibility = UNKNOWN_VISIBILITY) => {
  const runners = tenantRunnersCommand(visibility);
  return Command.make(CLI_NAME).pipe(
    Command.withDescription("Start and talk to your fleets from the terminal"),
    Command.withSharedFlags(globalFlags),
    Command.withSubcommands([
      ...authCommands(),
      ...diagnosticsCommands(),
      workspaceCommand(),
      fleetCommand(),
      modelsCommand(),
      secretsCommand(),
      appsCommand(),
      mcpCommand(),
      aiAppsCommand(),
      apiKeysCommand(),
      membersCommand(),
      usageCommand(),
      platformCommand(visibility),
      listedWhen(runners.listed)(runners.command),
      ...removedCommands(),
    ]),
  );
};
