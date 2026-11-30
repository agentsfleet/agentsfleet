# The check scripts write no byte-code caches into the tree.
export PYTHONDONTWRITEBYTECODE := 1

# Prints a heartbeat while a long command is silent, on stderr so a `tee`'d
# tally is unaffected. WITH_PROGRESS_DISABLE=1 passes commands straight through.
WITH_PROGRESS := $(CURDIR)/scripts/with-progress.sh

# The Rust helpers every lane shares. Recipes `cd` into rustd/ rather than pass
# `--manifest-path`: rustup picks the toolchain from the working directory, and
# the pinned one is in rustd/rust-toolchain.toml.
RUSTD_DIR := rustd

# $(call _need,<tool>,<how to install it>) is a recipe line that fails, naming
# the install hint, when the tool is absent.
define _need
command -v $(1) >/dev/null 2>&1 || { echo "✗ $(1) not found. Install via: $(2)"; exit 1; }
endef
_RUSTD_NEED_CARGO = $(call _need,cargo,mise install rust)
# The test runner. `rustd/.config/nextest.toml` names the lanes, and a test's
# name decides which one runs it. The version CI installs too
# (`.github/workflows/test-unit-rustd.yml`, `test-integration-rustd.yml`,
# `warm-cache.yml`).
CARGO_NEXTEST_VERSION := 0.9.152
_RUSTD_NEED_NEXTEST = $(call _need,cargo-nextest,mise use -g cargo:cargo-nextest@$(CARGO_NEXTEST_VERSION))

# A list of folder globs under rustd/ becomes the crate names of the manifests
# it finds, so a crate joins the lane of the folder it sits in with no edit here.
_rustd_manifest_name = $(shell awk -F'"' '/^name = /{print $$2; exit}' $(1))
_rustd_dirs = $(sort $(foreach manifest,$(wildcard $(addprefix $(RUSTD_DIR)/,$(addsuffix /Cargo.toml,$(1)))),$(call _rustd_manifest_name,$(manifest))))
_rustd_packages = $(foreach package,$(1),-p $(package))

# $(call _rust_lane,<tally>,<label>,<command>) closes two false passes:
# `bash -o pipefail` keeps the runner's status through `tee` (/bin/sh is dash in
# CI), and zero passed tests fails, whatever status a selection matching nothing
# exits with. The count is read from the runner's own summary line, never from
# a test's output: nextest's `Summary`, or libtest's `test result:` for the
# coverage shards, which run under libtest.
define _rust_lane
mkdir -p "$(CURDIR)/.tmp"; \
tally="$(CURDIR)/.tmp/$(1)"; \
rm -f "$$tally"; \
bash -o pipefail -c 'cd "$(RUSTD_DIR)" && { $(WITH_PROGRESS) "$(2)" -- $(3) ; } 2>&1 | tee "$$0"' "$$tally"; \
status=$$?; \
ran=$$(sed -n -e 's/^[[:space:]]*Summary .* \([0-9][0-9]*\) passed.*/\1/p' -e 's/^test result: [A-Za-z]*\. \([0-9][0-9]*\) passed.*/\1/p' "$$tally" 2>/dev/null | awk '{ t += $$1 } END { print t + 0 }'); \
if [ "$$status" -ne 0 ]; then \
  echo "✗ $(2) failed (exit $$status)"; \
  exit "$$status"; \
elif [ "$$ran" -eq 0 ]; then \
  echo "✗ $(2) ran no tests — a selection matching nothing is not a pass"; \
  exit 1; \
else \
  echo "✓ $(2) — $$ran passed"; \
fi
endef

# $(call _lcov_report,<lcov file>[,<revision file>]) renders the instrumented
# run's profile from rustd/ without the files the floor excludes, and records
# the commit it was measured at when a revision file is named.
define _lcov_report
cd $(CURDIR)/$(RUSTD_DIR) && cargo llvm-cov report --locked --workspace \
  --ignore-filename-regex '$(RUSTD_COVERAGE_IGNORE)' --lcov --output-path $(1) \
  || { echo "✗ [rustd] lcov report failed"; exit 1; }$(if $(2),; git rev-parse HEAD > $(2))
endef

include make/dev.mk
include make/quality.mk
include make/check-safety-gates.mk
include make/test.mk
include make/test-kernel.mk
include make/build.mk
include make/release-candidate.mk
.DEFAULT_GOAL := help

# Built from each rule's `## ` text; `_`-prefixed targets stay out.
help:  ## List every public target with its description, grouped by the file that declares it
	@echo "agentsfleet — make <target>"
	@awk 'BEGIN { FS = ":[^#]*## " } \
	  /^[A-Za-z0-9][A-Za-z0-9_.-]*:([^=]|$$)/ && /## / { \
	    if (FILENAME != shown) { printf "\n%s\n", FILENAME; shown = FILENAME } \
	    printf "  %-34s %s\n", $$1, $$2 }' $(MAKEFILE_LIST)
