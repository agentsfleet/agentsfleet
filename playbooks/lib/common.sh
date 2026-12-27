#!/usr/bin/env bash

set -euo pipefail

playbooks_require_tool() {
  local tool="$1"
  command -v "$tool" >/dev/null 2>&1 || {
    echo "ERROR: required tool not found: $tool" >&2
    exit 1
  }
}

playbooks_require_vault_read_approval() {
  if [ "${ALLOW_VAULT_READS:-0}" != "1" ]; then
    echo "ERROR: vault read approval required. Set ALLOW_VAULT_READS=1." >&2
    exit 1
  fi
}

playbooks_require_op_auth() {
  playbooks_require_tool op
  # Service accounts and `op signin` satisfy `op whoami`; 1Password Desktop App
  # CLI integration authenticates vault operations directly even when `op whoami`
  # reports `account is not signed in`.
  local vaults=""
  if op whoami >/dev/null 2>&1; then
    return 0
  fi
  vaults="$(op vault list --format=json 2>/dev/null || true)"
  if [ -n "$vaults" ]; then
    return 0
  fi
  echo "ERROR: op not authenticated; run 'op signin' or unlock 1Password Desktop App CLI integration" >&2
  exit 1
}

playbooks_read_ref_or_empty() {
  local ref="$1"
  op read "$ref" 2>/dev/null || true
}

# The last guard before a destructive or billing write.
#
# Production asks the operator to type a word naming the target: an operator
# who means dev and is pointed at prod types the wrong word and is refused.
# Development takes the ALLOW_* approval its caller has already checked as the
# confirmation, so an agent can run a dev step end to end with nothing piped
# in (Indy, Dec 13, 2026). Only the exact value `dev` skips the prompt; any
# other value is asked, so a mistyped ENV fails closed.
#
# Usage: playbooks_confirm_target <env> <word the operator types on prod>
# Returns 0 to proceed and 1 when the typed word does not match.
playbooks_confirm_target() {
  local env_mode="$1"
  local expected="$2"
  local confirmation=""
  if [ "$env_mode" = "dev" ]; then
    echo "dev: the ALLOW_* approval is the confirmation; no prompt."
    return 0
  fi
  echo "To proceed, type: $expected"
  read -r confirmation || true
  if [ "$confirmation" != "$expected" ]; then
    echo "❌ Confirmation failed. Expected '$expected', got '$confirmation'" >&2
    return 1
  fi
}

# Publish one list, `apps` or `models`, to one environment. Each list's own
# 00_gate.sh calls this with the variable that approves a write.
#
#   ENV=dev|prod         one environment per run
#   ACTION=diff|apply    diff prints what would change; apply prints it, then writes it
#   ALLOW_VAULT_READS=1  the database address comes from the vault
#   <approval>=1         apply only; prod also asks for the typed word prod
#
# Usage: playbooks_publish_list <list> <approval variable>
# Exits 1 on a failure and 2 on invalid input, refused before any vault read.
playbooks_publish_list() {
  local list="$1" approval="$2" item seed
  seed="$(dirname "${BASH_SOURCE[0]}")/../operations/$list/seed.ts"
  case "${ENV:-}" in
    dev) item="${VAULT_DEV:-ZMB_CD_DEV}/planetscale-dev" ;;
    prod) item="${VAULT_PROD:-ZMB_CD_PROD}/planetscale-prod" ;;
    *) echo "❌ ERROR: ENV must be dev or prod" >&2; exit 2 ;;
  esac
  case "${ACTION:-}" in
    diff) ;;
    apply)
      if [ "${!approval:-0}" != 1 ]; then
        echo "❌ ERROR: apply needs $approval=1. Run ACTION=diff first and read it" >&2
        exit 2
      fi
      ;;
    *) echo "❌ ERROR: ACTION must be diff or apply" >&2; exit 2 ;;
  esac

  playbooks_require_vault_read_approval
  playbooks_require_op_auth
  playbooks_require_tool bun
  DATABASE_URL="$(op read "op://$item/migrator-connection-string")"
  export DATABASE_URL

  # Apply prints the changes too, so the word typed on prod answers what was just read.
  bun "$seed"
  if [ "$ACTION" = apply ]; then
    playbooks_confirm_target "$ENV" "$ENV"
    bun "$seed" --apply
  fi
  echo "✅ $list $ACTION complete (env: $ENV)"
}

