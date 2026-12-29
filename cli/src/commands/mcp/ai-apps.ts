import { Effect } from "effect";
import { CLI_ERROR_TAG, NetworkError, ServerError, ValidationError } from "../../errors/index.ts";
import { HttpClient } from "../../services/http-client.ts";
import { Output, OUTPUT_FORMAT } from "../../services/output.ts";
import { MAX_OAUTH_RESPONSE_BYTES, OAUTH_REQUEST_TIMEOUT_MS, readBoundedText } from "../auth/login-oauth.ts";

const DISCOVERY_PATH = "/.well-known/oauth-protected-resource";
const UNREADABLE = "The CLI could not read the AI app address.";
const CHECK_API = "Check the API selected with --api and try again.";
const UNKNOWN_APP = "Unknown AI app.";
const INVALID_ADDRESS = "The server published an invalid AI app address.";
const NO_ADDRESS = "This server publishes no AI app address.";

const applications = new Map([
  ["other", "Paste this URL into your app’s remote MCP server field. For app-specific help, run agentsfleet ai-apps --help."],
  ["claude", "Open https://claude.ai/customize/connectors and add a custom connector named agentsfleet. Paste this URL."],
  ["chatgpt", "In Plugins, add a custom MCP server and paste this URL."],
  ["vscode", "Run MCP: Add Server, select HTTP and paste this URL."],
  ["claude-code", "Run this command in your terminal. Open /mcp in Claude Code and select agentsfleet, then authenticate."],
  ["grok-build", "In Grok Build (formerly Cursor), merge this entry inside mcpServers in .cursor/mcp.json. Keep existing servers. Save and enable agentsfleet."],
]);

export const aiAppsEffect = (app = "other") => Effect.gen(function* () {
  const hint = applications.get(app);
  if (!hint) return yield* Effect.fail(new ValidationError({
    detail: UNKNOWN_APP, suggestion: "Choose " + [...applications.keys()].join(", ") + ".",
  }));
  const http = yield* HttpClient;
  const output = yield* Output;
  const document = yield* http.request({
    path: DISCOVERY_PATH,
    signal: AbortSignal.timeout(OAUTH_REQUEST_TIMEOUT_MS),
    readText: response => readBoundedText(response, MAX_OAUTH_RESPONSE_BYTES),
  }).pipe(
    Effect.mapError(error => error instanceof NetworkError
      ? new NetworkError({detail: UNREADABLE, suggestion: CHECK_API, url: DISCOVERY_PATH, transient: error.transient})
      : new ServerError({
          detail: error.status === 404 ? NO_ADDRESS : UNREADABLE,
          suggestion: CHECK_API, code: CLI_ERROR_TAG.server, status: error.status, requestId: null, transient: error.transient,
        })),
  );
  const resource = document && typeof document === "object" && "resource" in document ? document.resource : null;
  if (typeof resource !== "string" || !/^https:\/\/[a-zA-Z0-9.-]+(:[0-9]+)?\/mcp$/.test(resource) ||
      !URL.canParse(resource) || new URL(resource).href !== resource ||
      new URL(resource).hostname.split(".").some(label => !label || label.startsWith("-") || label.endsWith("-"))) {
    return yield* Effect.fail(new ValidationError({
      detail: INVALID_ADDRESS,
      suggestion: "Ask the server administrator to check discovery.",
    }));
  }
  if (output.format !== OUTPUT_FORMAT.text) return yield* output.printJson({ resource });
  const value = app === "claude-code"
    ? `claude mcp add --scope user --transport http agentsfleet ${resource}`
    : app === "grok-build" ? `"agentsfleet": {"url": "${resource}"}` : resource;
  yield* output.info(value);
  yield* output.info(hint);
  yield* output.info("Review access in the browser. Then ask your app to list your fleets, let you choose one and ask it “What can you help me with?”");
});
