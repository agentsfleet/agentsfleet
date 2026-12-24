import type { ReactNode } from "react";

// Original symbols for recurring providers. The adjacent label carries the identity.
const marks = new Map([
  ["platform", "M12 2v5m0 10v5M2 12h5m10 0h5M5 5l3.5 3.5m7 7L19 19M5 19l3.5-3.5m7-7L19 5"],
  ["openai", "M12 2 21 7v10l-9 5-9-5V7zM3 7l9 5 9-5m-9 5v10M7.5 4.5l9 5v5"],
  ["anthropic", "m2.5 19 6-14 6 14M5 14h7m2-9 7 14"],
  ["gemini", "M12 2Q12 12 22 12Q12 12 12 22Q12 12 2 12Q12 12 12 2Z"],
  ["kimi","M6 3v18m12-18L6 14m5-4 8 11"],
  ["minimax","M2 17V7l5 5 5-5 5 5 5-5v10M7 17v-2m10 2v-2"],
  ["glm","M20 7a9 9 0 1 0 0 10v-5h-8"],
  ["deepseek","M3 9q7 5 14-1l4-4-1 6 2 4-5-1Q6 26 3 9ZM8 13h1"],
  ["qwen", "M12 8 15 3l6 10h-5m0 0 3 5H7l3-5m0 0H4l6-10 3 5M10 13l3-5 3 5Z"],
  ["blazeinfer", "M13 2c2 6-3 6 1 10l4-5c1 3 3 5 2 9s-5 6-8 6a8 8 0 0 1-7-12l2 3C7 9 9 5 13 2ZM10 21q-2-4 2-6 4 3 2 6"],
  ["openrouter", "M2 12h4c6 0 6-7 11-7h4m-4-4 4 4-4 4M6 12c6 0 6 7 11 7h4m-4-4 4 4-4 4"],
  ["meta", "M12 12C7 2 4 6 2 14s6 5 10-2 8-10 10 2-6 5-10-2Z"],
  ["groq", "M17 12a6 6 0 1 0-6 4h2m4-7v6c0 5-6 8-10 5"],
  ["mistral", "M3 19V5h3l6 8 6-8h3v14h-4v-7l-5 7-5-7v7Z"],
  ["fireworks", "m4 10 4-2m8 0 4 2M12 3v3m-7 9 3-2m8 0 3 2m-7-5v11"],
]);

const FAMILY = /(?:^|[/_-])(qwen|minimax|kimi|glm|deepseek|gemini|muse|gpt)(?:[0-9._/-]|$)/i;
const familyAliases = new Map([["muse", "meta"], ["gpt", "openai"]]);

export function ProviderMark({provider, model = "", children, className}: {provider: string; model?: string; children?: ReactNode; className?: string}) {
  const match = FAMILY.exec(model)?.[1]?.toLowerCase();
  const family = match && (familyAliases.get(match) ?? match);
  return <span data-slot="provider-mark" className={className} data-provider={provider} aria-hidden="true">
    {children ?? <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor"
      strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round">
      <path d={marks.get(provider) ?? "m7 6-5 6 5 6m10-12 5 6-5 6M14 4l-4 16"} />
      {provider === "platform" && <circle cx="12" cy="12" r="2" fill="currentColor" stroke="none" />}
    </svg>}
    {family && family !== provider && <svg data-model-family={family} fill="none" viewBox="0 0 24 24" width="18" height="18">
      <path d={marks.get(family)} stroke="currentColor" strokeLinejoin="round" strokeWidth="2" fill="none" />
    </svg>}
  </span>;
}
