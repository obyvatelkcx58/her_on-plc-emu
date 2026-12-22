use std::{path::PathBuf, process::ExitCode, time::Duration};

use anyhow::{Context as _, Result, anyhow};
use clap::Args;
use plc_emu_core::duration::parse_duration;

use crate::cli::target;

/// What `plc-emu probe` takes.
#[derive(Debug, Args)]
pub(super) struct Probe {
    /// Its address, such as 192.168.1.10 or 192.168.1.10:502.
    address: String,
    /// The unit id to ask.
    #[arg(long, default_value_t = 1)]
    unit: u8,
    /// A holding register that exists: the timed reads ask for it.
    #[arg(long, default_value_t = 0)]
    register: u16,
    /// How many requests each timed series has.
    #[arg(long, default_value_t = 200)]
    samples: u32,
    /// How long to wait for an answer.
    #[arg(long, default_value = "2s")]
    timeout: String,
    /// A holding register whose value changes, to see how often it does.
    #[arg(long)]
    watch: Option<u16>,
    /// How long to watch it.
    #[arg(long, default_value = "10s")]
    watch_for: String,
    /// How many connections to open at once, to find the limit; 0 leaves the test out. On a
    /// controller in service, this may lock another master out for a moment.
    #[arg(long, default_value_t = 0)]
    connections: u32,
    /// Write the draft of a vendor that behaves as the probe saw to this file.
    #[arg(long)]
    draft: Option<PathBuf>,
}

impl Probe {
    /// Asks the controller, and prints what it answers.
    pub(super) async fn run(self) -> Result<ExitCode> {
        let Self {
            address,
            unit,
            register,
            samples,
            timeout,
            watch,
            watch_for,
            connections,
            draft,
        } = self;
        let target = target(&address)?;
        let options = plc_emu_modbus_tcp::Options {
            unit,
            address: register,
            samples: samples.max(1),
            timeout: Duration::from_secs_f64(parse_duration(&timeout).map_err(|e| anyhow!(e))?),
            watch,
            watch_for: Duration::from_secs_f64(parse_duration(&watch_for).map_err(|e| anyhow!(e))?),
            connections,
        };
        eprintln!("probing {target}, unit {unit}, with reads only ...");
        let report = plc_emu_modbus_tcp::probe(target, &options).await;
        println!("{report}");
        if let Some(path) = draft {
            std::fs::write(&path, report.vendor())
                .with_context(|| format!("writing {}", path.display()))?;
            println!(
                "A draft vendor is in {}: check it before you use it.",
                path.display()
            );
        }
        Ok(ExitCode::SUCCESS)
    }
}
