/// How one request was answered.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    /// With what was asked for.
    Answer,
    /// With an exception.
    Exception(u8),
    /// Not at all.
    Silent,
    /// The connection failed.
    Failed(String),
}

impl std::fmt::Display for Outcome {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Outcome::Answer => f.write_str("answered"),
            Outcome::Exception(code) => {
                let name = match code {
                    1 => "illegal function",
                    2 => "illegal data address",
                    3 => "illegal data value",
                    4 => "device failure",
                    6 => "device busy",
                    0x0A => "gateway path unavailable",
                    0x0B => "gateway target failed to respond",
                    _ => "exception",
                };
                write!(f, "exception {code:02X} ({name})")
            }
            Outcome::Silent => f.write_str("no answer"),
            Outcome::Failed(why) => write!(f, "failed: {why}"),
        }
    }
}
