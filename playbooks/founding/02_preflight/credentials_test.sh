#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
script_under_test="$script_dir/02_credentials.sh"

passed=0
failed=0

ok() {
  passed=$((passed + 1))
  echo "  ✓ $1"
}

bad() {
  failed=$((failed + 1))
  echo "  ✗ $1: $2" >&2
}

work_dir="$(mktemp -d)"
stub_dir="$work_dir/bin"
mkdir -p "$stub_dir"

cleanup() {
  rm -rf -- "$work_dir"
}
trap cleanup EXIT

cat >"$stub_dir/op" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
[ "${1:-}" = "item" ] && [ "${2:-}" = "get" ] || exit 2
item="${3:-}"; vault=""
shift 3
while [ $# -gt 0 ]; do
  case "$1" in --vault) vault="${2:-}"; shift 2 ;; *) shift ;; esac
done
case "$item" in
  clerk-dev|clerk-prod) fields="issuer publishable-key secret-key webhook-secret" ;;
  e2e-fixtures-email) fields="regular admin" ;;
  agentsfleet-admin) fields="username credential" ;;
  tailscale) fields="oauth-client-id oauth-secret" ;;
  agentsfleet-runner-stream) fields="certificate-chain private-key ca-certificate server-name" ;;
  cloudflare-r2) fields="account-id access-key-id secret-access-key bucket" ;;
  planetscale-dev|planetscale-prod) fields="api-connection-string migrator-connection-string" ;;
  nats-dev|nats-prod) fields="api-url" ;;
  grafana-dev|grafana-prod) fields="otlp-endpoint instance-id api-key" ;;
  toolbox-release-key) fields="private-key password" ;;
  *) fields="credential" ;;
esac
printf '{"fields":['
first=1
for f in $fields; do
  ref="op://$vault/$item/$f"
  [ -n "${MISSING_REF:-}" ] && [ "$ref" = "$MISSING_REF" ] && continue
  if [ -n "${INVALID_URL_REF:-}" ] && [ "$ref" = "$INVALID_URL_REF" ]; then
    val="not-a-url"
  else
    case "$ref" in
      */issuer|*/grafana-url) val="https://provider.example.test" ;;
      */discord-*-webhook/credential) val="https://discord.example.test/${SECRET_SENTINEL:-stub-value}" ;;
      */migrator-connection-string) val="postgres://migrator:${SECRET_SENTINEL:-stub-value}@db.example.test:5432/agentsfleet?sslmode=verify-full" ;;
      */api-connection-string) val="postgres://api:${SECRET_SENTINEL:-stub-value}@db.example.test:6432/agentsfleet?sslmode=verify-full" ;;
      *) val="${SECRET_SENTINEL:-stub-value}" ;;
    esac
  fi
  [ "$first" -eq 1 ] || printf ','
  first=0
  printf '{"label":"%s","value":"%s"}' "$f" "$val"
done
printf ']}\n'
STUB
chmod +x "$stub_dir/op"

run_gate() {
  local stage="$1"
  local missing_ref="${2:-}"
  local target_env="${3:-dev}"
  local invalid_url_ref="${4:-}"

  env \
    PATH="$stub_dir:$PATH" \
    ENV="$target_env" \
    STAGE="$stage" \
    OP_READ_RETRIES=1 \
    OP_READ_MIN_INTERVAL_SECONDS=0 \
    MISSING_REF="$missing_ref" \
    INVALID_URL_REF="$invalid_url_ref" \
    SECRET_SENTINEL=do-not-print-provider-secret \
    bash "$script_under_test" 2>&1
}

test_bootstrap_checks_only_pre_priming_inputs() {
  local name="bootstrap checks only pre-priming inputs"
  local output status=0
  output="$(run_gate bootstrap \
    'op://ZMB_CD_DEV/planetscale-dev/api-connection-string')" || status=$?

  if [ "$status" -ne 0 ]; then
    bad "$name" "post-priming database output blocked bootstrap: $output"
  elif [[ "$output" == *"planetscale-dev/api-connection-string"* ]]; then
    bad "$name" "bootstrap read a post-priming database output"
  elif [[ "$output" != *"agentsfleet-admin/username"* ]] || \
       [[ "$output" != *"agentsfleet-admin/credential"* ]]; then
    bad "$name" "admin login inputs were not checked"
  else
    ok "$name"
  fi
}

