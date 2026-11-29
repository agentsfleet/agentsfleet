#!/usr/bin/env bash
# deploy.sh — install the agentsfleet-runner binary and its toolbox, and restart
# the systemd service.
#
# Two modes:
#   Local:    deploy.sh runner <version> <binary-path> <toolbox-dir>
#             Installs from local files (CI copied the binary and the toolbox's
#             image, manifest and signature to the server).
#
#   Release:  deploy.sh runner <version>
#             Downloads the offline bundle from GitHub Releases (tagged release
#             deploys); it carries the binary and the toolbox together.
#
# The toolbox lands in the runner's incoming directory, and the runner admits it
# at boot: it verifies the manifest's signature against the key it is built
# with, stages the image and mounts it. A host without an admitted toolbox
# refuses every run, so a deploy that lacks one stops before it writes
# anything to the host, as does every other refusal (see main).
#
# The guest set travels in the toolbox directory and lands where the
# Firecracker engine boots from (toolbox.sh): the monitor, its jailer, the
# guest kernel and the initramfs built around this release's runner. A deploy
# whose guest set is incomplete, or differs from its record, stops the same way.
#
# At most one deploy runs per host: main() takes a non-blocking flock and exits
# non-zero when another deploy already holds it. Sourcing this file runs no deploy
# — deploy_test.sh relies on that to exercise the functions directly.
#
# The runner holds zero datastore credentials, so an abrupt stop is safe: the
# control plane reclaims its in-flight run (see drain_runner).

set -euo pipefail

# Sourcing this file must never deploy: deploy_test.sh sources it to reach the
# individual functions, so both the stdbuf re-exec below and `main` at the bottom
# stay behind this guard.
if [[ "${BASH_SOURCE[0]}" == "${0}" ]]; then
  readonly DEPLOY_EXECUTED=1
else
  readonly DEPLOY_EXECUTED=0
fi

# Force line-buffered stdout/stderr so log output streams through SSH in real time.
if [[ "$DEPLOY_EXECUTED" == 1 && -z "${_DEPLOY_UNBUFFERED:-}" ]] && command -v stdbuf >/dev/null 2>&1; then
  export _DEPLOY_UNBUFFERED=1
  exec stdbuf -oL -eL "$0" "$@"
fi

readonly REPO="agentsfleet/agentsfleet"
# The host's paths and the unit's name (layout.sh, which the runner playbook
# reads too), the log line, what a toolbox set is and how it is staged
# (toolbox.sh, which the playbook reads too), and stopping, restarting and
# health-checking the unit
# (`drain_runner`, `restart_services`, `verify_healthy`), beside this file on
# the host as in the repository.
# shellcheck source=./layout.sh
source "$(dirname "${BASH_SOURCE[0]}")/layout.sh"
# shellcheck source=./log.sh
source "$(dirname "${BASH_SOURCE[0]}")/log.sh"
# shellcheck source=./toolbox.sh
source "$(dirname "${BASH_SOURCE[0]}")/toolbox.sh"
# shellcheck source=./service.sh
source "$(dirname "${BASH_SOURCE[0]}")/service.sh"

# The single deployable component. Kept as an explicit argument so the call site
# names what it deploys; the resolver rejects any other value (catches stale
# callers still passing a retired component name).
readonly COMPONENT_RUNNER="runner"
# The release's offline bundle is arch-specific. CI's local mode skips this —
# it copies the right-arch binary and toolbox and passes their paths.
case "$(uname -m)" in
  x86_64 | amd64) _arch="amd64" ;;
  aarch64 | arm64) _arch="arm64" ;;
  *) _arch="$(uname -m)" ;;
esac
readonly RELEASE_BINARY="${BINARY_NAME}-linux-${_arch}"
readonly RELEASE_BUNDLE="${BINARY_NAME}-bundle-linux-${_arch}"

# Serializes install + `systemctl restart`, which is not atomic: a manual run and
# a cancel-orphaned CI run can otherwise interleave on the same host. flock beats a
# lock file — the kernel drops it when the holder dies, so a SIGKILLed deploy never
# strands later ones. acquire_deploy_lock takes the path, so deploy_test.sh hands
# it a writable temp file (/var/lock is root-owned; the tests are not root).
readonly DEPLOY_LOCK_PATH="/var/lock/agentsfleet-deploy.lock"

