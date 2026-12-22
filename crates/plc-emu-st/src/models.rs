/// A place in a source file: line and column, from 1.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
pub struct Pos {
    /// The line.
    pub line: u32,
    /// The column.
    pub col: u32,
}

/// What is wrong with a program, and where.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    /// The source file.
    pub file: String,
    /// The place in it.
    pub pos: Pos,
    /// What is wrong.
    pub message: String,
}

impl Error {
    /// An error at `pos` of `file`.
    pub fn new(file: &str, pos: Pos, message: impl Into<String>) -> Error {
        Error {
            file: file.to_owned(),
            pos,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}:{}:{}: {}",
            self.file, self.pos.line, self.pos.col, self.message
        )
    }
}

impl std::error::Error for Error {}

/// A direct address in a program, such as `%MW100`, `%MX3.2`, `%QX0.1` or `%IW2.5.7.1`. Where it
/// lives is the host's business.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Direct {
    /// `I`, `Q` or `M`.
    pub location: char,
    /// `X`, `B`, `W`, `D` or `L`; `None` when the address gives no size, which means a bit.
    pub size: Option<char>,
    /// The numbers after the prefix, with dots between them: one at least.
    pub numbers: Vec<u32>,
}

impl std::fmt::Display for Direct {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "%{}", self.location)?;
        if let Some(size) = self.size {
            write!(f, "{size}")?;
        }
        let numbers: Vec<String> = self.numbers.iter().map(u32::to_string).collect();
        f.write_str(&numbers.join("."))
    }
}
