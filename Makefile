SHELL := /bin/bash

.DEFAULT_GOAL := help

CARGO ?= cargo
TRIVY ?= trivy
# The site of run and check, and the scenarios of scenarios.
SITE ?= examples/pumping/site.toml
SCENARIOS ?= examples/pumping/tests/*.toml

PLC_EMU = $(CARGO) run -q -p plc-emu --
# What the feature tokio-serial changes: off by default, so it is linted and tested apart.
TOKIO_SERIAL = -p plc-emu-serial -p plc-emu-modbus-rtu --features tokio-serial

.PHONY: help \
	build \
	b \
	release \
	test \
	t \
	trivy-install \
	scan \
	trivy \
	run \
	check \
	scenarios \
	fmt \
	fmt-check \
	clippy \
	lint \
	pre-commit-install \
	clean

help: ## Show available targets
	@grep -hE '^[a-zA-Z0-9_-]+:.*## ' $(MAKEFILE_LIST) | awk 'BEGIN {FS = ":.*## "} {printf "  %-20s %s\n", $$1, $$2}'

build: ## Build every crate, with the tests
	$(CARGO) build --workspace --all-targets

b: build ## Short for build

release: ## Build plc-emu optimised: target/release/plc-emu
	$(CARGO) build --release -p plc-emu

test: ## Run the unit tests, the doc tests and the scenarios of the examples
	$(CARGO) test --workspace
	$(CARGO) test $(TOKIO_SERIAL)

t: test ## Short for test

trivy-install: ## Install Trivy
	curl -sfL https://raw.githubusercontent.com/aquasecurity/trivy/main/contrib/install.sh | sudo sh -s -- -b /usr/local/bin v0.76.0

scan: ## Run Trivy and fail on HIGH/CRITICAL vulnerabilities
	$(TRIVY) fs --scanners vuln --severity HIGH,CRITICAL --exit-code 1 $(TRIVY_SKIP_DIRS) .

trivy: scan ## Alias for scan

run: ## Run a site and its REST API (SITE=..., the example pump station by default)
	$(PLC_EMU) run $(SITE)

check: ## Read a site and build its programs without running it (SITE=...)
	$(PLC_EMU) check $(SITE)

scenarios: ## Run scenario tests, each against its site on free ports (SCENARIOS=...)
	$(PLC_EMU) test $(SCENARIOS)

# rustfmt.toml has options of nightly rustfmt only.
fmt: ## Format the code
	$(CARGO) +nightly fmt --all

fmt-check: ## Check the formatting of the code
	$(CARGO) +nightly fmt --all -- --check

clippy: ## Lint the code, warnings are errors
	$(CARGO) clippy --workspace --all-targets -- -D warnings
	$(CARGO) clippy $(TOKIO_SERIAL) --all-targets -- -D warnings

lint: fmt-check clippy ## fmt-check and clippy

pre-commit-install: ## Install the hooks of .pre-commit-config.yaml, once per clone
	pre-commit install

clean: ## Remove what cargo built
	$(CARGO) clean