# How long a stopping runner gets before it is killed (drain_runner). Equal
# to the unit's TimeoutStopSec (agentsfleet-runner.service): a shorter wait
# cuts any run the unit would have let finish.
readonly DRAIN_TIMEOUT_SECONDS=300
# How many times, and how many seconds apart, verify_healthy looks for the
# restarted unit to come up.
readonly HEALTH_ATTEMPTS=5
readonly HEALTH_DELAY_SECONDS=2
# How long a restarted runner must stay up, with systemd restarting it no time
# in between, before the deploy calls it healthy. A runner that exits during
# boot (a refused token, a toolbox it cannot admit) still reads active between
# exits: Restart=always brings it back RestartSec after each one, and that
# cycle never reaches `failed`. So the window outlasts the unit's RestartSec
# plus a first boot, which copies and hashes the toolbox image before the
# runner dials the control plane. No check ties it to the unit, so keep it
# above RestartSec in agentsfleet-runner.service when changing either.
readonly HEALTH_STABLE_SECONDS=30

# `agentsfleet-runner --version` prints `agentsfleet-runner <version>`: clap's
# `version` flag over the workspace version (`rustd/crates/runner/main/src/main.rs`).
# The version is whitespace-delimited field 2.
readonly VERSION_FIELD_INDEX=2

# ── Version check ────────────────────────────────────────────────────────────

# Exact equality, never a substring: `0.1.0-rc1` contains `0.1.0` and `0.10.2`
# contains `0.1`, so a glob match skips a real upgrade, leaves the old binary
# running, and reports success.
version_token_matches() {
  local version_output="$1"
  local target="${2#v}"

  local token
  token=$(printf '%s\n' "$version_output" \
    | awk -v field="$VERSION_FIELD_INDEX" 'NR == 1 && NF >= field { print $field }')

  [[ -n "$token" && "$token" == "$target" ]]
}

# `dest` is injectable so the test can point at a stub binary (production passes
# nothing). An unreadable or unexpected `--version` shape yields no token → reports
# "not installed"; a redundant reinstall is safe, a wrong skip is not.
is_already_installed() {
  local dest="${1:-${INSTALL_DIR}/${BINARY_NAME}}"
  [[ -x "$dest" ]] || return 1

  local current
  current=$("$dest" --version 2>/dev/null || true)
  version_token_matches "$current" "$VERSION" || return 1

  log "✓ ${BINARY_NAME} ${VERSION} already installed — ensuring service is up."
  systemctl enable "$SERVICE_NAME" || return 1
  systemctl is-active --quiet "$SERVICE_NAME" && return 0

  # Not active: start it AND verify it stays up. `systemctl start` exits zero once
  # systemd accepts the job, so a runner that starts then dies would otherwise skip
  # to "ok" over a dead service. Any failure → report not-installed so the caller
  # runs the full reinstall path, which surfaces the real fault.
  if ! systemctl start "$SERVICE_NAME" \
    || ! verify_healthy "$SERVICE_NAME" "$HEALTH_ATTEMPTS" "$HEALTH_DELAY_SECONDS" "$HEALTH_STABLE_SECONDS"; then
    log "✗ ${SERVICE_NAME} is installed but will not stay up — forcing a full redeploy."
    return 1
  fi
  return 0
}

# ── Deploy mutex ─────────────────────────────────────────────────────────────

# Holds the lock on a descriptor open for the life of the process, so it releases
# on any exit — normal, fatal, or killed. Non-blocking: an operator wants to hear
# "a deploy is already running", not queue silently behind one.
acquire_deploy_lock() {
  local path="$1"
  command -v flock >/dev/null 2>&1 \
    || die "flock not found — install util-linux; refusing to deploy without a mutex."

  exec {DEPLOY_LOCK_FD}>"$path" \
    || die "cannot open deploy lock $path"

  flock -n "$DEPLOY_LOCK_FD" \
    || die "another deploy holds $path — refusing to run install+restart concurrently."
}

# ── Binary acquisition ───────────────────────────────────────────────────────

install_binary() {
  local src="$1"
  log "Installing ${BINARY_NAME} from $src"
  install -m 755 "$src" "${INSTALL_DIR}/${BINARY_NAME}"
}

# The bundle is built on a Continuous Integration (CI) runner, so every member,
# `./` included, carries that runner's uid. Unpacked as root with tar's
# defaults, `./` would hand the directory, and the binary in it, to whichever
# host account has that uid before root installs it; these keep root the owner
# and the directory's own 0700.
readonly BUNDLE_EXTRACT_FLAGS=(--no-same-owner --no-overwrite-dir)

