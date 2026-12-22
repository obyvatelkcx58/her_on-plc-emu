use crate::{
    Direct, Error, Pos, Value,
    lexer::{PARTS, Tok},
    value::{self, date_literal},
};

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
                let body = self.ahead(|c| c.is_ascii_digit() || matches!(c, '-' | ':' | '.' | '_'));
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
