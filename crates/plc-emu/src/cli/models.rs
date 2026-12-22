use clap::Parser;

use crate::cli::Command;

#[derive(Debug, Parser)]
#[command(
    name = "plc-emu",
    version,
    about = "A PLC emulator: IEC 61131-3 programs, vendor specifications, Modbus TCP and RTU"
)]
pub(super) struct Cli {
    #[command(subcommand)]
    pub(super) command: Command,
}
