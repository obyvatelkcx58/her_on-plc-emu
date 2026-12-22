/// The Structured Text a PLCopen file comes to, and what could not be converted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conversion {
    /// The program text.
    pub st: String,
    /// What was left out or changed, for people.
    pub warnings: Vec<String>,
}

/// Why a file could not be converted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The file.
    pub file: String,
    /// What is wrong, and where.
    pub message: String,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.file, self.message)
    }
}

impl std::error::Error for Error {}
