#!/usr/bin/env bash
# Self-tests for deploy.sh's version-skip equality, its deploy mutex, and the
# runner it stops before the guest set changes. The drain timeout must equal
# TimeoutStopSec in agentsfleet-runner.service; no check ties the two, so
# change them together.
#
#     bash deploy/baremetal/deploy_test.sh
#
# Sourcing deploy.sh runs no deploy (its `main` call is guarded), so every
# function is reachable here directly. Each case sources it in a fresh subshell:
# deploy.sh's `readonly` constants can only be assigned once per shell, and its
# `set -e` would abort on the non-zero returns these tests assert on.
#
# The two flock cases need flock, which ships with util-linux and is absent on
# macOS. They SKIP on a machine without it and hard-fail when CI is set, so the
# mutex is always proven on the ubuntu-latest runners that gate a merge.

set -uo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
readonly DEPLOY_SH="$SCRIPT_DIR/deploy.sh"

# The install + restart calls deploy.sh would make on a real host. Stubbed onto
# PATH so a test can assert a deploy never reached them.
readonly SENTINEL_INSTALL="install-ran"
readonly SENTINEL_SYSTEMCTL="systemctl-ran"
# The name deploy.sh installs the runner's unit under.
readonly RUNNER_UNIT_FILE="agentsfleet-runner.service"

passed=0
failed=0
skipped=0

ok()      { printf 'ok   %s\n' "$1"; passed=$((passed + 1)); }
bad()     { printf 'FAIL %s\n       %s\n' "$1" "$2" >&2; failed=$((failed + 1)); }
skip()    { printf 'SKIP %s\n       %s\n' "$1" "$2"; skipped=$((skipped + 1)); }

WORK_DIR="$(mktemp -d)"
readonly WORK_DIR
readonly STUB_DIR="$WORK_DIR/bin"
mkdir -p "$STUB_DIR"
cleanup() { rm -rf "$WORK_DIR"; }
trap cleanup EXIT

write_stub() {
  local name="$1" sentinel="$2"
  cat >"$STUB_DIR/$name" <<STUB
#!/usr/bin/env bash
touch "\$SENTINEL_DIR/$sentinel"
exit 0
STUB
  chmod +x "$STUB_DIR/$name"
}

# systemctl needs per-subcommand control: `is-active` gates whether the version
# path starts the service and whether verify_healthy sees it come up, so a test
# drives it via SYSTEMCTL_IS_ACTIVE_RC (default 0 = active, so the common
# exact-match skip works). Every call still drops the sentinel for reachability.
# A case that sets SYSTEMCTL_CALLS gets each call's arguments appended there, one
# line per call, with ` unit-synced` added when SYSTEMCTL_UNIT exists by then.
cat >"$STUB_DIR/systemctl" <<STUB
#!/usr/bin/env bash
touch "\$SENTINEL_DIR/$SENTINEL_SYSTEMCTL"
if [[ -n "\${SYSTEMCTL_CALLS:-}" ]]; then
  synced=""
  [[ -f "\${SYSTEMCTL_UNIT:-}" ]] && synced=" unit-synced"
  printf '%s%s\\n' "\$*" "\$synced" >>"\$SYSTEMCTL_CALLS"
fi
for arg in "\$@"; do
  case "\$arg" in
    is-active) exit "\${SYSTEMCTL_IS_ACTIVE_RC:-0}" ;;
  esac
done
exit 0
STUB
chmod +x "$STUB_DIR/systemctl"

write_stub install "$SENTINEL_INSTALL"

# A fake agentsfleet-runner whose --version output is whatever the case needs.
make_stub_runner() {
  local name="$1" version_output="$2"
  local path="$WORK_DIR/$name"
  {
    printf '#!/usr/bin/env bash\n'
    printf 'printf "%%s\\n" %q\n' "$version_output"
  } >"$path"
  chmod +x "$path"
  printf '%s' "$path"
}

