# The runner's Firecracker sandbox on a real Linux kernel: the kernel lane, the
# systemd startup proof, and the daemon-and-runner suites that start a runner.
# Each FAILS naming what is missing rather than skipping.
.PHONY: test-kernel test-kernel-startup _kernel-lane-run test-coverage-kernel test-coverage-kernel-toolbox test-coverage-kernel-kvm test-coverage-kvm-stream test-coverage-kvm-workflows test-coverage-kvm-drills test-integration-kvm test-integration-kvm-stream test-integration-kvm-workflows test-integration-kvm-drills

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
_kernel-lane-run:
	@image="$${AFR_TOOLBOX_IMAGE:-}"; \
	  if [ -z "$$image" ]; then image="$$($(KERNEL_LANE_RUNNER) bash scripts/toolbox/build.sh "$(TOOLBOX_DIR)")" || exit $$?; fi; \
	  test -f "$$image" && image="$$(realpath "$$image")" && \
	  cd $(RUSTD_DIR) && AFR_TOOLBOX_IMAGE="$$image" AFR_TOOLBOX_SOURCE="$(CURDIR)/scripts/toolbox" \
	  AFR_KERNEL_LANE_ENGINE="$(KERNEL_LANE_ENGINE)" \
	  CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" \
	  cargo run --locked -p agentsfleet_runner --features test-util --example kernel_lane$(if $(KERNEL_LANE_ARGS), -- $(KERNEL_LANE_ARGS),)

test-kernel:  ## Hold the runner's engine (KERNEL_LANE_ENGINE, default firecracker) to the conformance suite on a real Linux kernel, then its own trials; fails, never skips
	@$(KERNEL_LANE_RUNNER) bash playbooks/operations/acceptance/test_toolbox_first_use.sh
	@$(MAKE) --no-print-directory _kernel-lane-run
	@$(MAKE) --no-print-directory test-kernel-startup

# The deployed unit and the shipping binary: an absent toolbox must refuse
# admission after host preparation.
test-kernel-startup:  ## Prove the runner starts under its systemd unit and refuses an unfit host (Linux)
	@cd $(RUSTD_DIR) && cargo build --locked -p agentsfleet_runner --bin agentsfleet-runner
	@target="$$(cd $(RUSTD_DIR) && cargo metadata --no-deps --format-version 1 | python3 -c 'import json,sys; print(json.load(sys.stdin)["target_directory"])')" && \
	  $(KERNEL_LANE_RUNNER) bash scripts/test-runner-startup.sh "$$target/debug/agentsfleet-runner" deploy/baremetal/agentsfleet-runner.service

# The daemon-and-runner suites that start a runner. A runner builds each sandbox
# as a Firecracker microVM, so these run only where one boots: Linux, root, a
# usable /dev/kvm, and the toolbox image and guest kernel and initramfs the
# kernel lane takes (AFR_TOOLBOX_IMAGE, AFR_GUEST_KERNEL, AFR_GUEST_INITRD,
# AFR_TOOLBOX_SOURCE). Continuous Integration runs them across three purpose-named
# KVM coverage jobs (`test-coverage-kvm-{stream,workflows,drills}`, or all at once
# locally via `test-coverage-kernel-kvm`); every other lane skips them by name. The
# drills checkpoint into the CI R2 bucket, so they read AGENTSFLEET_R2_CI_* too.
# The `kvm` profile of rustd/.config/nextest.toml names the suites, by module
# path, and a test that starts a runner joins it there. The recovery drills
# start the runner as a process of its own, and a runner process holds the
# host's egress lock for its life (afr_firewall::own_host). The suites boot
# their engines inside the test process, which holds that lock until it exits,
# so the `drills` profile runs them in an invocation of their own, one at a
# time; every other lane skips both profiles' tests.

test-integration-kvm-stream: $(TEST_STATE_DEP) _migrate-test-db  ## Run KVM runner carrier outage, schedule, durable-task failover, and context-compaction suites
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	@echo "→ [rustd] Running KVM runner stream, schedule, failover, and context suites..."; \
	$(call _rust_lane,rustd-integration-kvm-stream.log,[rustd] KVM runner stream,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile kvm-stream --locked -p af_e2e --all-features --test e2e_suite)

test-integration-kvm-workflows: $(TEST_STATE_DEP) _migrate-test-db  ## Run KVM runner definitions, redirects, repairs, reviews, subagents, and telemetry suites
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	@echo "→ [rustd] Running KVM runner workflow, repair, review, and definition suites..."; \
	$(call _rust_lane,rustd-integration-kvm-workflows.log,[rustd] KVM runner workflows,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile kvm-workflows --locked -p af_e2e --all-features --test e2e_suite)

test-integration-kvm-drills: $(TEST_STATE_DEP) _migrate-test-db  ## Run multi-host killed-runner process recovery and R2 checkpoint drills on a KVM host
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	@cd $(RUSTD_DIR) && cargo build --locked --all-features -p agentsfleet_runner --bin agentsfleet-recovery-fixture
	@echo "→ [rustd] Running the recovery drills, one runner process at a time..."; \
	$(call _rust_lane,rustd-integration-kvm-drills.log,[rustd] KVM recovery drills,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile drills --locked -p af_e2e --all-features --test e2e_suite)

