import { fileURLToPath } from 'node:url'
import { defineConfig } from 'vitest/config'

// The heavy dialog suites drive multi-field userEvent flows through happy-dom
// and legitimately run 8–15s on a loaded worker; 10s put them on a scheduling
// cliff. Owned here — not as a per-script CLI flag — so every entry point
// (scripts, bare `vitest`, watch mode, editor integrations) agrees on the
// budget instead of flaking only outside `bun run test`.
const TEST_TIMEOUT_MS = 60_000

// Time tests assert the calendar of the UTC runners CI uses. Pinning the zone
// here, before any worker starts, grades them the same on a developer machine
// in IST or New York instead of failing on the machine's own clock.
process.env.TZ = "UTC";

export default defineConfig({
  cacheDir: '.tmp/vite',
  resolve: {
    alias: {
      '@': fileURLToPath(new URL('./', import.meta.url)),
    },
  },
  test: {
    // Bun and Vitest 5.1.1 disagree on listener counts on fork shutdown.
    pool: 'threads',
    // Vitest's default exclude is `['**/node_modules/**', '**/dist/**', ...]`.
    // Overriding `exclude` REPLACES the default — losing the node_modules
    // skip — so the workspace symlink `node_modules/@agentsfleet/design-system`
    // got followed into the design-system's own tests, which ran without
    // that package's `test-setup.ts` and failed on `toBeInTheDocument`.
    // Restoring the defaults alongside the e2e exclude fixes the flake.
    exclude: [
      '**/node_modules/**',
      '**/dist/**',
      '**/.{idea,git,cache,output,temp}/**',
      'tests/e2e/**',
    ],
    testTimeout: TEST_TIMEOUT_MS,
    setupFiles: ['./vitest.setup.ts'],
    // Global DOM environment so every test file can render React components
    // and fire interactions through @testing-library. Node-only tests still
    // work under happy-dom (it provides a superset of the globals they use).
    environment: 'happy-dom',
    coverage: {
      // Istanbul (source-instrumented counters), not the default v8 provider.
      // v8 maps executed byte-ranges back onto the AST and merges across
      // workers; for async React components (FleetThread's steer/retry paths)
      // that remap is non-deterministic under parallel load — branch coverage
      // flickered run-to-run at this suite's exact-97% margin (vitest#7660,
      // "v8 does not properly report react coverage, istanbul does"; #9725).
      // Istanbul increments a per-branch counter at execution, so the count is
      // deterministic.
      provider: 'istanbul',
      reporter: ['text', 'lcov'],
      include: [
        'app/**/*.tsx',
        'app/**/*.ts',
        // Hooks and helpers under components/ are `.ts`: a `.tsx`-only glob
        // left the chat's delivery, ledger and thread hooks out of the count.
        'components/**/*.tsx',
        'components/**/*.ts',
        'lib/**/*.ts',
        'instrumentation-client.ts',
      ],
      exclude: [
        'lib/types.ts',
        'next-env.d.ts',
        'next.config.ts',
        'playwright.acceptance.config.ts',
        'playwright.config.ts',
        'global.d.ts',
        'proxy.ts',
        // Test infrastructure, not production code. The shared mock harnesses
        // (tests/helpers/*.tsx) build React elements via React.createElement,
        // so the `app/**/*.tsx` include glob otherwise sweeps them into the
        // production-coverage denominator. Coverage measures shipped code.
        'tests/**',
        // Next.js route-loading skeletons: each is a single `RouteLoading`
        // element built from two title constants, with no branch, no state and
        // no handler. A render assertion here would pin the framework's file
        // convention rather than any behaviour of ours.
        'app/**/loading.tsx',
        // Pure `next/dynamic` lazy-loading shims with no state, branches, or
        // business logic. Listed explicitly so a future `*Dynamic.tsx` file
        // with real logic cannot silently escape coverage.
        'components/domain/conversation/thread/FleetThreadDynamic.tsx',
        'components/domain/fleet/FleetListSectionsDynamic.tsx',
        'components/domain/fleet/NewFleetChatDynamic.tsx',
        'components/domain/network/FleetNetworkSectionDynamic.tsx',
        'components/domain/shared/dialogs/AddSecretFormDynamic.tsx',
        'components/domain/shared/dialogs/CreateApiKeyDialogDynamic.tsx',
        'components/domain/shared/dialogs/CreateWorkspaceDialogDynamic.tsx',
        'components/domain/shared/dialogs/EditSecretDialogDynamic.tsx',
        'components/domain/shared/dialogs/InviteDialogDynamic.tsx',
      ],
      thresholds: {
        // Aggregate logic-bearing coverage floor across app source modules.
        statements: 99.8,
        branches: 99.9,
        functions: 99.7,
        lines: 99.9,
      },
    },
  },
})
