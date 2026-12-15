// Pure numeric timeout defaults (side-effect free so client bundles can share
// the exact canonical ceiling without pulling server env-parsing code).

export const DEFAULT_STREAM_HANDSHAKE_TIMEOUT_MS = 30_000;
export const DEFAULT_STREAM_ROTATION_MS = 240_000;
export const DEFAULT_APPROVAL_READ_TIMEOUT_MS = 10_000;
export const DEFAULT_PROXY_READ_TIMEOUT_MS = 30_000;
export const DEFAULT_PROXY_WRITE_TIMEOUT_MS = 60_000;
