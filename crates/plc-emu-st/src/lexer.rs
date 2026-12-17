//! Structured Text source to tokens.

use crate::{
    Direct, Error, Pos, Value,
    value::{self, date_literal},
};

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
const PARTS: [(char, u8); 4] = [('X', 1), ('B', 8), ('W', 16), ('D', 32)];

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

/// The place after the comment that begins at `at`, if it ends. A comment may hold others of its
/// kind; a `/*` that opens more of them than it closes ends at its first `*/`, as it did before
/// the standard let these nest.
pub(crate) fn comment_end(
    chars: &[char],
    at: usize,
    opens: [char; 2],
    closes: [char; 2],
) -> Option<usize> {
    let (mut depth, mut here, mut first) = (1, at + 2, None);
    while here + 1 < chars.len() {
        let pair = [chars[here], chars[here + 1]];
        if pair != opens && pair != closes {
            here += 1;
            continue;
        }
        here += 2;
        if pair == opens {
            depth += 1;
            continue;
        }
        first.get_or_insert(here);
        depth -= 1;
        if depth == 0 {
            return Some(here);
        }
    }
    first.filter(|_| opens == ['/', '*'])
}

struct Lexer<'a> {
    chars: Vec<char>,
    at: usize,
    line: u32,
    col: u32,
    file: &'a str,
}

/// An integer literal.
fn integer(n: u64) -> Tok {
    i64::try_from(n).map_or(Tok::Big(n), Tok::Int)
}

