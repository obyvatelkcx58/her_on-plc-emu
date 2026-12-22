use crate::{
    builtins::StdFb,
    value::{Clock, Value, convert, exact, fit, low_bits, nearest, round, timed, whole, wrap},
};

/// The characters a string without a length has room for: what `LEN_MAX` says of it.
pub(crate) const STRING_LIMIT: u32 = 32_767;

/// The units the characters of a string are kept in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Coding {
    /// A byte each: `STRING`, `CHAR`.
    Byte,
    /// UTF-16: `WSTRING`, `WCHAR`.
    Utf16,
    /// UTF-8: `USTRING`, `UCHAR`.
    Utf8,
}

/// How a string is kept. It does not make another type of it: any string goes into any other.
#[derive(Debug, Clone, Copy)]
pub struct Text {
    /// The characters there is room for, where the declaration says: 80 in `STRING[80]`.
    pub max: Option<u32>,
    /// What they are kept in.
    pub coding: Coding,
}

impl PartialEq for Text {
    fn eq(&self, _: &Text) -> bool {
        true
    }
}

impl Text {
    const fn of(coding: Coding) -> Text {
        Text { max: None, coding }
    }

    /// The bytes of one character on a controller.
    fn unit(self) -> usize {
        if self.coding == Coding::Utf16 { 2 } else { 1 }
    }

    /// `s` without the characters there is no room for.
    fn cut(self, mut s: String) -> String {
        let room = self.max.unwrap_or(STRING_LIMIT) as usize;
        let end = (s.len() > room)
            .then(|| s.char_indices().nth(room))
            .flatten()
            .map(|(end, _)| end);
        if let Some(end) = end {
            s.truncate(end);
        }
        s
    }
}

/// What the declaration of an integer says besides its bits and its sign. It does not make
/// another type of it: a `WORD` and a `UINT` go into each other, and so does an `INT(0..100)`
/// into an `INT`.
#[derive(Debug, Clone, Default)]
pub struct Declared {
    /// A bit string, such as `WORD`, and not a number, such as `UINT`.
    pub is_word: bool,
    /// The lowest and the highest value of a subrange, `INT(0..100)`.
    pub range: Option<Box<(i128, i128)>>,
    /// The names that its type gives some of its values, by their number in the machine:
    /// `DWORD (RED := 16#FF0000)`.
    pub(crate) names: Option<usize>,
}

impl PartialEq for Declared {
    fn eq(&self, _: &Declared) -> bool {
        true
    }
}

/// The type of a variable.
#[derive(Debug, Clone, PartialEq)]
pub enum Type {
    /// `BOOL`.
    Bool,
    /// An integer or a bit string of so many bits.
    Int {
        /// 8, 16, 32 or 64.
        bits: u8,
        /// Whether it has a sign: `INT` has, `UINT` and `WORD` have not.
        signed: bool,
        /// Which of the two it is, and its limits.
        declared: Declared,
    },
    /// `REAL`: 32 bits.
    Real,
    /// `LREAL`: 64 bits.
    LReal,
    /// `TIME`.
    Time,
    /// `LTIME`.
    LTime,
    /// `DATE`, `LDATE`.
    Date,
    /// `TIME_OF_DAY`, `TOD`.
    Tod,
    /// `LTIME_OF_DAY`, `LTOD`.
    LTod,
    /// `DATE_AND_TIME`, `DT`.
    Dt,
    /// `LDATE_AND_TIME`, `LDT`.
    LDt,
    /// `STRING`, `WSTRING`, `USTRING`.
    Str(Text),
    /// `CHAR`, `WCHAR`, `UCHAR`: a string of one character.
    Char(Text),
    /// `REF_TO type`, `POINTER TO type`.
    Ref(Box<Type>),
    /// `REFERENCE TO type`: a reference that is used as the variable it refers to.
    Alias(Box<Type>),
    /// An interface, by its number in the machine: a reference to an object that implements it.
    Interface(usize),
    /// `ARRAY[*] OF type`: whatever array the parameter is connected to.
    Open {
        /// How many dimensions it has.
        dims: usize,
        /// What its elements are.
        elem: Box<Type>,
    },
    /// An array of one dimension; more dimensions are arrays of arrays.
    Array {
        /// The first index.
        low: i64,
        /// How many elements.
        len: usize,
        /// What they are.
        elem: Box<Type>,
    },
    /// A structure, by its number in the machine.
    Struct(usize),
    /// An enumeration, by its number in the machine. Its values are integers.
    Enum(usize),
    /// A function block or a class of the program, by its number in the machine.
    Fb(usize),
    /// A standard function block.
    StdFb(StdFb),
}

