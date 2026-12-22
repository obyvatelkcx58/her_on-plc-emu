use std::process::ExitCode;

use anyhow::{Result, anyhow};
use clap::Args;
use plc_emu_core::Vendor;

/// What `plc-emu vendors` takes.
#[derive(Debug, Args)]
pub(super) struct Vendors {
    /// The one to print.
    name: Option<String>,
}

impl Vendors {
    /// Lists the built-in vendors, or prints the one that is named.
    pub(super) fn run(self) -> Result<ExitCode> {
        let Self { name } = self;
        match name {
            Some(name) => {
                let vendor = Vendor::builtin(&name)
                    .ok_or_else(|| anyhow!("{name} is not a built-in vendor"))?;
                println!("{}", toml::to_string(&vendor)?);
            }
            None => {
                for name in Vendor::builtins() {
                    let vendor = Vendor::builtin(name).expect("built in");
                    let aliases = Vendor::aliases(name);
                    let also = if aliases.is_empty() {
                        String::new()
                    } else {
                        format!(" (also {})", aliases.join(", "))
                    };
                    println!("{name}{also}\n    {}\n", vendor.description);
                }
            }
        }
        Ok(ExitCode::SUCCESS)
    }
}
