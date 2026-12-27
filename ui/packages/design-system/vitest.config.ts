import { defineConfig } from "vitest/config";

const TEST_FILE_PATTERN = "src/**/*.test.{ts,tsx}" as const;

// Time tests assert the calendar of the UTC runners CI uses. Pinning the zone
// here, before any worker starts, grades them the same on a developer machine
// in IST or New York instead of failing on the machine's own clock.
process.env.TZ = "UTC";

export default defineConfig({
  test: {
    // Keep Vitest workers on threads under the pinned Bun runtime.
    pool: "threads",
    environment: "jsdom",
    globals: true,
    setupFiles: ["./src/test-setup.ts"],
    include: [TEST_FILE_PATTERN],
    coverage: {
      provider: "v8",
      reporter: ["text", "json-summary", "lcov"],
      include: ["src/**/*.{ts,tsx}"],
      exclude: [
        TEST_FILE_PATTERN,
        "src/test-setup.ts",
        // Pure re-export barrels — no logic to cover.
        "src/index.ts",
        "src/design-system/index.ts",
        // Pure styled/Radix/SVG wrappers with no React state, effects, or
        // event handlers. Excluding them keeps the coverage denominator focused
        // on logic-bearing primitives (DataTable, Dialog, ConfirmDialog, Form,
        // Pagination, Select, Terminal, Time, Toast, etc.) without padding
        // className-assertion tests.
        "src/design-system/Accordion.tsx",
        "src/design-system/ActionForm.tsx",
        "src/design-system/Badge.tsx",
        "src/design-system/BrandMark.tsx",
        "src/design-system/Button.tsx",
        "src/design-system/Card.tsx",
        "src/design-system/Checkbox.tsx",
        "src/design-system/DashboardPanel.tsx",
        "src/design-system/DashboardShellHeader.tsx",
        "src/design-system/Display.tsx",
        "src/design-system/DropdownMenu.tsx",
        "src/design-system/Grid.tsx",
        "src/design-system/Label.tsx",
        "src/design-system/MetaGrid.tsx",
        "src/design-system/NavItem.tsx",
        "src/design-system/PageHeader.tsx",
        "src/design-system/PageLayout.tsx",
        "src/design-system/PageTitle.tsx",
        "src/design-system/Popover.tsx",
        "src/design-system/RadioGroup.tsx",
        "src/design-system/Section.tsx",
        "src/design-system/SectionHeader.tsx",
        "src/design-system/SectionLabel.tsx",
        "src/design-system/Separator.tsx",
        "src/design-system/ServiceStatus.tsx",
        "src/design-system/Skeleton.tsx",
        "src/design-system/StatusLine.tsx",
        "src/design-system/Switch.tsx",
        "src/design-system/Tabs.tsx",
        "src/design-system/Textarea.tsx",
      ],
      thresholds: {
        statements: 100,
        // Remaining 0.8% branches are pure Tailwind CSS ternaries (Select
        // composer caret spacing, Terminal green border/text color) whose
        // className-assertion tests were purged.
        branches: 99,
        functions: 100,
        lines: 100,
      },
    },
  },
});
