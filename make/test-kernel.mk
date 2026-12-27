# The runner's Firecracker sandbox on a real Linux kernel: the kernel lane, the
# systemd startup proof, and the daemon-and-runner suites that start a runner.
# Each FAILS naming what is missing rather than skipping.
.PHONY: test-kernel test-kernel-startup _kernel-lane-run test-coverage-kernel-build test-coverage-kernel-build-sandbox test-coverage-kernel-build-kvm test-coverage-kernel test-coverage-kernel-toolbox test-coverage-kernel-kvm test-coverage-kvm-stream test-coverage-kvm-workflows test-coverage-kvm-drills test-integration-kvm test-integration-kvm-stream test-integration-kvm-workflows test-integration-kvm-drills

# Optional directory holding prebuilt llvm-cov-instrumented binaries and nextest
# archives produced once by `test-coverage-kernel-build`. When set, the five
# Kernel-based Virtual Machine (KVM) coverage targets skip compiling workspace
# crates and run directly from the staged artifacts while still producing
# identical lcov reports.
_KERNEL_PREBUILT := $(if $(KERNEL_PREBUILT_DIR),$(abspath $(KERNEL_PREBUILT_DIR)))

define _stage_kernel_prebuilt
mkdir -p target/debug/deps target/debug/examples; \
for bin in agentsfleetd agentsfleet-runner agentsfleet-recovery-fixture; do \
  if [ -f "$(_KERNEL_PREBUILT)/$$bin" ]; then \
    cp -f "$(_KERNEL_PREBUILT)/$$bin" "target/debug/$$bin"; \
    chmod +x "target/debug/$$bin"; \
  fi; \
done; \
if [ -f "$(_KERNEL_PREBUILT)/examples/kernel_lane" ]; then \
  cp -f "$(_KERNEL_PREBUILT)/examples/kernel_lane" target/debug/examples/kernel_lane; \
  chmod +x target/debug/examples/kernel_lane; \
fi
endef