# Sources deploy.sh, relaxes its `set -e`, then reports is_already_installed's
# status for `target_version` against a stub binary printing `version_output`.
version_check_status() {
  local target_version="$1" version_output="$2"
  local stub
  stub="$(make_stub_runner "runner-$RANDOM" "$version_output")"
  (
    export SENTINEL_DIR="$WORK_DIR"
    export PATH="$STUB_DIR:$PATH"
    # shellcheck source=./deploy.sh
    source "$DEPLOY_SH" >/dev/null 2>&1
    set +e
    VERSION="$target_version"
    is_already_installed "$stub" >/dev/null 2>&1
  )
}

# The version negatives assert is_already_installed returns non-zero. That is
# also what a broken harness yields — a missing awk, or deploy.sh failing to
# source — so those tests could pass for the wrong reason. Fail loud up front if
# the harness itself is not sound, converting a vacuous green into a red.
preflight() {
  command -v awk >/dev/null 2>&1 \
    || { printf 'FATAL preflight: awk not found — version parsing untestable\n' >&2; exit 2; }
  (
    # shellcheck source=./deploy.sh
    source "$DEPLOY_SH" >/dev/null 2>&1
    declare -F is_already_installed >/dev/null && declare -F version_token_matches >/dev/null
  ) || { printf 'FATAL preflight: sourcing deploy.sh did not define the functions under test\n' >&2; exit 2; }
}

preflight

# ── §1 — version equality ────────────────────────────────────────────────────

test_deploy_version_substring_not_equal_reinstalls() {
  local name="test_deploy_version_substring_not_equal_reinstalls"

  if version_check_status "v0.1.0" "agentsfleet-runner 0.1.0-rc1 (git abc1234)"; then
    bad "$name" "installed 0.1.0-rc1 reported as v0.1.0 — the substring skip is still live"
    return
  fi
  if version_check_status "v0.1" "agentsfleet-runner 0.10.2 (git abc1234)"; then
    bad "$name" "installed 0.10.2 reported as v0.1 — two-part tag collides on substring"
    return
  fi
  ok "$name"
}

test_deploy_version_exact_match_skips() {
  local name="test_deploy_version_exact_match_skips"

  if version_check_status "v0.1.0" "agentsfleet-runner 0.1.0 (git deadbee)"; then
    ok "$name"
  else
    bad "$name" "exact version token 0.1.0 did not match target v0.1.0 — deploy would reinstall needlessly"
  fi
}

test_deploy_malformed_version_reinstalls() {
  local name="test_deploy_malformed_version_reinstalls"

  if version_check_status "v0.1.0" ""; then
    bad "$name" "empty --version output reported as installed"
    return
  fi
  if version_check_status "v0.1.0" "agentsfleet-runner"; then
    bad "$name" "--version output with no field 2 reported as installed"
    return
  fi
  ok "$name"
}

# `systemctl start` exits zero once systemd accepts the job, so a version match
# whose service starts then immediately dies must NOT report installed — it has
# to run verify_healthy and fall through to a full reinstall on failure.
test_deploy_version_match_unhealthy_service_reinstalls() {
  local name="test_deploy_version_match_unhealthy_service_reinstalls"
  local stub
  stub="$(make_stub_runner "runner-unhealthy" "agentsfleet-runner 0.1.0 (git abc1234)")"

  local status=0
  (
    export SENTINEL_DIR="$WORK_DIR" PATH="$STUB_DIR:$PATH"
    # Service never active: it started but did not stay up. The stub answers
    # is-failed too, so verify_healthy gives up after one probe.
    export SYSTEMCTL_IS_ACTIVE_RC=1
    # shellcheck source=./deploy.sh
    source "$DEPLOY_SH" >/dev/null 2>&1
    set +e
    VERSION="v0.1.0"
    is_already_installed "$stub" >/dev/null 2>&1
  ) || status=$?

  if [[ "$status" -ne 0 ]]; then
    ok "$name"
  else
    bad "$name" "version matched but the service never came up healthy, yet is_already_installed reported installed"
  fi
}

# ── §1b — unit sync ──────────────────────────────────────────────────────────