impl Lexer<'_> {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.chars.get(self.at + ahead).copied()
    }

    fn bump(&mut self) -> Option<char> {
        let c = self.peek(0)?;
        self.at += 1;
        if c == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(c)
    }

    fn pos(&self) -> Pos {
        Pos {
            line: self.line,
            col: self.col,
        }
    }

    fn error(&self, pos: Pos, message: impl Into<String>) -> Error {
        Error::new(self.file, pos, message)
    }

    /// Skips spaces and comments: `(* *)`, `/* */`, `//`, and `{ }` pragmas.
    fn skip(&mut self) -> Result<(), Error> {
        loop {
            match (self.peek(0), self.peek(1)) {
                (Some(c), _) if c.is_whitespace() => {
                    self.bump();
                }
                (Some('/'), Some('/')) => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.bump();
                    }
                }
                (Some(c @ ('(' | '/')), Some('*')) => {
                    let closes = if c == '(' { ['*', ')'] } else { ['*', '/'] };
                    let Some(end) = comment_end(&self.chars, self.at, [c, '*'], closes) else {
                        return Err(self.error(self.pos(), "this comment never ends"));
                    };
                    while self.at < end {
                        self.bump();
                    }
                }
                (Some('{'), _) => {
                    let start = self.pos();
                    while self.peek(0).is_some_and(|c| c != '}') {
                        self.bump();
                    }
                    if self.bump().is_none() {
                        return Err(self.error(start, "this pragma never ends"));
                    }
                }
                _ => return Ok(()),
            }
        }
    }

    fn take_while(&mut self, keep: impl Fn(char) -> bool) -> String {
        let mut text = String::new();
        while let Some(c) = self.peek(0).filter(|c| keep(*c)) {
            text.push(c);
            self.bump();
        }
        text
    }

    /// What follows of a literal, up to the `..` of a range.
    fn ahead(&self, keep: impl Fn(char) -> bool) -> String {
        let ends = |at: usize| self.peek(at) == Some('.') && self.peek(at + 1) == Some('.');
        (0..)
            .map_while(|at| self.peek(at).filter(|c| keep(*c) && !ends(at)))
            .collect()
    }

    fn number(&mut self, pos: Pos) -> Result<Tok, Error> {
        let digits = self
            .take_while(|c| c.is_ascii_digit() || c == '_')
            .replace('_', "");
        // 16#FF: the number was the base.
        if self.peek(0) == Some('#') {
            self.bump();
            let base: u32 = digits
                .parse()
                .ok()
                .filter(|b| [2, 8, 10, 16].contains(b))
                .ok_or_else(|| {
                    self.error(pos, format!("{digits}# is not a base: 2#, 8#, 10# or 16#"))
                })?;
            let text = self
                .take_while(|c| c.is_ascii_alphanumeric() || c == '_')
                .replace('_', "");
            return u64::from_str_radix(&text, base)
                .map(integer)
                .map_err(|_| self.error(pos, format!("{text:?} is not a number in base {base}")));
        }
        let mut text = digits;
        let mut real = false;
        if self.peek(0) == Some('.') && self.peek(1).is_some_and(|c| c.is_ascii_digit()) {
            real = true;
            self.bump();
            text.push('.');
            text += &self
                .take_while(|c| c.is_ascii_digit() || c == '_')
                .replace('_', "");
        }
        if matches!(self.peek(0), Some('e' | 'E'))
            && (self.peek(1).is_some_and(|c| c.is_ascii_digit())
                || (matches!(self.peek(1), Some('+' | '-'))
                    && self.peek(2).is_some_and(|c| c.is_ascii_digit())))
        {
            real = true;
            self.bump();
            text.push('e');
            if let Some(sign) = self.peek(0).filter(|c| matches!(c, '+' | '-')) {
                text.push(sign);
                self.bump();
            }
            text += &self.take_while(|c| c.is_ascii_digit());
        }
        if real {
            text.parse()
                .map(Tok::Real)
                .map_err(|_| self.error(pos, format!("{text} is not a number")))
        } else {
            text.parse()
                .map(integer)
                .map_err(|_| self.error(pos, format!("{text} is too large")))
        }
    }

    /// A duration after `T#`: `1h2m3s4ms`, `1.5s`, `-250ms`, with `_` between the parts.
    fn duration(&mut self, pos: Pos, long: bool) -> Result<Tok, Error> {
        let negative = self.peek(0) == Some('-');
        if negative {
            self.bump();
        }
        let text = self.ahead(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.'));
        text.chars().for_each(|_| {
            self.bump();
        });
        let text = text.replace('_', "").to_lowercase();
        let bad = || {
            let sign = if negative { "-" } else { "" };
            let problem = format!("T#{sign}{text} is not a duration such as T#1h2m3s4ms");
            self.error(pos, problem)
        };
        let mut rest = text.as_str();
        if rest.is_empty() {
            return Err(bad());
        }
        let mut total = 0i128;
        while !rest.is_empty() {
            let digits = rest
                .find(|c: char| !(c.is_ascii_digit() || c == '.'))
                .ok_or_else(bad)?;
            let (number, unit) = rest.split_at(digits);
            let letters = unit
                .find(|c: char| c.is_ascii_digit())
                .unwrap_or(unit.len());
            let nanoseconds: i128 = match &unit[..letters] {
                "d" => 86_400_000_000_000,
                "h" => 3_600_000_000_000,
                "m" => 60_000_000_000,
                "s" => 1_000_000_000,
                "ms" => 1_000_000,
                "us" => 1000,
                "ns" => 1,
                _ => return Err(bad()),
            };
            let (whole, part) = number.split_once('.').unwrap_or((number, ""));
            let whole: u64 = whole.parse().map_err(|_| bad())?;
            total += i128::from(whole) * nanoseconds;
            let mut weight = nanoseconds;
            for digit in part.chars() {
                weight /= 10;
                total += i128::from(digit.to_digit(10).ok_or_else(bad)?) * weight;
            }
            rest = &unit[letters..];
        }
        value::duration(if negative { -total } else { total }, long)
            .map(Tok::Time)
            .map_err(|message| self.error(pos, message))
    }

    /// The character of a code after `$`, whose first digit is taken: `{1F579}` or so many
    /// digits.
    fn code(&mut self, pos: Pos, first: char, digits: usize) -> Result<char, Error> {
        let text = if first == '{' {
            let text = self.take_while(|c| c.is_ascii_hexdigit());
            match self.bump() {
                Some('}') => text,
                _ => return Err(self.error(pos, "${ takes hex digits and a }")),
            }
        } else {
            let rest = (1..digits).map_while(|_| self.bump().filter(char::is_ascii_hexdigit));
            std::iter::once(first).chain(rest).collect()
        };
        if first != '{' && text.len() != digits {
            let many = if digits == 2 { "two" } else { "four" };
            return Err(self.error(pos, format!("$ takes {many} hex digits")));
        }
        u32::from_str_radix(&text, 16)
            .ok()
            .and_then(char::from_u32)
            .ok_or_else(|| self.error(pos, format!("no character has the code {text}")))
    }

    fn string(&mut self, pos: Pos, quote: char) -> Result<Tok, Error> {
        let mut text = String::new();
        loop {
            match self.bump() {
                None | Some('\n') => return Err(self.error(pos, "this string never ends")),
                Some('"') if quote == '"' => return Ok(Tok::Wide(text)),
                Some('\'') if quote == '\'' => return Ok(Tok::Str(text)),
                Some('$') => match self.bump() {
                    Some('N' | 'n' | 'L' | 'l') => text.push('\n'),
                    Some('R' | 'r') => text.push('\r'),
                    Some('T' | 't') => text.push('\t'),
                    Some('P' | 'p') => text.push('\u{c}'),
                    Some(c @ ('$' | '\'' | '"')) => text.push(c),
                    Some(first) if first == '{' || first.is_ascii_hexdigit() => {
                        // A wide character has four digits; two are taken where no more follow.
                        let wide = quote == '"'
                            && (0..3).all(|i| self.peek(i).is_some_and(|c| c.is_ascii_hexdigit()));
                        text.push(self.code(pos, first, if wide { 4 } else { 2 })?);
                    }
                    _ => return Err(self.error(pos, "unknown $ escape in a string")),
                },
                Some(c) => text.push(c),
            }
        }
    }

    /// What comes after `%`: a direct address, `MW100`, `QX0.3`, `M5`, `IW2.5.7.1`, or one left
    /// open, `I*`; or a part of an integer, `X3`, `B1`, or `3`, a bit too.
    fn direct(&mut self, pos: Pos) -> Result<Tok, Error> {
        let size = self.peek(0).map(|c| c.to_ascii_uppercase());
        let part = PARTS.iter().find(|(known, _)| Some(*known) == size);
        let digit = |at| self.peek(at).is_some_and(|c: char| c.is_ascii_digit());
        if digit(0) || (part.is_some() && digit(1)) {
            let bits = part.map_or(1, |(_, bits)| *bits);
            if part.is_some() {
                self.bump();
            }
            let index = self.take_while(|c| c.is_ascii_digit());
            return index
                .parse()
                .map(|index| Tok::Part(bits, index))
                .map_err(|_| self.error(pos, format!("no integer has a part number {index}")));
        }
        let bad = |lexer: &Lexer| {
            lexer.error(
                pos,
                "a direct address is % then I, Q or M, a size (X, B, W, D, L) and a number: %MW100",
            )
        };
        let location = self
            .bump()
            .map(|c| c.to_ascii_uppercase())
            .filter(|c| matches!(c, 'I' | 'Q' | 'M'));
        let location = location.ok_or_else(|| bad(self))?;
        let size = self
            .peek(0)
            .map(|c| c.to_ascii_uppercase())
            .filter(|c| matches!(c, 'X' | 'B' | 'W' | 'D' | 'L'));
        if size.is_some() {
            self.bump();
        }
        if self.peek(0) == Some('*') {
            self.bump();
            return Ok(Tok::OpenDirect(location));
        }
        let mut numbers = Vec::new();
        loop {
            let digits = self.take_while(|c| c.is_ascii_digit());
            numbers.push(digits.parse().map_err(|_| bad(self))?);
            if self.peek(0) != Some('.') || !self.peek(1).is_some_and(|c| c.is_ascii_digit()) {
                break;
            }
            self.bump();
        }
        Ok(Tok::Direct(Direct {
            location,
            size,
            numbers,
        }))
    }

    fn next(&mut self) -> Result<(Tok, Pos), Error> {
        self.skip()?;
        let pos = self.pos();
        let Some(c) = self.peek(0) else {
            return Ok((Tok::Eof, pos));
        };
        if c.is_ascii_digit() {
            return Ok((self.number(pos)?, pos));
        }
        if c.is_alphabetic() || c == '_' {
            let word = self
                .take_while(|c| c.is_alphanumeric() || c == '_')
                .to_uppercase();
            if self.peek(0) == Some('#') {
                self.bump();
                if matches!(word.as_str(), "T" | "TIME" | "LT" | "LTIME") {
                    return Ok((self.duration(pos, word.starts_with('L'))?, pos));
                }
                // What may be a date or a time of day, up to its last digit: a `-` after it is
                // a subtraction.
                let body =
                    self.ahead(|c| c.is_ascii_digit() || matches!(c, '-' | ':' | '.' | '_'));
                let body = body.trim_end_matches(|c: char| !c.is_ascii_digit());
                return match date_literal(&word, body) {
                    Some(Ok(value)) => {
                        for _ in body.chars() {
                            self.bump();
                        }
                        Ok((Tok::Time(value), pos))
                    }
                    Some(Err(message)) => Err(self.error(pos, message)),
                    // INT#5, or a value of an enumeration named with its type: Mode#RUN.
                    None => Ok((Tok::Typed(word), pos)),
                };
            }
            return Ok((Tok::Word(word), pos));
        }
        self.bump();
        let two = |lexer: &mut Lexer, next: char, yes: Tok, no: Tok| {
            if lexer.peek(0) == Some(next) {
                lexer.bump();
                yes
            } else {
                no
            }
        };
        let tok = match c {
            '\'' | '"' => self.string(pos, c)?,
            '%' => self.direct(pos)?,
            ':' => two(self, '=', Tok::Assign, Tok::Colon),
            '=' => two(self, '>', Tok::Arrow, Tok::Eq),
            '*' => two(self, '*', Tok::Power, Tok::Star),
            '.' => two(self, '.', Tok::DotDot, Tok::Dot),
            '<' => match self.peek(0) {
                Some('>') => {
                    self.bump();
                    Tok::Ne
                }
                Some('=') => {
                    self.bump();
                    Tok::Le
                }
                _ => Tok::Lt,
            },
            '>' => two(self, '=', Tok::Ge, Tok::Gt),
            ';' => Tok::Semi,
            ',' => Tok::Comma,
            '(' => Tok::LParen,
            ')' => Tok::RParen,
            '[' => Tok::LBracket,
            ']' => Tok::RBracket,
            '+' => Tok::Plus,
            '-' => Tok::Minus,
            '/' => Tok::Slash,
            '&' => Tok::Amp,
            '^' => Tok::Caret,
            '?' => two(self, '=', Tok::Attempt, Tok::Question),
            other => return Err(self.error(pos, format!("unexpected character {other:?}"))),
        };
        Ok((tok, pos))
    }
}

