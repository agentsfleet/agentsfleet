export const OPENAI_PROVIDER = "openai";

// Vendor spelling for configured provider identifiers; unknown names use title case.
const PROVIDER_LABELS: ReadonlyMap<string, string> = new Map([
  ["azure_openai", "Azure OpenAI"],
  ["aihubmix", "AIHubMix"],
  ["blazeinfer", "BlazeInfer"],
  ["byteplus", "BytePlus"],
  ["byteplus-plan", "BytePlus Plan"],
  ["deepseek", "DeepSeek"],
  ["evolink", "EvoLink"],
  ["gemini", "Google"],
  ["glm", "GLM"],
  ["huggingface", "Hugging Face"],
  ["hunyuan", "Tencent Hunyuan"],
  ["minimax", "MiniMax"],
  ["moonshot", "Moonshot AI"],
  ["moonshot-intl", "Moonshot AI International"],
  ["nearai", "NEAR AI"],
  ["novita", "Novita AI"],
  ["nvidia", "NVIDIA"],
  [OPENAI_PROVIDER, "OpenAI"],
  ["openai-compatible", "Custom — OpenAI-compatible"],
  ["opencode", "OpenCode"],
  ["openrouter", "OpenRouter"],
  ["ovhcloud", "OVHcloud"],
  ["siliconflow", "SiliconFlow"],
  ["together", "Together AI"],
  ["venice", "Venice AI"],
  ["vercel-ai", "Vercel AI"],
  ["xai", "xAI"],
]);

const SLUG_SEPARATOR = /[-_]+/;
const WORD_SEPARATOR = " ";

/** `atlas-cloud` → `Atlas Cloud`: each hyphen- or underscore-separated word capitalised. */
function titleCaseSlug(slug: string): string {
  return slug
    .split(SLUG_SEPARATOR)
    .filter((word) => word.length > 0)
    .map((word) => word.charAt(0).toUpperCase() + word.slice(1))
    .join(WORD_SEPARATOR);
}

/** Human label for a provider id; an id the table does not name is title-cased from its slug. */
export function providerLabel(provider: string): string {
  return PROVIDER_LABELS.get(provider) ?? titleCaseSlug(provider);
}
