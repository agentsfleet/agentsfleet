#!/usr/bin/env bash
# Regression tests for the runner prepare and deploy lanes.
#
#     bash playbooks/lib/runner/runner_test.sh
#
# The verify lane has its own suite next door (runner_verify_test.sh); both run
# on the stub harness in runner_test_support.sh.

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=./runner_test_support.sh
source "$SCRIPT_DIR/runner_test_support.sh"

test_should_deliver_only_public_stream_trust() {
  local output status=0
  output="$(run_script ENV=dev bash "$DEPLOY")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "stream trust delivery" "$output"
  elif ! grep -Fxq 'AGENTSFLEET_RUNNER_STREAM_URL=https://agentsfleetd-dev.internal:4443' "$work_dir/transferred.env" ||
    ! grep -Fxq 'AGENTSFLEET_RUNNER_STREAM_TLS_CA_CERT_FILE=/etc/agentsfleet/runner-stream-trust.pem' "$work_dir/transferred.env" ||
    ! cmp -s "$stream_ca_fixture" "$work_dir/transferred-ca.pem"; then
    bad "stream trust delivery" "native endpoint or public trust was not delivered"
  elif grep -Eq '/(ca-private-key|private-key|certificate-chain)' "$calls"; then
    bad "stream trust delivery" "runner deployment read daemon or signing material"
  else
    ok "stream trust delivery"
  fi
}

test_should_refuse_missing_or_wrong_environment_stream_inputs() {
  local output status=0
  output="$(run_script ENV=dev STUB_MISSING_CA=1 bash "$DEPLOY")" || status=$?
  if [ "$status" -eq 0 ] || grep -q '^ssh ' "$calls"; then
    bad "missing stream trust refusal" "$output"
  else
    ok "missing stream trust refusal"
  fi
  status=0
  output="$(run_script ENV=dev STUB_STREAM_SERVER_NAME=agentsfleetd-prod.internal bash "$DEPLOY")" || status=$?
  if [ "$status" -eq 0 ] || grep -q '^ssh ' "$calls"; then
    bad "wrong environment stream refusal" "$output"
  else
    ok "wrong environment stream refusal"
  fi
  status=0
  output="$(run_script ENV=dev STUB_CORRUPT_CA=1 bash "$DEPLOY")" || status=$?
  if [ "$status" -eq 0 ] || grep -q '^ssh ' "$calls" ||
    [[ "$output" != *'valid PEM certificate'* ]]; then
    bad "malformed stream trust refusal" "$output"
  else
    ok "malformed stream trust refusal"
  fi
}