impl Type {
    /// `SINT`.
    pub const SINT: Type = Type::int(8, true);
    /// `INT`.
    pub const INT: Type = Type::int(16, true);
    /// `DINT`.
    pub const DINT: Type = Type::int(32, true);
    /// `LINT`.
    pub const LINT: Type = Type::int(64, true);
    /// `USINT`.
    pub const USINT: Type = Type::int(8, false);
    /// `UINT`.
    pub const UINT: Type = Type::int(16, false);
    /// `UDINT`.
    pub const UDINT: Type = Type::int(32, false);
    /// `ULINT`.
    pub const ULINT: Type = Type::int(64, false);

    /// A number of so many bits.
    pub const fn int(bits: u8, signed: bool) -> Type {
        Type::Int {
            bits,
            signed,
            declared: Declared {
                is_word: false,
                range: None,
                names: None,
            },
        }
    }

    /// A bit string of so many bits: `BYTE`, `WORD`, `DWORD`, `LWORD`.
    pub const fn word(bits: u8) -> Type {
        Type::Int {
            bits,
            signed: false,
            declared: Declared {
                is_word: true,
                range: None,
                names: None,
            },
        }
    }

    /// `STRING`.
    pub const STRING: Type = Type::Str(Text::of(Coding::Byte));
    /// `CHAR`.
    pub const CHAR: Type = Type::Char(Text::of(Coding::Byte));

    /// The elementary type of this name, in upper case.
    pub fn elementary(name: &str) -> Option<Type> {
        Some(match name {
            "BOOL" => Type::Bool,
            "SINT" => Type::SINT,
            "INT" => Type::INT,
            "DINT" => Type::DINT,
            "LINT" => Type::LINT,
            "USINT" => Type::USINT,
            "UINT" => Type::UINT,
            "UDINT" => Type::UDINT,
            "ULINT" => Type::ULINT,
            "BYTE" => Type::word(8),
            "WORD" => Type::word(16),
            "DWORD" => Type::word(32),
            "LWORD" => Type::word(64),
            "REAL" => Type::Real,
            "LREAL" => Type::LReal,
            "TIME" => Type::Time,
            "LTIME" => Type::LTime,
            "DATE" | "LDATE" => Type::Date,
            "TIME_OF_DAY" | "TOD" => Type::Tod,
            "LTIME_OF_DAY" | "LTOD" => Type::LTod,
            "DATE_AND_TIME" | "DT" => Type::Dt,
            "LDATE_AND_TIME" | "LDT" => Type::LDt,
            "STRING" => Type::STRING,
            "WSTRING" => Type::Str(Text::of(Coding::Utf16)),
            "USTRING" => Type::Str(Text::of(Coding::Utf8)),
            "CHAR" => Type::CHAR,
            "WCHAR" => Type::Char(Text::of(Coding::Utf16)),
            "UCHAR" => Type::Char(Text::of(Coding::Utf8)),
            _ => return None,
        })
    }

