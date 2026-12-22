use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, anyhow};
use serde_json::json;

use crate::{
    launch::{Bind, Running},
    scenario::{File, Outcome, Ran, Run, StepOutcome, TIMEOUT, Time},
    site::Site,
};

/// How `runs` went, as `plc-emu test --report FILE` writes it.
pub fn report(runs: &[Ran]) -> serde_json::Value {
    let seconds = |took: Duration| (took.as_secs_f64() * 1000.0).round() / 1000.0;
    let (mut passed, mut failed) = (0, 0);
    let scenarios: Vec<serde_json::Value> = runs
        .iter()
        .map(|ran| {
            let file = ran.path.display().to_string();
            let outcome = match &ran.outcome {
                Ok(outcome) => outcome,
                Err(error) => {
                    failed += 1;
                    return json!({ "error": error, "file": file, "seconds": seconds(ran.took) });
                }
            };
            passed += outcome.passed;
            failed += outcome.failed.len();
            let steps: Vec<serde_json::Value> = outcome
                .steps
                .iter()
                .map(|step| {
                    json!({
                        "failures": step.failures,
                        "name": step.name,
                        "passed": step.failures.is_empty(),
                        "seconds": seconds(step.took),
                    })
                })
                .collect();
            json!({
                "file": file,
                "name": outcome.name,
                "notes": outcome.notes,
                "seconds": seconds(ran.took),
                "steps": steps,
            })
        })
        .collect();
    json!({
        "failed": failed,
        "passed": passed,
        "scenarios": scenarios,
        "seconds": seconds(runs.iter().map(|ran| ran.took).sum()),
    })
}

/// Runs the scenario in `path`, printing each step, and says how it went.
pub async fn run(path: &Path) -> Result<Outcome> {
    run_in(path, None).await
}

/// Runs the scenario in `path` in the time `time`, or in the one it names itself.
pub async fn run_in(path: &Path, time: Option<Time>) -> Result<Outcome> {
    let text =
        std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    let file: File = toml::from_str(&text).map_err(|e| anyhow!("{}: {e}", path.display()))?;
    let base = path.parent().unwrap_or(Path::new("."));
    let site_path: PathBuf = base.join(&file.scenario.site);
    let mut site = Site::load(&site_path)?;
    // A test starts from the same values every run, and leaves no file.
    site.retain = None;
    let default_device = file
        .scenario
        .device
        .clone()
        .or_else(|| site.devices.first().map(|d| d.name.clone()))
        .ok_or_else(|| anyhow!("{} has no device", site_path.display()))?;
    let name = file
        .scenario
        .name
        .clone()
        .unwrap_or_else(|| path.display().to_string());
    let timeout = match file.scenario.timeout {
        None => TIMEOUT,
        Some(timeout) => Duration::try_from_secs_f64(timeout.0)
            .ok()
            .filter(|timeout| !timeout.is_zero())
            .ok_or_else(|| anyhow!("{}: a timeout of {} s", path.display(), timeout.0))?,
    };
    let running = match time.unwrap_or(file.scenario.time) {
        Time::Real => {
            println!("{name} ({})", path.display());
            Running::start(&site, Bind::Ephemeral).await?
        }
        Time::Simulated => {
            println!("{name} ({}, simulated time)", path.display());
            Running::start_simulated(&site, Bind::Ephemeral).await?
        }
    };
    let mut run = Run {
        running: &running,
        clients: HashMap::new(),
        timeout,
    };
    let mut outcome = Outcome {
        name: name.clone(),
        ..Outcome::default()
    };
    // The ASSERTs of the programs that failed before a step ends fail it.
    let asserted = || {
        let runtime = running.runtime.lock().unwrap_or_else(|e| e.into_inner());
        (runtime.asserts.count, runtime.asserts.last.clone())
    };
    let mut asserts = 0;
    for (number, step) in file.steps.iter().enumerate() {
        let started = Instant::now();
        let device = step
            .device
            .clone()
            .unwrap_or_else(|| default_device.clone());
        let label = step
            .name
            .clone()
            .unwrap_or_else(|| format!("step {}", number + 1));
        let mut failures = match run.step(step, &device).await {
            Ok(failures) => failures,
            Err(error) => vec![format!("{error:#}")],
        };
        let (count, last) = asserted();
        if let Some(last) = last.filter(|_| count > asserts) {
            failures.push(match count - asserts {
                1 => last,
                more => format!("{more} times an ASSERT failed, the last: {last}"),
            });
        }
        asserts = count;
        if failures.is_empty() {
            println!("  ok      {label}");
            outcome.passed += 1;
        } else {
            println!("  FAILED  {label}");
            for failure in &failures {
                println!("          {failure}");
            }
            outcome
                .failed
                .push(format!("{name}: {label}: {}", failures.join("; ")));
        }
        outcome.steps.push(StepOutcome {
            name: label,
            failures,
            took: started.elapsed(),
        });
    }
    drop(run);
    let runtime = running.runtime.lock().unwrap_or_else(|e| e.into_inner());
    for station in &runtime.stations {
        if let Some(fault) = &station.fault {
            let note = format!("{} has a program fault: {fault}", station.config.name);
            println!("  note: {note}");
            outcome.notes.push(note);
        }
    }
    drop(runtime);
    Ok(outcome)
}
