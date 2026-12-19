import { fileURLToPath } from "node:url";
import { packageManager } from "../../../../package.json";

// Hosted builders can choose Bun from the lockfile format. The site prebuild needs
// the workspace runtime because jsdom uses its undici implementation.
if (packageManager === `bun@${Bun.version}`) {
  await import("./prebuild.mjs");
} else {
  const prebuild = fileURLToPath(new URL("./prebuild.mjs", import.meta.url));
  const result = Bun.spawnSync(
    [process.execPath, "x", "--bun", packageManager, prebuild, ...process.argv.slice(2)],
    { stdin: "inherit", stdout: "inherit", stderr: "inherit" },
  );
  process.exit(result.exitCode);
}
