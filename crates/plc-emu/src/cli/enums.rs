use clap::{Subcommand, ValueEnum};

use crate::cli::{Check, Convert, Libraries, Probe, Run, Test, Vendors};

#[derive(Debug, Subcommand)]
pub(super) enum Command {
    /// Run a site: its devices on the network, their programs, the world, the REST API.
    Run(Run),
    /// Read a site, or program files (.st, PLCopen .xml), and say what is wrong. Runs nothing.
    Check(Check),
    /// Ask a real controller how it behaves on the wire, with reads only (functions 1, 2, 3, 4,
    /// 17 and 43): what it knows, how much a request may ask, what is past its memory, how long
    /// an answer takes and whether it waits for the end of the scan.
    Probe(Probe),
    /// List the built-in vendors, or print one.
    #[command(alias = "personalities")]
    Vendors(Vendors),
    /// List the libraries of function blocks built into the emulator, or print one. A site
    /// runs one as `lib:NAME`.
    Libraries(Libraries),
    /// Print what a program file converts to: a PLCopen XML file (ladder, FBD, SFC, IL, ST) to
    /// Structured Text, a file of Structured Text to Instruction List.
    Convert(Convert),
    /// Run scenario tests: each starts its site on free ports and checks it through Modbus.
    Test(Test),
}

/// What `plc-emu convert` writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub(super) enum Language {
    /// Structured Text.
    ST,
    /// Instruction List.
    IL,
}
