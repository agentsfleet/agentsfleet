# The runner's Firecracker sandbox on a real Linux kernel: the kernel lane, the
# systemd startup proof, and the daemon-and-runner suites that start a runner.
# Each FAILS naming what is missing rather than skipping.
.PHONY: test-kernel test-kernel-startup test-coverage-kernel test-integration-kvm

# Cargo builds as the invoking user; only the lane binary runs as root, through
# cargo's per-host runner variable. An empty KERNEL_LANE_RUNNER (already root)
# falls back to `env`, because the runner must name a command.
KERNEL_LANE_RUNNER ?= sudo -E
# The engine the lane builds and holds to the conformance suite; any other name
# fails the lane.
KERNEL_LANE_ENGINE ?= firecracker
KERNEL_LANE_HOST = $(shell cd $(RUSTD_DIR) && rustc -vV | sed -n 's/^host: //p' | tr 'a-z-' 'A-Z_')
# AFR_TOOLBOX_IMAGE reuses an image; unset, the lane builds one from the manifest.
# AFR_GUEST_KERNEL and AFR_GUEST_INITRD name the guest kernel and initramfs the
# lane boots (`make guest-pinned guest-set` writes both); the lane refuses to
# run without either. The monitor and jailer are read where a host installs
# them (install_guest in deploy/baremetal/toolbox.sh).
test-kernel:  ## Hold the runner's engine (KERNEL_LANE_ENGINE, default firecracker) to the conformance suite on a real Linux kernel, then its own trials; fails, never skips
	@$(KERNEL_LANE_RUNNER) bash playbooks/operations/acceptance/test_toolbox_first_use.sh
	@image="$${AFR_TOOLBOX_IMAGE:-}"; \
	  if [ -z "$$image" ]; then image="$$($(KERNEL_LANE_RUNNER) bash scripts/toolbox/build.sh "$(TOOLBOX_DIR)")" || exit $$?; fi; \
	  test -f "$$image" && image="$$(realpath "$$image")" && \
	  cd $(RUSTD_DIR) && AFR_TOOLBOX_IMAGE="$$image" AFR_TOOLBOX_SOURCE="$(CURDIR)/scripts/toolbox" \
	  AFR_KERNEL_LANE_ENGINE="$(KERNEL_LANE_ENGINE)" \
	  CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" \
	  cargo run --locked -p agentsfleet_runner --features test-util --example kernel_lane
	@$(MAKE) --no-print-directory test-kernel-startup

# The deployed unit and the shipping binary: an absent toolbox must refuse
# admission after host preparation.
test-kernel-startup:  ## Prove default and explicit engine startup under systemd on a Linux host
	@cd $(RUSTD_DIR) && cargo build --locked -p agentsfleet_runner --bin agentsfleet-runner
	@target="$$(cd $(RUSTD_DIR) && cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')" && \
	  $(KERNEL_LANE_RUNNER) bash scripts/test-runner-startup.sh "$$target/debug/agentsfleet-runner" deploy/baremetal/agentsfleet-runner.service

# The daemon-and-runner suites that start a runner. A runner builds each sandbox
# as a Firecracker microVM, so these run only where one boots: Linux, root, a
# usable /dev/kvm, and the toolbox image and guest kernel and initramfs the
# kernel lane takes (AFR_TOOLBOX_IMAGE, AFR_GUEST_KERNEL, AFR_GUEST_INITRD,
# AFR_TOOLBOX_SOURCE). Continuous Integration's kernel job runs them beside that
# lane (test-coverage-kernel); every other lane skips them by name. The
# drills checkpoint into the CI R2 bucket, so they read AGENTSFLEET_R2_CI_* too.
# The `kvm` profile of rustd/.config/nextest.toml names the suites, by module
# path, and a test that starts a runner joins it there. The recovery drills
# start the runner as a process of its own, and a runner process holds the
# host's egress lock for its life (afr_firewall::own_host). The suites boot
# their engines inside the test process, which holds that lock until it exits,
# so the `drills` profile runs them in an invocation of their own, one at a
# time; every other lane skips both profiles' tests.

test-integration-kvm: $(TEST_STATE_DEP) _migrate-test-db  ## Run the daemon-and-runner suites that start a runner, on a Kernel-based Virtual Machine (KVM) host (Linux, root, the toolbox and guest artifacts)
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	@cd $(RUSTD_DIR) && cargo build --locked --all-features -p agentsfleet_runner --bin agentsfleet-recovery-fixture
	@echo "→ [rustd] Running the suites that start a runner on this KVM host..."; \
	$(call _rust_lane,rustd-integration-kvm.log,[rustd] KVM suites,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile kvm --locked -p af_e2e --all-features --test e2e_suite)
	@echo "→ [rustd] Running the recovery drills, one runner process at a time..."; \
	$(call _rust_lane,rustd-integration-kvm-drills.log,[rustd] KVM recovery drills,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile drills --locked -p af_e2e --all-features --test e2e_suite)

# The kernel lane under coverage, so the Linux-only lines it reaches count, then
# the suites that start a runner (test-integration-kvm), which need the same
# host; test-coverage-merge grades its report with the shards'.
# The guest crates' own tests run last, as root: the fanotify tracker, the
# namespaces and the mounts need it, so the unprivileged shards never measure them.
# A recipe line that names `$(MAKE)` runs even under `make -n`, and the workflow
# target check dry-runs every target a workflow names, so naming it here ran this
# whole lane (the instrumented build, the guest tests, the report) from a lint.
# The indirection keeps a dry run dry; a real run recurses the same way.
_SUB_MAKE = $(MAKE)

test-coverage-kernel:  ## Measure the kernel lane under coverage into rustd/lcov-kernel.info for test-coverage-merge
	@$(call _need,cargo-llvm-cov,cargo install cargo-llvm-cov)
	@$(_RUSTD_NEED_NEXTEST)
	@set -e; cd $(RUSTD_DIR); \
	  coverage_env="$$(cargo llvm-cov show-env --sh)"; eval "$$coverage_env"; \
	  cargo llvm-cov clean --locked --workspace; \
	  cd ..; $(_SUB_MAKE) --no-print-directory test-kernel; \
	  $(_SUB_MAKE) --no-print-directory test-integration-kvm; \
	  $(call _rust_lane,rustd-coverage-guest.log,[rustd] guest crates as root,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile unit --locked -p afg_agent -p afg_entry --all-features); \
	  $(call _lcov_report,lcov-kernel.info,lcov-kernel.rev)
	@echo "✓ [rustd] kernel lane measured: $(RUSTD_DIR)/lcov-kernel.info"
