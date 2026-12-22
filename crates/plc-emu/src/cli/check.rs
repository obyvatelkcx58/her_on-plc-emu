use std::{path::PathBuf, process::ExitCode};

use anyhow::{Result, anyhow, bail};
use clap::Args;
use plc_emu_st::{Machine, NoHost};

use crate::{runtime::Runtime, site::Site, sources::Sources};

/// What `plc-emu check` takes.
#[derive(Debug, Args)]
pub(super) struct Check {
    /// A site file, or program files.
    #[arg(required = true)]
    files: Vec<PathBuf>,
}

impl Check {
    /// Reads the files, and says what is wrong with them.
    pub(super) fn run(self) -> Result<ExitCode> {
        let files = &self.files;
        let sites: Vec<&PathBuf> = files
            .iter()
            .filter(|f| f.extension().is_some_and(|e| e == "toml"))
            .collect();
        let programs: Vec<&PathBuf> = files
            .iter()
            .filter(|f| f.extension().is_none_or(|e| e != "toml"))
            .collect();
        for path in sites {
            let site = Site::load(path)?;
            let runtime = Runtime::build(&site)?;
            let devices = runtime.stations.len();
            let plural = if devices == 1 { "" } else { "s" };
            println!(
                "{}: {devices} device{plural}, every map and program builds",
                path.display()
            );
            for station in &runtime.stations {
                let programs: Vec<String> = station
                    .programs()
                    .iter()
                    .map(|p| match (p.interval_ms, p.event) {
                        (Some(ms), false) => format!("{} every {ms} ms", p.name),
                        (Some(ms), true) => format!("{} every {ms} ms and on its event", p.name),
                        (None, true) => format!("{} on its event", p.name),
                        (None, false) => p.name.clone(),
                    })
                    .collect();
                println!(
                    "  {:<16} {:<18} {} values, scan {} ms, programs: {}",
                    station.config.name,
                    station.device.vendor().name,
                    station.device.tags().len(),
                    station.period_ms(),
                    if programs.is_empty() {
                        "none".into()
                    } else {
                        programs.join(", ")
                    }
                );
                for note in station.device.notes() {
                    println!("    note: {note}");
                }
            }
            for note in &site.notes {
                println!("  note: {note}");
            }
            for warning in &runtime.warnings {
                println!("  warning: {warning}");
            }
        }
        if !programs.is_empty() {
            let mut sources = Sources::default();
            let mut units = Vec::new();
            for path in &programs {
                units.push(sources.load(path)?);
            }
            let refs: Vec<&plc_emu_st::Unit> = units.iter().map(|u| u.as_ref()).collect();
            let machine = Machine::build(&refs, &[], &mut NoHost::default()).map_err(|e| {
                anyhow!("{e}\n(a name from a register map, or a direct address, needs the device: check the site file instead)")
            })?;
            let names: Vec<String> = machine.programs().iter().map(|p| p.name.clone()).collect();
            println!(
                "{} files build: programs {}",
                programs.len(),
                names.join(", ")
            );
            for warning in &sources.warnings {
                println!("  warning: {warning}");
            }
        }
        if files.is_empty() {
            bail!("nothing to check");
        }
        Ok(ExitCode::SUCCESS)
    }
}
