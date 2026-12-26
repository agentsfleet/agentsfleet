// Which endpoint URLs a sign-in may send a code or a token to.

export const isSafeEndpointUrl = (raw: string): boolean => {
  try {
    const parsed = new URL(raw);
    if (parsed.username || parsed.password || parsed.search || parsed.hash) return false;
    if (parsed.protocol === "https:") return true;
    return parsed.protocol === "http:" && isLoopbackHost(parsed.hostname);
  } catch {
    return false;
  }
};

export const isSafeSameOrigin = (candidate: string, issuer: string): boolean =>
  isSafeEndpointUrl(candidate) && new URL(candidate).origin === new URL(issuer).origin;

const isLoopbackHost = (hostname: string): boolean =>
  hostname === "localhost" || hostname === "127.0.0.1" || hostname === "[::1]";
