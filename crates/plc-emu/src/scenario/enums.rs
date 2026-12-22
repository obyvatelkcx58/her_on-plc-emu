use plc_emu_core::{Area, Scalar};
use serde::Deserialize;

/// How the time of a scenario passes.
#[derive(
    Debug,
    Clone,
    Copy,
    Default,
    PartialEq,
    Eq,
    Deserialize,
    clap::ValueEnum
)]
#[serde(rename_all = "kebab-case")]
pub enum Time {
    /// As the host's: a step that waits two seconds takes two seconds.
    #[default]
    Real,
    /// As the steps move it: a step that waits takes as long as its scans take to compute, and
    /// the scenario goes the same way every run.
    Simulated,
}

/// How a device turns a request down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Refused {
    /// With this exception.
    Exception(u8),
    /// With no answer within the scenario's timeout.
    NoAnswer,
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refused::Exception(1) => "illegal-function",
            Refused::Exception(2) => "illegal-address",
            Refused::Exception(3) => "illegal-value",
            Refused::Exception(4) => "device-failure",
            Refused::Exception(6) => "busy",
            Refused::Exception(10) => "gateway-path-unavailable",
            Refused::Exception(11) => "gateway-target-failed",
            Refused::Exception(code) => return write!(f, "exception {code:02X}"),
            Refused::NoAnswer => "no-answer",
        })
    }
}

/// What an expectation compares with.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Wanted {
    Value(Scalar),
    /// The read must be turned down so.
    Refused(Refused),
}

/// What reading a target gets: its value, or how the device turned the read down, with what a
/// step that did not expect it says.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum Got {
    Value(Scalar),
    Refused(Refused, String),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Op {
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum Target {
    Point(String),
    Register(Area, u16),
    Variable(String),
    World(String),
}
