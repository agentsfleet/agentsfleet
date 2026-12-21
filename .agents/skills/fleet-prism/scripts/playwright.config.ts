import {resolve} from "node:path";

export default {
  testDir: import.meta.dirname,
  testMatch: "prism.spec.ts",
  tsconfig: resolve(import.meta.dirname, "../tsconfig.json"),
  workers: 1,
  retries: 0,
  timeout: 0,
  reporter: "line",
  outputDir: resolve(process.env.PRISM_DIR!, "playwright"),
  use: {
    browserName: "chromium",
    locale: "en-US",
    timezoneId: "UTC",
    deviceScaleFactor: 1,
    reducedMotion: "reduce",
    serviceWorkers: "block",
    actionTimeout: 5000,
    navigationTimeout: 20000,
  },
};
