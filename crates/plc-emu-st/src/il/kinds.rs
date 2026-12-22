use crate::{
    ast::BinOp,
    compiler::binary_type,
    il::{Result, is_comparison, is_logic, unknown},
    value::Type,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Kind {
    Known(String),
    /// A number without a type of its own: it takes the type of what it meets.
    Integer,
    Real,
    Unknown,
}

impl Kind {
    /// The type named `name`, as a declaration has it: `STRING[20]` is a `STRING`.
    pub(super) fn known(name: &str) -> Kind {
        let name = name.split(['[', '(']).next().unwrap_or("").trim();
        let name = name.to_uppercase();
        match Type::elementary(&name) {
            Some(ty) => Kind::Known(ty.name()),
            None if name.is_empty() || name.contains(' ') || name == "ARRAY" => Kind::Unknown,
            None => Kind::Known(name),
        }
    }

    pub(super) fn is_bool(&self) -> bool {
        *self == Kind::known("BOOL")
    }

    pub(super) fn is_integer(&self) -> bool {
        let ty = self.declared().and_then(Type::elementary);
        matches!(ty, Some(Type::Int { .. }))
    }

    /// Whether a variable of this type holds what one of the other does: a `WORD`, a `UINT`.
    fn holds(&self, other: &Kind) -> bool {
        let ty = |kind: &Kind| Type::elementary(kind.declared()?);
        self == other || ty(self).is_some_and(|own| Some(own) == ty(other))
    }

    /// The type a hidden variable for such a value is declared with.
    pub(super) fn declared(&self) -> Option<&str> {
        match self {
            Kind::Known(name) => Some(name),
            Kind::Integer => Some("LINT"),
            Kind::Real => Some("LREAL"),
            Kind::Unknown => None,
        }
    }

    /// The type of `self op other`.
    pub(super) fn meet(self, op: BinOp, other: Kind) -> Kind {
        let ty = |kind: &Kind| match kind {
            Kind::Known(name) => Type::elementary(name),
            Kind::Real => Some(Type::LReal),
            Kind::Integer | Kind::Unknown => None,
        };
        match (&self, &other) {
            _ if is_comparison(op) => Kind::known("BOOL"),
            (Kind::Unknown, _) | (_, Kind::Unknown) => Kind::Unknown,
            (Kind::Integer, Kind::Integer) => Kind::Integer,
            (Kind::Integer | Kind::Real, Kind::Integer | Kind::Real) => Kind::Real,
            // A number does not widen what it meets.
            (Kind::Known(name), Kind::Real) | (Kind::Real, Kind::Known(name)) if name == "REAL" => {
                Kind::known("REAL")
            }
            _ => match binary_type(op, ty(&self), ty(&other)) {
                Some(ty) => Kind::Known(ty.name()),
                None => Kind::Unknown,
            },
        }
    }

    /// The type of the result of a function that gives back one of these.
    pub(super) fn one_of(kinds: impl IntoIterator<Item = Kind>) -> Kind {
        let kinds = kinds.into_iter();
        kinds
            .reduce(|a, b| if a == b { a } else { a.meet(BinOp::Add, b) })
            .unwrap_or(Kind::Unknown)
    }
}

/// How an expression is made, for the parentheses it needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Shape {
    Operand,
    Call,
    Not,
    Binary(BinOp),
}

/// An expression, such as the current result.
#[derive(Debug, Clone)]
pub(super) struct Value {
    pub(super) text: String,
    pub(super) shape: Shape,
    pub(super) kind: Kind,
    /// The calls in it: they are made even when nothing uses their result.
    pub(super) calls: Vec<String>,
}

impl Value {
    pub(super) fn operand(text: impl Into<String>, kind: Kind) -> Value {
        Value {
            text: text.into(),
            shape: Shape::Operand,
            kind,
            calls: Vec::new(),
        }
    }

    pub(super) fn negated(self) -> Value {
        let text = match self.shape {
            Shape::Operand | Shape::Call => format!("NOT {}", self.text),
            _ => format!("NOT ({})", self.text),
        };
        Value {
            text,
            shape: Shape::Not,
            ..self
        }
    }

    /// The value where a BOOL is meant: IL writes `1` and `0` for `TRUE` and `FALSE`, and the
    /// bits of a number are not what `NOT 1` should turn over then.
    pub(super) fn boolean(self) -> Value {
        let text = match self.text.as_str() {
            "1" | "NOT 0" => "TRUE",
            "0" | "NOT 1" => "FALSE",
            _ => return self,
        };
        Value::operand(text, Kind::known("BOOL"))
    }

    /// Its text as an operand of `op`, the first or the second one.
    pub(super) fn beside(&self, op: BinOp, first: bool) -> String {
        let plain = match self.shape {
            Shape::Operand => first || !self.text.starts_with(['-', '+']),
            Shape::Call => true,
            Shape::Not => is_logic(op),
            Shape::Binary(own) => first && own == op && !is_comparison(op),
        };
        if plain {
            self.text.clone()
        } else {
            format!("({})", self.text)
        }
    }

    pub(super) fn is_literal(&self) -> bool {
        self.shape == Shape::Operand
            && (self
                .text
                .starts_with(|c: char| c.is_ascii_digit() || "+-'\"".contains(c))
                || prefix(&self.text).is_some()
                || ["TRUE", "FALSE"]
                    .iter()
                    .any(|word| self.text.eq_ignore_ascii_case(word)))
    }

    /// Whether storing in `target` may change it.
    pub(super) fn leans_on(&self, target: &str) -> bool {
        let area = |text: &str| {
            let at = text.find('%')?;
            text[at..].chars().nth(1).map(|c| c.to_ascii_uppercase())
        };
        match (area(target), area(&self.text)) {
            (Some(a), Some(b)) => a == b,
            (None, None) => {
                let root = target.split(['.', '[']).next().unwrap_or(target).trim();
                self.text
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .any(|word| word.eq_ignore_ascii_case(root))
            }
            // The variable may be declared at that address.
            _ => true,
        }
    }
}

/// What stands before the `#` of a literal such as `T#5s` or `16#FF`, or of a value of an
/// enumeration.
pub(super) fn prefix(text: &str) -> Option<&str> {
    let (head, _) = text.split_once('#')?;
    (!head.contains(['[', '(', '\'', '"'])).then_some(head.trim_start_matches(['+', '-']))
}

/// Where jumps come together with the current result still needed.
#[derive(Debug)]
pub(super) struct Join {
    pub(super) name: String,
    pub(super) line: u32,
    pub(super) kinds: Vec<Kind>,
}

impl Join {
    /// The type of the result there: every way to the label has to bring the same.
    pub(super) fn kind(&self) -> Result<Kind, String> {
        if self.kinds.contains(&Kind::Unknown) {
            return Err(unknown("comes to this label"));
        }
        let mut kinds: Vec<&Kind> = Vec::new();
        for kind in &self.kinds {
            if *kind != Kind::Integer && !kinds.iter().any(|known| known.holds(kind)) {
                kinds.push(kind);
            }
        }
        // A number with a point goes into a REAL as well.
        if kinds.contains(&&Kind::known("REAL")) {
            kinds.retain(|kind| **kind != Kind::Real);
        }
        match kinds[..] {
            [] => Ok(Kind::Integer),
            [kind] => Ok(kind.clone()),
            _ => {
                let names: Vec<&str> = kinds.into_iter().filter_map(Kind::declared).collect();
                Err(format!(
                    "the current result comes to this label as {}",
                    names.join(" and as ")
                ))
            }
        }
    }
}
