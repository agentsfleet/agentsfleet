import { useSyncExternalStore } from "react";

const subscribeToHydration = () => () => {};

// Keep controls that need JS out of the static page and the first hydration pass.
export function useInteractive() {
  return useSyncExternalStore(subscribeToHydration, () => true, () => false);
}
