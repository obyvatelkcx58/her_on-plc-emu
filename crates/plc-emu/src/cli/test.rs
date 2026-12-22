use std::{path::PathBuf, process::ExitCode, time::Instant};

use anyhow::{Context as _, Result};
use clap::Args;

use crate::scenario::{self};

/// What `plc-emu test` takes.
#[derive(Debug, Args)]
pub(super) struct Test {
    /// The scenario files.
    #[arg(required = true)]
    scenarios: Vec<PathBuf>,
    /// The time every scenario runs in, whatever it says itself: the host's, or one the
    /// steps move, which takes as long as the scans take to compute.
    #[arg(long, value_enum)]
    time: Option<scenario::Time>,
    /// Write how it went to this file as well, as JSON: every scenario and every step, with
    /// what did not hold and how long it took.
    #[arg(long, value_name = "FILE")]
    report: Option<PathBuf>,
}

impl Test {
    /// Runs the scenarios, and says how they went.
    pub(super) async fn run(self) -> Result<ExitCode> {
        let Self {
            scenarios,
            time,
            report,
        } = self;
        let mut passed = 0;
        let mut failed = Vec::new();
        let mut runs = Vec::new();
        for path in scenarios {
            let started = Instant::now();
            let outcome = scenario::run_in(&path, time)
                .await
                .map_err(|error| format!("{}: {error:#}", path.display()));
            match &outcome {
                Ok(outcome) => {
                    passed += outcome.passed;
                    failed.extend(outcome.failed.iter().cloned());
                }
                Err(error) => failed.push(error.clone()),
            }
            runs.push(scenario::Ran {
                path,
                outcome,
                took: started.elapsed(),
            });
        }
        println!("\n{passed} steps passed, {} failed", failed.len());
        for failure in &failed {
            println!("  {failure}");
        }
        if let Some(file) = report {
            let text = serde_json::to_string_pretty(&scenario::report(&runs))?;
            std::fs::write(&file, text + "\n")
                .with_context(|| format!("writing {}", file.display()))?;
        }
        Ok(if failed.is_empty() {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        })
    }
}
