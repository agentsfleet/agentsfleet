// Partition helper shared by scripts/enforce-coverage.mjs and
// test/acceptance/acceptance-lanes.test.ts: every CLI test file outside
// test/acceptance/**/*.spec.ts runs under the unit coverage gate, while
// test/acceptance/**/*.spec.ts runs in deterministic or live acceptance.
export function unitTestFiles(cliDir) {
  const files = [...new Bun.Glob("test/**/*.{test,spec}.{js,ts}").scanSync({ cwd: cliDir })]
    .filter((file) => !(file.startsWith("test/acceptance/") && file.endsWith(".spec.ts")))
    .sort();
  if (files.length === 0) {
    throw new Error("enforce-coverage: no unit test files matched under test/");
  }
  return files;
}