test_post_deploy_values_are_not_early_inputs() {
  local name="post-deploy values are not early inputs"
  local -a refs=(
    'op://ZMB_CD_DEV/agentsfleet-admin/api-key'
    'op://ZMB_CD_DEV/agentsfleet-admin/platform_admin_workspace_id'
    'op://ZMB_CD_DEV/agentsfleet-dev-runner-ant/tailscale-hostname'
    'op://ZMB_CD_DEV/agentsfleet-dev-runner-ant/runner-token'
  )
  local ref early_stage

  # 8 independent run_gate invocations (4 refs × 2 stages), each a fresh fork
  # of 02_credentials.sh — the dominant cost of this file. They share no
  # state (each writes only to its own result file), so nothing about what
  # is being proven changes by running them concurrently; only the serial
  # short-circuit-on-first-failure ordering is lost, which this test never
  # relied on for correctness (every combination must pass regardless of
  # check order).
  local combo_dir; combo_dir="$(mktemp -d)"
  local pids=""
  for ref in "${refs[@]}"; do
    for early_stage in bootstrap deployment; do
      (
        status=0
        output="$(run_gate "$early_stage" "$ref")" || status=$?
        if [ "$status" -ne 0 ] || [[ "$output" == *"$ref"* ]]; then
          printf '%s was read during %s\n' "$ref" "$early_stage" \
            > "$combo_dir/$(echo "${ref}_${early_stage}" | tr -c 'A-Za-z0-9' '_')"
        fi
      ) &
      pids="$pids $!"
    done
  done
  for pid in $pids; do wait "$pid"; done

  local violation; violation="$(find "$combo_dir" -type f -print -quit)"
  if [ -n "$violation" ]; then
    bad "$name" "$(cat "$violation")"
    rm -rf -- "$combo_dir"
    return
  fi
  rm -rf -- "$combo_dir"
  ok "$name"
}

test_deployment_checks_complete_infrastructure_inputs() {
  local name="deployment checks complete infrastructure inputs"
  local output status=0
  output="$(run_gate deployment)" || status=$?
  local -a refs=(
    'approval-signing-secret/credential'
    'planetscale-dev/api-connection-string'
    'planetscale-dev/migrator-connection-string'
    'nats-dev/api-url'
    'agentsfleet-runner-stream/certificate-chain'
    'agentsfleet-runner-stream/private-key'
    'agentsfleet-runner-stream/ca-certificate'
    'agentsfleet-runner-stream/server-name'
    'grafana-dev/otlp-endpoint'
    'grafana-dev/instance-id'
    'grafana-dev/api-key'
    'cloudflare-tunnel-dev/credential'
    'cloudflare-r2/account-id'
    'cloudflare-r2/access-key-id'
    'cloudflare-r2/secret-access-key'
    'cloudflare-r2/bucket'
  )
  local ref

  if [ "$status" -ne 0 ]; then
    bad "$name" "complete development inventory failed: $output"
    return
  fi
  for ref in "${refs[@]}"; do
    if [[ "$output" != *"$ref"* ]]; then
      bad "$name" "missing inventory check: $ref"
      return
    fi
  done
  if [[ "$output" == *"github-app/"* ]] ||
     [[ "$output" == *"agentsfleet-admin/api-key"* ]] ||
     [[ "$output" == *"agentsfleet-fleets-investigation-service-token/"* ]]; then
    bad "$name" "post-deploy operations input blocked initial deployment"
  elif [[ "$output" == *do-not-print-provider-secret* ]]; then
    bad "$name" "gate printed a provider secret"
  else
    ok "$name"
  fi
}

test_deployment_rejects_missing_runtime_input() {
  local name="deployment rejects a missing runtime input"
  local ref='op://ZMB_CD_DEV/approval-signing-secret/credential'
  local output status=0
  output="$(run_gate deployment "$ref")" || status=$?

  if [ "$status" -ne 1 ]; then
    bad "$name" "missing input returned status $status"
  elif [[ "$output" != *"MISSING: $ref"* ]]; then
    bad "$name" "failure did not name $ref"
  elif [[ "$output" == *do-not-print-provider-secret* ]]; then
    bad "$name" "failure printed a provider secret"
  else
    ok "$name"
  fi
}

test_prod_checks_both_discord_webhooks() {
  local name="production checks development and release Discord webhooks"
  local output status=0
  output="$(run_gate bootstrap '' prod)" || status=$?

  if [ "$status" -ne 0 ]; then
    bad "$name" "complete production inventory failed: $output"
  elif [[ "$output" != *"discord-ci-webhook/credential"* ]]; then
    bad "$name" "development webhook was not checked"
  elif [[ "$output" != *"discord-release-webhook/credential"* ]]; then
    bad "$name" "release webhook was not checked"
  elif [[ "$output" == *do-not-print-provider-secret* ]]; then
    bad "$name" "gate printed a webhook secret"
  else
    ok "$name"
  fi
}

