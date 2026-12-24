import { RouteLoading } from "@/components/layout/RouteLoading";

// Cover the first app response while the entry route resolves the destination
// or the dashboard layout verifies the workspace. Nested loaders take over.
export default function Loading() {
  return <RouteLoading fullScreen />;
}