    /// What a message calls it.
    pub fn name(&self) -> String {
        match self {
            Type::Bool => "BOOL".into(),
            Type::Int {
                bits,
                signed,
                declared,
            } => {
                let name = match (bits, signed, declared.is_word) {
                    (8, true, _) => "SINT",
                    (16, true, _) => "INT",
                    (32, true, _) => "DINT",
                    (_, true, _) => "LINT",
                    (8, _, false) => "USINT",
                    (16, _, false) => "UINT",
                    (32, _, false) => "UDINT",
                    (_, _, false) => "ULINT",
                    (8, ..) => "BYTE",
                    (16, ..) => "WORD",
                    (32, ..) => "DWORD",
                    _ => "LWORD",
                };
                match declared.range.as_deref() {
                    Some((low, high)) => format!("{name}({low}..{high})"),
                    None => name.into(),
                }
            }
            Type::Real => "REAL".into(),
            Type::LReal => "LREAL".into(),
            Type::Time => "TIME".into(),
            Type::LTime => "LTIME".into(),
            Type::Date => "DATE".into(),
            Type::Tod => "TIME_OF_DAY".into(),
            Type::LTod => "LTIME_OF_DAY".into(),
            Type::Dt => "DATE_AND_TIME".into(),
            Type::LDt => "LDATE_AND_TIME".into(),
            Type::Str(text) | Type::Char(text) => {
                let letter = match text.coding {
                    Coding::Byte => "",
                    Coding::Utf16 => "W",
                    Coding::Utf8 => "U",
                };
                let name = if matches!(self, Type::Str(_)) {
                    "STRING"
                } else {
                    "CHAR"
                };
                format!("{letter}{name}")
            }
            Type::Ref(to) => format!("REF_TO {}", to.name()),
            Type::Alias(to) => format!("REFERENCE TO {}", to.name()),
            Type::Interface(_) => "an interface".into(),
            Type::Open { elem, .. } => format!("ARRAY[*] OF {}", elem.name()),
            Type::Array { elem, .. } => format!("ARRAY OF {}", elem.name()),
            Type::Struct(_) => "a structure".into(),
            Type::Enum(_) => "an enumeration".into(),
            Type::Fb(_) => "a function block".into(),
            Type::StdFb(kind) => kind.name(),
        }
    }

    /// Whether it is one value, not an array, a structure or a function block.
    pub fn is_elementary(&self) -> bool {
        !matches!(
            self,
            Type::Array { .. } | Type::Struct(_) | Type::Fb(_) | Type::StdFb(_) | Type::Open { .. }
        )
    }

    /// Whether a variable of it holds a reference: what it refers to matters, and only inside
    /// its machine.
    pub fn is_reference(&self) -> bool {
        matches!(self, Type::Ref(_) | Type::Alias(_) | Type::Interface(_))
    }

    /// Its value before anything is stored: zero, false, an empty string, the lowest value of a
    /// subrange. A structure or a function block comes out empty: its members are the machine's
    /// to fill.
    pub fn zero(&self) -> Value {
        match self {
            Type::Bool => Value::Bool(false),
            Type::Int { declared, .. } => match &declared.range {
                Some(range) => whole(range.0),
                None => Value::Int(0),
            },
            Type::Enum(_) => Value::Int(0),
            Type::Real | Type::LReal => Value::Real(0.0),
            Type::Time => Value::Time(0),
            Type::LTime => Value::LTime(0),
            Type::Date => Value::Date(0),
            Type::Tod => Value::Tod(0),
            Type::LTod => Value::LTod(0),
            Type::Dt => Value::Dt(0),
            Type::LDt => Value::LDt(0),
            Type::Str(_) => Value::Str(String::new()),
            Type::Char(_) => Value::Str("\0".into()),
            Type::Ref(_) | Type::Alias(_) | Type::Interface(_) | Type::Open { .. } => {
                Value::Ref(None)
            }
            Type::Array { len, elem, .. } => Value::Array(vec![elem.zero(); *len]),
            Type::Struct(_) | Type::Fb(_) | Type::StdFb(_) => Value::Record(Vec::new()),
        }
    }

    /// The lowest and the highest value of an integer type, or of a subrange of one.
    pub(crate) fn limits(&self) -> Option<(i128, i128)> {
        let Type::Int {
            bits,
            signed,
            declared,
        } = self
        else {
            return None;
        };
        Some(match &declared.range {
            Some(range) => **range,
            None if *signed => (-(1 << (bits - 1)), (1 << (bits - 1)) - 1),
            None => (0, (1 << bits) - 1),
        })
    }

