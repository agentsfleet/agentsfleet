import {renderHook} from "@testing-library/react";
import {expect, it, vi} from "vitest";
import {useOpenFleet} from "./useFleetMessageRoute";

const router = vi.hoisted(() => ({push: vi.fn()}));
vi.mock("next/navigation", () => ({useRouter: () => router}));

it("opens a fleet's chat at that fleet's page in the workspace", () => {
  const workspace = "0199a801-1000-7000-8000-000000000001";
  const recipient = "0199a801-1000-7000-8000-0000000000b0";
  const {result, unmount} = renderHook(() => useOpenFleet(workspace));
  const open = result.current;
  open(recipient);
  unmount();
  open(recipient);
  expect(router.push).toHaveBeenCalledExactlyOnceWith(`/w/${workspace}/fleets/${recipient}`);
});