playbooks_is_ipv4_cidr_json_array() {
  local payload="$1"
  printf '%s' "$payload" | jq -e '
    type == "array" and
    length > 0 and
    all(.[]; type == "string" and test("^(25[0-5]|2[0-4][0-9]|1?[0-9]{1,2})(\\.(25[0-5]|2[0-4][0-9]|1?[0-9]{1,2})){3}/([0-9]|[12][0-9]|3[0-2])$"))
  ' >/dev/null
}

playbooks_is_recent_utc_timestamp() {
  local timestamp="$1"
  local max_age_days="$2"
  local now="${PLAYBOOKS_NOW:-}"

  python3 - "$timestamp" "$max_age_days" "$now" <<'PY'
from datetime import datetime, timezone
import sys

value, max_age, override = sys.argv[1:]
try:
    observed = datetime.fromisoformat(value.replace("Z", "+00:00"))
    current = (
        datetime.fromisoformat(override.replace("Z", "+00:00"))
        if override
        else datetime.now(timezone.utc)
    )
    age = current - observed
    valid = observed.tzinfo is not None and 0 <= age.total_seconds() <= int(max_age) * 86400
except (TypeError, ValueError):
    valid = False
raise SystemExit(0 if valid else 1)
PY
}

# Name the layer that refused an SSH or SCP call. A worker running
# `tailscale up --ssh` hands tailnet port 22 to tailscaled, so an access
# decision made by the tailnet policy surfaces to the caller as a bare exit 255
# with no indication of which layer said no.
playbooks_explain_ssh_failure() {
  local output="$1"
  case "$output" in
    *"tailnet policy does not permit"*)
      echo "  → cause: the tailnet policy has no ssh rule matching this source." >&2
      echo "    CI joins the tailnet as a TAGGED node (tag:ci) with no user" >&2
      echo "    identity, so autogroup:member rules never match it. The policy" >&2
      echo "    needs an accept rule from tag:ci to tag:worker." >&2
      echo "    See playbooks/founding/02_preflight/tailnet-policy.hujson" >&2
      ;;
    *"Host key verification failed"*)
      echo "  → cause: the node is not advertising Tailscale SSH host keys." >&2
      echo "    Re-run 'tailscale up ... --ssh' on the worker host." >&2
      ;;
    *"Permission denied"*)
      echo "  → cause: the host's sshd rejected the key (authorized_keys path)." >&2
      echo "    Note that Tailscale SSH bypasses authorized_keys entirely on the" >&2
      echo "    tailnet address; this path only applies to the public IP." >&2
      ;;
  esac
}

# Run an ssh/scp command, and on failure print the transcript followed by the
# named cause. Returns the original exit status so `set -e` callers still die.
playbooks_ssh_run() {
  local description="$1"
  shift
  local output status=0
  output="$("$@" 2>&1)" || status=$?
  if [ "$status" -ne 0 ]; then
    echo "  ✗ ${description} failed (exit ${status})" >&2
    printf '%s\n' "$output" >&2
    playbooks_explain_ssh_failure "$output"
    return "$status"
  fi
  if [ -n "$output" ]; then
    printf '%s\n' "$output"
  fi
  return 0
}

# Shared Postgres client image matching docker-compose.yml and deploy/self-host/compose.yaml
# so operators reuse the local pgvector image instead of pulling a second postgres image.
PLAYBOOKS_POSTGRES_IMAGE="pgvector/pgvector:1.0.0-pg19"

# Run a command inside PLAYBOOKS_POSTGRES_IMAGE with the host CA bundle mounted at
# /etc/ssl/certs/ca-certificates.crt so libpq `sslrootcert=system` / `PGSSLROOTCERT=system`
# verifies managed Postgres TLS certificates without installing ca-certificates.
# Usage: playbooks_postgres_docker_run [docker-run-flags...] -- <cmd...>
playbooks_postgres_docker_run() {
  local docker_args=(--rm)
  local ca_bundle=""
  local candidate
  for candidate in /etc/ssl/cert.pem /etc/ssl/certs/ca-certificates.crt /etc/pki/tls/certs/ca-bundle.crt; do
    if [ -r "$candidate" ]; then
      ca_bundle="$candidate"
      break
    fi
  done
  if [ -n "$ca_bundle" ]; then
    docker_args+=(-v "${ca_bundle}:/etc/ssl/certs/ca-certificates.crt:ro")
  fi
  while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do
    docker_args+=("$1")
    shift
  done
  if [ "${1:-}" = "--" ]; then
    shift
  fi
  docker run "${docker_args[@]}" "$PLAYBOOKS_POSTGRES_IMAGE" "$@"
}
