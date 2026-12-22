use std::{
    net::{SocketAddr, ToSocketAddrs},
    process::ExitCode,
};

use anyhow::{Result, anyhow};
use clap::{CommandFactory as _, FromArgMatches as _};

use crate::cli::{Cli, Command};

/// Runs the command line of `plc-emu`.
pub fn main() -> ExitCode {
    run_cli(Cli::command())
}

/// Runs the command line of `plc-emu` under the name and version of another binary: that of a
/// project which ships the emulator with sites of its own. `--version` names the engine's version
/// too.
///
/// ```no_run
/// fn main() -> std::process::ExitCode {
///     plc_emu::cli::main_as(env!("CARGO_PKG_NAME"), env!("CARGO_PKG_VERSION"))
/// }
/// ```
pub fn main_as(name: &'static str, version: &str) -> ExitCode {
    // clap holds the strings of a command for as long as the program runs.
    let version: &'static str =
        Box::leak(format!("{version} (plc-emu {})", env!("CARGO_PKG_VERSION")).into_boxed_str());
    run_cli(Cli::command().name(name).bin_name(name).version(version))
}

fn run_cli(command: clap::Command) -> ExitCode {
    let cli = match Cli::from_arg_matches(&command.get_matches()) {
        Ok(cli) => cli,
        Err(error) => error.exit(),
    };
    let quiet = matches!(
        cli.command,
        Command::Test(_) | Command::Check(_) | Command::Convert(_)
    );
    let filter = tracing_subscriber::EnvFilter::try_from_default_env().unwrap_or_else(|_| {
        tracing_subscriber::EnvFilter::new(if quiet { "warn" } else { "info" })
    });
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .init();
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("error: {error}");
            return ExitCode::FAILURE;
        }
    };
    match runtime.block_on(run(cli.command)) {
        Ok(code) => code,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}

async fn run(command: Command) -> Result<ExitCode> {
    match command {
        Command::Run(run) => run.run().await,
        Command::Check(check) => check.run(),
        Command::Probe(probe) => probe.run().await,
        Command::Vendors(vendors) => vendors.run(),
        Command::Libraries(libraries) => libraries.run(),
        Command::Convert(convert) => convert.run(),
        Command::Test(test) => test.run().await,
    }
}

/// An address with the Modbus port if it gives none.
pub(super) fn target(text: &str) -> Result<SocketAddr> {
    let with_port = if text.contains(':') {
        text.to_owned()
    } else {
        format!("{text}:502")
    };
    with_port
        .to_socket_addrs()?
        .next()
        .ok_or_else(|| anyhow!("{text} names no address"))
}
