//! `plc-emu`: run a site of emulated controllers, check one, probe a real controller, convert
//! PLCopen XML, run scenario tests.

fn main() -> std::process::ExitCode {
    plc_emu::cli::main()
}