# `cargo nextest run --archive-file` extracts test binaries under
# `target/debug/build/<crate>/<hash>/out/<bin>`, whereas `cargo llvm-cov report`
# discovers test objects under `target/debug/deps/`. Move only extracted test
# executables (never shared libraries) into `target/debug/deps/` so report
# generation sees every profiled test binary once without duplicating disk use.
define _index_extracted_test_bins
if [ -d target/debug/build ]; then \
  mkdir -p target/debug/deps; \
  for bin in target/debug/build/*/*/out/*; do \
    [ -f "$$bin" ] && [ -x "$$bin" ] || continue; \
    case "$$bin" in *.so|*.so.*|*.dylib|*.d) continue ;; esac; \
    mv -f "$$bin" target/debug/deps/; \
  done; \
fi
endef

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
	  $(if $(_KERNEL_PREBUILT),$(or $(KERNEL_LANE_RUNNER),env) ./target/debug/examples/kernel_lane $(KERNEL_LANE_ARGS),CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo run --locked -p agentsfleet_runner --features test-util --example kernel_lane$(if $(KERNEL_LANE_ARGS), -- $(KERNEL_LANE_ARGS),))

test-kernel:  ## Hold the runner's engine (KERNEL_LANE_ENGINE, default firecracker) to the conformance suite on a real Linux kernel, then its own trials; fails, never skips
	@$(KERNEL_LANE_RUNNER) bash playbooks/operations/acceptance/test_toolbox_first_use.sh
	@$(MAKE) --no-print-directory _kernel-lane-run
	@$(MAKE) --no-print-directory test-kernel-startup

# The deployed unit and the shipping binary: an absent toolbox must refuse
# admission after host preparation.
test-kernel-startup:  ## Prove the runner starts under its systemd unit and refuses an unfit host (Linux)
	$(if $(_KERNEL_PREBUILT),@test -x $(RUSTD_DIR)/target/debug/agentsfleet-runner,@cd $(RUSTD_DIR) && cargo build --locked -p agentsfleet_runner --bin agentsfleet-runner)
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

_KVM_NEXTEST_ARGS = $(if $(_KERNEL_PREBUILT),--archive-file "$(_KERNEL_PREBUILT)/kvm-e2e.tar.zst" --workspace-remap . --extract-to . --extract-overwrite,--locked -p af_e2e --all-features --test e2e_suite)

test-integration-kvm-stream: $(TEST_STATE_DEP) _migrate-test-db  ## Run KVM runner carrier outage, schedule, durable-task failover, and context-compaction suites
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	@echo "→ [rustd] Running KVM runner stream, schedule, failover, and context suites..."; \
	$(call _rust_lane,rustd-integration-kvm-stream.log,[rustd] KVM runner stream,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile kvm-stream $(_KVM_NEXTEST_ARGS))

test-integration-kvm-workflows: $(TEST_STATE_DEP) _migrate-test-db  ## Run KVM runner definitions, redirects, repairs, reviews, subagents, and telemetry suites
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	@echo "→ [rustd] Running KVM runner workflow, repair, review, and definition suites..."; \
	$(call _rust_lane,rustd-integration-kvm-workflows.log,[rustd] KVM runner workflows,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile kvm-workflows $(_KVM_NEXTEST_ARGS))

test-integration-kvm-drills: $(TEST_STATE_DEP) _migrate-test-db  ## Run multi-host killed-runner process recovery and R2 checkpoint drills on a KVM host
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	$(if $(_KERNEL_PREBUILT),@test -x $(RUSTD_DIR)/target/debug/agentsfleet-recovery-fixture,@cd $(RUSTD_DIR) && cargo build --locked --all-features -p agentsfleet_runner --bin agentsfleet-recovery-fixture)
	@echo "→ [rustd] Running the recovery drills, one runner process at a time..."; \
	$(call _rust_lane,rustd-integration-kvm-drills.log,[rustd] KVM recovery drills,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile drills $(_KVM_NEXTEST_ARGS))

test-integration-kvm: $(TEST_STATE_DEP) _migrate-test-db  ## Run all daemon-and-runner suites that start a runner, on a Kernel-based Virtual Machine (KVM) host (Linux, root, the toolbox and guest artifacts)
	@$(_RUSTD_NEED_CARGO)
	@$(_RUSTD_NEED_NEXTEST)
	$(if $(_KERNEL_PREBUILT),@test -x $(RUSTD_DIR)/target/debug/agentsfleet-recovery-fixture,@cd $(RUSTD_DIR) && cargo build --locked --all-features -p agentsfleet_runner --bin agentsfleet-recovery-fixture)
	@echo "→ [rustd] Running the suites that start a runner on this KVM host..."; \
	$(call _rust_lane,rustd-integration-kvm.log,[rustd] KVM suites,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile kvm $(_KVM_NEXTEST_ARGS))
	@echo "→ [rustd] Running the recovery drills, one runner process at a time..."; \
	$(call _rust_lane,rustd-integration-kvm-drills.log,[rustd] KVM recovery drills,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile drills $(_KVM_NEXTEST_ARGS))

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

# Build the sandbox and KVM instrumented artifacts into `target/llvm-cov-target`
# so CI reuses the warmed `Swatinem/rust-cache` dependency builds instead of
# compiling ~565 third-party crates cold in `target/debug`, and keep `--all-features`
# uniform across every cargo invocation to eliminate mid-job feature-graph churn.
test-coverage-kernel-build-sandbox:  ## Build instrumented sandbox binaries and guest test archive into KERNEL_PREBUILT_DIR/sandbox
	@$(call _need,cargo-llvm-cov,cargo install cargo-llvm-cov)
	@$(_RUSTD_NEED_NEXTEST)
	@test -n "$(_KERNEL_PREBUILT)" || { echo "✗ KERNEL_PREBUILT_DIR is required"; exit 1; }
	@set -e; \
	  mkdir -p "$(_KERNEL_PREBUILT)/sandbox/examples"; \
	  cd $(RUSTD_DIR); \
	  cargo llvm-cov clean --locked --workspace; \
	  coverage_env="$$(cargo llvm-cov show-env --sh)"; eval "$$coverage_env"; \
	  export CARGO_TARGET_DIR="$$PWD/target/llvm-cov-target"; \
	  cargo build --locked --all-features -p agentsfleet_runner --bin agentsfleet-runner --example kernel_lane; \
	  cargo nextest archive --locked -p afg_agent -p afg_entry --all-features --archive-file "$(_KERNEL_PREBUILT)/sandbox/guest-tests.tar.zst"; \
	  cp -f target/llvm-cov-target/debug/agentsfleet-runner "$(_KERNEL_PREBUILT)/sandbox/agentsfleet-runner"; \
	  cp -f target/llvm-cov-target/debug/examples/kernel_lane "$(_KERNEL_PREBUILT)/sandbox/examples/kernel_lane"
	@echo "✓ [rustd] prebuilt instrumented sandbox artifacts ready in $(_KERNEL_PREBUILT)/sandbox"

test-coverage-kernel-build-kvm:  ## Build instrumented KVM binaries and e2e test archive into KERNEL_PREBUILT_DIR/kvm
	@$(call _need,cargo-llvm-cov,cargo install cargo-llvm-cov)
	@$(_RUSTD_NEED_NEXTEST)
	@test -n "$(_KERNEL_PREBUILT)" || { echo "✗ KERNEL_PREBUILT_DIR is required"; exit 1; }
	@set -e; \
	  mkdir -p "$(_KERNEL_PREBUILT)/kvm"; \
	  cd $(RUSTD_DIR); \
	  cargo llvm-cov clean --locked --workspace; \
	  coverage_env="$$(cargo llvm-cov show-env --sh)"; eval "$$coverage_env"; \
	  export CARGO_TARGET_DIR="$$PWD/target/llvm-cov-target"; \
	  cargo build --locked --all-features --bin agentsfleetd --bin agentsfleet-recovery-fixture; \
	  cargo nextest archive --locked -p af_e2e --all-features --test e2e_suite --archive-file "$(_KERNEL_PREBUILT)/kvm/kvm-e2e.tar.zst"; \
	  cp -f target/llvm-cov-target/debug/agentsfleetd "$(_KERNEL_PREBUILT)/kvm/agentsfleetd"; \
	  cp -f target/llvm-cov-target/debug/agentsfleet-recovery-fixture "$(_KERNEL_PREBUILT)/kvm/agentsfleet-recovery-fixture"
	@echo "✓ [rustd] prebuilt instrumented KVM artifacts ready in $(_KERNEL_PREBUILT)/kvm"

test-coverage-kernel-build: test-coverage-kernel-build-sandbox test-coverage-kernel-build-kvm  ## Build instrumented kernel/KVM binaries and nextest archives once into KERNEL_PREBUILT_DIR
	@echo "✓ [rustd] prebuilt instrumented kernel and KVM artifacts ready in $(_KERNEL_PREBUILT)"

define _run_kvm_coverage
	@$(call _need,cargo-llvm-cov,cargo install cargo-llvm-cov)
	@$(_RUSTD_NEED_NEXTEST)
	@set -e; cd $(RUSTD_DIR); \
	  coverage_env="$$(cargo llvm-cov show-env --sh)"; eval "$$coverage_env"; \
	  $(if $(_KERNEL_PREBUILT),cargo llvm-cov clean --locked --profraw-only; $(_stage_kernel_prebuilt); test -x target/debug/agentsfleetd || { echo "✗ missing prebuilt agentsfleetd in $(_KERNEL_PREBUILT)"; exit 1; }; mkdir -p target/llvm-cov-target; ln -sfn ../debug target/llvm-cov-target/debug,cargo llvm-cov clean --locked --workspace); \
	  cd ..; \
	  $(_SUB_MAKE) --no-print-directory $(1)$(if $(_KERNEL_PREBUILT), KERNEL_PREBUILT_DIR="$(_KERNEL_PREBUILT)"); \
	  $(if $(_KERNEL_PREBUILT),cd $(RUSTD_DIR); rm -f target/llvm-cov-target/debug; rmdir target/llvm-cov-target 2>/dev/null || true; $(_index_extracted_test_bins); cd ..;) \
	  $(call _lcov_report,lcov-$(2).info,lcov-$(2).rev)
	@echo "✓ [rustd] $(3) measured: $(RUSTD_DIR)/lcov-$(2).info"
endef

test-coverage-kernel:  ## Measure guest crates and Firecracker sandbox conformance into rustd/lcov-kernel-sandbox.info
	@$(call _need,cargo-llvm-cov,cargo install cargo-llvm-cov)
	@$(_RUSTD_NEED_NEXTEST)
	@set -e; cd $(RUSTD_DIR); \
	  coverage_env="$$(cargo llvm-cov show-env --sh)"; eval "$$coverage_env"; \
	  $(if $(_KERNEL_PREBUILT),cargo llvm-cov clean --locked --profraw-only; $(_stage_kernel_prebuilt); test -x target/debug/examples/kernel_lane || { echo "✗ missing prebuilt kernel_lane in $(_KERNEL_PREBUILT)"; exit 1; }; mkdir -p target/llvm-cov-target; ln -sfn ../debug target/llvm-cov-target/debug,cargo llvm-cov clean --locked --workspace); \
	  cd ..; \
	  $(call _rust_lane,rustd-coverage-guest.log,[rustd] guest crates as root,env CARGO_TARGET_$(KERNEL_LANE_HOST)_RUNNER="$(or $(KERNEL_LANE_RUNNER),env)" cargo nextest run --profile unit $(if $(_KERNEL_PREBUILT),--archive-file "$(_KERNEL_PREBUILT)/guest-tests.tar.zst" --workspace-remap . --extract-to . --extract-overwrite,--locked -p afg_agent -p afg_entry --all-features)); \
	  $(_SUB_MAKE) --no-print-directory _kernel-lane-run KERNEL_LANE_ARGS="--skip test_toolbox_build_is_reproducible"$(if $(_KERNEL_PREBUILT), KERNEL_PREBUILT_DIR="$(_KERNEL_PREBUILT)"); \
	  $(if $(_KERNEL_PREBUILT),cd $(RUSTD_DIR); rm -f target/llvm-cov-target/debug; rmdir target/llvm-cov-target 2>/dev/null || true; $(_index_extracted_test_bins); cd ..;) \
	  $(call _lcov_report,lcov-kernel-sandbox.info,lcov-kernel-sandbox.rev)
	@echo "✓ [rustd] kernel sandbox conformance measured: $(RUSTD_DIR)/lcov-kernel-sandbox.info"

test-coverage-kernel-toolbox:  ## Measure toolbox first-use, reproducible toolbox rebuild, and systemd startup into rustd/lcov-kernel-toolbox.info
	@$(call _need,cargo-llvm-cov,cargo install cargo-llvm-cov)
	@set -e; cd $(RUSTD_DIR); \
	  coverage_env="$$(cargo llvm-cov show-env --sh)"; eval "$$coverage_env"; \
	  $(if $(_KERNEL_PREBUILT),cargo llvm-cov clean --locked --profraw-only; $(_stage_kernel_prebuilt); test -x target/debug/agentsfleet-runner && test -x target/debug/examples/kernel_lane || { echo "✗ missing prebuilt sandbox binaries in $(_KERNEL_PREBUILT)"; exit 1; },cargo llvm-cov clean --locked --workspace); \
	  cd ..; \
	  $(KERNEL_LANE_RUNNER) bash playbooks/operations/acceptance/test_toolbox_first_use.sh; \
	  $(_SUB_MAKE) --no-print-directory _kernel-lane-run KERNEL_LANE_ARGS="--exact test_toolbox_build_is_reproducible"$(if $(_KERNEL_PREBUILT), KERNEL_PREBUILT_DIR="$(_KERNEL_PREBUILT)"); \
	  $(_SUB_MAKE) --no-print-directory test-kernel-startup$(if $(_KERNEL_PREBUILT), KERNEL_PREBUILT_DIR="$(_KERNEL_PREBUILT)"); \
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
