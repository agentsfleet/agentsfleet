import { RouteLoading } from "@/components/layout/RouteLoading";

/** OAuth consent and device routes load client-side Clerk state; keep the shared spinner. */
export default function Loading() {
  return <RouteLoading fullScreen />;
}
