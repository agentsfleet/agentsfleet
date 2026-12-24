#!/usr/bin/env bash
# Prove .gitleaks.toml still loads the default rules and catches a secret. A
# config that dropped them would pass every scan.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
# gitleaks exits 1 on its own errors, so a caught secret gets another code.
DETECTED_EXIT=17
# Kept apart from the `api_key` it is written under, so a scan of this
# repository does not catch it here.
SEED="0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"

SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/agentsfleet-gitleaks.XXXXXX")"
trap 'rm -rf -- "$SCRATCH"' EXIT
# JSON, because the config's widest allowlist reads JSON keys.
printf '{"api_key":"%s"}\n' "$SEED" > "$SCRATCH/example.json"

status=0
output="$(gitleaks detect --no-git --source "$SCRATCH" --config "$ROOT/.gitleaks.toml" \
  --no-banner --redact --exit-code "$DETECTED_EXIT" 2>&1)" || status=$?
if [ "$status" -ne "$DETECTED_EXIT" ]; then
  printf 'FAIL: gitleaks did not catch the seeded secret (exit %s, expected %s)\n%s\n' \
    "$status" "$DETECTED_EXIT" "$output" >&2
  exit 1
fi

printf 'OK: .gitleaks.toml catches a seeded secret\n'
