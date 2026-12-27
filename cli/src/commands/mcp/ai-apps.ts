import { Effect } from "effect";
import { ServerError, ValidationError } from "../../errors/index.ts";
import { HttpClient } from "../../services/http-client.ts";
import { Output, OUTPUT_FORMAT } from "../../services/output.ts";

const applications = new Map([
  ["other", "Paste this URL into your app’s remote MCP server field. For app-specific help, run agentsfleet ai-apps --help."],
  ["claude", "Open https://claude.ai/customize/connectors and add a custom connector named agentsfleet. Paste this URL."],
  ["chatgpt", "In Plugins, add a custom MCP server and paste this URL."],
  ["vscode", "Run MCP: Add Server, select HTTP and paste this URL."],
  ["claude-code", "Run this command in your terminal. Open /mcp in Claude Code and select agentsfleet, then authenticate."],
  ["cursor", "Merge this entry inside mcpServers in mcp.json. Keep existing servers. Save and enable agentsfleet."],
]);

export const aiAppsEffect = (app = "other") => Effect.gen(function* () {
  const hint = applications.get(app);
  if (!hint) return yield* Effect.fail(new ValidationError({
    detail: "Unknown AI app.", suggestion: "Choose " + [...applications.keys()].join(", ") + ".",
  }));
  const http = yield* HttpClient;
  const output = yield* Output;
  const document = yield* http.request({ path: "/.well-known/oauth-protected-resource" }).pipe(
    Effect.mapError(error => new ValidationError({
      detail: error instanceof ServerError && error.status === 404
        ? "This server publishes no AI app address." : "The CLI could not read the AI app address.",
      suggestion: "Check the API selected with --api and try again.",
    })),
  );
  const resource = document && typeof document === "object" && "resource" in document ? document.resource : null;
  if (typeof resource !== "string" || !/^https:\/\/[a-zA-Z0-9.-]+(:[0-9]+)?\/mcp$/.test(resource) ||
      !URL.canParse(resource) || new URL(resource).href !== resource ||
      new URL(resource).hostname.split(".").some(label => !label || label.startsWith("-") || label.endsWith("-"))) {
    return yield* Effect.fail(new ValidationError({
      detail: "The server published an invalid AI app address.",
      suggestion: "Ask the server administrator to check discovery.",
    }));
  }
  if (output.format !== OUTPUT_FORMAT.text) return yield* output.printJson({ resource });
  const value = app === "claude-code"
    ? `claude mcp add --scope user --transport http agentsfleet ${resource}`
    : app === "cursor" ? `"agentsfleet": {"url": "${resource}"}` : resource;
  yield* output.info(value);
  yield* output.info(hint);
  yield* output.info("Review access in the browser. Then ask your app to list your fleets, let you choose one and ask it “What can you help me with?”");
});
