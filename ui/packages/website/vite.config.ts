import { createElement } from "react";
import { renderToString } from "react-dom/server";
import Fleets from "./src/pages/Fleets";
import { GuideFooter, SiteFooter } from "./src/components/SiteFooter";
import Home from "./src/pages/Home";
import { websiteRouting } from "./scripts/page-routing";
import { structuredData } from "./src/landing/metadata";
import { DEFAULT_WAITLIST_URL } from "./src/lib/site-links";
import { resolve } from "node:path";
import { defineConfig, loadEnv } from "vite";
import react from "@vitejs/plugin-react";
import tailwindcss from "@tailwindcss/vite";

const TEST_FILE_PATTERN = "src/**/*.test.{ts,tsx}" as const;
const pageEntries = {
  index: resolve(import.meta.dirname, "index.html"),
  agents: resolve(import.meta.dirname, "agents/index.html"),
  privacy: resolve(import.meta.dirname, "privacy/index.html"),
  terms: resolve(import.meta.dirname, "terms/index.html"),
  notFound: resolve(import.meta.dirname, "404.html"),
};

// Set the palette before paint without a separate script request.
const SYSTEM_THEME = `<script>
  (() => {
    const scheme = matchMedia("(prefers-color-scheme: light)");
    const apply = () => { document.documentElement.dataset.theme = scheme.matches ? "light" : "dark"; };
    apply();
    scheme.addEventListener("change", apply);
  })();
</script>`;

function transformPage(html: string, signup: string): string {
  const themed = html.replace("<!--system-theme-->", () => SYSTEM_THEME);
  if (themed.includes("<!--connection-guide-->")) {
    return themed.replace("<!--connection-guide-->", () => renderToString(createElement(Fleets, { signup })))
      .replace("<!--guide-footer-->", () => renderToString(createElement(GuideFooter)));
  }
  if (themed.includes("<!--application-footer-->")) {
    return themed.replace("<!--application-footer-->", () => renderToString(createElement(SiteFooter, { waitlistUrl: signup })));
  }
  if (!themed.includes("<!--landing-page-->")) return themed;
  const page = renderToString(createElement(Home, { waitlistUrl: signup }));
  const schema = JSON.stringify(structuredData(signup)).replaceAll("<", "\\u003c");
  return themed.replace("<!--landing-page-->", () => page)
    .replace("<!--landing-schema-->", () => `<script type="application/ld+json">${schema}</script>`);
}

export default defineConfig(({ mode }) => {
  const env = loadEnv(mode, process.cwd(), "VITE_");
  const signup = env.VITE_WAITLIST_URL?.trim() || DEFAULT_WAITLIST_URL;
  return {
    appType: "mpa",
    plugins: [
      tailwindcss(),
      react(),
      websiteRouting(),
      { name: "website-pages", transformIndexHtml: (html) => transformPage(html, signup) },
    ],
    build: { rollupOptions: { input: pageEntries } },
    test: {
      // Keep Vitest workers on threads under the pinned Bun runtime.
      pool: "threads",
      environment: "jsdom",
      globals: true,
      setupFiles: ["../design-system/src/test-setup.ts", "./src/test-setup.ts"],
      include: [TEST_FILE_PATTERN],
      exclude: ["tests/e2e/**", "node_modules/**", "dist/**"],
      css: true,
      maxWorkers: 2,
      minWorkers: 1,
      coverage: {
        // Source counters retain every browser startup and hydration under Bun.
        provider: "istanbul",
        reporter: ["text", "json-summary", "lcov"],
        include: ["src/**/*.{ts,tsx}", "scripts/page-routing.ts"],
        exclude: [
          "src/test-setup.ts",
          "src/vite-env.d.ts",
          TEST_FILE_PATTERN,
          // Visual DS gallery pages and browser mount entrypoint. Zero
          // business logic; rendering is verified by e2e smoke specs.
          "src/main.tsx",
          "src/pages/DesignSystemGallery.tsx",
          "src/pages/DesignSystemDataGallery.tsx",
        ],
        thresholds: {
          statements: 100,
          branches: 100,
          functions: 100,
          lines: 100,
        },
      },
    },
  };
});