# A unit edit reaches a host only if the deploy copies the file in and then
# reloads systemd; a restart without the reload keeps running the old unit.
test_deploy_syncs_the_unit_then_reloads_systemd() {
  local name="test_deploy_syncs_the_unit_then_reloads_systemd"
  local source_dir="$WORK_DIR/deploy-$RANDOM" unit_dir="$WORK_DIR/systemd-$RANDOM" calls="$WORK_DIR/calls-$RANDOM"
  mkdir -p "$source_dir" "$unit_dir"
  printf '[Service]\nExecStart=/usr/local/bin/agentsfleet-runner\n' >"$source_dir/$RUNNER_UNIT_FILE"

  local status=0
  (
    export SENTINEL_DIR="$WORK_DIR" PATH="$STUB_DIR:$PATH"
    # shellcheck source=./deploy.sh
    source "$DEPLOY_SH" >/dev/null 2>&1
    set +e
    export SYSTEMCTL_CALLS="$calls" SYSTEMCTL_UNIT="$unit_dir/$RUNNER_UNIT_FILE"
    sync_systemd_unit "$source_dir/$RUNNER_UNIT_FILE" "$unit_dir" >/dev/null 2>&1
  ) || status=$?

  if [[ "$status" -ne 0 ]]; then
    bad "$name" "sync_systemd_unit exited $status"
  elif ! cmp -s "$source_dir/$RUNNER_UNIT_FILE" "$unit_dir/$RUNNER_UNIT_FILE"; then
    bad "$name" "the unit file was not copied into the systemd directory"
  elif ! grep -qx 'daemon-reload unit-synced' "$calls" 2>/dev/null; then
    bad "$name" "systemd was not reloaded after the unit was copied: $(cat "$calls" 2>/dev/null)"
  else
    ok "$name"
  fi
}

# ── §1c — bubblewrap removal ─────────────────────────────────────────────────

# Runs remove_bubblewrap on a host whose dpkg-query answers `dpkg_status` (empty
# means the package is unknown and dpkg-query exits 1). Every apt-get call lands
# in `calls` with the environment's DEBIAN_FRONTEND.
remove_bubblewrap_calls() {
  local dpkg_status="$1" calls="$2" bin="$WORK_DIR/bin-$RANDOM"
  mkdir -p "$bin"
  cat >"$bin/dpkg-query" <<STUB
#!/usr/bin/env bash
[[ -n "$dpkg_status" ]] || exit 1
printf '%s' "$dpkg_status"
STUB
  cat >"$bin/apt-get" <<'STUB'
#!/usr/bin/env bash
printf '%s %s\n' "${DEBIAN_FRONTEND:-}" "$*" >>"$APT_CALLS"
exit 0
STUB
  chmod +x "$bin/dpkg-query" "$bin/apt-get"
  (
    export APT_CALLS="$calls" PATH="$bin:$PATH"
    # shellcheck source=./deploy.sh
    source "$DEPLOY_SH" >/dev/null 2>&1
    set +e
    remove_bubblewrap >/dev/null 2>&1
  )
}

test_deploy_purges_bubblewrap_only_when_installed() {
  local name="test_deploy_purges_bubblewrap_only_when_installed"
  local calls="$WORK_DIR/apt-installed-$RANDOM"

  remove_bubblewrap_calls "install ok installed" "$calls"
  if ! grep -qx 'noninteractive purge -y bubblewrap' "$calls" 2>/dev/null; then
    bad "$name" "a host with bubblewrap installed did not get a noninteractive purge: $(cat "$calls" 2>/dev/null)"
    return
  fi

  calls="$WORK_DIR/apt-absent-$RANDOM"
  remove_bubblewrap_calls "" "$calls"
  if [[ -e "$calls" ]]; then
    bad "$name" "a host without bubblewrap made an apt call: $(cat "$calls")"
    return
  fi

  calls="$WORK_DIR/apt-removed-$RANDOM"
  remove_bubblewrap_calls "deinstall ok config-files" "$calls"
  if [[ -e "$calls" ]]; then
    bad "$name" "a host whose bubblewrap is already removed made an apt call: $(cat "$calls")"
    return
  fi
  ok "$name"
}

# ── §2 — deploy mutex ────────────────────────────────────────────────────────

