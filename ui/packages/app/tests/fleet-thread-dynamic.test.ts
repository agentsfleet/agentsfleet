import React from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { cleanup, render, waitFor } from "@testing-library/react";

import FleetRouteLoading from "@/app/(dashboard)/w/[workspaceId]/fleets/[id]/loading";

const loading = vi.hoisted(() => vi.fn());

// Stub the heavy inner component (it pulls in @assistant-ui/react) so the
// dynamic import factory resolves to a light module.
vi.mock("@/components/domain/conversation/thread/FleetThread", () => ({
  FleetThread: () => null,
}));
vi.mock("@/components/domain/fleet/FleetListSections", () => ({
  FleetListSections: () => null,
}));
vi.mock("@/components/domain/network/FleetNetworkSection", () => ({
  FleetNetworkSection: () => null,
}));
vi.mock("@/app/(dashboard)/w/[workspaceId]/settings/models/components/CreateModelForm", () => ({
  CreateModelForm: () => null,
}));

// `next/dynamic` lazy-loads the inner component asynchronously. Mock it
// to return a deterministic placeholder so the shim's mount path is
// covered without depending on the full Next.js runtime loader.
vi.mock("next/dynamic", () => {
  type Loader = () => Promise<unknown>;
  type LoaderOpts = { loading?: () => React.ReactNode };
  return {
    default: (loader: Loader, opts: LoaderOpts) => {
      // Render the configured loading fallback on first mount, then
      // resolve to a stub on the next tick. Mirrors next/dynamic's
      // ssr:false posture: server renders nothing/the loader,
      // client mounts the real component after hydration.
      return function MockedDynamic(props: Record<string, unknown>) {
        const [ready, setReady] = React.useState(false);
        React.useEffect(() => {
          // Exercise the real import factory (its `.then` mapper too); the
          // resolved module is irrelevant to this deterministic stub.
          void loader();
          setReady(true);
        }, []);
        if (!ready && opts.loading) {
          loading(opts.loading);
          return opts.loading();
        }
        return React.createElement(
          "div",
          { "data-testid": "mounted-inner", ...props },
          "inner",
        );
      };
    },
  };
});

import FleetThreadDynamic from "@/components/domain/conversation/thread/FleetThreadDynamic";
import FleetListSectionsDynamic from "@/components/domain/fleet/FleetListSectionsDynamic";
import FleetNetworkSectionDynamic from "@/components/domain/network/FleetNetworkSectionDynamic";
import CreateModelFormDynamic from "@/components/domain/shared/dialogs/CreateModelFormDynamic";
import { SECRETS_LOAD } from "@/app/(dashboard)/w/[workspaceId]/settings/models/components/secrets-load";

afterEach(() => cleanup());

describe("FleetThreadDynamic", () => {
  it("mounts the inner component after the dynamic-load tick", async () => {
    const { findByTestId } = render(
      React.createElement(FleetThreadDynamic, {
        workspaceId: "ws_1",
        fleetId: "zomb_1",
        senderLabel: "reviewer",
        initial: [],
        viewer: null,
        senderNames: [],
      }),
    );
    expect(loading).toHaveBeenCalledWith(FleetRouteLoading);
    await waitFor(async () => {
      expect(await findByTestId("mounted-inner")).toBeTruthy();
    });
  });

  it("forwards workspace/fleet props to the inner component", async () => {
    const { findByTestId } = render(
      React.createElement(FleetThreadDynamic, {
        workspaceId: "ws_prod",
        fleetId: "zomb_42",
        senderLabel: "github-pr-reviewer",
        initial: [],
        viewer: null,
        senderNames: [],
      }),
    );
    const inner = await findByTestId("mounted-inner");
    expect(inner.getAttribute("workspaceid")).toBe("ws_prod");
    expect(inner.getAttribute("fleetid")).toBe("zomb_42");
    expect(inner.getAttribute("senderlabel")).toBe("github-pr-reviewer");
  });

  it("mounts the deferred fleet summary shims", async () => {
    const lists = render(React.createElement(FleetListSectionsDynamic, { workspace: "ws_1" }));
    expect(await lists.findByTestId("mounted-inner")).toBeTruthy();
    cleanup();
    const network = render(React.createElement(FleetNetworkSectionDynamic));
    expect(await network.findByTestId("mounted-inner")).toBeTruthy();
    cleanup();
    const modelForm = render(React.createElement(CreateModelFormDynamic, {
      workspaceId: "ws_1", secrets: [], secretsLoad: SECRETS_LOAD.ready,
      onSecretsNeeded: () => {}, onSecretsChanged: () => {}, onPendingChange: () => {}, onCreated: () => {}, onComplete: () => {}, onCancel: () => {},
    }));
    expect(await modelForm.findByTestId("mounted-inner")).toBeTruthy();
  });
});
