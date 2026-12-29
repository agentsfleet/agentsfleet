#!/usr/bin/env bash

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
SCRIPT="$SCRIPT_DIR/02_vercel_env.sh"
passed=0
failed=0
work_dir="$(mktemp -d)"
stub_dir="$work_dir/bin"
calls="$work_dir/calls"
captures="$work_dir/captures"
mkdir -p "$stub_dir" "$captures"
trap 'rm -rf "$work_dir"' EXIT

ok() {
  printf 'ok   %s\n' "$1"
  passed=$((passed + 1))
}

bad() {
  printf 'FAIL %s\n       %s\n' "$1" "$2" >&2
  failed=$((failed + 1))
}

cat >"$stub_dir/op" <<'STUB'
#!/usr/bin/env bash
case "${1:-}" in
  whoami) printf 'stub-user\n' ;;
  read)
    case "${2:-}" in
      */vercel-api-token/credential) printf 'vercel-secret\n' ;;
      */posthog-*/credential) printf 'posthog-value\n' ;;
      */clerk-*/publishable-key) printf 'clerk-publishable\n' ;;
      */clerk-*/secret-key) printf 'clerk-secret\n' ;;
      *) exit 1 ;;
    esac
    ;;
  *) exit 1 ;;
esac
STUB

cat >"$stub_dir/curl" <<'STUB'
#!/usr/bin/env bash
printf '%s\n' "$*" >>"$CALLS"
method=GET
input_file=""
previous=""
for argument in "$@"; do
  case "$previous" in
    --request) method="$argument" ;;
    --data-binary) input_file="${argument#@}" ;;
  esac
  previous="$argument"
done
url="${*: -1}"

if [ "$method" = "POST" ]; then
  cp "$input_file" "$CAPTURES/$(date +%s%N).json"
  printf '{"created":true}\n'
elif [[ "$url" == */v10/projects/agentsfleet-website ]]; then
  printf '{"id":"website-id"}\n'
elif [[ "$url" == */v10/projects/agentsfleet-app ]]; then
  printf '{"id":"app-id"}\n'
elif [[ "$url" == */env?decrypt=false ]]; then
  printf '{"envs":[]}\n'
elif [[ "$url" == */v10/projects?limit=100 ]]; then
  printf '{"projects":[]}\n'
else
  printf '{}\n'
fi
STUB

chmod +x "$stub_dir/op" "$stub_dir/curl"

