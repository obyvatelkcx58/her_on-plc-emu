/// Why a device refuses a request: the Modbus exception it answers with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// Exception 01.
    IllegalFunction,
    /// Exception 02.
    IllegalAddress,
    /// Exception 03.
    IllegalValue,
}

/// How a device's communication is disturbed, for tests.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Comm {
    /// As the vendor says.
    Normal,
    /// No answer: a master times out.
    Silent,
    /// Every request gets this exception code.
    Exception(u8),
    /// Every answer waits this many seconds more.
    Slow(f64),
}

impl std::fmt::Display for Comm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Comm::Normal => f.write_str("normal"),
            Comm::Silent => f.write_str("silent"),
            Comm::Exception(code) => write!(f, "exception {code:02X}"),
            Comm::Slow(seconds) => write!(f, "slow, {seconds} s more"),
        }
    }
}
