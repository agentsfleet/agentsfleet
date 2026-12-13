import type { ReactNode } from "react";

// Original symbols for recurring providers. The adjacent label carries the identity.
const marks = new Map([
  ["platform", "M12 2v5m0 10v5M2 12h5m10 0h5M5 5l3.5 3.5m7 7L19 19M5 19l3.5-3.5m7-7L19 5"],
  ["openai", "M12 2 21 7v10l-9 5-9-5V7zM3 7l9 5 9-5m-9 5v10M7.5 4.5l9 5v5"],
  ["anthropic", "m2.5 19 6-14 6 14M5 14h7m2-9 7 14"],
  ["gemini", "M12 2Q12 12 22 12Q12 12 12 22Q12 12 2 12Q12 12 12 2Z"],
  ["fireworks", "m4 10 4-2m8 0 4 2M12 3v3m-7 9 3-2m8 0 3 2m-7-5v11"],
]);

export function ProviderMark({provider, children}: {provider: string; children?: ReactNode}) {
  return <span data-slot="provider-mark" data-provider={provider} aria-hidden="true">
    {children ?? <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor"
      strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
      <path d={marks.get(provider) ?? "m7 6-5 6 5 6m10-12 5 6-5 6M14 4l-4 16"} />
      {provider === "platform" && <circle cx="12" cy="12" r="2" fill="currentColor" stroke="none" />}
    </svg>}
  </span>;
}
