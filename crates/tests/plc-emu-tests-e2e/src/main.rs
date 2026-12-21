//! The emulator under the name of this crate, as a project that ships it with sites of its own
//! builds it: the program that the tests run.

fn main() -> std::process::ExitCode {
    plc_emu::cli::main_as(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
}
