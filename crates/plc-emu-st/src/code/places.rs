use crate::{
    Pos,
    code::Ir,
    value::{self, Type, Value},
};

/// What a cell's number counts from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Root {
    /// The start of the memory.
    Global,
    /// The program or the function block whose statements run, its methods' among them.
    This,
    /// The variables of the function or the method that runs.
    Frame,
}

#[derive(Debug, Clone)]
pub(crate) enum Base {
    Cell(Root, usize),
    /// The object whose statements run: `THIS^`.
    Object,
    Ext(u32),
    /// Of the global variables whose names several resources have, the one of this number of the
    /// resource that the program runs in: each resource has cells that refer to its own.
    Own(usize),
    /// What the reference that an expression gives refers to.
    Deref(Box<Ir>),
}

#[derive(Debug, Clone)]
pub(crate) enum Step {
    /// So many cells on.
    Field(usize),
    /// An element of an array, each of `size` cells.
    Index {
        low: i64,
        len: usize,
        size: usize,
        index: Ir,
    },
    /// What the reference in the cell refers to.
    Follow,
    /// What a `VAR_IN_OUT` is linked to, or its own cells, which come next.
    Home,
    /// What a `REFERENCE TO`, or a variable `AT %I*`, refers to.
    Through,
    /// `p[i]`: of the array a pointer points into, the element so many after that one.
    Nth { size: usize, index: Ir },
    /// An element of what an `ARRAY[*]` is connected to.
    Open { size: usize, indices: Vec<Ir> },
}

/// A part of the value at a place.
#[derive(Debug, Clone)]
pub(crate) enum Part {
    /// So many bits of an integer, from this one on.
    Bits { from: u8, width: u8 },
    /// A character of a string, the first one being 1.
    Char(Box<Ir>),
}

/// Where a character of a text begins, the first one being 1, and what it is.
fn character(text: &str, number: i64) -> Result<(usize, char), String> {
    let before = number.checked_sub(1).and_then(|n| usize::try_from(n).ok());
    { before.and_then(|before| text.char_indices().nth(before)) }.ok_or_else(|| {
        let length = text.chars().count();
        format!("there is no character {number} in a string of {length}")
    })
}

impl Part {
    /// The number of the character it is, where that is a constant.
    pub fn number(&self) -> i64 {
        match self {
            Part::Char(number) => match &**number {
                Ir::Const(number) => number.as_i64().unwrap_or(0),
                _ => 0,
            },
            Part::Bits { .. } => 0,
        }
    }

    /// This part of a value; of a string, its character of this number.
    pub fn of(&self, value: &Value, number: i64) -> Result<Value, String> {
        match (self, value) {
            (Part::Bits { from, width }, _) => {
                let word = value.bits();
                let word = word.ok_or_else(|| format!("{} has no bits", value.kind()))?;
                let bits = (word >> from) & value::low_bits((*width).into());
                Ok(match width {
                    1 => Value::Bool(bits == 1),
                    _ => Value::Int(bits as i64),
                })
            }
            (Part::Char(_), Value::Str(text)) => {
                character(text, number).map(|(_, c)| Value::Str(c.into()))
            }
            _ => Err(format!("{} has no characters", value.kind())),
        }
    }

    /// `value`, of type `ty`, with `part` as this part of it. A character right after the last
    /// one makes the string longer, if it has room for it.
    pub fn put(&self, ty: &Type, value: Value, number: i64, part: Value) -> Result<Value, String> {
        match (self, value, part) {
            (Part::Bits { from, width }, value, part) => {
                let bits = part.bits().unwrap_or(u64::from(part == Value::Bool(true)));
                let place = value::low_bits((*width).into()) << from;
                let kept = value.bits().unwrap_or(0) & !place;
                Ok(value::unsigned(kept | (bits << from) & place))
            }
            (Part::Char(_), Value::Str(mut text), Value::Str(c)) => {
                let length = text.chars().count() as i64;
                let room = match ty {
                    Type::Str(text) => text.max.map_or(i64::MAX, i64::from),
                    _ => length,
                };
                if number == length + 1 && number <= room {
                    text.push_str(&c);
                    return Ok(Value::Str(text));
                }
                let (at, old) = character(&text, number)?;
                text.replace_range(at..at + old.len_utf8(), &c);
                Ok(Value::Str(text))
            }
            (_, value, _) => Err(format!("{} has no characters", value.kind())),
        }
    }
}

/// Where a value lives: a variable, then the way into it.
#[derive(Debug, Clone)]
pub(crate) struct Place {
    pub base: Base,
    pub steps: Vec<Step>,
    pub part: Option<Part>,
    /// The type of what is there, the whole value's when `part` picks a part of it.
    pub ty: Type,
    pub pos: Pos,
}

impl Place {
    pub fn new(base: Base, ty: Type, pos: Pos) -> Place {
        Place {
            base,
            steps: Vec::new(),
            part: None,
            ty,
            pos,
        }
    }

    pub fn value_type(&self) -> Type {
        match (&self.part, &self.ty) {
            (None, ty) => ty.clone(),
            (Some(Part::Bits { width: 1, .. }), _) => Type::Bool,
            (Some(Part::Bits { width, .. }), _) => Type::word(*width),
            (Some(Part::Char(_)), Type::Str(text)) => Type::Char(*text),
            (Some(Part::Char(_)), _) => Type::CHAR,
        }
    }

    /// Whether it is the same variable whenever it is asked for.
    pub fn is_fixed(&self) -> bool {
        self.part.is_none() && self.is_steady()
    }

    /// Whether it is the same variable, or the same part of it, whenever it is asked for.
    pub fn is_steady(&self) -> bool {
        !matches!(self.base, Base::Deref(_))
            && !matches!(&self.part, Some(Part::Char(at)) if !matches!(**at, Ir::Const(_)))
            && self.steps.iter().all(|step| match step {
                Step::Field(_) => true,
                Step::Index { index, .. } => matches!(index, Ir::Const(_)),
                _ => false,
            })
    }
}
