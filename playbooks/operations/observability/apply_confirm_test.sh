#!/usr/bin/env bash

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
readonly APPLY="$SCRIPT_DIR/03_apply.sh"

passed=0
failed=0
work_dir="$(mktemp -d)"
stub_dir="$work_dir/bin"
calls="$work_dir/calls"
mkdir -p "$stub_dir"
trap 'rm -rf "$work_dir"' EXIT

ok() { printf 'ok   %s\n' "$1"; passed=$((passed + 1)); }
bad() { printf 'FAIL %s\n       %s\n' "$1" "$2" >&2; failed=$((failed + 1)); }

cat >"$stub_dir/op" <<'STUB'
#!/usr/bin/env bash
printf 'op %s\n' "$*" >>"$CALLS"
case "${1:-}" in
  whoami) printf 'stub-user\n' ;;
  read)
    case "${2:-}" in
      */grafana-url) printf 'https://grafana.example.test\n' ;;
      */grafana-sa-token) printf 'grafana-token\n' ;;
      */grafana-namespace) printf 'default\n' ;;
      */prometheus-datasource-uid) printf 'prom-uid\n' ;;
      */loki-datasource-uid) printf 'loki-uid\n' ;;
      *) exit 1 ;;
    esac
    ;;
  *) exit 1 ;;
esac
STUB

cat >"$stub_dir/curl" <<'STUB'
#!/usr/bin/env bash
printf 'curl %s\n' "$*" >>"$CALLS"
output_file=""
previous=""
for arg in "$@"; do
  if [ "$previous" = "--output" ]; then
    output_file="$arg"
  fi
  previous="$arg"
done
if [ -n "$output_file" ]; then
  printf '{"metadata":{"resourceVersion":"1"},"spec":{"title":"agentsfleet — development"}}\n' >"$output_file"
fi
printf '200'
STUB

chmod +x "$stub_dir/op" "$stub_dir/curl"

run_apply() {
  : >"$calls"
  env PATH="${stub_dir}:$PATH" CALLS="$calls" "$@" bash "$APPLY" 2>&1
}

test_should_refuse_prod_apply_without_typed_confirmation() {
  local name="test_should_refuse_prod_apply_without_typed_confirmation"
  local output status=0
  output="$(run_apply OBS_ENV=prod <<<"dev")" || status=$?
  if [ "$status" -eq 0 ] || [ -s "$calls" ]; then
    bad "$name" "prod apply accepted wrong confirmation word: $output"
    return
  fi

  status=0
  output="$(run_apply OBS_ENV=prod </dev/null)" || status=$?
  if [ "$status" -eq 0 ] || [ -s "$calls" ]; then
    bad "$name" "prod apply proceeded with closed stdin: $output"
  else
    ok "$name"
  fi
}

test_should_proceed_when_prod_is_confirmed() {
  local name="test_should_proceed_when_prod_is_confirmed"
  local output status=0
  output="$(run_apply OBS_ENV=prod <<<"prod")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "prod apply failed with confirmation: $output"
  elif ! grep -q '^op ' "$calls" || ! grep -q '^curl ' "$calls"; then
    bad "$name" "prod apply did not call op and curl after confirmation: $output"
  else
    ok "$name"
  fi
}

test_should_skip_prompt_on_dev_apply() {
  local name="test_should_skip_prompt_on_dev_apply"
  local output status=0
  output="$(run_apply OBS_ENV=dev </dev/null)" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "dev apply failed with closed stdin: $output"
  elif ! grep -q '^op ' "$calls" || ! grep -q '^curl ' "$calls"; then
    bad "$name" "dev apply did not run op and curl: $output"
  else
    ok "$name"
  fi
}

test_should_refuse_prod_apply_without_typed_confirmation
test_should_proceed_when_prod_is_confirmed
test_should_skip_prompt_on_dev_apply

printf '\n%d passed, %d failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