# The holder signals readiness with a marker file rather than the parent probing
# the lock: a probe is itself an acquisition, so it races the holder and — with a
# non-blocking holder — wins, leaving the lock free and the test vacuously green.
wait_for_marker() {
  local marker="$1" attempt
  for attempt in $(seq 1 100); do
    [[ -e "$marker" ]] && return 0
    sleep 0.05
  done
  return 1
}

test_deploy_lock_refused_while_another_deploy_holds_it() {
  local name="test_deploy_lock_refused_while_another_deploy_holds_it"
  local lock="$WORK_DIR/held.lock"
  local marker="$WORK_DIR/held.marker"

  ( flock -w 5 9 || exit 1; touch "$marker"; sleep 30 ) 9>"$lock" &
  local holder=$!
  if ! wait_for_marker "$marker"; then
    kill "$holder" 2>/dev/null
    bad "$name" "background holder never took $lock — test harness fault, not a deploy fault"
    return
  fi

  local status=0
  (
    # shellcheck source=./deploy.sh
    source "$DEPLOY_SH" >/dev/null 2>&1
    set +e
    acquire_deploy_lock "$lock" >/dev/null 2>&1
  ) || status=$?
  kill "$holder" 2>/dev/null
  wait "$holder" 2>/dev/null

  if [[ "$status" -eq 0 ]]; then
    bad "$name" "acquire_deploy_lock returned while another process held $lock"
  else
    ok "$name"
  fi
}

# Runs deploy.sh's main in local mode with its lock answering `lock_status`
# and its input checks passed, and succeeds when the deploy reached install.
deploy_reaches_install() {
  local lock_status="$1" sentinels="$2" binary="$3"
  mkdir -p "$sentinels"
  (
    export SENTINEL_DIR="$sentinels" PATH="$STUB_DIR:$PATH"
    # shellcheck source=./deploy.sh
    source "$DEPLOY_SH" >/dev/null 2>&1
    set +e
    acquire_deploy_lock() { [[ "$lock_status" -eq 0 ]] || exit "$lock_status"; }
    check_deploy_inputs() { :; }
    # A CI host has bubblewrap installed; its purge is a host write of its own,
    # proved by test_deploy_purges_bubblewrap_only_when_installed.
    remove_bubblewrap() { :; }
    main runner v9.9.9 "$binary" "$WORK_DIR/toolbox" >/dev/null 2>&1
  )
  [[ -e "$sentinels/$SENTINEL_INSTALL" ]]
}

# main takes the lock before its first write to the host. With the lock free
# the same run reaches install, so a refused run that never does was stopped
# by the lock and not by something earlier.
test_deploy_takes_the_lock_before_any_write() {
  local name="test_deploy_takes_the_lock_before_any_write"
  local binary="$WORK_DIR/staged-binary"
  : >"$binary"
  if ! deploy_reaches_install 0 "$WORK_DIR/lock-free" "$binary"; then
    bad "$name" "a deploy with the lock free never reached install — test harness fault, not a deploy fault"
  elif deploy_reaches_install 1 "$WORK_DIR/lock-held" "$binary"; then
    bad "$name" "a deploy refused the lock still reached install — the lock is taken too late"
  else
    ok "$name"
  fi
}

test_deploy_acquires_lock_when_free() {
  local name="test_deploy_acquires_lock_when_free"
  local lock="$WORK_DIR/free.lock"

  # Proves acquisition rather than mere exit 0: once acquire_deploy_lock returns,
  # a separate process must no longer be able to take the same lock.
  if (
    # shellcheck source=./deploy.sh
    source "$DEPLOY_SH" >/dev/null 2>&1
    set +e
    acquire_deploy_lock "$lock" >/dev/null 2>&1 || exit 1
    flock -n "$lock" true 2>/dev/null && exit 1
    exit 0
  ); then
    ok "$name"
  else
    bad "$name" "acquire_deploy_lock did not take $lock when it was free"
  fi
}

# ── §3 — guest set under a stopped runner ────────────────────────────────────

