use serde::Deserialize;

/// What a program error does to a device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum OnFault {
    /// The device stops running its programs, as a controller halts; it still answers.
    #[default]
    Stop,
    /// The error is logged and the next scan runs.
    Continue,
}

/// How the copies of a replicated device are told apart.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReplicateBy {
    /// One address, one unit id each: devices behind a gateway.
    #[default]
    Unit,
    /// One port each, the same unit id.
    Port,
}