    /// Whether a subrange limits its values, or those of its elements.
    pub(crate) fn is_limited(&self) -> bool {
        match self {
            Type::Int { declared, .. } => declared.range.is_some(),
            Type::Array { elem, .. } => elem.is_limited(),
            _ => false,
        }
    }

    /// Whether a variable of one type may be used as one of the other, which is the same but for
    /// its limits.
    pub(crate) fn limits_alike(&self, other: &Type) -> bool {
        match (self, other) {
            (Type::Array { elem, .. }, Type::Array { elem: of, .. }) => elem.limits_alike(of),
            _ => self.limits() == other.limits(),
        }
    }

    /// The type without the limits of a subrange: that of what is worked out of its values.
    pub(crate) fn unlimited(&self) -> Type {
        match self {
            Type::Int {
                bits,
                signed,
                declared,
            } if declared.is_word && !signed => Type::word(*bits),
            Type::Int { bits, signed, .. } => Type::int(*bits, *signed),
            Type::Array { low, len, elem } => Type::Array {
                low: *low,
                len: *len,
                elem: Box::new(elem.unlimited()),
            },
            other => other.clone(),
        }
    }

    /// How many bytes a value of it takes on a controller; `None` where that is the controller's
    /// own matter, or the matter of what it is made of.
    pub(crate) fn bytes(&self) -> Option<usize> {
        Some(match self {
            Type::Bool => 1,
            Type::Int { bits, .. } => usize::from(bits / 8),
            Type::Real | Type::Time | Type::Date | Type::Tod | Type::Dt => 4,
            Type::LReal | Type::LTime | Type::LTod | Type::LDt => 8,
            Type::Ref(_) | Type::Alias(_) | Type::Interface(_) => 8,
            Type::Char(text) => text.unit(),
            Type::Str(text) if text.coding != Coding::Utf8 => {
                (text.max? as usize + 1) * text.unit()
            }
            _ => return None,
        })
    }

    /// The bits of one value of it, as the lowest ones of a number: a date is its seconds, a
    /// character its code.
    pub(crate) fn to_bits(&self, value: &Value) -> u64 {
        let bits = match (self, value) {
            (Type::Real, Value::Real(x)) => u64::from((*x as f32).to_bits()),
            (_, Value::Real(x)) => x.to_bits(),
            (_, Value::Str(s)) => s.chars().next().map_or(0, |c| u32::from(c).into()),
            (_, value) => convert(&Type::LINT, value.clone())
                .ok()
                .and_then(|value| value.bits())
                .unwrap_or(0),
        };
        bits & low_bits(self.bytes().unwrap_or(0) * 8)
    }

    /// The value that has these bits: what [`Type::to_bits`] makes of it.
    pub(crate) fn value_of_bits(&self, bits: u64) -> Value {
        let value = match self {
            Type::Bool => return Value::Bool(bits & 1 == 1),
            Type::Real => return Value::Real(f32::from_bits(bits as u32).into()),
            Type::LReal => return Value::Real(f64::from_bits(bits)),
            Type::Char(_) => {
                let c = char::from_u32(bits as u32).unwrap_or('\0');
                return Value::Str(c.into());
            }
            Type::Int {
                bits: size, signed, ..
            } => return fit(bits as i64, *size, *signed),
            // The others are numbers with a sign.
            other => wrap(bits as i64, (other.bytes().unwrap_or(8) * 8) as u8, true),
        };
        convert(self, Value::Int(value)).unwrap_or_else(|_| self.zero())
    }

    /// What a value of time of this type counts, and whether in nanoseconds.
    pub(super) fn clock(&self) -> Option<(Clock, bool)> {
        Some(match self {
            Type::Time => (Clock::Span, false),
            Type::LTime => (Clock::Span, true),
            Type::Date => (Clock::Date, false),
            Type::Tod => (Clock::Tod, false),
            Type::LTod => (Clock::Tod, true),
            Type::Dt => (Clock::Moment, false),
            Type::LDt => (Clock::Moment, true),
            _ => return None,
        })
    }

