use std::process::ExitCode;

use anyhow::{Result, anyhow};
use clap::Args;

/// What `plc-emu libraries` takes.
#[derive(Debug, Args)]
pub(super) struct Libraries {
    /// The one to print.
    name: Option<String>,
}

impl Libraries {
    /// Lists the built-in libraries, or prints the one that is named.
    pub(super) fn run(self) -> Result<ExitCode> {
        let Self { name } = self;
        match name {
            Some(name) => {
                let text = crate::sources::library(&name).ok_or_else(|| {
                    anyhow!(
                        "{name} is not a built-in library: there is {}",
                        crate::sources::libraries().join(", ")
                    )
                })?;
                print!("{text}");
            }
            None => {
                for name in crate::sources::libraries() {
                    let text = crate::sources::library(name).expect("built in");
                    let blocks: Vec<&str> = text
                        .lines()
                        .filter_map(|line| {
                            line.strip_prefix("FUNCTION_BLOCK ")
                                .or_else(|| line.strip_prefix("FUNCTION "))
                        })
                        .map(|rest| rest.split([' ', ':']).next().unwrap_or(rest))
                        .collect();
                    println!("lib:{name}\n    {}\n", blocks.join(", "));
                }
            }
        }
        Ok(ExitCode::SUCCESS)
    }
}
