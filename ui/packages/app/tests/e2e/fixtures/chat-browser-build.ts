/// <reference types="bun" />
import path from "node:path";

const built = await Bun.build({
  entrypoints: ["tests/e2e/fixtures/chat-browser-probe.tsx"], target: "browser", format: "esm", minify: true,
  define: {"process.env": "{}", "process.env.NODE_ENV": '"production"', "process.env.NEXT_PUBLIC_API_URL": "location.origin", "process.env.NEXT_PUBLIC_APP_URL": "location.origin"},
  plugins: [{name: "server-action-http-boundary", setup(build) {
    // Match Next's default export when Bun bundles its CommonJS image entry.
    build.onLoad({filter: /\/next\/image\.js$/}, () => ({
      contents: 'module.exports = require("./dist/shared/lib/image-external").default;', loader: "js",
    }));
    build.onResolve({filter: /^\.\.\/mcp-actions$/},
      () => ({path: path.join(import.meta.dirname, "mcp-browser-actions.ts")}));
    build.onResolve({filter: /^@\/lib\/actions\/fleet-approvals$/},
      () => ({path: path.join(import.meta.dirname, "resource-settings-actions.ts")}));
    build.onResolve({filter: /^\.\.\/(actions|connector-actions)$|^@\/app\/\(dashboard\)\/w\/\[workspaceId\]\/secrets\/actions$/}, args => {
      if (/settings\/(members|models|security)\/components\/|\/(secrets|integrations)\/components\//.test(args.importer)) return {path: path.join(import.meta.dirname, "resource-settings-actions.ts")};
    });
    build.onResolve({filter: /^@\/lib\/auth\/(client|account-client)$/},
      () => ({path: path.join(import.meta.dirname, "visual-auth-fixture.tsx")}));
    build.onResolve({filter: /^@\/lib\/auth\/credential$/},
      () => ({path: path.join(import.meta.dirname, "visual-auth-fixture.tsx")}));
    build.onResolve({filter: /^\.\.\/\.\.\/actions$|^@\/app\/\(dashboard\)\/w\/\[workspaceId\]\/fleets\/actions$/},
      () => ({path: path.join(import.meta.dirname, "turn-detail-browser-action.ts")}));
  }}],
});
if (!built.success) throw new AggregateError(built.logs, "Chat fixture build failed");
const output = built.outputs[0];
if (!output) throw new Error("Chat fixture build produced no JavaScript");
process.stdout.write(await output.text());
