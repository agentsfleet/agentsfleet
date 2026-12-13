import React, { Profiler } from "react";
import { vi } from "vitest";

// The thread shell under a streamed reply, through the real runtime: every
// flush hands the thread a new turn array, and the counters below say who
// rendered because of it.
const shell = vi.hoisted(() => ({
  user: "user_flush",
  viewportRenders: 0,
  composerCommits: 0,
  adapters: [] as unknown[],
  stream: vi.fn(),
  listApprovals: vi.fn(),
  answerApproval: vi.fn(),
}));

vi.mock("next/navigation", () => ({
  useRouter: () => ({ refresh: vi.fn() }),
  usePathname: () => "/w/ws_flush/fleets/fleet_flush",
}));
vi.mock("@/lib/auth/client", () => ({
  useCurrentUser: () => ({ isLoaded: true, isSignedIn: true, userId: shell.user, emailAddress: null, hasImage: false }),
}));
vi.mock("@/lib/api/fleet-steer", () => ({ postSteer: vi.fn() }));
vi.mock("@/lib/actions/fleet-approvals", () => ({listApprovalsAction: shell.listApprovals, answerApprovalAction: shell.answerApproval}));
vi.mock("@/app/(dashboard)/w/[workspaceId]/fleets/actions", () => ({}));

// The runtime is handed its adapter once per thread render.
vi.mock("@assistant-ui/react", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@assistant-ui/react")>();
  return {
    ...actual,
    useExternalStoreRuntime: (adapter: Parameters<typeof actual.useExternalStoreRuntime>[0]) => {
      shell.adapters.push(adapter);
      return actual.useExternalStoreRuntime(adapter);
    },
  };
});

// The viewport is memoised; a memo with the same props gate in front of it
// counts exactly the renders that get through to it, one commit each.
vi.mock("@/components/domain/conversation/thread/FleetThreadViewport", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/components/domain/conversation/thread/FleetThreadViewport")>();
  const Counted = React.memo(function Counted(props: React.ComponentProps<typeof actual.FleetThreadViewport>) {
    React.useLayoutEffect(() => {
      shell.viewportRenders += 1;
    });
    return <actual.FleetThreadViewport {...props} />;
  });
  return { ...actual, FleetThreadViewport: Counted };
});

// A commit anywhere in the composer's subtree — its own subscriptions or its
// parent's render — reaches this profiler.
vi.mock("@/components/domain/conversation/composer/SteerComposer", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/components/domain/conversation/composer/SteerComposer")>();
  return {
    ...actual,
    SteerComposer: (props: React.ComponentProps<typeof actual.SteerComposer>) => (
      <Profiler id="composer" onRender={() => { shell.composerCommits += 1; }}>
        <actual.SteerComposer {...props} />
      </Profiler>
    ),
  };
});

vi.mock("@/components/domain/conversation/stream/useFleetTurnStream", async (importOriginal) => {
  const actual = await importOriginal<typeof import("@/components/domain/conversation/stream/useFleetTurnStream")>();
  return { ...actual, useFleetTurnStream: shell.stream };
});

export { shell };