/// The tokens of `source`, the last being [`Tok::Eof`]; `file` names it in errors.
pub fn tokens(source: &str, file: &str) -> Result<Vec<(Tok, Pos)>, Error> {
    let spans = spans(source, file)?;
    Ok(spans.into_iter().map(|(tok, pos, _)| (tok, pos)).collect())
}

/// The tokens of `source` as [`tokens`] gives them, each with the place of the character after
/// it.
pub fn spans(source: &str, file: &str) -> Result<Vec<(Tok, Pos, Pos)>, Error> {
    let mut lexer = Lexer {
        chars: source.chars().collect(),
        at: 0,
        line: 1,
        col: 1,
        file,
    };
    let mut out = Vec::new();
    loop {
        let (tok, pos) = lexer.next()?;
        let end = tok == Tok::Eof;
        out.push((tok, pos, lexer.pos()));
        if end {
            return Ok(out);
        }
    }
}

/// The value of a text that is one literal of time and nothing else, in upper case: `T#1M30S`,
/// `LTIME#5NS`, `D#2026-12-16`, `DT#2026-12-16-14:30:00`.
pub fn time_literal(text: &str) -> Option<Value> {
    match tokens(text, "").ok()?.as_slice() {
        [(Tok::Time(value), _), (Tok::Eof, _)] => Some(value.clone()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lex(source: &str) -> Vec<Tok> {
        let mut toks: Vec<Tok> = tokens(source, "t")
            .unwrap()
            .into_iter()
            .map(|(t, _)| t)
            .collect();
        assert_eq!(toks.pop(), Some(Tok::Eof));
        toks
    }

    #[test]
    fn numbers() {
        assert_eq!(
            lex("42 1_000 16#FF 2#1010_1010 8#17"),
            [
                Tok::Int(42),
                Tok::Int(1000),
                Tok::Int(255),
                Tok::Int(170),
                Tok::Int(15)
            ]
        );
        assert_eq!(
            lex("1.5 2.0E-3 1e3 0.5"),
            [
                Tok::Real(1.5),
                Tok::Real(0.002),
                Tok::Real(1000.0),
                Tok::Real(0.5)
            ]
        );
        // A range is not a real number.
        assert_eq!(lex("1..5"), [Tok::Int(1), Tok::DotDot, Tok::Int(5)]);
        assert_eq!(
            lex("9223372036854775807 18446744073709551615 16#8000_0000_0000_0000"),
            [Tok::Int(i64::MAX), Tok::Big(u64::MAX), Tok::Big(1 << 63)]
        );
        assert!(tokens("18446744073709551616", "t").is_err());
        assert!(tokens("7#12", "t").is_err());
    }

    #[test]
    fn durations_strings_and_typed_literals() {
        assert_eq!(
            lex("T#1h2m3s4ms TIME#500ms t#1.5s T#-250ms T#1d"),
            [3_723_004, 500, 1500, -250, 86_400_000].map(|ms| Tok::Time(Value::Time(ms)))
        );
        // Nanoseconds are an LTIME's: what is said to be one, or has a part of a millisecond.
        assert_eq!(
            lex("LT#1ms T#5ns LTIME#1s_2us3ns T#1.5us T#-1500us"),
            [1_000_000, 5, 1_000_002_003, 1500, -1_500_000].map(|ns| Tok::Time(Value::LTime(ns)))
        );
        assert!(tokens("LT#300000d", "t").is_err());
        assert_eq!(
            lex("'it$'s' 'a$Nb'"),
            [Tok::Str("it's".into()), Tok::Str("a\nb".into())]
        );
        assert_eq!(
            lex(r#"'$41$P${1F579}b' "$0041$2211${9}$42""#),
            [
                Tok::Str("A\u{c}\u{1F579}b".into()),
                Tok::Wide("A\u{2211}\tB".into())
            ]
        );
        for (bad, why) in [
            ("'$4g'", "$ takes two hex digits"),
            ("'${41'", "${ takes hex digits and a }"),
            ("'${110000}'", "no character has the code 110000"),
            ("'$z'", "unknown $ escape"),
        ] {
            let error = tokens(bad, "t").unwrap_err().to_string();
            assert!(error.contains(why), "{error}");
        }
        assert_eq!(
            lex("INT#5 real#1.5 BOOL#TRUE"),
            [
                Tok::Typed("INT".into()),
                Tok::Int(5),
                Tok::Typed("REAL".into()),
                Tok::Real(1.5),
                Tok::Typed("BOOL".into()),
                Tok::Word("TRUE".into())
            ]
        );
        assert!(tokens("T#5parsecs", "t").is_err());
    }

    #[test]
    fn dates_and_times_of_day() {
        let shown: Vec<String> = lex(
            "D#2026-12-16 date#2026-12-16 TOD#14:30:00.5 TIME_OF_DAY#07:05:00 \
             DT#2026-12-16-14:30:00 DATE_AND_TIME#2026-12-16-14:30:00 LDT#1970-01-01-00:00:00",
        )
        .iter()
        .map(Tok::describe)
        .collect();
        assert_eq!(
            shown,
            [
                "D#2026-12-16",
                "D#2026-12-16",
                "TOD#14:30:00.500",
                "TOD#07:05:00",
                "DT#2026-12-16-14:30:00",
                "DT#2026-12-16-14:30:00",
                "LDT#1970-01-01-00:00:00"
            ]
        );
        // A - after the last digit is a subtraction, a . or a ) what follows.
        let shown: Vec<String> = lex("(D#2026-12-16-D#2026-12-01).x TOD#12:00:00-T#1h")
            .iter()
            .map(Tok::describe)
            .collect();
        assert_eq!(
            shown,
            [
                "(",
                "D#2026-12-16",
                "-",
                "D#2026-12-01",
                ")",
                ".",
                "X",
                "TOD#12:00:00",
                "-",
                "T#3600000ms"
            ]
        );
        let error = tokens("x := DT#2026-12-16;", "t").unwrap_err().to_string();
        assert!(
            error.contains("DT#2026-12-16 is not a literal such as DT#2026-12-16-14:30:00"),
            "{error}"
        );
        assert!(tokens("D#2026-13-01", "t").is_err());
    }

    #[test]
    fn words_operators_and_comments() {
        assert_eq!(
            lex(
                "x := a_1 <> b; (* note (* nested *) *) y => z // end\n{attribute 'x'} ** <= >= & /* c */ ."
            ),
            [
                Tok::Word("X".into()),
                Tok::Assign,
                Tok::Word("A_1".into()),
                Tok::Ne,
                Tok::Word("B".into()),
                Tok::Semi,
                Tok::Word("Y".into()),
                Tok::Arrow,
                Tok::Word("Z".into()),
                Tok::Power,
                Tok::Le,
                Tok::Ge,
                Tok::Amp,
                Tok::Dot
            ]
        );
        assert!(tokens("(* open", "t").is_err());
    }

    #[test]
    fn direct_addresses_and_positions() {
        let direct = |location, size, numbers: &[u32]| {
            let numbers = numbers.to_vec();
            Tok::Direct(Direct {
                location,
                size,
                numbers,
            })
        };
        assert_eq!(
            lex("%MW100 %qx0.3 %M5 %MD4 %IW2.5.7.1"),
            [
                direct('M', Some('W'), &[100]),
                direct('Q', Some('X'), &[0, 3]),
                direct('M', None, &[5]),
                direct('M', Some('D'), &[4]),
                direct('I', Some('W'), &[2, 5, 7, 1])
            ]
        );
        assert_eq!(
            lex("%I* %qx* w.%X3 w.%b1 p^.x a ?= b"),
            [
                Tok::OpenDirect('I'),
                Tok::OpenDirect('Q'),
                Tok::Word("W".into()),
                Tok::Dot,
                Tok::Part(1, 3),
                Tok::Word("W".into()),
                Tok::Dot,
                Tok::Part(8, 1),
                Tok::Word("P".into()),
                Tok::Caret,
                Tok::Dot,
                Tok::Word("X".into()),
                Tok::Word("A".into()),
                Tok::Attempt,
                Tok::Word("B".into())
            ]
        );
        let toks = tokens("a\n  b", "t").unwrap();
        assert_eq!(toks[1].1, Pos { line: 2, col: 3 });
        let error = tokens("a\n  !", "prog.st").unwrap_err();
        assert_eq!(error.to_string(), "prog.st:2:3: unexpected character '!'");
    }

    #[test]
    fn spans_end_where_tokens_do() {
        let at = |line, col| Pos { line, col };
        let ends: Vec<(Pos, Pos)> = spans("x := 'é'; (* c *)\n  T#1s", "t")
            .unwrap()
            .into_iter()
            .map(|(_, from, to)| (from, to))
            .collect();
        assert_eq!(
            ends,
            [
                (at(1, 1), at(1, 2)),
                (at(1, 3), at(1, 5)),
                (at(1, 6), at(1, 9)),
                (at(1, 9), at(1, 10)),
                (at(2, 3), at(2, 7)),
                (at(2, 7), at(2, 7))
            ]
        );
    }
}