    /// `value` as a variable of this type holds it. An integer wraps to the type's bits, a real
    /// number going into an integer is rounded, a `REAL` keeps 32 bits of precision, a string
    /// the characters it has room for, and what is outside of a subrange is an error. Numbers,
    /// conditions and durations go into one another; a date, a time of day, a string, an array
    /// or a structure only into its like.
    pub fn coerce(&self, value: Value) -> Result<Value, String> {
        let mismatch = |value: &Value| format!("{} does not go into {}", value.kind(), self.name());
        Ok(match self {
            Type::Bool => match &value {
                Value::Bool(_) => value,
                Value::Int(_) | Value::Big(_) => Value::Bool(value != Value::Int(0)),
                _ => return Err(mismatch(&value)),
            },
            Type::Int {
                bits,
                signed,
                declared,
            } => {
                let held = match &value {
                    Value::Int(n) | Value::Time(n) | Value::LTime(n) => fit(*n, *bits, *signed),
                    Value::Big(n) => fit(*n as i64, *bits, *signed),
                    Value::Bool(b) => Value::Int(i64::from(*b)),
                    Value::Real(x) if (*bits, *signed) == (64, false) && *x > 0.0 => nearest(*x),
                    Value::Real(x) => fit(round(*x), *bits, *signed),
                    _ => return Err(mismatch(&value)),
                };
                if let Some((low, high)) = declared.range.as_deref() {
                    let n = exact(&value).or(exact(&held)).unwrap_or(*low);
                    if !(*low..=*high).contains(&n) {
                        return Err(format!("{n} is outside {low}..{high}"));
                    }
                }
                held
            }
            Type::Enum(_) => match &value {
                Value::Int(_) | Value::Big(_) => value,
                Value::Bool(b) => Value::Int(i64::from(*b)),
                Value::Real(x) => Value::Int(round(*x)),
                _ => return Err(mismatch(&value)),
            },
            Type::Real => match value.as_f64() {
                Some(x) => Value::Real(f64::from(x as f32)),
                None => return Err(mismatch(&value)),
            },
            Type::LReal => match value.as_f64() {
                Some(x) => Value::Real(x),
                None => return Err(mismatch(&value)),
            },
            Type::Time => match &value {
                Value::Time(_) => value,
                Value::LTime(ns) => timed(Clock::Span, i128::from(*ns), false)?,
                Value::Int(_) | Value::Real(_) => Value::Time(value.as_i64().unwrap_or(0)),
                _ => return Err(mismatch(&value)),
            },
            Type::LTime | Type::Date | Type::Tod | Type::LTod | Type::Dt | Type::LDt => {
                match (self.clock(), value.span()) {
                    (Some((clock, long)), Some((like, ns))) if clock == like => {
                        timed(clock, ns, long)?
                    }
                    (Some((Clock::Span, _)), None)
                        if matches!(value, Value::Int(_) | Value::Real(_)) =>
                    {
                        Value::LTime(value.as_i64().unwrap_or(0))
                    }
                    _ => return Err(mismatch(&value)),
                }
            }
            Type::Str(text) => match value {
                Value::Str(s) => Value::Str(text.cut(s)),
                other => return Err(mismatch(&other)),
            },
            Type::Char(_) => match value {
                Value::Str(s) if s.chars().count() == 1 => Value::Str(s),
                Value::Str(s) => return Err(format!("'{s}' is not one character")),
                other => return Err(mismatch(&other)),
            },
            Type::Ref(_) | Type::Alias(_) | Type::Interface(_) | Type::Open { .. } => match value {
                Value::Ref(_) => value,
                other => return Err(mismatch(&other)),
            },
            Type::Array { len, elem, .. } => match value {
                Value::Array(items) if items.len() == *len => Value::Array(
                    items
                        .into_iter()
                        .map(|item| elem.coerce(item))
                        .collect::<Result<_, _>>()?,
                ),
                other => return Err(mismatch(&other)),
            },
            Type::Struct(_) | Type::Fb(_) | Type::StdFb(_) => match value {
                Value::Record(_) => value,
                other => return Err(mismatch(&other)),
            },
        })
    }
}