test_should_prepare_host_without_reading_runner_token() {
  local name="test_should_prepare_host_without_reading_runner_token"
  local output status=0
  output="$(
    run_script \
      ENV=dev \
      ALLOW_VAULT_READS=1 \
      ALLOW_RUNNER_HOST_PREPARE=1 \
      bash "$PREPARE"
  )" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif grep -q '/runner-token' "$calls"; then
    bad "$name" "host preparation read a runner token"
  elif ! grep -q 'wireguard-tools' "$calls"; then
    bad "$name" "development host preparation did not install wireguard-tools"
  elif ! grep -q 'net.ipv4.ip_forward = 1' "$calls"; then
    bad "$name" "host preparation did not turn on IPv4 forwarding for allowlisted sandboxes"
  elif grep -q '/opt/agentsfleet/deploy/deploy.sh runner' "$calls"; then
    bad "$name" "host preparation deployed a runner"
  else
    ok "$name"
  fi
}
test_should_require_host_prepare_approval() {
  local name="test_should_require_host_prepare_approval"
  local output status=0
  output="$(
    run_script \
      ENV=dev \
      ALLOW_VAULT_READS=1 \
      ALLOW_RUNNER_HOST_PREPARE=0 \
      bash "$PREPARE"
  )" || status=$?
  if [ "$status" -eq 0 ]; then
    bad "$name" "host preparation ran without Human approval"
  else
    ok "$name"
  fi
}
test_should_refuse_host_without_required_cgroup_support() {
  local name="test_should_refuse_host_without_required_cgroup_support"
  local output status=0
  printf 'cpuset cpu memory pids\n' >"$cgroup_fixture/cgroup.controllers"
  output="$(
    run_script \
      ENV=dev \
      ALLOW_VAULT_READS=1 \
      ALLOW_RUNNER_HOST_PREPARE=1 \
      STUB_EXECUTE_CGROUP_GATE=1 \
      STUB_CGROUP_ROOT="$cgroup_fixture" \
      bash "$PREPARE"
  )" || status=$?
  if [ "$status" -eq 0 ]; then
    bad "$name" "host preparation passed without required cgroup support"
    return
  elif ! grep -q '/sys/fs/cgroup/cgroup.controllers' "$calls"; then
    bad "$name" "host preparation did not check cgroup support"
    return
  elif ! grep -Fq "for controller in $required_controllers; do" "$calls" ||
    [[ "$output" != *"ERROR: required cgroup v2 controller unavailable: io"* ]]
  then
    bad "$name" "host preparation did not identify every required cgroup controller"
    return
  elif grep -Eq 'apt-get install|mkdir -p|chown -R' "$calls"; then
    bad "$name" "host preparation changed the host before the cgroup gate"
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
  if [ "$status" -eq 0 ]; then
    bad "$name" "runner deployment passed without required cgroup support"
  elif ! grep -q '/sys/fs/cgroup/cgroup.controllers' "$calls"; then
    bad "$name" "runner deployment did not check cgroup support"
  elif ! grep -Fq "for controller in $required_controllers; do" "$calls" ||
    [[ "$output" != *"ERROR: required cgroup v2 controller unavailable: io"* ]]
  then
    bad "$name" "runner deployment did not identify every required cgroup controller"
  elif grep -q '/opt/agentsfleet' "$calls"; then
    bad "$name" "runner deployment changed the host before the cgroup gate"
  else
    ok "$name"
  fi
}
test_should_deploy_development_without_secret_arguments() {
  local name="test_should_deploy_development_without_secret_arguments"
  local output status=0
  output="$(run_script ENV=dev bash "$DEPLOY")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif grep -q 'agt_rREAL_TOKEN' "$calls"; then
    bad "$name" "runner token appeared in a command argument"
  elif ! grep -q 'ZMB_CD_DEV/agentsfleet-dev-runner-ant/runner-token' "$calls"; then
    bad "$name" "development vault selection was not used"
  else
    ok "$name"
  fi
}
test_should_select_production_runner() {
  local name="test_should_select_production_runner"
  local output status=0
  output="$(run_script ENV=prod RUNNER_ITEM=prod-runner bash "$DEPLOY")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif ! grep -q 'ZMB_CD_PROD/prod-runner/runner-token' "$calls"; then
    bad "$name" "production runner item was not used"
  else
    ok "$name"
  fi
}
test_should_not_install_packages_during_deploy() {
  local name="test_should_not_install_packages_during_deploy"
  local output status=0
  output="$(run_script ENV=dev bash "$DEPLOY")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif grep -q 'apt-get install' "$calls"; then
    bad "$name" "routine deployment attempted package installation"
  else
    ok "$name"
  fi
}
# nft and ip live in /usr/sbin, which Debian leaves off a non-interactive
# Tailscale SSH session's PATH; the host tool check puts it back before its
# first probe, in preparation and in every deploy.
sbin_precedes_tool_probe() {
  awk '
    index($0, "export PATH=\"/usr/sbin:/sbin:$PATH\"") {
      getline
      if (index($0, "for tool in ")) found = 1
    }
    END { exit !found }
  ' "$calls"
}
test_should_include_sbin_when_checking_host_tools() {
  local name="test_should_include_sbin_when_checking_host_tools"
  local output status=0
  output="$(run_script ENV=dev ALLOW_RUNNER_HOST_PREPARE=1 bash "$PREPARE")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
    return
  elif ! sbin_precedes_tool_probe; then
    bad "$name" "host preparation did not expose Debian sbin tools"
    return
  fi

  status=0
  output="$(run_script ENV=dev bash "$DEPLOY")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif ! sbin_precedes_tool_probe; then
    bad "$name" "runner deployment did not expose Debian sbin tools"
  else
    ok "$name"
  fi
}
test_should_reject_placeholder_token() {
  local name="test_should_reject_placeholder_token"
  local output status=0
  output="$(run_script ENV=dev STUB_TOKEN=agt_rFAKE_TOKEN bash "$DEPLOY")" || status=$?
  if [ "$status" -eq 0 ]; then
    bad "$name" "placeholder token passed"
  elif [[ "$output" != *"placeholder runner token"* ]]; then
    bad "$name" "$output"
  else
    ok "$name"
  fi
}
test_should_reject_shell_unsafe_runner_inputs() {
  local name="test_should_reject_shell_unsafe_runner_inputs"
  local output status=0
  output="$(run_script ENV=dev STUB_TOKEN='agt_r;false' bash "$DEPLOY")" || status=$?
  if [ "$status" -eq 0 ]; then
    bad "$name" "shell-unsafe runner token passed"
    return
  fi
  status=0
  output="$(run_script ENV=dev AGENTSFLEET_API_URL='https://api.example.test;false' bash "$DEPLOY")" || status=$?
  if [ "$status" -eq 0 ]; then
    bad "$name" "shell-unsafe API URL passed"
  else
    ok "$name"
  fi
}
test_should_require_vault_read_approval() {
  local name="test_should_require_vault_read_approval"
  local output status=0
  output="$(run_script ENV=dev ALLOW_VAULT_READS=0 bash "$DEPLOY")" || status=$?
  if [ "$status" -eq 0 ]; then
    bad "$name" "runner deployment read the vault without approval"
  elif [[ "$output" != *"vault read approval required"* ]]; then
    bad "$name" "runner deployment omitted the approval error: $output"
  elif grep -qE '^(read|ssh )' "$calls"; then
    bad "$name" "runner deployment reached the vault or host without approval"
  else
    ok "$name"
  fi
}
test_should_copy_the_toolbox_beside_the_binary() {
  local name="test_should_copy_the_toolbox_beside_the_binary"
  local output status=0 part
  output="$(run_script ENV=dev bash "$DEPLOY")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
    return
  fi
  for part in erofs json json.sig; do
    if ! grep -q "/opt/agentsfleet/toolbox/toolbox-$TOOLBOX_FIXTURE_DIGEST.$part" "$calls"; then
      bad "$name" "the toolbox's .$part never reached the host"
      return
    fi
  done
  if ! grep -q '/opt/agentsfleet/deploy/deploy.sh runner .* /opt/agentsfleet/toolbox' "$calls"; then
    bad "$name" "the canonical deploy was not handed the toolbox directory"
  else
    ok "$name"
  fi
}
test_should_clear_an_earlier_toolbox_before_staging() {
  local name="test_should_clear_an_earlier_toolbox_before_staging"
  local output status=0 cleared copied
  output="$(run_script ENV=dev bash "$DEPLOY")" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
    return
  fi
  cleared="$(grep -nF "find /opt/agentsfleet/toolbox -maxdepth 1 -name 'toolbox-*' -type f -delete" "$calls" | head -1 | cut -d: -f1)"
  copied="$(grep -nF "/opt/agentsfleet/toolbox/toolbox-$TOOLBOX_FIXTURE_DIGEST.erofs" "$calls" | head -1 | cut -d: -f1)"
  if [ -z "$cleared" ]; then
    bad "$name" "an earlier deploy's toolbox set is never removed from the host's staging directory"
  elif [ -z "$copied" ] || [ "$cleared" -ge "$copied" ]; then
    bad "$name" "the staging directory is cleared after the new set lands, not before it"
  else
    ok "$name"
  fi
}
test_should_refuse_a_deploy_without_its_toolbox() {
  local name="test_should_refuse_a_deploy_without_its_toolbox"
  local signature="$toolbox_fixture/toolbox-$TOOLBOX_FIXTURE_DIGEST.json.sig"
  local output status=0
  mv "$signature" "$signature.aside"
  output="$(run_script ENV=dev bash "$DEPLOY")" || status=$?
  mv "$signature.aside" "$signature"
  if [ "$status" -eq 0 ]; then
    bad "$name" "a deploy without the manifest's signature passed"
  elif [[ "$output" != *"toolbox file missing"* ]]; then
    bad "$name" "$output"
  elif grep -q '/opt/agentsfleet/deploy/deploy.sh runner' "$calls"; then
    bad "$name" "the refused deploy still reached the host's deploy"
  else
    ok "$name"
  fi
}
# The guest set a Firecracker microVM boots from, laid beside the toolbox as
# every workflow lays it: each file, and a record naming its real SHA-256.
readonly GUEST_FIXTURE_FILES=(firecracker jailer vmlinux guest.cpio)
guest_fixture() {
  local name artifacts='{}'
  for name in "${GUEST_FIXTURE_FILES[@]}"; do
    printf '%s\n' "$name" >"$toolbox_fixture/$name"
    artifacts="$(jq -c --arg name "$name" --arg sha256 "$(sha256sum "$toolbox_fixture/$name" | cut -d' ' -f1)" \
      '.[$name]={sha256:$sha256}' <<<"$artifacts")"
  done
  jq -n --argjson artifacts "$artifacts" '{artifacts:$artifacts,guest_version:"9.9.9"}' >"$toolbox_fixture/guest.json"
}
guest_fixture_remove() {
  local name
  for name in "${GUEST_FIXTURE_FILES[@]}" guest.json; do rm -f "$toolbox_fixture/$name"; done
}
test_should_copy_the_guest_set_after_clearing_an_earlier_one() {
  local name="test_should_copy_the_guest_set_after_clearing_an_earlier_one"
  local output status=0 file cleared copied
  guest_fixture
  output="$(run_script ENV=dev bash "$DEPLOY")" || status=$?
  guest_fixture_remove
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
    return
  fi
  for file in "${GUEST_FIXTURE_FILES[@]}" guest.json; do
    if ! grep -q "cat > '/opt/agentsfleet/toolbox/$file.new'" "$calls"; then
      bad "$name" "the guest set's $file never reached the host"
      return
    fi
  done
  cleared="$(grep -nF 'rm -f /opt/agentsfleet/toolbox/firecracker /opt/agentsfleet/toolbox/jailer /opt/agentsfleet/toolbox/vmlinux /opt/agentsfleet/toolbox/guest.cpio /opt/agentsfleet/toolbox/guest.json' "$calls" | head -1 | cut -d: -f1)"
  copied="$(grep -nF "cat > '/opt/agentsfleet/toolbox/firecracker.new'" "$calls" | head -1 | cut -d: -f1)"
  if [ -z "$cleared" ]; then
    bad "$name" "an earlier deploy's guest set is never removed from the host's staging directory"
  elif [ "$cleared" -ge "$copied" ]; then
    bad "$name" "the staging directory is cleared after the new guest set lands, not before it"
  else
    ok "$name"
  fi
}
test_should_refuse_a_guest_set_that_differs_from_its_record() {
  local name="test_should_refuse_a_guest_set_that_differs_from_its_record"
  local output status=0
  guest_fixture
  printf 'another release\n' >"$toolbox_fixture/guest.cpio"
  output="$(run_script ENV=dev bash "$DEPLOY")" || status=$?
  guest_fixture_remove
  if [ "$status" -eq 0 ]; then
    bad "$name" "a deploy whose initramfs differs from its record passed"
  elif [[ "$output" != *"guest file is not the one"* ]]; then
    bad "$name" "$output"
  elif grep -q '/opt/agentsfleet/deploy/deploy.sh runner' "$calls"; then
    bad "$name" "the refused deploy still reached the host's deploy"
  else
    ok "$name"
  fi
}
test_should_load_what_a_microvm_needs_and_install_no_bubblewrap() {
  local name="test_should_load_what_a_microvm_needs_and_install_no_bubblewrap"
  local output status=0
  output="$(
    run_script \
      ENV=dev \
      ALLOW_VAULT_READS=1 \
      ALLOW_RUNNER_HOST_PREPARE=1 \
      bash "$PREPARE"
  )" || status=$?
  if [ "$status" -ne 0 ]; then
    bad "$name" "$output"
  elif grep -q 'bubblewrap' "$calls"; then
    bad "$name" "host preparation still installs bubblewrap"
  elif ! grep -q 'sudo modprobe -a kvm .* tun ublk_drv' "$calls"; then
    bad "$name" "host preparation did not load kvm, tun and ublk_drv"
  elif ! grep -q "sudo tee '/etc/modules-load.d/agentsfleet-runner.conf'" "$calls"; then
    bad "$name" "host preparation did not keep the modules loaded across boots"
  elif ! grep -q "sudo install -d -m 755 -o 0 -g 0 '/usr/local/lib/agentsfleet'" "$calls"; then
    bad "$name" "host preparation did not make the guest kernel's directory"
  else
    ok "$name"
  fi
}
test_should_prepare_host_without_reading_runner_token
test_should_require_host_prepare_approval
test_should_refuse_host_without_required_cgroup_support
test_should_deploy_development_without_secret_arguments
test_should_select_production_runner
test_should_not_install_packages_during_deploy
test_should_include_sbin_when_checking_host_tools
test_should_reject_placeholder_token
test_should_reject_shell_unsafe_runner_inputs
test_should_require_vault_read_approval
test_should_copy_the_toolbox_beside_the_binary
test_should_clear_an_earlier_toolbox_before_staging
test_should_refuse_a_deploy_without_its_toolbox
test_should_copy_the_guest_set_after_clearing_an_earlier_one
test_should_refuse_a_guest_set_that_differs_from_its_record
test_should_load_what_a_microvm_needs_and_install_no_bubblewrap
test_should_deliver_only_public_stream_trust
test_should_refuse_missing_or_wrong_environment_stream_inputs
report_results
