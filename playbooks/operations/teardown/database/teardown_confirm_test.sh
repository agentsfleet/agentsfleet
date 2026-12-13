#!/usr/bin/env bash
#
# The confirmation in front of the real 02_teardown.sh, in every environment
# and input it can meet.
#
# gate_env_test.sh proves the gate dispatches and stubs every step; this runs
# the real step with stub `op`, `docker` and `sleep`, so "teardown ran" means
# the step reached `docker run`, and nothing touches a database. Development
# takes ALLOW_DATABASE_TEARDOWN=1 as its confirmation and reads no input;
# production runs only when the operator types PRODUCTION.

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
STEP="$SCRIPT_DIR/02_teardown.sh"
readonly DATABASE_URL_SENTINEL="postgres://teardown-user:teardown-sentinel@db.example.test/app"

passed=0
failed=0
work_dir="$(mktemp -d)"
trap 'rm -rf -- "$work_dir"' EXIT
stub_dir="$work_dir/bin"
mkdir -p "$stub_dir"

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
printf '%s\n' "$*" >>"$CASE_DIR/op.log"
case "${1:-} ${2:-}" in
  "whoami "*) exit 0 ;;
  "read "*"/migrator-connection-string") printf '%s\n' "$STUB_DATABASE_URL" ;;
  *) echo "unexpected op call: $*" >&2; exit 1 ;;
esac
STUB
printf '#!/usr/bin/env bash\nprintf "%%s\\n" "$*" >>"$CASE_DIR/docker.log"\n' >"$stub_dir/docker"
printf '#!/usr/bin/env bash\nexit 0\n' >"$stub_dir/sleep"
chmod +x "$stub_dir/op" "$stub_dir/docker" "$stub_dir/sleep"

# Runs the real step. $1 case name, $2 ENV, $3 what standard input holds
# ("closed" for none). Prints the case directory; the exit status is in it.
run_step() {
  local case_dir="$work_dir/$1" status=0
  mkdir -p "$case_dir"
  : >"$case_dir/op.log"
  : >"$case_dir/docker.log"
  if [ "$3" = "closed" ]; then
    env -i PATH="${stub_dir}:/usr/bin:/bin" HOME="$HOME" CASE_DIR="$case_dir" \
      STUB_DATABASE_URL="$DATABASE_URL_SENTINEL" ALLOW_VAULT_READS=1 \
      ALLOW_DATABASE_TEARDOWN=1 ENV="$2" \
      bash "$STEP" </dev/null >"$case_dir/out" 2>&1 || status=$?
  else
    env -i PATH="${stub_dir}:/usr/bin:/bin" HOME="$HOME" CASE_DIR="$case_dir" \
      STUB_DATABASE_URL="$DATABASE_URL_SENTINEL" ALLOW_VAULT_READS=1 \
      ALLOW_DATABASE_TEARDOWN=1 ENV="$2" \
      bash "$STEP" <<<"$3" >"$case_dir/out" 2>&1 || status=$?
  fi
  printf '%s' "$status" >"$case_dir/status"
  printf '%s' "$case_dir"
}

# $1 case name, $2 ENV, $3 input, $4 the vault the URL must come from.
assert_teardown_ran() {
  local name="$1" case_dir
  case_dir="$(run_step "$name" "$2" "$3")"
  if [ "$(cat "$case_dir/status")" != "0" ]; then
    bad "$name" "expected exit 0, got $(cat "$case_dir/status"): $(tail -3 "$case_dir/out")"
  elif ! grep -q '^run ' "$case_dir/docker.log"; then
    bad "$name" "the teardown never reached docker run"
  elif ! grep -q "/${4}/migrator-connection-string\$" "$case_dir/op.log"; then
    bad "$name" "the URL was not read from $4: $(paste -sd '|' "$case_dir/op.log")"
  elif grep -q "teardown-sentinel" "$case_dir/docker.log" "$case_dir/out"; then
    bad "$name" "the connection string reached a process argument or the output"
  else
    ok "$name"
  fi
}

# $1 case name, $2 input.
assert_prod_refused() {
  local name="$1" case_dir
  case_dir="$(run_step "$name" prod "$2")"
  if [ "$(cat "$case_dir/status")" = "0" ]; then
    bad "$name" "expected a refusal, got exit 0"
  elif [ -s "$case_dir/docker.log" ]; then
    bad "$name" "docker ran although the confirmation failed: $(cat "$case_dir/docker.log")"
  elif ! grep -q 'Skipping PRODUCTION teardown' "$case_dir/out"; then
    bad "$name" "the refusal does not say it skipped: $(tail -3 "$case_dir/out")"
  else
    ok "$name"
  fi
}

test_should_tear_down_dev_with_standard_input_closed() {
  assert_teardown_ran should_tear_down_dev_with_standard_input_closed \
    dev closed ZMB_CD_DEV/planetscale-dev
}

test_should_tear_down_dev_whatever_line_is_waiting() {
  assert_teardown_ran should_tear_down_dev_whatever_line_is_waiting \
    dev "something else" ZMB_CD_DEV/planetscale-dev
}

test_should_tear_down_prod_when_production_is_typed() {
  assert_teardown_ran should_tear_down_prod_when_production_is_typed \
    prod PRODUCTION ZMB_CD_PROD/planetscale-prod
}

test_should_refuse_prod_when_another_word_is_typed() {
  assert_prod_refused should_refuse_prod_when_another_word_is_typed prod
}

test_should_refuse_prod_when_standard_input_is_closed() {
  assert_prod_refused should_refuse_prod_when_standard_input_is_closed closed
}

test_should_tear_down_dev_with_standard_input_closed
test_should_tear_down_dev_whatever_line_is_waiting
test_should_tear_down_prod_when_production_is_typed
test_should_refuse_prod_when_another_word_is_typed
test_should_refuse_prod_when_standard_input_is_closed

printf '\n%d passed, %d failed\n' "$passed" "$failed"
[ "$failed" -eq 0 ]
