import { expect, test } from "bun:test";
import { copyFileSync, mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";

function audit(source?: string) {
  const root = mkdtempSync(join(tmpdir(), "const audit #"));
  try {
    mkdirSync(join(root, "scripts"));
    mkdirSync(join(root, "src", "bin"), { recursive: true });
    const script = join(root, "scripts", "audit-const-names.mjs");
    copyFileSync(join(import.meta.dir, "..", "scripts", "audit-const-names.mjs"), script);
    if (source !== undefined) writeFileSync(join(root, "src", "bin", "entry.ts"), source);
    return Bun.spawnSync([process.execPath, script], { cwd: root, timeout: 5_000 });
  } finally {
    rmSync(root, { recursive: true, force: true });
  }
}

test("the const audit rejects an empty source tree", () => {
  const run = audit();
  expect(run.exitCode).toBe(1);
  expect(run.stderr.toString()).toContain("no source files");
});

test("the const audit reports a forbidden name inside nested TypeScript", () => {
  const run = audit("\nconst K_PUNCT_ABCDEF = ':';");
  expect(run.exitCode).toBe(1);
  expect(run.stderr.toString()).toContain("src/bin/entry.ts:2  K_PUNCT_ABCDEF");
});

test("the const audit counts the sources it inspected", () => {
  const run = audit("const COMMAND_SEPARATOR = ':';");
  expect(run.exitCode).toBe(0);
  expect(run.stdout.toString()).toContain("1 file");
});