# Downloads the release's offline bundle and unpacks it into RELEASE_DIR, a
# fresh directory removed on exit. Changes nothing else on the host.
fetch_release() {
  local url="https://github.com/${REPO}/releases/download/${VERSION}/${RELEASE_BUNDLE}.tar.gz"
  RELEASE_DIR=$(mktemp -d)
  # shellcheck disable=SC2064
  trap "rm -rf '$RELEASE_DIR'" EXIT

  log "Downloading ${RELEASE_BUNDLE} ${VERSION} ..."
  curl -fsSL -o "${RELEASE_DIR}/${RELEASE_BUNDLE}.tar.gz" "$url" \
    || die "Download failed. Check that release ${VERSION} includes ${RELEASE_BUNDLE}."
  tar xzf "${RELEASE_DIR}/${RELEASE_BUNDLE}.tar.gz" -C "$RELEASE_DIR" "${BUNDLE_EXTRACT_FLAGS[@]}"
}

# ── Systemd sync ─────────────────────────────────────────────────────────────

# `src` and `unit_dir` are injectable so deploy_test.sh can sync a fixture into
# a scratch directory (production passes nothing).
sync_systemd_unit() {
  local src="${1:-${HOST_DEPLOY_DIR}/${SERVICE_NAME}}" unit_dir="${2:-$SYSTEMD_DIR}"
  [[ -f "$src" ]] || return 0
  cp "$src" "${unit_dir}/${SERVICE_NAME}"
  systemctl daemon-reload
  log "Synced ${SERVICE_NAME} → systemd."
}

