use crate::scenario::Refused;

/// Cells read through Modbus, or how the device turned the read down.
pub(super) type Cells = std::result::Result<Vec<u16>, (Refused, String)>;
