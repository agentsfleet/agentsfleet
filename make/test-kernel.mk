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
# A test that starts a runner joins the filter by its module path.
KVM_E2E_FILTER := integration_rust_runner integration_runner_schedule_tool integration_runner_stream::recovery
# The recovery drills start the runner as a process of its own, and a runner
# process holds the host's egress lock for its life (afr_firewall::own_host).
# The suites above boot their engines inside the test process, which holds that
# lock until it exits, so the drills run in an invocation of their own, one at
# a time; every other lane skips both filters.
KVM_DRILL_FILTER := recovery_process::
KVM_E2E_SKIP := $(addprefix --skip ,$(KVM_E2E_FILTER) $(KVM_DRILL_FILTER))

test-integration-kvm: $(TEST_STATE_DEP) _migrate-test-db  ## Run the daemon-and-runner suites that start a runner, on a Kernel-based Virtual Machine (KVM) host (Linux, root, the toolbox and guest artifacts)
	@$(_RUSTD_NEED_CARGO)
	@cd $(RUSTD_DIR) && cargo build --locked --all-features -p agentsfleet_runner --bin agentsfleet-recovery-fixture
	@echo "→ [rustd] Running the suites that start a runner on this KVM host..."; \
	$(call _rust_lane,rustd-integration-kvm.log,[rustd] KVM suites,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo test --locked -p af_e2e --all-features --test e2e_suite --no-fail-fast -- --ignored $(KVM_E2E_FILTER))
	@echo "→ [rustd] Running the recovery drills, one runner process at a time..."; \
	$(call _rust_lane,rustd-integration-kvm-drills.log,[rustd] KVM recovery drills,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo test --locked -p af_e2e --all-features --test e2e_suite --no-fail-fast -- --ignored --test-threads=1 $(KVM_DRILL_FILTER))

# The kernel lane under coverage, so the Linux-only lines it reaches count, then
# the suites that start a runner (test-integration-kvm), which need the same
# host; test-coverage-merge grades its report with the shards'.
# The guest crates' own tests run last, as root: the fanotify tracker, the
# namespaces and the mounts need it, so the unprivileged shards never measure them.
test-coverage-kernel:  ## Measure the kernel lane under coverage into rustd/lcov-kernel.info for test-coverage-merge
	@$(call _need,cargo-llvm-cov,cargo install cargo-llvm-cov)
	@set -e; cd $(RUSTD_DIR); \
	  coverage_env="$$(cargo llvm-cov show-env --sh)"; eval "$$coverage_env"; \
	  cargo llvm-cov clean --locked --workspace; \
	  cd ..; $(MAKE) --no-print-directory test-kernel; \
	  $(MAKE) --no-print-directory test-integration-kvm; \
	  $(call _rust_lane,rustd-coverage-guest.log,[rustd] guest crates as root,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo test --locked -p afg_agent -p afg_entry --all-features --no-fail-fast); \
	  $(call _lcov_report,lcov-kernel.info,lcov-kernel.rev)
	@echo "✓ [rustd] kernel lane measured: $(RUSTD_DIR)/lcov-kernel.info"
