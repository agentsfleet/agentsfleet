#!/usr/bin/env bash
set -euo pipefail

echo ""
echo "== 002_preflight Section 2: procurement readiness gate =="

env_mode="${ENV:-all}"
stage="${STAGE:-bootstrap}"
vault_dev="${VAULT_DEV:-ZMB_CD_DEV}"
vault_prod="${VAULT_PROD:-ZMB_CD_PROD}"

missing=0

if ! command -v jq >/dev/null 2>&1; then
  echo "❌ missing required command: jq" >&2
  exit 1
fi

# Parent-shell per-item cache (bash 3.2 parallel arrays; no `$(...)` subshells
# so cached `op item get` payloads survive across check_ref/check_distinct/port).
OP_ITEM_KEYS=()
OP_ITEM_JSONS=()
OP_ITEM_STATUSES=()
OP_ITEM_JSON=""
OP_READ_VALUE=""
OP_CACHE_INDEX=-1

op_item_cache_find() {
  local wanted="$1" index=0
  OP_CACHE_INDEX=-1
  while [ "$index" -lt "${#OP_ITEM_KEYS[@]}" ]; do
    if [ "${OP_ITEM_KEYS[index]}" = "$wanted" ]; then OP_CACHE_INDEX="$index"; return 0; fi
    index=$((index + 1))
  done
  return 1
}

op_item_cache_put() {
  if op_item_cache_find "$1"; then
    OP_ITEM_STATUSES[OP_CACHE_INDEX]="$2"; OP_ITEM_JSONS[OP_CACHE_INDEX]="$3"; return 0
  fi
  OP_ITEM_KEYS+=("$1"); OP_ITEM_STATUSES+=("$2"); OP_ITEM_JSONS+=("$3")
}

case "$stage" in
  bootstrap|deployment) ;;
  *) echo "Unknown STAGE: $stage (supported: bootstrap, deployment)" >&2; exit 2 ;;
esac

op_fetch_item() {
  local vault="$1" item="$2" key="$1/$2"
  OP_ITEM_JSON=""
  if op_item_cache_find "$key"; then
    [ "${OP_ITEM_STATUSES[OP_CACHE_INDEX]}" = "ok" ] || return 1
    OP_ITEM_JSON="${OP_ITEM_JSONS[OP_CACHE_INDEX]}"; return 0
  fi
  local attempts="${OP_READ_RETRIES:-4}" delay_s="${OP_READ_BASE_DELAY_SECONDS:-2}"
  local min_interval_s="${OP_READ_MIN_INTERVAL_SECONDS:-0.2}" attempt=1 payload=""
  while [ "$attempt" -le "$attempts" ]; do
    [ "$min_interval_s" = "0" ] || sleep "$min_interval_s"
    if payload="$(op item get "$item" --vault "$vault" --format json --reveal 2>/dev/null)" && [ -n "$payload" ]; then
      op_item_cache_put "$key" ok "$payload"; OP_ITEM_JSON="$payload"; return 0
    fi
    if [ "$attempt" -lt "$attempts" ]; then sleep "$delay_s"; delay_s=$((delay_s * 2)); fi
    attempt=$((attempt + 1))
  done
  op_item_cache_put "$key" err ""; return 1
}

