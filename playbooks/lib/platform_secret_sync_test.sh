#!/usr/bin/env bash
set -euo pipefail

script_dir="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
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
cleanup() {
  rm -rf -- "$work_dir"
}
trap cleanup EXIT

# The script runs from a copy, beside the real native apps and four made-up MCP
# apps, so adding, changing or retiring a real MCP app needs no change here.
stub_dir="$work_dir/bin"
script_under_test="$work_dir/lib/platform_secret_sync.sh"
apps_json="operations/apps/apps.json"
mkdir -p "$stub_dir" "$work_dir/lib" "$work_dir/${apps_json%/*}"
cp "$script_dir/platform_secret_sync.sh" "$script_dir/common.sh" "$work_dir/lib/"
jq 'map(select(.id | endswith("-mcp") | not)) + [
  {id: "new-mcp", client_auth: "client_secret_post"}, {id: "public-mcp", client_auth: "none"},
  {id: "waiting-mcp", client_auth: "client_secret_basic"}, {id: "retired-mcp", client_auth: "client_secret_post", retired: true}
]' "$script_dir/../$apps_json" >"$work_dir/$apps_json"

cat >"$stub_dir/op" <<'STUB'
#!/usr/bin/env bash
if [ "${1:-}" = "whoami" ]; then
  exit 0
fi
ref="${2:-}"
[[ -z "${MISSING_REF_MATCH:-}" || "$ref" != *"$MISSING_REF_MATCH"* ]] || exit 1
if [ -n "${EMPTY_REF_MATCH:-}" ] && [[ "$ref" == *"$EMPTY_REF_MATCH"* ]]; then
  exit 0
fi
case "$ref" in
  */agentsfleet-admin/api-key)
    printf '%s\n' "${OP_API_KEY:-ak_test_$(printf 'a%.0s' {1..32})}"
    ;;
  */agentsfleet-admin/platform_admin_workspace_id)
    printf '%s\n' "${OP_WORKSPACE_ID:-0190f5a2-4b2d-7c11-8d5e-2a5f31d98210}"
    ;;
  */openrouter/credential | */anthropic/credential)
    # These keys live in `openrouter-api-token` and `agentsfleet-anthropic-api-token`.
    exit 1
    ;;
  *)
    printf 'provider-secret-sentinel\n'
    ;;
esac
STUB

cat >"$stub_dir/curl" <<'STUB'
#!/usr/bin/env bash
# -e makes each `jq -e` key check below fail the write; without it they ran
# and their verdict was discarded.
set -euo pipefail
output=""
method=GET
payload=""
url=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    --output)
      output="$2"
      shift 2
      ;;
    --request)
      method="$2"
      shift 2
      ;;
    --data-binary)
      payload="${2#@}"
      shift 2
      ;;
    --config)
      shift 2
      ;;
    *)
      url="$1"
      shift
      ;;
  esac
done

if [ "$method" = "GET" ]; then
  if [ "${CURL_FAIL:-0}" = "1" ]; then
    exit 22
  fi
  if [ "${SECRET_EXISTS:-0}" = "1" ]; then
    printf '{"secrets":[{"name":"%s"}]}\n' "${EXPECTED_NAME:-}" >"$output"
  else
    printf '{"secrets":[]}\n' >"$output"
  fi
  exit 0
fi

# When testing the `all` target, `EXPECTED_NAME` is unset; derive the bag name
# from the payload so every synced bag is recorded and validated.
bag_name="${EXPECTED_NAME:-}"
if [ -z "$bag_name" ] && [ -n "$payload" ]; then
  bag_name="$(jq -r '.name // empty' "$payload")"
fi
if [ -n "${SYNCED_LOG:-}" ] && [ -n "$bag_name" ]; then
  printf '%s\n' "$bag_name" >>"$SYNCED_LOG"
fi
if [ -n "${FAIL_BAG:-}" ] && [ "$bag_name" = "$FAIL_BAG" ]; then
  exit 22
fi

# The exact keys and kind each bag must carry; one check below applies the list.
expected_kind="platform_key"
expected_provider=""
case "$bag_name" in
  app-github) expected='["app_id","app_slug","client_id","client_secret","private_key_pem","webhook_secret"]' ;;
  app-slack | app-linear) expected='["client_id","client_secret","signing_secret"]' ;;
  mail-smtp) expected='["from_address","host","password","port","username"]' ;;
  app-public-mcp) expected='["client_id"]' ;;
  app-zoho | app-jira | app-*-mcp) expected='["client_id","client_secret"]' ;;
  app-pushover) expected='["subscription_code","token"]' ;;
  approval-signing) expected='["webhook_secret"]' ;;
  decision-typesafe | search-parallel | search-exa | memory-openai | analytics-posthog) expected='["api_key"]' ;;
  model-blazeinfer | model-openrouter | model-anthropic)
    expected='["api_key","provider"]'
    expected_kind="provider_key"
    expected_provider="${bag_name#model-}"
    ;;
  storage-r2) expected='["access_key_id","secret_access_key"]' ;;
  *) expected="" ;;