test-integration-kvm: $(TEST_STATE_DEP) _migrate-test-db  ## Run all daemon-and-runner suites that start a runner, on a Kernel-based Virtual Machine (KVM) host (Linux, root, the toolbox and guest artifacts)
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	@cd $(RUSTD_DIR) && cargo build --locked --all-features -p agentsfleet_runner --bin agentsfleet-recovery-fixture
	@echo "→ [rustd] Running the suites that start a runner on this KVM host..."; \
	$(call _rust_lane,rustd-integration-kvm.log,[rustd] KVM suites,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile kvm --locked -p af_e2e --all-features --test e2e_suite)
	@echo "→ [rustd] Running the recovery drills, one runner process at a time..."; \
	$(call _rust_lane,rustd-integration-kvm-drills.log,[rustd] KVM recovery drills,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile drills --locked -p af_e2e --all-features --test e2e_suite)

# The kernel lane under coverage, split into five purpose-named targets that
# Continuous Integration runs concurrently on separate KVM hosts:
#   test-coverage-kernel          guest crates as root and Firecracker sandbox conformance
#   test-coverage-kernel-toolbox  toolbox first-use, reproducible toolbox rebuild, and systemd startup
#   test-coverage-kvm-stream      runner carrier outage recovery (H2/H3), schedules, failover, context compaction
#   test-coverage-kvm-workflows   runner definitions, redirects, host approval, repairs, reviews, subagents, telemetry
#   test-coverage-kvm-drills      multi-host killed-runner recovery drills with R2 workspace checkpoints
# test-coverage-merge grades all five reports alongside the datastore shards'.
# A recipe line that names `$(MAKE)` runs even under `make -n`, and the workflow
# target check dry-runs every target a workflow names, so naming it here ran this
# whole lane (the instrumented build, the guest tests, the report) from a lint.
# The indirection keeps a dry run dry; a real run recurses the same way.
_SUB_MAKE = $(MAKE)

define _run_kvm_coverage
	@$(call _need,cargo-llvm-cov,cargo install cargo-llvm-cov)
	@$(_RUSTD_NEED_NEXTEST)
	@set -e; cd $(RUSTD_DIR); \
	  coverage_env="$$(cargo llvm-cov show-env --sh)"; eval "$$coverage_env"; \
	  cargo llvm-cov clean --locked --workspace; \
	  cd ..; \
	  $(_SUB_MAKE) --no-print-directory $(1); \
	  $(call _lcov_report,lcov-$(2).info,lcov-$(2).rev)
	@echo "✓ [rustd] $(3) measured: $(RUSTD_DIR)/lcov-$(2).info"
endef

test-coverage-kernel:  ## Measure guest crates and Firecracker sandbox conformance into rustd/lcov-kernel-sandbox.info
	@$(call _need,cargo-llvm-cov,cargo install cargo-llvm-cov)
	@$(_RUSTD_NEED_NEXTEST)
	@set -e; cd $(RUSTD_DIR); \
	  coverage_env="$$(cargo llvm-cov show-env --sh)"; eval "$$coverage_env"; \
	  cargo llvm-cov clean --locked --workspace; \
	  cd ..; \
	  $(call _rust_lane,rustd-coverage-guest.log,[rustd] guest crates as root,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile unit --locked -p afg_agent -p afg_entry --all-features); \
	  $(_SUB_MAKE) --no-print-directory _kernel-lane-run KERNEL_LANE_ARGS="--skip test_toolbox_build_is_reproducible"; \
	  $(call _lcov_report,lcov-kernel-sandbox.info,lcov-kernel-sandbox.rev)
	@echo "✓ [rustd] kernel sandbox conformance measured: $(RUSTD_DIR)/lcov-kernel-sandbox.info"

test-coverage-kernel-toolbox:  ## Measure toolbox first-use, reproducible toolbox rebuild, and systemd startup into rustd/lcov-kernel-toolbox.info
	@$(call _need,cargo-llvm-cov,cargo install cargo-llvm-cov)
	@set -e; cd $(RUSTD_DIR); \
	  coverage_env="$$(cargo llvm-cov show-env --sh)"; eval "$$coverage_env"; \
	  cargo llvm-cov clean --locked --workspace; \
	  cd ..; \
	  $(KERNEL_LANE_RUNNER) bash playbooks/operations/acceptance/test_toolbox_first_use.sh; \
	  $(_SUB_MAKE) --no-print-directory _kernel-lane-run KERNEL_LANE_ARGS="--exact test_toolbox_build_is_reproducible"; \
	  $(_SUB_MAKE) --no-print-directory test-kernel-startup; \
	  $(call _lcov_report,lcov-kernel-toolbox.info,lcov-kernel-toolbox.rev)
	@echo "✓ [rustd] kernel toolbox and startup measured: $(RUSTD_DIR)/lcov-kernel-toolbox.info"

test-coverage-kvm-stream:  ## Measure KVM runner stream recovery, schedule, failover, and context suites into rustd/lcov-kvm-runner-stream.info
	$(call _run_kvm_coverage,test-integration-kvm-stream,kvm-runner-stream,KVM runner stream suites)

test-coverage-kvm-workflows:  ## Measure KVM runner definition, repair, review, subagent, and telemetry suites into rustd/lcov-kvm-runner-workflows.info
	$(call _run_kvm_coverage,test-integration-kvm-workflows,kvm-runner-workflows,KVM runner workflow suites)

test-coverage-kvm-drills:  ## Measure KVM multi-host killed-runner recovery drills into rustd/lcov-kvm-recovery-drills.info
	$(call _run_kvm_coverage,test-integration-kvm-drills,kvm-recovery-drills,KVM recovery drills)

test-coverage-kernel-kvm:  ## Measure all KVM runner suites and recovery drills locally into rustd/lcov-kernel-kvm.info
	$(call _run_kvm_coverage,test-integration-kvm,kernel-kvm,all KVM runner suites)
