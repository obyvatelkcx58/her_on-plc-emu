use std::{path::PathBuf, time::Duration};

use plc_emu_core::Seconds;
use serde::Deserialize;

use crate::{launch::CommChange, scenario::Time};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Header {
    pub(super) name: Option<String>,
    pub(super) site: String,
    pub(super) device: Option<String>,
    #[serde(default)]
    pub(super) time: Time,
    pub(super) timeout: Option<Seconds>,
}

/// One step of a scenario.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Step {
    pub(super) name: Option<String>,
    pub(super) device: Option<String>,
    pub(super) comm: Option<CommChange>,
    #[serde(default)]
    pub(super) set: toml::Table,
    #[serde(default)]
    pub(super) world: toml::Table,
    #[serde(default)]
    pub(super) poke: toml::Table,
    #[serde(default)]
    pub(super) write: toml::Table,
    pub(super) refused: Option<String>,
    pub(super) wait: Option<Seconds>,
    pub(super) within: Option<Seconds>,
    #[serde(default)]
    pub(super) expect: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct File {
    pub(super) scenario: Header,
    #[serde(default, rename = "step")]
    pub(super) steps: Vec<Step>,
}

/// How a scenario went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    /// The steps that held.
    pub passed: usize,
    /// The ones that did not, with why.
    pub failed: Vec<String>,
    /// The scenario's name.
    pub name: String,
    /// Every step, in order.
    pub steps: Vec<StepOutcome>,
    /// What else there is to know, such as a program that faulted.
    pub notes: Vec<String>,
}

/// How a step went.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StepOutcome {
    /// Its name, or its number.
    pub name: String,
    /// What did not hold; nothing when the step passed.
    pub failures: Vec<String>,
    /// How long it took, of the host's time.
    pub took: Duration,
}

/// A scenario file that was run.
#[derive(Debug, Clone)]
pub struct Ran {
    /// The scenario's file.
    pub path: PathBuf,
    /// How it went, or why it did not start.
    pub outcome: std::result::Result<Outcome, String>,
    /// How long it took, of the host's time.
    pub took: Duration,
}
