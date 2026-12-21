SHELL := /bin/bash

.DEFAULT_GOAL := help

CARGO ?= cargo
# The git submodule of the scripts that the targets below run.
RUST_SCRIPTS = deps/her_on-rust-scripts
# The compose of docker-build and docker-run: the first of these that reaches its engine.
COMPOSE ?= $(shell for compose in "docker compose" docker-compose "podman compose" podman-compose; do \
	$$compose -f docker/docker-compose.yml ps >/dev/null 2>&1 && echo "$$compose" && break; done)
TRIVY ?= trivy
# What scan leaves out: modbusctl, the Go tool of the end-to-end tests, which the emulator neither
# links nor ships.
TRIVY_SKIP_DIRS ?= --skip-dirs deps/otfabric/modbusctl
# The site of run, check and docker-run, and the scenarios of scenarios.
SITE ?= examples/pumping/site.toml
SCENARIOS ?= examples/pumping/tests/*.toml

PLC_EMU = $(CARGO) run -q -p plc-emu --
# The user of the host, whom rootless podman knows as root in the container.
PLC_EMU_USER = $(if $(findstring podman,$(COMPOSE)),0:0,$(shell id -u):$(shell id -g))
# The old docker-compose, in Python, refuses a name: in the file, hence -p, and fails to recreate a
# container that up has left, hence run --rm.
PLC_EMU_COMPOSE = SITE=$(SITE) PLC_EMU_USER=$(PLC_EMU_USER) \
	$(or $(COMPOSE),$(error No compose reaches Docker or Podman: start the engine (systemctl --user start podman.socket) or install docker compose or podman-compose)) \
	-p plc-emu -f docker/docker-compose.yml
# What the feature tokio-serial changes: off by default, so it is linted and tested apart.
TOKIO_SERIAL = -p plc-emu-serial -p plc-emu-modbus-rtu --features tokio-serial
# Run by test-smoke, test-integration and test-e2e: test leaves them out of its workspace run.
TEST_CRATES_EXCLUDED = --exclude plc-emu-tests-smoke --exclude plc-emu-tests-integration --exclude plc-emu-tests-e2e

.PHONY: help \
	build \
	b \
	release \
	test \
	t \
	test-smoke \
	test-integration \
	test-e2e \
	modbusctl \
	trivy-install \
	scan \
	trivy \
	audit \
	licenses \
	license-check \
	deny \
	deny-all \
	security \
	sec \
	ci \
	cargo-sort \
	cargo-generate-lockfile \
	rust-apply-base-toml-files \
	fix-scripts \
	pre-commit-install \
	pre-commit-run \
	git-submodules-update \
	git-pull \
	cargo-fmt \
	fmt \
	clippy \
	run \
	check \
	scenarios \
	docker-build \
	docker-run \
	fmt-check \
	lint \
	clean \
	sweep

help: $(RUST_SCRIPTS)/scripts/make-help.sh ## Show available targets
	@bash ./$(RUST_SCRIPTS)/scripts/make-help.sh $(MAKEFILE_LIST)

# A clone without its submodules gets the scripts the first time make needs one.
$(RUST_SCRIPTS)/scripts/make-help.sh:
	git submodule update --init -- $(RUST_SCRIPTS)

build: ## Build every crate, with the tests
	$(CARGO) build --workspace --all-targets

b: build ## Short for build

release: ## Build plc-emu optimised: target/release/plc-emu
	$(CARGO) build --release -p plc-emu

test: ## Run every test, the end-to-end ones too, and the example scenarios
	$(MAKE) test-smoke
	$(CARGO) test --workspace --no-fail-fast $(TEST_CRATES_EXCLUDED)
	$(CARGO) test $(TOKIO_SERIAL)
	$(MAKE) test-integration
	$(MAKE) test-e2e

t: test ## Short for test

test-smoke: ## Run the smoke tests: the program checks a site, runs one and stops
	$(CARGO) test -p plc-emu-tests-smoke --no-fail-fast

test-integration: ## Run the integration tests: Modbus TCP, RTU and REST on one site
	$(CARGO) test -p plc-emu-tests-integration --no-fail-fast

test-e2e: modbusctl ## Run the end-to-end tests: modbusctl, a Modbus master, asks a site
	$(CARGO) test -p plc-emu-tests-e2e --no-fail-fast -- --include-ignored

modbusctl: ## Build modbusctl, the master of the end-to-end tests (deps/otfabric/modbusctl)
	bash ./scripts/build-modbusctl.sh

trivy-install: ## Install Trivy
	curl -sfL https://raw.githubusercontent.com/aquasecurity/trivy/main/contrib/install.sh | sudo sh -s -- -b /usr/local/bin v0.76.0

scan: ## Run Trivy and fail on HIGH/CRITICAL vulnerabilities
	$(TRIVY) fs --scanners vuln --severity HIGH,CRITICAL --exit-code 1 $(TRIVY_SKIP_DIRS) .

trivy: scan ## Alias for scan

audit: ## Run RustSec advisory checks with cargo-audit
	$(CARGO) audit --format terminal
	@echo $$?

licenses: ## List licenses in the active workspace dependency graph
	$(CARGO) deny --workspace --all-features --exclude-dev list
	@echo $$?

license-check: ## Run cargo-deny license policy checks from deny.toml
	$(CARGO) deny --workspace --all-features --exclude-dev check licenses --show-stats
	@echo $$?

deny: ## Run cargo-deny advisories check using the workspace graph
	$(CARGO) deny --workspace --all-features --exclude-dev check advisories
	@echo $$?

deny-all: ## Run all configured cargo-deny checks from deny.toml
	$(CARGO) deny --workspace --all-features --exclude-dev check all
	@echo $$?

security: ## Run the default security checks (all of them run even if one fails; exit code is non-zero if any failed)
	$(MAKE) --keep-going audit deny scan

sec: security ## Alias for security

ci: build test security ## Run the local CI bundle

cargo-sort: ## Sort all Cargo.toml files inside the project
	python3 ./$(RUST_SCRIPTS)/scripts/cargo-sort.py --use-cwd

cargo-generate-lockfile: ## (Re)generate all cargo .lock files inside the project
	find . -name Cargo.lock -not -path '*/target/*' -delete
	## for d in . crates/*/; do (cd "$d" && [ -f Cargo.toml ] && cargo generate-lockfile); done
	python3 ./$(RUST_SCRIPTS)/scripts/cargo-generate-lockfile.py --use-cwd

