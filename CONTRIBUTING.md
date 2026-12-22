# Contributing to her_on-plc-emu

See:
- https://contributing.md/
- https://contributing.md/generator/
- https://agents.md/
- https://agents.md/#examples

## Purpose

This repository is a PLC emulator: Modbus devices, on TCP and on serial lines, that answer as real controllers do and run their programs, in IEC 61131-3 Structured Text or Instruction List, or in ladder, function block diagram and sequential function chart from PLCopen XML, so that Modbus masters (SCADA, gateways, data collectors) can be developed and tested without the hardware.

It provides:
- `crates/plc-emu` - the `plc-emu` command: `run`, `check`, `test`, `probe`, `vendors`, `libraries`, `convert`.
- `crates/plc-emu-core`, `plc-emu-st`, `plc-emu-plcopen`, `plc-emu-modbus`, `plc-emu-modbus-tcp`, `plc-emu-modbus-rtu`, `plc-emu-serial`, `plc-emu-rt` - the device, Structured Text, PLCopen XML, Modbus and its two frontends, the serial ports, and the real-time settings of the scan thread (see the crate table of `README.md`).
- `crates/tests/plc-emu-tests`, `plc-emu-tests-smoke`, `plc-emu-tests-integration`, `plc-emu-tests-e2e` - the tests of the emulator as a whole and what they share; `tests/` - a test of the repository as a whole.
- `deps/` - what the repository needs and Rust does not bring, as git submodules: `her_on-rust-scripts`, the scripts that the Makefile runs, and `otfabric/modbusctl`, the Modbus master of the end-to-end tests.
- `vendors/` - the built-in vendors, one TOML file per family of controllers.
- `resources/st/` - the built-in libraries of function blocks (`lib:control`).
- `examples/` - sites to learn from, with their scenario tests: `cargo test` runs them.
- `docker/` - the image of `plc-emu`, and the compose file that builds it and runs a site in it.

## Repository Scope

- The engine only: what any user of the emulator can use. The sites, maps, vendors and libraries of one's own devices belong in the project that uses the emulator, which may take this repository as a git submodule.
- A built-in vendor stands for a family of controllers and takes its values from its maker's documents: list them in `references` and mark `# assumed` every value they do not give.
- `plc-emu probe` reads, never writes: function codes 1, 2, 3, 4, 17 and 43 only.

## Dev stack

- Rust: the toolchain of `rust-toolchain.toml` (rustup installs it on first use), and a nightly rustfmt for `make fmt`
- make
- pre-commit (`make pre-commit-install`) for the hooks of `.pre-commit-config.yaml`
- Optional: Docker or Podman, with any compose, for `make docker-build` and `make docker-run`
- Optional: a Modbus TCP master (mbpoll, QModMaster, ...) to look at a running site
- For the end-to-end tests (`make test-e2e`): Go, or podman or docker, to build modbusctl. Without Go, `scripts/build-modbusctl.sh` installs it with apt-get or dnf

## Versioning and Changelog

- The version is `version` of `[workspace.package]` in `Cargo.toml`, which every crate inherits, and follows Semantic Versioning.
- `CHANGELOG.md` follows Keep a Changelog. [Unreleased] section is disallowed: every change goes under the current version, under a new heading once the version is bumped.
- Bump the patch for a fix, the minor for a feature, the major for a breaking change (see AGENTS.md). Docs, and any file which doesn't change what the emulator does, need no bump.

## Documentation Discovery

Before making changes, read:

1. `README.md`, `CHANGELOG.md` and this file.
2. The module docs (`//!`) of the modules you change, in their `mod.rs`: the formats of sites, maps, vendors and scenarios are documented there, with examples.
3. `examples/pumping`: a site that uses every part, with its tests.

## Documentation Maintenance

- `README.md` covers what the emulator does and how to use it: the commands, the formats, the vendors, the REST API and the example. Keep it in step with the code.
- Each format is documented once, in the module docs of the code that reads it; `README.md` shows it by example.
- A vendor says in its own file what it stands for and where its values come from (`description`, `references`, `# assumed`).

## Development Principles

- CHANGELOG.md file maintenance: simple sentences describing the change without complex technical details (exception would be that there is no other better place to put certain info for other developers).
- Do not over-complicate things. Take simplicity as priority and do not produce code which will not be used at all. Less code, less bugs and less to maintain, read and understand (KISS principle).
- Wherever you find similar code, re-use it where it makes sense instead of duplicating the same functionality (DRY principle).
- Follow DRY, KISS, YAGNI, and SOLID where they apply, with judgment.
- Prefer existing repository patterns over new abstractions.
- Keep changes focused and avoid unrelated refactors.
- Ensure new JSON, TOML, and YAML properties or array items are added in alphabetical order when the format and local style allow it.
- Comments only where another developer could not easily infer the intent.
- What a device does on the wire has a reason: a document of its maker, or a measurement with `plc-emu probe`. Say which.

## Coding Guidelines

- Edition 2024. Formatting by `rustfmt.toml` (nightly options); lints by `[workspace.lints]` and `clippy.toml`, and warnings are errors.
- No `unwrap`, `expect` or `panic!` outside tests, but for what cannot fail; an error says what was wrong and where (file, line, name).
- A new key of a site, map, vendor or scenario keeps `deny_unknown_fields`, gets a default that keeps the files of old working, and is documented where its format is.
- Unit tests next to the code, integration tests in `tests/`, the behaviour of a whole site as a scenario in `examples/*/tests`.
- The emulator as a whole in `crates/tests/plc-emu-tests-smoke` (the program), `plc-emu-tests-integration` (a site through its three interfaces) and `plc-emu-tests-e2e` (a site asked by modbusctl): they run the site of `crates/tests/plc-emu-tests/site`.

## Source Layout

- A module is a folder. Its `mod.rs` holds the module docs (`//!`), the `mod` lines and the re-exports (`pub use models::*;`), and no code.
- `<module>_internal.rs` holds the entry points of the module, and what belongs in no other file.
- Types are in files of their kind, small ones together: `enums.rs`, `models.rs` for structs, `aliases.rs`. A type with much code of its own has its own file (`device/image.rs`).
- The rest is in files by theme, of a few hundred lines at most: a part of the language in `parser/`, a side of a device in `device/`. An `impl` may go on in another file of the module.
- A command of `plc-emu` is a struct with its arguments and a `run` method, in `cli/<command>.rs`, and a variant of `Command`.
- Unit tests are in `tests.rs` of the module. Short ones, and those that reach into the private parts of one file, stay in that file.
- A crate root is laid out the same, without `_internal`: `lib.rs` holds the crate docs, the `mod` lines and the re-exports.
- Names are used through the module, never through a file: `crate::site::Site`, not `crate::site::models::Site`. What another file of the module needs is `pub(super)`, or `pub(crate)` in a crate root, and no wider.
- Split where it helps the reader. A small module or crate root, a flat list of integration tests and a file that is one long function stay whole.

## Validation

- `make fmt-check`, `make clippy` and `make test` pass: every test, the end-to-end ones too, and the scenarios of the examples.
- `make check` reads the example site and its programs, `make scenarios` runs its scenario tests.
- `make test-e2e` runs the end-to-end tests alone, for a change to what a device answers on the wire: it builds modbusctl first.
- A vendor: `plc-emu vendors NAME` prints it as it is read; a scenario shows what it changes.
- Timing and the wire: try them with a Modbus master and, where they imitate a real controller, compare with `plc-emu probe` of one.
- `make` lists the Makefile targets, `make -n <target>` shows what a target runs.
