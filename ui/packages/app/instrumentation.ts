import { telemetryConfigured } from "./lib/telemetry/otlp";

/** Next.js server instrumentation hook — validates optional OTLP trace export on boot. */
export function register(): boolean {
  return telemetryConfigured();
}