run_script() {
  : >"$calls"
  rm -f "$captures"/*
  env \
    PATH="$stub_dir:$PATH" \
    CALLS="$calls" \
    CAPTURES="$captures" \
    "$@" 2>&1
}

test_should_apply_complete_matrix_without_exposing_values() {
  local name="test_should_apply_complete_matrix_without_exposing_values"
  local output status=0
  output="$(
    run_script ENV=dev bash "$SCRIPT" --apply
  )" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "dev apply failed: $output"
    return
  elif [ "$(find "$captures" -type f | wc -l | tr -d ' ')" -ne 8 ]; then
    bad "$name" "expected eight preview target updates"
    return
  elif ! grep -ERq '"preview"' "$captures" || grep -ERq '"production"' "$captures"; then
    bad "$name" "dev apply did not target preview exclusively"
    return
  elif grep -Eq 'vercel-secret|posthog-value|clerk-secret' "$calls"; then
    bad "$name" "a credential appeared in process arguments"
    return
  fi

  status=0
  output="$(
    run_script ENV=prod bash "$SCRIPT" --apply <<<"prod"
  )" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "prod apply failed: $output"
  elif [ "$(find "$captures" -type f | wc -l | tr -d ' ')" -ne 8 ]; then
    bad "$name" "expected eight production target updates"
  elif ! grep -ERq '"production"' "$captures" || grep -ERq '"preview"' "$captures"; then
    bad "$name" "prod apply did not target production exclusively"
  elif grep -Eq 'vercel-secret|posthog-value|clerk-secret' "$calls"; then
    bad "$name" "a credential appeared in process arguments"
  elif ! grep -ERq '"key": "NEXT_PUBLIC_API_URL"' "$captures"; then
    bad "$name" "dashboard API URL was not managed"
  elif ! grep -ERq '"key": "CLERK_SECRET_KEY"' "$captures"; then
    bad "$name" "dashboard Clerk secret was not managed"
  elif ! grep -ERq '"key": "VITE_APP_BASE_URL"' "$captures"; then
    bad "$name" "website dashboard URL was not managed"
  elif grep -ERq 'agentsfleet-agents-dev' "$calls" "$captures"; then
    bad "$name" "the static installer received unused environment values"
  else
    ok "$name"
  fi
}

test_should_refuse_apply_without_explicit_dev_or_prod() {
  local name="test_should_refuse_apply_without_explicit_dev_or_prod"
  local env_value output status
  for env_value in "" "all" "staging"; do
    status=0
    : >"$calls"
    rm -f "$captures"/*
    if [ -z "$env_value" ]; then
      output="$(env -u ENV PATH="${stub_dir}:$PATH" CALLS="$calls" CAPTURES="$captures" bash "$SCRIPT" --apply 2>&1)" || status=$?
    else
      output="$(env PATH="${stub_dir}:$PATH" CALLS="$calls" CAPTURES="$captures" ENV="$env_value" bash "$SCRIPT" --apply 2>&1)" || status=$?
    fi
    if [ "$status" -ne 2 ] || [ -s "$calls" ] || find "$captures" -type f | grep -q .; then
      bad "$name" "apply ENV='$env_value' exited ${status}: $output"
      return
    fi
  done
  ok "$name"
}

test_should_require_prod_confirmation_on_vercel_apply() {
  local name="test_should_require_prod_confirmation_on_vercel_apply"
  local output status=0
  output="$(run_script ENV=prod bash "$SCRIPT" --apply <<<"dev")" || status=$?
  if [ "$status" -eq 0 ] || [ -s "$calls" ] || find "$captures" -type f | grep -q .; then
    bad "$name" "prod apply accepted wrong confirmation word: $output"
    return
  fi

  status=0
  output="$(run_script ENV=prod bash "$SCRIPT" --apply </dev/null)" || status=$?
  if [ "$status" -eq 0 ] || [ -s "$calls" ] || find "$captures" -type f | grep -q .; then
    bad "$name" "prod apply proceeded without confirmation: $output"
  else
    ok "$name"
  fi
}

test_should_report_drift_without_writes() {
  local name="test_should_report_drift_without_writes"
  local output status=0
  output="$(run_script bash "$SCRIPT" --check)" || status=$?
  if [ "$status" -eq 0 ]; then
    bad "$name" "empty Vercel projects passed the drift check"
  elif find "$captures" -type f | grep -q .; then
    bad "$name" "read-only check wrote Vercel values"
  else
    ok "$name"
  fi
}

test_should_ignore_ambient_api_endpoint_override() {
  local name="test_should_ignore_ambient_api_endpoint_override"
  local output status=0
  output="$(
    run_script VERCEL_API=https://attacker.example bash "$SCRIPT" --check
  )" || status=$?
  if [ "$status" -eq 0 ] || grep -Eq attacker.example "$calls" ||
    ! grep -Eq api.vercel.com "$calls"; then
    bad "$name" "check used the ambient endpoint: $output"
    return
  fi
  status=0
  output="$(
    run_script ENV=dev VERCEL_API=https://attacker.example \
      bash "$SCRIPT" --apply
  )" || status=$?
  if [ "$status" -ne 0 ] || grep -Eq attacker.example "$calls" ||
    ! grep -Eq api.vercel.com "$calls"; then
    bad "$name" "apply used the ambient endpoint: $output"
  else
    ok "$name"
  fi
}

test_should_scope_check_by_environment_and_refuse_invalid_env() {
  local name="test_should_scope_check_by_environment_and_refuse_invalid_env"
  local output status=0
  output="$(run_script ENV=dev bash "$SCRIPT" --check)" || status=$?
  if [ "$status" -eq 0 ] || ! grep -q '\[preview\]' <<<"$output" || grep -q '\[production\]' <<<"$output"; then
    bad "$name" "ENV=dev --check did not scope to preview only: $output"
    return
  fi

  status=0
  output="$(run_script ENV=prod bash "$SCRIPT" --check)" || status=$?
  if [ "$status" -eq 0 ] || ! grep -q '\[production\]' <<<"$output" || grep -q '\[preview\]' <<<"$output"; then
    bad "$name" "ENV=prod --check did not scope to production only: $output"
    return
  fi

  status=0
  output="$(run_script ENV=staging bash "$SCRIPT" --check)" || status=$?
  if [ "$status" -ne 2 ] || [ -s "$calls" ]; then
    bad "$name" "ENV=staging --check did not exit 2 before calling API: $output"
  else
    ok "$name"
  fi
}

test_should_apply_complete_matrix_without_exposing_values
test_should_refuse_apply_without_explicit_dev_or_prod
test_should_require_prod_confirmation_on_vercel_apply
test_should_report_drift_without_writes
test_should_scope_check_by_environment_and_refuse_invalid_env
test_should_ignore_ambient_api_endpoint_override

printf '\n%d passed, %d failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
