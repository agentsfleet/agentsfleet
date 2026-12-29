#!/usr/bin/env bash
# Regression tests for what host preparation installs and what it asks of a
# host's cgroups.
#
#     bash playbooks/lib/runner/runner_prepare_test.sh
#
# Split out of runner_test.sh, which was already past the 350-line cap. Both
# run on the stub harness in runner_test_support.sh.

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=./runner_test_support.sh
source "$SCRIPT_DIR/runner_test_support.sh"

# The package names every `apt-get install` the last run sent to the host
# named, one per line, whether the command ran over one line or continued onto
# the next with a backslash.
installed_packages() {
  awk '
    /apt-get install/ { collecting = 1 }
    collecting {
      line = $0
      sub(/.*--no-install-recommends/, "", line)
      continued = (line ~ /\\[ \t]*$/)
      sub(/\\[ \t]*$/, "", line)
      count = split(line, words, " ")
      for (i = 1; i <= count; i++) print words[i]
      if (!continued) collecting = 0
    }
  ' "$calls"
}

# The names among the arguments after `packages` that `packages`, one name per
# line, does not hold, on one line.
missing_from() {
  local packages="$1" package missing=""
  shift
  for package in "$@"; do
    grep -qx "$package" <<<"$packages" || missing="$missing $package"
  done
  printf '%s' "${missing# }"
}

# The runner starts no `git` and no `openssl` (it fetches repositories with a
# native library and verifies TLS on its own), and a host that never runs the
# development lane's WireGuard peer or its private-stream probes has no use
# for either. Every host keeps what runs beside the runner: the collector
# unit's nft, ip, the trust store, curl and jq.
test_should_install_only_what_a_runner_host_runs() {
  local name="test_should_install_only_what_a_runner_host_runs"
  local output status=0 packages missing present package

  output="$(run_script ENV=dev bash "$PREPARE")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "development host preparation failed: $output"
    return
  fi
  packages="$(installed_packages)"
  missing="$(missing_from "$packages" nftables iproute2 ca-certificates curl jq wireguard-tools openssl)"
  if [ -n "$missing" ]; then
    bad "$name" "development host preparation did not install: $missing"
    return
  elif grep -qx git <<<"$packages"; then
    bad "$name" "development host preparation installed git, which nothing on the host runs"
    return
  fi

  status=0
  output="$(run_script ENV=prod RUNNER_ITEM=prod-runner bash "$PREPARE" <<<"prod")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "production host preparation failed: $output"
    return
  fi
  packages="$(installed_packages)"
  missing="$(missing_from "$packages" nftables iproute2 ca-certificates curl jq)"
  present=""
  for package in git openssl wireguard-tools; do
    if grep -qx "$package" <<<"$packages"; then present="$present $package"; fi
  done
  if [ -n "$missing" ]; then
    bad "$name" "production host preparation did not install: $missing"
  elif [ -n "$present" ]; then
    bad "$name" "production host preparation installed what only development runs:$present"
  else
    ok "$name"
  fi
}

# The runner's probe asks a host's delegated cgroup for `cpu` and `memory`
# alone, so a host whose kernel offers neither `io` nor `pids` is prepared and
# deployed to.
test_should_admit_a_host_whose_cgroups_offer_only_cpu_and_memory() {
  local name="test_should_admit_a_host_whose_cgroups_offer_only_cpu_and_memory"
  local output status=0
  printf 'cpu memory\n' >"$cgroup_fixture/cgroup.controllers"
  output="$(
    run_script \
      ENV=dev \
      STUB_EXECUTE_CGROUP_GATE=1 \
      STUB_CGROUP_ROOT="$cgroup_fixture" \
      bash "$PREPARE"
  )" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "host preparation refused a host with cpu and memory: $output"
    return
  fi
  status=0
  output="$(
    run_script \
      ENV=dev \
      STUB_EXECUTE_CGROUP_GATE=1 \
      STUB_CGROUP_ROOT="$cgroup_fixture" \
      bash "$DEPLOY"
  )" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "runner deployment refused a host with cpu and memory: $output"
  elif [[ "$output" == *"required cgroup v2 controller unavailable"* ]]; then
    bad "$name" "$output"
  else
    ok "$name"
  fi
}

# Refusing a host that lacks either one is what the case above must not loosen.
test_should_still_refuse_a_host_missing_cpu_or_memory() {
  local name="test_should_still_refuse_a_host_missing_cpu_or_memory"
  local output status controller other
  for controller in cpu memory; do
    other="memory"
    [ "$controller" = memory ] && other="cpu"
    printf '%s io pids\n' "$other" >"$cgroup_fixture/cgroup.controllers"
    status=0
    output="$(
      run_script \
        ENV=dev \
        STUB_EXECUTE_CGROUP_GATE=1 \
        STUB_CGROUP_ROOT="$cgroup_fixture" \
        bash "$PREPARE"
    )" || status=$?
    if [ "$status" -eq 0 ]; then
      bad "$name" "a host without $controller was prepared"
      return
    elif [[ "$output" != *"required cgroup v2 controller unavailable: $controller"* ]]; then
      bad "$name" "the refusal did not name $controller: $output"
      return
    fi
  done
  ok "$name"
}

test_should_require_prod_confirmation_before_preparing_prod_host() {
  local name="test_should_require_prod_confirmation_before_preparing_prod_host"
  local output status=0
  output="$(run_script ENV=prod RUNNER_ITEM=prod-runner bash "$PREPARE" <<<"dev")" || status=$?
  if [ "$status" -eq 0 ] || grep -q '^tailscale ' "$calls"; then
    bad "$name" "prod host preparation accepted wrong confirmation word: $output"
    return
  fi

  status=0
  output="$(run_script ENV=prod RUNNER_ITEM=prod-runner bash "$PREPARE" </dev/null)" || status=$?
  if [ "$status" -eq 0 ] || grep -q '^tailscale ' "$calls"; then
    bad "$name" "prod host preparation proceeded without confirmation: $output"
  else
    ok "$name"
  fi
}

test_should_keep_stdin_for_each_prod_host_in_bootstrap_wrapper() {
  local name="test_should_keep_stdin_for_each_prod_host_in_bootstrap_wrapper"
  local wrapper="$SCRIPT_DIR/../../founding/08_runner_bootstrap_prod/prepare.sh"
  local output status=0
  output="$(
    run_script \
      PROD_RUNNER_HOSTS='[{"vault_key":"prod-runner"},{"vault_key":"prod-runner-2"}]' \
      bash "$wrapper" <<<$'prod\nprod\n'
  )" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "multi-host prod wrapper failed: $output"
  elif ! grep -q 'Preparing prod-runner in prod' <<<"$output" || ! grep -q 'Preparing prod-runner-2 in prod' <<<"$output"; then
    bad "$name" "wrapper did not confirm and prepare both hosts: $output"
  else
    ok "$name"
  fi
}

test_should_install_only_what_a_runner_host_runs
test_should_admit_a_host_whose_cgroups_offer_only_cpu_and_memory
test_should_still_refuse_a_host_missing_cpu_or_memory
test_should_require_prod_confirmation_before_preparing_prod_host
test_should_keep_stdin_for_each_prod_host_in_bootstrap_wrapper
report_results
