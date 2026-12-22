use serde::{Deserialize, Serialize};

/// What a read of an address that does not exist answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnmappedRead {
    /// Zeros.
    Zero,
    /// Exception 02, illegal data address.
    IllegalAddress,
}

/// What a write to an address that does not exist does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnmappedWrite {
    /// The value is kept and reads back.
    Accept,
    /// The write is acknowledged and dropped.
    Ignore,
    /// Exception 02, illegal data address.
    IllegalAddress,
}

/// What a write to a value the map marks read-only does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReadOnlyWrite {
    /// The value is stored, as plain controller memory is; the program overwrites it on its
    /// next scan if it drives that value.
    Accept,
    /// The write is acknowledged and dropped.
    Ignore,
    /// Exception 02, illegal data address.
    IllegalAddress,
}

/// What a write of a value outside the `min` and `max` of its point does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RangeWrite {
    /// Stored as it is: controller memory knows no ranges, the program checks them.
    Accept,
    /// Stored at the nearest end of the range.
    Clamp,
    /// Exception 03, illegal data value, and nothing is stored.
    IllegalValue,
}

/// What a request that cuts a multi-register value in two gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum PartialValue {
    /// Served: registers are registers.
    Allow,
    /// Exception 02, illegal data address.
    IllegalAddress,
}

/// What happens to a connection over the limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Overflow {
    /// The new connection is closed at once.
    Refuse,
    /// The oldest connection is closed to make room.
    DropOldest,
}

/// Whether the unit id of a request matters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnitIdPolicy {
    /// Any unit id is answered, as most Modbus TCP devices do.
    Any,
    /// Only the device's own unit id is answered.
    Strict,
}

/// What a request for a unit id nobody has gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum UnknownUnit {
    /// No answer: the master times out.
    Silent,
    /// Exception 0B, gateway target device failed to respond.
    GatewayTargetFailed,
    /// Exception 0A, gateway path unavailable.
    GatewayPathUnavailable,
}

/// When a controller serves a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Answer {
    /// As it arrives: communication has a processor of its own, which answers from the image.
    #[default]
    Immediate,
    /// When the scan that is running ends: the controller serves communication between scans,
    /// so a master gets one answer a scan from each connection, and a write lands between two
    /// scans, never in the middle of one.
    EndOfScan,
}