esac
if [ -n "$expected" ]; then
  jq -e --arg bag "$bag_name" --arg method "$method" --arg kind "$expected_kind" --arg prov "$expected_provider" --argjson expected "$expected" '
    (.name == $bag or .data != null)
    and ($method != "POST" or .kind == $kind)
    and ((.data // {}) | keys == $expected)
    and ((.data // {}) as $data | ($data | has("provider") | not) or $data.provider == $prov)
  ' "$payload" >/dev/null
fi

printf '%s|%s\n' "$method" "$url" >>"$CALLS_FILE"
printf '{"name":"%s"}\n' "${RESPONSE_NAME:-$bag_name}" >"$output"
STUB

chmod +x "$stub_dir/op" "$stub_dir/curl"

run_sync() {
  local name="$1"
  local exists="${2:-0}"
  shift 2
  env \
    PATH="$stub_dir:$PATH" \
    ENV=dev \
    ALLOW_VAULT_READS=1 \
    ALLOW_PLATFORM_SECRET_WRITES=1 \
    SECRET_EXISTS="$exists" \
    EXPECTED_NAME="$name" \
    CALLS_FILE="$work_dir/calls" \
    "$@" \
    bash "$script_under_test" "$name" 2>&1
}

test_requires_explicit_write_approval() {
  local name="requires explicit write approval"
  local output status=0
  output="$(
    env PATH="$stub_dir:$PATH" ENV=dev ALLOW_VAULT_READS=1 \
      bash "$script_under_test" app-github 2>&1
  )" || status=$?

  if [ "$status" -ne 1 ] || [[ "$output" != *"write approval required"* ]]; then
    bad "$name" "write ran without approval"
  else
    ok "$name"
  fi
}

test_creates_complete_github_bag_without_leaking() {
  local name="creates complete GitHub bag without leaking"
  : >"$work_dir/calls"
  local output status=0
  output="$(run_sync app-github 0)" || status=$?

  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif ! grep -Fq \
    'POST|https://api-dev.agentsfleet.net/v1/workspaces/0190f5a2-4b2d-7c11-8d5e-2a5f31d98210/secrets' \
    "$work_dir/calls"; then
    bad "$name" "create did not use the workspace collection"
  elif [[ "$output" == *provider-secret-sentinel* ]] || [[ "$output" == *ak_test_* ]]; then
    bad "$name" "secret material reached output"
  else
    ok "$name"
  fi
}

test_replaces_existing_bag_in_one_put() {
  local name="replaces existing bag in one PUT"
  : >"$work_dir/calls"
  local output status=0
  output="$(run_sync app-github 1)" || status=$?

  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif ! grep -Fq \
    'PUT|https://api-dev.agentsfleet.net/v1/workspaces/0190f5a2-4b2d-7c11-8d5e-2a5f31d98210/secrets/app-github' \
    "$work_dir/calls"; then
    bad "$name" "replacement did not use the item route"
  else
    ok "$name"
  fi
}

test_maps_every_provider_field_name() {
  local name="maps every provider field name"
  local secret_name output status
  local -a secret_names=(app-slack app-zoho app-jira app-linear app-new-mcp app-public-mcp app-waiting-mcp app-retired-mcp app-pushover memory-openai analytics-posthog approval-signing decision-typesafe storage-r2 search-parallel search-exa model-blazeinfer model-openrouter model-anthropic)
  for secret_name in "${secret_names[@]}"; do
    : >"$work_dir/calls"
    status=0
    output="$(run_sync "$secret_name" 0)" || status=$?
    if [ "$status" -ne 0 ]; then
      bad "$name" "$secret_name failed: $output"
      return
    fi
  done
  ok "$name"
}

test_secret_sync_maps_smtp_relay() {
  local name="maps exactly the five mail-smtp fields"
  local output status=0
  : >"$work_dir/calls"
  output="$(run_sync mail-smtp 0)" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif [[ "$output" == *provider-secret-sentinel* ]]; then
    bad "$name" "the relay password reached output"
  else
    ok "$name"
  fi
}

test_rejects_invalid_inputs_before_writes() {
  local name="rejects invalid inputs before writes"
  local arguments case_entry expected output status
  local -a cases=(
    'app-github|OP_API_KEY=bad|api-key is missing or malformed'
    'app-github|OP_WORKSPACE_ID=bad|is not UUIDv7'
    'app-slack|EMPTY_REF_MATCH=client_secret|empty 1Password field'
    'unknown||unsupported platform secret'
    'github-app||unsupported platform secret'
    'app-unknown-mcp||unsupported platform secret'
  )
  for case_entry in "${cases[@]}"; do
    arguments="${case_entry#*|}"
    expected="${arguments#*|}"
    arguments="${arguments%%|*}"
    status=0
    if [ -n "$arguments" ]; then
      output="$(run_sync "${case_entry%%|*}" 0 "$arguments")" || status=$?
    else
      output="$(run_sync "${case_entry%%|*}" 0)" || status=$?
    fi
    if [ "$status" -eq 0 ] || [[ "$output" != *"$expected"* ]]; then
      bad "$name" "$case_entry did not fail closed: $output"
      return
    fi
  done
  ok "$name"
}

test_rejects_invalid_environment() {
  local name="rejects invalid environment" output status=0
  output="$(env PATH="$stub_dir:$PATH" ENV=staging ALLOW_VAULT_READS=1 ALLOW_PLATFORM_SECRET_WRITES=1 bash "$script_under_test" app-github 2>&1)" || status=$?
  if [ "$status" -ne 2 ] || [[ "$output" != *"ENV must be dev or prod"* ]]; then bad "$name" "$output"; else ok "$name"; fi
}

test_rejects_failed_or_mismatched_api_responses() {
  local name="rejects failed or mismatched API responses" output status=0
  output="$(run_sync app-github 0 CURL_FAIL=1)" || status=$?
  if [ "$status" -eq 0 ]; then bad "$name" "a failed list request passed"; return; fi
  status=0
  output="$(run_sync app-github 0 RESPONSE_NAME=wrong)" || status=$?
  if [ "$status" -eq 0 ]; then bad "$name" "a mismatched write response passed"; else ok "$name"; fi
}

test_ignores_ambient_api_endpoint_override() {
  local name="ignores ambient API endpoint override"
  local output status=0
  : >"$work_dir/calls"
  output="$(run_sync app-github 0 API_BASE=https://attacker.example)" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif grep -Eq attacker.example "$work_dir/calls"; then
    bad "$name" "provider secrets were sent to the ambient endpoint"
  elif ! grep -Eq api-dev.agentsfleet.net "$work_dir/calls"; then
    bad "$name" "the canonical development endpoint was not used"
  else
    ok "$name"
  fi
}

test_all_target_syncs_every_bag_and_fails_closed() {
  local name="all target syncs each bag once, skips an unregistered MCP app and fails closed"
  local synced_log="$work_dir/synced_all" output status=0 flag
  : >"$synced_log"
  output="$(run_sync all 0 EXPECTED_NAME="" SYNCED_LOG="$synced_log" MISSING_REF_MATCH=waiting-mcp-app/client_id)" || status=$?
  local expected_bags=(
    app-github app-slack app-linear app-jira app-zoho app-pushover
    app-new-mcp app-public-mcp
    mail-smtp memory-openai analytics-posthog approval-signing decision-typesafe
    storage-r2 search-parallel search-exa model-blazeinfer model-openrouter model-anthropic
  )
  if [ "$status" -ne 0 ]; then bad "$name" "all target failed unexpectedly: $output"; return; fi
  if ! output="$output$(diff <(printf '%s\n' "${expected_bags[@]}" | sort) <(sort "$synced_log"))"; then
    bad "$name" "all target synced other bags: $output"; return
  fi
  if [[ "$output" != *"app-waiting-mcp skipped: no client_id"* ]]; then bad "$name" "the skip was not reported"; return; fi
  for flag in FAIL_BAG=analytics-posthog MISSING_REF_MATCH=jira-app/client_id MISSING_REF_MATCH=new-mcp-app/client_secret; do
    if run_sync all 0 EXPECTED_NAME="" "$flag" >/dev/null; then bad "$name" "all target passed with $flag"; return; fi
  done
  ok "$name"
}

echo "platform-secret sync regression tests"
test_requires_explicit_write_approval
test_creates_complete_github_bag_without_leaking
test_replaces_existing_bag_in_one_put
test_maps_every_provider_field_name
test_secret_sync_maps_smtp_relay
test_all_target_syncs_every_bag_and_fails_closed
test_rejects_invalid_inputs_before_writes
test_rejects_invalid_environment
test_rejects_failed_or_mismatched_api_responses
test_ignores_ambient_api_endpoint_override

echo ""
echo "results: $passed passed, $failed failed"
test "$failed" -eq 0
