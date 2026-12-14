// The static game runs outside Next's client runtime. Inline only public analytics settings.
import { loadEnvFile } from "node:process";
import { resolveConfig } from "../lib/analytics/config.ts";

if (process.env.AGENTSFLEET_UI_ENV_FILE) loadEnvFile(process.env.AGENTSFLEET_UI_ENV_FILE);
const { enabled, host, key } = resolveConfig(process.env);
if (enabled && key) {
  const result = await Bun.build({
    entrypoints: ["scripts/orbit-analytics.ts"],
    target: "browser",
    format: "esm",
    minify: true,
    define: { ORBIT_CONFIG: JSON.stringify({ host, key }) },
  });
  if (!result.success) throw new AggregateError(result.logs, "Orbit analytics build failed");
  await Bun.write(Bun.stdout, result.outputs[0]);
}