op_read_ref() {
  local ref="$1" rest vault item field
  OP_READ_VALUE=""
  rest="${ref#op://}"; vault="${rest%%/*}"; rest="${rest#*/}"; item="${rest%%/*}"; field="${rest#*/}"
  [ -n "$vault" ] && [ -n "$item" ] && [ -n "$field" ] && [ "$ref" != "$rest" ] || return 1
  op_fetch_item "$vault" "$item" || return 1
  OP_READ_VALUE="$(printf '%s' "$OP_ITEM_JSON" | jq -er --arg f "$field" '
    ((.fields // []) | map(select(.label == $f))) as $lbl |
    if ($lbl | length) == 1 then $lbl[0].value // empty
    else ((.fields // []) | map(select(.id == $f))) as $id |
      if ($id | length) == 1 then $id[0].value // empty else empty end
    end' 2>/dev/null || true)"
  [ -n "$OP_READ_VALUE" ]
}

check_ref() {
  local ref="$1"
  op_read_ref "$ref" || true
  if [ -z "$OP_READ_VALUE" ]; then
    echo "✗ MISSING: $ref"
    missing=$((missing + 1))
  else
    echo "✓ $ref"
  fi
}

check_url_ref() {
  local ref="$1"
  op_read_ref "$ref" || true
  if [ -z "$OP_READ_VALUE" ]; then
    echo "✗ MISSING: $ref"
    missing=$((missing + 1))
  elif ! printf '%s\n' "$OP_READ_VALUE" | grep -qE '^https://[^[:space:]]+$'; then
    echo "✗ INVALID URL: $ref"
    missing=$((missing + 1))
  else
    echo "✓ $ref"
  fi
}

check_distinct() {
  local left_ref="$1"
  local right_ref="$2"
  local label="$3"
  local left right

  op_read_ref "$left_ref" || true
  left="$OP_READ_VALUE"
  op_read_ref "$right_ref" || true
  right="$OP_READ_VALUE"

  if [ -z "$left" ] || [ -z "$right" ]; then
    return
  fi

  if [ "$left" = "$right" ]; then
    echo "✗ INVALID: $label must differ"
    echo "  left:  $left_ref"
    echo "  right: $right_ref"
    missing=$((missing + 1))
  else
    echo "✓ distinct: $label"
  fi
}

# The port a Postgres URL names, checked without printing the URL.
#
# The API role must arrive at PlanetScale's PgBouncer on 6432 and the migrator
# at Postgres itself on 5432. A string on the wrong port is a deploy that fails
# later and further from the cause: the API on 5432 hits the cluster's own
# `max_connections` under load and answers 503 while Postgres is healthy; the
# migrator on 6432 loses its session advisory lock to the transaction pooler.
check_port_ref() {
  local ref="$1"
  local expected="$2"
  local label="$3"
  local port
  op_read_ref "$ref" || true
  # An absent string was already counted by check_ref; counting it twice would
  # report one missing field as two failures.
  [ -n "$OP_READ_VALUE" ] || return 0
  port="$(printf '%s' "$OP_READ_VALUE" |
    sed -nE 's#^postgres(ql)?://[^@/]*@[^/?]*:([0-9]+)(/.*)?$#\2#p')"
  if [ "$port" = "$expected" ]; then
    echo "✓ port $expected: $label"
  else
    echo "✗ INVALID: $label must name port $expected (found: ${port:-none})"
    missing=$((missing + 1))
  fi
}

check_runner_stream() {
  local vault="$1" field
  for field in certificate-chain private-key ca-certificate server-name; do
    check_ref "op://$vault/agentsfleet-runner-stream/$field"
  done
}

check_prod() {
  local v="$vault_prod"
  echo "-- checking PROD vault: $v ($stage)"

  # JWKS URL is derived from the issuer (the daemon builds
  # <issuer>/.well-known/jwks.json); the vault jwks-url field was removed.
  # OIDC_ISSUER is the single source of identity truth.
  check_url_ref "op://$v/clerk-prod/issuer"
  check_ref "op://$v/cloudflare-api-token/credential"
  check_ref "op://$v/npm-publish-token/credential"
  check_ref "op://$v/vercel-api-token/credential"
  check_ref "op://$v/vercel-bypass-website/credential"
  check_ref "op://$v/vercel-bypass-agents/credential"
  check_ref "op://$v/vercel-bypass-app/credential"
  check_ref "op://$v/posthog-prod/credential"
  check_ref "op://$v/clerk-prod/publishable-key"
  check_ref "op://$v/clerk-prod/secret-key"
  check_ref "op://$v/clerk-prod/webhook-secret"
  check_ref "op://$v/e2e-fixtures-email/regular"
  check_ref "op://$v/e2e-fixtures-email/admin"
  check_ref "op://$v/agentsfleet-admin/username"
  check_ref "op://$v/agentsfleet-admin/credential"
  check_ref "op://$v/encryption-master-key/credential"
  # Tailscale OAuth clients mint short-lived tagged access keys for CI and
  # persistent runner enrollment.
  check_ref "op://$v/tailscale/oauth-client-id"
  check_ref "op://$v/tailscale/oauth-secret"
  check_url_ref "op://$v/discord-ci-webhook/credential"
  check_url_ref "op://$v/discord-release-webhook/credential"
  check_ref "op://$v/fly-api-token/credential"

  if [ "$stage" = "deployment" ]; then
    check_runner_stream "$v"
    # Browser callbacks bind workspace intent with this agentsfleet-owned
    # signing key. `platform_secret_sync.sh approval-signing` syncs it into the
    # admin vault, and `agentsfleetd` reads it from there.
    check_ref "op://$v/approval-signing-secret/credential"
    check_ref "op://$v/cloudflare-r2/account-id"
    check_ref "op://$v/cloudflare-r2/access-key-id"
    check_ref "op://$v/cloudflare-r2/secret-access-key"
    check_ref "op://$v/cloudflare-r2/bucket"
    check_ref "op://$v/planetscale-prod/api-connection-string"
    check_ref "op://$v/planetscale-prod/migrator-connection-string"
    # One reference, not two. The hosted store had a restricted runtime URL
    # beside a root one; a self-hosted cluster on the private network has a
    # single seed and no second, more privileged credential to keep apart.
    check_ref "op://$v/nats-prod/api-url"
    check_ref "op://$v/grafana-prod/otlp-endpoint"
    check_ref "op://$v/grafana-prod/instance-id"
    check_ref "op://$v/grafana-prod/api-key"
    check_ref "op://$v/cloudflare-tunnel-prod/credential"
    # The release key signs every runner toolbox, and the runner refuses a
    # toolbox its built-in public key does not verify
    # (.github/actions/build-toolbox/action.yml).
    check_ref "op://$v/toolbox-release-key/private-key"
    check_ref "op://$v/toolbox-release-key/password"

    check_distinct \
      "op://$v/planetscale-prod/migrator-connection-string" \
      "op://$v/planetscale-prod/api-connection-string" \
      "prod postgres migrator vs api"
    check_port_ref "op://$v/planetscale-prod/api-connection-string" 6432 \
      "prod postgres api (PgBouncer)"
    check_port_ref "op://$v/planetscale-prod/migrator-connection-string" 5432 \
      "prod postgres migrator (direct)"
  fi

}

check_dev() {
  local v="$vault_dev"
  echo "-- checking DEV vault: $v ($stage)"

  # JWKS URL is derived from the issuer (the daemon builds
  # <issuer>/.well-known/jwks.json); the vault jwks-url field was removed.
  # OIDC_ISSUER is the single source of identity truth.
  check_url_ref "op://$v/clerk-dev/issuer"
  check_ref "op://$v/clerk-dev/publishable-key"
  check_ref "op://$v/clerk-dev/secret-key"
  check_ref "op://$v/clerk-dev/webhook-secret"
  check_ref "op://$v/e2e-fixtures-email/regular"
  check_ref "op://$v/e2e-fixtures-email/admin"
  check_ref "op://$v/agentsfleet-admin/username"
  check_ref "op://$v/agentsfleet-admin/credential"
  check_ref "op://$v/encryption-master-key/credential"
  check_ref "op://$v/posthog-dev/credential"
  check_ref "op://$v/fly-api-token/credential"
  # Development workflows post CI verdicts through the shared production
  # community webhook rather than storing a duplicate in the development vault.
  check_url_ref "op://$vault_prod/discord-ci-webhook/credential"

  if [ "$stage" = "deployment" ]; then
    check_runner_stream "$v"
    check_ref "op://$v/approval-signing-secret/credential"
    check_ref "op://$v/planetscale-dev/api-connection-string"
    check_ref "op://$v/planetscale-dev/migrator-connection-string"
    check_ref "op://$v/nats-dev/api-url"
    check_ref "op://$v/grafana-dev/otlp-endpoint"
    check_ref "op://$v/grafana-dev/instance-id"
    check_ref "op://$v/grafana-dev/api-key"
    check_ref "op://$v/cloudflare-tunnel-dev/credential"
    check_ref "op://$v/cloudflare-r2/account-id"
    check_ref "op://$v/cloudflare-r2/access-key-id"
    check_ref "op://$v/cloudflare-r2/secret-access-key"
    check_ref "op://$v/cloudflare-r2/bucket"
    # Dev signs its toolbox with the production release key, read from the
    # production vault (.github/workflows/deploy-dev-build.yml), because the
    # runner trusts one built-in key.
    check_ref "op://$vault_prod/toolbox-release-key/private-key"
    check_ref "op://$vault_prod/toolbox-release-key/password"

    check_distinct \
      "op://$v/planetscale-dev/migrator-connection-string" \
      "op://$v/planetscale-dev/api-connection-string" \
      "dev postgres migrator vs api"
    check_port_ref "op://$v/planetscale-dev/api-connection-string" 6432 \
      "dev postgres api (PgBouncer)"
    check_port_ref "op://$v/planetscale-dev/migrator-connection-string" 5432 \
      "dev postgres migrator (direct)"
  fi

}

case "$env_mode" in
  all)
    check_prod
    check_dev
    ;;
  dev)
    check_dev
    ;;
  prod)
    check_prod
    ;;
  *)
    echo "Unknown ENV: $env_mode (supported: all, dev, prod)" >&2
    exit 2
    ;;
esac

if [ "$missing" -gt 0 ]; then
  echo ""
  echo "❌ section 2 failed: $missing issue(s) detected"
  exit 1
fi

echo ""
echo "✅ section 2 passed"