test_dev_checks_ci_discord_webhook() {
  local name="development checks its shared CI Discord webhook"
  local output status=0
  output="$(run_gate bootstrap)" || status=$?

  if [ "$status" -ne 0 ]; then
    bad "$name" "complete development inventory failed: $output"
  elif [[ "$output" != *"ZMB_CD_PROD/discord-ci-webhook/credential"* ]]; then
    bad "$name" "shared CI webhook was not checked"
  elif [[ "$output" == *do-not-print-provider-secret* ]]; then
    bad "$name" "gate printed the webhook secret"
  else
    ok "$name"
  fi
}

test_prod_rejects_malformed_discord_webhook() {
  local name="production rejects a malformed Discord webhook"
  local ref='op://ZMB_CD_PROD/discord-release-webhook/credential'
  local output status=0
  output="$(run_gate bootstrap '' prod "$ref")" || status=$?

  if [ "$status" -ne 1 ]; then
    bad "$name" "malformed webhook returned status $status"
  elif [[ "$output" != *"INVALID URL: $ref"* ]]; then
    bad "$name" "failure did not name $ref"
  elif [[ "$output" == *not-a-url* ]]; then
    bad "$name" "failure printed the malformed credential"
  else
    ok "$name"
  fi
}

test_smtp_relay_is_a_post_deploy_input() {
  local name="smtp-relay is a post-deploy input"
  local stage output status

  # The invite email degrades to `unconfigured` without the relay, so the
  # item must never block a gate that runs before the first deployment.
  for stage in bootstrap deployment; do
    status=0
    output="$(run_gate "$stage" "" all)" || status=$?
    if [ "$status" -ne 0 ]; then
      bad "$name" "$stage gate failed with every item present: $output"
      return
    fi
    if [[ "$output" == *"smtp-relay/"* ]]; then
      bad "$name" "$stage gate read the post-deploy smtp-relay item"
      return
    fi
  done
  ok "$name"
}

test_unknown_stage_fails_closed() {
  local name="unknown stage fails closed"
  local output status=0
  output="$(run_gate nope)" || status=$?
  if [ "$status" -eq 2 ] && [[ "$output" == *"Unknown STAGE"* ]]; then
    ok "$name"
  else
    bad "$name" "unknown stage returned status $status: $output"
  fi
}

test_runner_stream_runtime_material_is_deployment_only() {
  local target_env field ref output status
  for target_env in dev prod; do
    for field in certificate-chain private-key ca-certificate server-name; do
      case "$target_env" in dev) ref="op://ZMB_CD_DEV/agentsfleet-runner-stream/$field" ;; prod) ref="op://ZMB_CD_PROD/agentsfleet-runner-stream/$field" ;; esac
      status=0
      output="$(run_gate deployment "$ref" "$target_env")" || status=$?
      if [ "$status" -ne 1 ] || [[ "$output" != *"MISSING: $ref"* ]]; then
        bad "stream deployment input" "$target_env did not refuse missing $field"
        return
      fi
    done
    output="$(run_gate bootstrap '' "$target_env")" || { bad "stream bootstrap boundary" "$output"; return; }
    if [[ "$output" == *agentsfleet-runner-stream/* ]]; then
      bad "stream bootstrap boundary" "bootstrap read post-generation material"
      return
    fi
    output="$(run_gate deployment '' "$target_env")" || { bad "complete stream inventory" "$output"; return; }
    if [[ "$output" == *agentsfleet-runner-stream/ca-private-key* ]] || [[ "$output" == *do-not-print-provider-secret* ]]; then
      bad "stream runtime boundary" "deployment read signing material or printed a value"
      return
    fi
  done
  ok "stream runtime inputs are required only at deployment"
}

echo "credential-stage regression tests"
test_runner_stream_runtime_material_is_deployment_only
test_bootstrap_checks_only_pre_priming_inputs
test_post_deploy_values_are_not_early_inputs
test_deployment_checks_complete_infrastructure_inputs
test_deployment_rejects_missing_runtime_input
test_prod_checks_both_discord_webhooks
test_dev_checks_ci_discord_webhook
test_prod_rejects_malformed_discord_webhook
test_smtp_relay_is_a_post_deploy_input
test_unknown_stage_fails_closed

echo ""
echo "results: $passed passed, $failed failed"
test "$failed" -eq 0