rust-apply-base-toml-files: ## Apply base Rust .toml files
	python3 ./$(RUST_SCRIPTS)/scripts/rust-apply-base-toml-files.py --mode copy --force

fix-scripts: ## Fix .sh and .py scripts new line endings and missing +x permissions
	bash ./$(RUST_SCRIPTS)/scripts/perms.sh --use-cwd --skip $(RUST_SCRIPTS)

run: ## Run a site and its REST API (SITE=..., the example pump station by default)
	$(PLC_EMU) run $(SITE)

check: ## Read a site and build its programs without running it (SITE=...)
	$(PLC_EMU) check $(SITE)

scenarios: ## Run scenario tests, each against its site on free ports (SCENARIOS=...)
	$(PLC_EMU) test $(SCENARIOS)

docker-build: ## Build the Docker image plc-emu (docker/Dockerfile)
	$(PLC_EMU_COMPOSE) build

docker-run: docker-build ## Build the image and run a site in it, as run does (SITE=..., a path in this repository)
	$(PLC_EMU_COMPOSE) run --rm plc-emu

# rustfmt.toml has options of nightly rustfmt only.
fmt: ## Format the code
	$(CARGO) +nightly fmt --all

fmt-check: ## Check the formatting of the code
	$(CARGO) +nightly fmt --all -- --check

clippy: ## Lint the code, warnings are errors
	$(CARGO) clippy --workspace --all-targets -- -D warnings
	$(CARGO) clippy $(TOKIO_SERIAL) --all-targets -- -D warnings

lint: fmt-check clippy ## fmt-check and clippy

pre-commit-install: ## (Re)installs pre-commit hooks defined in the .pre-commit-config.yaml
	pre-commit uninstall 2>/dev/null || true
	pre-commit install --install-hooks

pre-commit-run: ## Run pre-commit against all files in the current repository no matter their git status is and whether they are staged or not
	$(MAKE) fix-scripts
	pre-commit run --all-files

git-submodules-update: ## Update git submodules to the latest commit on their respective branches
	bash ./$(RUST_SCRIPTS)/scripts/git-sync-submodules.sh --no-recursive

git-pull: ## Pull the latest changes from the remote repository and all submodules recursively (matching their respective upstream commit hashes)
	git pull --all --recurse-submodules

cargo-fmt: # Alias for make fmt
	$(MAKE) fmt

clean: ## Remove what cargo built
	$(CARGO) clean

sweep: ## Sweep unused items in ./target dir
	$(CARGO) sweep --all
