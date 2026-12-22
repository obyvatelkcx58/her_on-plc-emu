use crate::{Direct, Value};

/// A token.
#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    /// An identifier or a keyword, in upper case: the language does not tell `Run` from `RUN`.
    Word(String),
    /// An integer literal: `42`, `16#FF`, `2#1010`, `1_000`.
    Int(i64),
    /// An integer literal above `i64::MAX`.
    Big(u64),
    /// A real literal: `1.5`, `2.0E-3`.
    Real(f64),
    /// A string literal: `'text'`.
    Str(String),
    /// A literal of a wide string: `"text"`.
    Wide(String),
    /// A literal of a duration, a date, a time of day or a date and time: `T#1h2m3s4ms`,
    /// `LTIME#500ns`, `D#2026-12-16`, `TOD#14:30:00`, `DT#2026-12-16-14:30:00`.
    Time(Value),
    /// The type of a typed literal, such as `INT#`: the literal follows.
    Typed(String),
    /// A direct address: `%MW100`, `%QX0.3`.
    Direct(Direct),
    /// An address in an area, left open: `%I*`, `%QX*`.
    OpenDirect(char),
    /// A part of an integer, after a dot, or a place in a structure: `%X3`, `%B1`, `%W0`: how
    /// many bits, and which part.
    Part(u8, u32),
    /// `:=`
    Assign,
    /// `?=`
    Attempt,
    /// `?`: of `ST?`, in IL.
    Question,
    /// `=>`
    Arrow,
    /// `;`
    Semi,
    /// `:`
    Colon,
    /// `,`
    Comma,
    /// `.`
    Dot,
    /// `..`
    DotDot,
    /// `(`
    LParen,
    /// `)`
    RParen,
    /// `[`
    LBracket,
    /// `]`
    RBracket,
    /// `+`
    Plus,
    /// `-`
    Minus,
    /// `*`
    Star,
    /// `/`
    Slash,
    /// `**`
    Power,
    /// `=`
    Eq,
    /// `<>`
    Ne,
    /// `<`
    Lt,
    /// `<=`
    Le,
    /// `>`
    Gt,
    /// `>=`
    Ge,
    /// `&`
    Amp,
    /// `^`
    Caret,
    /// The end of the source.
    Eof,
}

/// The sizes of the parts of an integer, as `%X3` and `%B1` name them, with their bits.
pub(super) const PARTS: [(char, u8); 4] = [('X', 1), ('B', 8), ('W', 16), ('D', 32)];

impl Tok {
    /// How a message names the token.
    pub fn describe(&self) -> String {
        match self {
            Tok::Word(word) => word.clone(),
            Tok::Int(n) => n.to_string(),
            Tok::Big(n) => n.to_string(),
            Tok::Real(x) => x.to_string(),
            Tok::Str(s) => format!("'{s}'"),
            Tok::Wide(s) => format!("\"{s}\""),
            Tok::Time(value) => value.to_string(),
            Tok::Typed(name) => format!("{name}#"),
            Tok::Direct(direct) => direct.to_string(),
            Tok::OpenDirect(location) => format!("%{location}*"),
            Tok::Part(bits, index) => {
                let size = PARTS.iter().find(|(_, known)| known == bits);
                format!("%{}{index}", size.map_or('X', |(size, _)| *size))
            }
            Tok::Assign => ":=".into(),
            Tok::Attempt => "?=".into(),
            Tok::Arrow => "=>".into(),
            Tok::Semi => ";".into(),
            Tok::Colon => ":".into(),
            Tok::Comma => ",".into(),
            Tok::Dot => ".".into(),
            Tok::DotDot => "..".into(),
            Tok::LParen => "(".into(),
            Tok::RParen => ")".into(),
            Tok::LBracket => "[".into(),
            Tok::RBracket => "]".into(),
            Tok::Plus => "+".into(),
            Tok::Minus => "-".into(),
            Tok::Star => "*".into(),
            Tok::Slash => "/".into(),
            Tok::Power => "**".into(),
            Tok::Eq => "=".into(),
            Tok::Ne => "<>".into(),
            Tok::Lt => "<".into(),
            Tok::Le => "<=".into(),
            Tok::Gt => ">".into(),
            Tok::Ge => ">=".into(),
            Tok::Question => "?".into(),
            Tok::Amp => "&".into(),
            Tok::Caret => "^".into(),
            Tok::Eof => "the end of the file".into(),
        }
    }
}