# The engine copies the guest kernel and initramfs out of the shared directory
# at every boot and hashes the initramfs once per process, so a guest set
# replaced under a serving runner boots microVMs from one release while the
# runner speaks, and records in each checkpoint, another's. main stops the
# runner before the first guest file changes and starts it after the last.
test_deploy_stops_the_runner_before_the_guest_set_changes() {
  local name="test_deploy_stops_the_runner_before_the_guest_set_changes"
  local calls="$WORK_DIR/order-$RANDOM" binary="$WORK_DIR/order-binary" bin="$WORK_DIR/bin-$RANDOM"
  : >"$binary"
  mkdir -p "$bin"
  # macOS ships no `timeout`; the drain needs only that it runs the stop.
  printf '#!/usr/bin/env bash\nshift\nexec "$@"\n' >"$bin/timeout"
  chmod +x "$bin/timeout"

  local status=0
  (
    export SENTINEL_DIR="$WORK_DIR" PATH="$bin:$STUB_DIR:$PATH" SYSTEMCTL_CALLS="$calls"
    # shellcheck source=./deploy.sh
    source "$DEPLOY_SH" >/dev/null 2>&1
    set +e
    acquire_deploy_lock() { :; }
    check_deploy_inputs() { :; }
    remove_bubblewrap() { :; }
    install_toolbox() { :; }
    install_guest() { printf 'guest-set-installed\n' >>"$calls"; }
    # A runner host has the unit staged, and the real sync would copy it in.
    sync_systemd_unit() { :; }
    verify_healthy() { :; }
    main runner v9.9.9 "$binary" "$WORK_DIR/toolbox" >/dev/null 2>&1
  ) || status=$?

  local stopped installed restarted
  stopped="$(grep -nx "stop $RUNNER_UNIT_FILE" "$calls" 2>/dev/null | head -1 | cut -d: -f1)"
  installed="$(grep -nx 'guest-set-installed' "$calls" 2>/dev/null | head -1 | cut -d: -f1)"
  restarted="$(grep -nx "restart $RUNNER_UNIT_FILE" "$calls" 2>/dev/null | head -1 | cut -d: -f1)"
  if [[ "$status" -ne 0 ]]; then
    bad "$name" "main exited $status: $(tr '\n' ';' <"$calls" 2>/dev/null)"
  elif [[ -z "$stopped" || -z "$installed" || -z "$restarted" ]]; then
    bad "$name" "the deploy did not stop the runner, install the guest set and restart the runner: $(tr '\n' ';' <"$calls" 2>/dev/null)"
  elif [[ "$stopped" -gt "$installed" ]]; then
    bad "$name" "the guest set changed while the runner still served: $(tr '\n' ';' <"$calls")"
  elif [[ "$installed" -gt "$restarted" ]]; then
    bad "$name" "the runner was restarted before the guest set was installed: $(tr '\n' ';' <"$calls")"
  else
    ok "$name"
  fi
}

# ── Runner ───────────────────────────────────────────────────────────────────

test_deploy_version_substring_not_equal_reinstalls
test_deploy_version_exact_match_skips
test_deploy_malformed_version_reinstalls
test_deploy_version_match_unhealthy_service_reinstalls
test_deploy_syncs_the_unit_then_reloads_systemd
test_deploy_purges_bubblewrap_only_when_installed
test_deploy_takes_the_lock_before_any_write
test_deploy_stops_the_runner_before_the_guest_set_changes

if command -v flock >/dev/null 2>&1; then
  test_deploy_lock_refused_while_another_deploy_holds_it
  test_deploy_acquires_lock_when_free
elif [[ -n "${CI:-}" ]]; then
  bad "deploy mutex tests" "flock not found on a CI runner — the deploy lock must be proven here"
else
  skip "test_deploy_lock_refused_while_another_deploy_holds_it" "flock not installed (macOS: brew install flock; Linux: apt-get install util-linux)"
  skip "test_deploy_acquires_lock_when_free" "flock not installed (macOS: brew install flock; Linux: apt-get install util-linux)"
fi

printf '\n%d passed, %d failed, %d skipped\n' "$passed" "$failed" "$skipped"
[[ "$failed" -eq 0 ]]