# Refuses the env file sync_env would install. `env_file` is injectable so
# deploy_test.sh can read a fixture (production passes nothing).
check_env_file() {
  local env_file="${1:-$HOST_ENV_FILE}"
  [[ -f "$env_file" ]] \
    || die "missing $env_file — deploy through playbooks/lib/runner/deploy.sh"

  # Fail loud when any required runner env var is absent. The runner's own boot
  # check (`afr_supervisor::Config::from_env`) would catch this too, but a
  # 1/FAILURE systemd loop with `run_failed` is a confusing surface for an
  # operator — die here with the specific missing keys instead.
  local required=(AGENTSFLEET_API_URL AGENTSFLEET_RUNNER_TOKEN AGENTSFLEET_RUNNER_STREAM_URL AGENTSFLEET_RUNNER_STREAM_TLS_CA_CERT_FILE)
  local missing=()
  local k
  for k in "${required[@]}"; do
    grep -qE "^${k}=.+$" "$env_file" || missing+=("$k")
  done
  if [[ ${#missing[@]} -gt 0 ]]; then
    die "missing required runner env vars in $env_file: ${missing[*]}"
  fi

  # Reject the documented placeholder shape (`agt_rFAKE_…`). The daemon's prefix
  # check only enforces `agt_r*`, which a placeholder satisfies — that would
  # loop on 401s. Better to fail at deploy time with a clear cause.
  if grep -qE '^AGENTSFLEET_RUNNER_TOKEN=agt_rFAKE' "$env_file"; then
    die "AGENTSFLEET_RUNNER_TOKEN in $env_file is the placeholder; mint a real agt_r via POST /v1/admin/runners and update 1Password before re-running"
  fi
}

sync_env() {
  install -D -m 0644 "$HOST_STREAM_CA_FILE" "$UNIT_STREAM_CA_FILE"
  install -D -m 0644 "$(dirname "${BASH_SOURCE[0]}")/agentsfleet-runner.toml" "$UNIT_CONFIG_FILE"
  install -m 0600 "$HOST_ENV_FILE" "$UNIT_ENV_FILE"
  log "Synced .env → ${UNIT_ENV_FILE}"
}

# Every check that can refuse this deploy, run before its first write to the
# host. A binary replaced ahead of a refusal boots at the next restart against
# the toolbox the previous release staged, and the runner refuses a manifest
# that does not name its own version, so the host would stop serving long
# after the deploy that broke it.
check_deploy_inputs() {
  local binary="$1" toolbox_dir="$2" env_file="${3:-$HOST_ENV_FILE}"
  [[ -f "$binary" ]] || die "runner binary not found: $binary"
  toolbox_set_files "$toolbox_dir" >/dev/null \
    || die "the toolbox under $toolbox_dir is not one complete set"
  guest_set_files "$toolbox_dir" >/dev/null \
    || die "the guest set under $toolbox_dir is not complete; no microVM would boot"
  check_env_file "$env_file"
  [[ -s "${4:-$HOST_STREAM_CA_FILE}" ]] || die "missing runner stream public CA certificate"
  [[ -s "$(dirname "${BASH_SOURCE[0]}")/agentsfleet-runner.toml" ]] || die "missing runner TOML profile"
}

# Stages the toolbox under `src` where the runner reads it at boot: under the
# storage home the env file names, else the runner's default.
stage_toolbox() {
  local src="$1" incoming
  incoming="$(storage_home "$HOST_ENV_FILE")/${TOOLBOX_INCOMING_SUBDIR}"
  install_toolbox "$src" "$incoming" \
    || die "could not stage the toolbox under $src into $incoming"
  log "Staged toolbox → ${incoming}"
}

# Bubblewrap was the runner's sandbox before it became Firecracker-only, and
# hosts provisioned then still carry the package. Runs after every check that
# can refuse this deploy, so a refused deploy leaves the host as it was. The
# status string is matched whole: `deinstall ok installed` is a package marked
# for removal, which this does not purge twice.
remove_bubblewrap() {
  local status
  status=$(dpkg-query -W -f='${Status}' bubblewrap 2>/dev/null || true)
  [[ "$status" == "install ok installed" ]] || return 0
  log "Removing bubblewrap: the runner is Firecracker-only."
  DEBIAN_FRONTEND=noninteractive apt-get purge -y bubblewrap \
    || die "could not purge the bubblewrap package"
}

# Installs the guest set under `src` where the Firecracker engine boots each
# microVM from: the monitor and jailer, the guest kernel, and the initramfs
# built around this release's guest agent, agentsfleet-guest.
stage_guest() {
  local src="$1"
  install_guest "$src" \
    || die "could not install the guest set under $src"
  log "Installed guest set → ${GUEST_PROGRAM_DIR_DEFAULT}, ${GUEST_IMAGE_DIR_DEFAULT}"
}

# ── Main ─────────────────────────────────────────────────────────────────────

main() {
  if [[ $# -lt 2 || $# -gt 4 || $# -eq 3 ]]; then
    echo "Usage: deploy.sh runner <version> [binary-path toolbox-dir]"
    echo "  version:     GitHub release tag (e.g. v0.1.0) or dev SHA (e.g. dev-abc1234)"
    echo "  binary-path: local path to the pre-staged binary; with it, toolbox-dir is required"
    echo "  toolbox-dir: local directory holding toolbox-<sha256>.{erofs,json,json.sig}"
    echo "               and the guest set: firecracker, jailer, vmlinux, guest.cpio, guest.json"
    echo "  Both omitted: the release's offline bundle is downloaded from GitHub Releases."
    exit 1
  fi

  COMPONENT="$1"
  VERSION="$2"
  LOCAL_BINARY="${3:-}"
  LOCAL_TOOLBOX="${4:-}"

  [[ "$COMPONENT" == "$COMPONENT_RUNNER" ]] \
    || die "Unknown component '$COMPONENT'. The only deployable component is '${COMPONENT_RUNNER}'."

  # After argument validation, before anything that touches the host: a usage or
  # bad-component error needs no lock, and must not fail on an unwritable /var/lock.
  acquire_deploy_lock "$DEPLOY_LOCK_PATH"

  # Skip version check when CI provides a local binary — always do a full
  # install+restart cycle. The shortcut is only for release-download mode.
  if [[ -z "$LOCAL_BINARY" ]] && is_already_installed; then
    return 0
  fi

  local binary="$LOCAL_BINARY" toolbox_dir="$LOCAL_TOOLBOX"
  if [[ -z "$LOCAL_BINARY" ]]; then
    fetch_release
    binary="${RELEASE_DIR}/${RELEASE_BINARY}"
    toolbox_dir="$RELEASE_DIR"
  fi

  check_deploy_inputs "$binary" "$toolbox_dir"
  remove_bubblewrap
  install_binary "$binary"
  stage_toolbox "$toolbox_dir"
  # The engine copies the kernel and initramfs out of the guest set's directory
  # at every boot, and hashes the initramfs once per process for the digest its
  # checkpoints record. A guest set replaced under a serving runner would boot
  # this release's guest agent under the previous release's runner, recorded
  # under the previous initramfs's digest, so the runner stops first.
  drain_runner "$SERVICE_NAME" "$DRAIN_TIMEOUT_SECONDS"
  stage_guest "$toolbox_dir"
  sync_systemd_unit
  sync_env
  restart_services "$SERVICE_NAME"

  if verify_healthy "$SERVICE_NAME" "$HEALTH_ATTEMPTS" "$HEALTH_DELAY_SECONDS" "$HEALTH_STABLE_SECONDS"; then
    log "Deploy complete: ${BINARY_NAME} ${VERSION}"
  else
    exit 1
  fi
}

if [[ "$DEPLOY_EXECUTED" == 1 ]]; then
  main "$@"
fi
