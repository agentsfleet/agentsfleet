#!/usr/bin/env bash
# The deployment gate refuses a Postgres string on the wrong port.
#
# Split from credentials_test.sh, which is at the file cap: these cases share
# its stub shape but test one clause, and they need a stub that can put each
# string on a port of the test's choosing.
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

# Every item answers once; the two Postgres fields answer on the ports the test
# chose, with the password carried so a leak would be visible in the output.
cat >"$stub_dir/op" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
[ "${1:-}" = "item" ] && [ "${2:-}" = "get" ] || exit 2
item="${3:-}"; vault=""
shift 3
while [ $# -gt 0 ]; do
  case "$1" in --vault) vault="${2:-}"; shift 2 ;; *) shift ;; esac
done
if [ -n "${OP_CALL_LOG:-}" ]; then
  printf '%s/%s\n' "$vault" "$item" >> "$OP_CALL_LOG"
fi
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
  case "$ref" in
    */issuer|*/grafana-url|*/discord-*-webhook/credential) val="https://provider.example.test" ;;
    */migrator-connection-string) val="postgres://migrator:${SECRET_SENTINEL}@db.example.test:${MIGRATOR_PORT}/agentsfleet?sslmode=verify-full" ;;
    */api-connection-string) val="postgres://api:${SECRET_SENTINEL}@db.example.test:${API_PORT}/agentsfleet?sslmode=verify-full" ;;
    *) val="stub-value" ;;
  esac
  [ "$first" -eq 1 ] || printf ','
  first=0
  printf '{"label":"%s","value":"%s"}' "$f" "$val"
done
printf ']}\n'
STUB
chmod +x "$stub_dir/op"

run_gate() {
  local api_port="$1"
  local migrator_port="$2"
  local target_env="${3:-dev}"
  local call_log="${4:-}"
  env \
    PATH="$stub_dir:$PATH" \
    ENV="$target_env" \
    STAGE=deployment \
    OP_READ_RETRIES=1 \
    OP_READ_MIN_INTERVAL_SECONDS=0 \
    OP_CALL_LOG="$call_log" \
    API_PORT="$api_port" \
    MIGRATOR_PORT="$migrator_port" \
    SECRET_SENTINEL=do-not-print-provider-secret \
    bash "$script_under_test" 2>&1
}

test_the_right_ports_pass() {
  local name="api on 6432 and migrator on 5432 pass"
  local output status=0
  output="$(run_gate 6432 5432)" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "gate failed: $output"
  elif [[ "$output" != *"✓ port 6432: dev postgres api"* ]] ||
       [[ "$output" != *"✓ port 5432: dev postgres migrator"* ]]; then
    bad "$name" "port checks did not report: $output"
  else
    ok "$name"
  fi
}

test_the_api_string_off_the_pooler_port_fails() {
  local name="api on 5432 is refused"
  local output status=0
  output="$(run_gate 5432 5432)" || status=$?
  if [ "$status" -eq 0 ]; then
    bad "$name" "gate passed an API string on the direct port"
  elif [[ "$output" != *"dev postgres api (PgBouncer) must name port 6432 (found: 5432)"* ]]; then
    bad "$name" "wrong refusal: $output"
  else
    ok "$name"
  fi
}

test_the_migrator_string_on_the_pooler_port_fails() {
  local name="migrator on 6432 is refused"
  local output status=0
  output="$(run_gate 6432 6432)" || status=$?
  if [ "$status" -eq 0 ]; then
    bad "$name" "gate passed a migrator string on the pooler port"
  elif [[ "$output" != *"dev postgres migrator (direct) must name port 5432 (found: 6432)"* ]]; then
    bad "$name" "wrong refusal: $output"
  else
    ok "$name"
  fi
}

test_no_secret_is_printed_on_refusal() {
  local name="a refused string never prints its password"
  local output
  output="$(run_gate 5432 6432 || true)"
  if [[ "$output" == *"do-not-print-provider-secret"* ]]; then
    bad "$name" "the password reached the output"
  else
    ok "$name"
  fi
}

test_each_unique_item_is_fetched_once() {
  local name="fetches each unique 1Password item once (no per-field or subshell re-reads)"
  local dev_log="$work_dir/dev.calls" all_log="$work_dir/all.calls"
  local dev_total dev_unique dev_pg all_total all_unique
  run_gate 6432 5432 dev "$dev_log" >/dev/null
  run_gate 6432 5432 all "$all_log" >/dev/null
  dev_total="$(wc -l < "$dev_log" | tr -d ' ')"
  dev_unique="$(sort -u "$dev_log" | wc -l | tr -d ' ')"
  dev_pg="$(grep -c '^ZMB_CD_DEV/planetscale-dev$' "$dev_log")"
  all_total="$(wc -l < "$all_log" | tr -d ' ')"
  all_unique="$(sort -u "$all_log" | wc -l | tr -d ' ')"
  if [ "$dev_total" -ne "$dev_unique" ] || [ "$dev_pg" -ne 1 ]; then
    bad "$name" "dev fetched $dev_total times for $dev_unique unique items (planetscale-dev=$dev_pg)"
  elif [ "$all_total" -ne "$all_unique" ]; then
    bad "$name" "all fetched $all_total times for $all_unique unique items"
  else
    ok "$name (dev=$dev_total, all=$all_total)"
  fi
}

echo "credential-port regression tests"
test_the_right_ports_pass
test_the_api_string_off_the_pooler_port_fails
test_the_migrator_string_on_the_pooler_port_fails
test_no_secret_is_printed_on_refusal
test_each_unique_item_is_fetched_once

echo ""
echo "results: $passed passed, $failed failed"
test "$failed" -eq 0
