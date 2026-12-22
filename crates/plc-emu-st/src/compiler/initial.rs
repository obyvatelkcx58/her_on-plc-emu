use crate::{
    Error, Pos,
    ast::{ArrayInit, Expr, Init},
    code::Ir,
    compiler::{Compiler, fold},
    value::{self, Type, Value},
    visitor::Visitor,
};

/// A value of type `ty` made of `value`: so many of it in an array.
pub(super) fn filled(ty: &Type, value: Value) -> Value {
    match ty {
        Type::Array { len, elem, .. } => Value::Array(vec![filled(elem, value); *len]),
        _ => value,
    }
}

/// `value` with nothing but zeros in it: what a structure with `OVERLAP` starts from.
fn zeros(value: Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.into_iter().map(zeros).collect()),
        Value::Record(members) => Value::Record(members.into_iter().map(zeros).collect()),
        Value::Bool(_) => Value::Bool(false),
        Value::Int(_) | Value::Big(_) => Value::Int(0),
        Value::Real(_) => Value::Real(0.0),
        Value::Time(_) => Value::Time(0),
        Value::LTime(_) => Value::LTime(0),
        Value::Date(_) => Value::Date(0),
        Value::Tod(_) => Value::Tod(0),
        Value::LTod(_) => Value::LTod(0),
        Value::Dt(_) => Value::Dt(0),
        Value::LDt(_) => Value::LDt(0),
        Value::Str(_) => Value::Str("\0".into()),
        Value::Ref(_) => Value::Ref(None),
    }
}

impl<'u, 'r> Compiler<'u, 'r> {
    pub fn const_value(&mut self, expr: &Expr) -> Result<Value, Error> {
        let (ir, _) = self.visit_expr(expr)?;
        fold(&ir).ok_or_else(|| self.error(expr.pos(), "this must be a constant"))
    }

    /// `value` of the enumeration `name`, or of another type with names for its values.
    pub(super) fn enum_value(
        &mut self,
        name: &str,
        value: &str,
        pos: Pos,
    ) -> Result<(Ir, Option<Type>), Error> {
        self.unambiguous(name, pos)?;
        if self.find_naming(name).is_none() {
            // A type not looked into yet.
            let _ = self.named_type(name, pos);
        }
        let Some(index) = self.find_naming(name) else {
            return Err(self.error(pos, format!("{name} is not an enumeration")));
        };
        let naming = &self.namings[index];
        match naming.value(value) {
            Some(number) => Ok((Ir::Const(number.clone()), Some(naming.ty.clone()))),
            None => Err(self.error(pos, format!("{name} has no value {value}"))),
        }
    }

    pub fn const_int(&mut self, expr: &Expr) -> Result<i64, Error> {
        match self.const_value(expr)? {
            Value::Int(n) => Ok(n),
            Value::Big(n) => Err(self.error(expr.pos(), format!("{n} is too large here"))),
            other => Err(self.error(
                expr.pos(),
                format!("this must be an integer, not {}", other.kind()),
            )),
        }
    }

    /// An integer constant of any size, of type `ty`.
    pub(super) fn const_whole(&mut self, expr: &Expr, ty: &Type) -> Result<i128, Error> {
        let value = match self.value_named_by(ty, expr) {
            Some(value) => value,
            None => self.const_value(expr)?,
        };
        value::exact(&value).ok_or_else(|| {
            self.error(
                expr.pos(),
                format!("this must be an integer, not {}", value.kind()),
            )
        })
    }

    /// A label of a `CASE` that chooses by a value of type `ty`.
    pub(super) fn label(&mut self, expr: &Expr, ty: &Type) -> Result<Value, Error> {
        if matches!(ty, Type::Int { .. } | Type::Enum(_)) {
            return self.const_whole(expr, ty).map(value::whole);
        }
        let pos = expr.pos();
        let ir = self.value_for(ty, expr, pos)?;
        let value = fold(&ir).ok_or_else(|| self.error(pos, "this must be a constant"))?;
        ty.coerce(value).map_err(|message| self.error(pos, message))
    }

    /// The value a variable of this type has before anything is stored in it.
    pub fn default_value(&mut self, ty: &Type, pos: Pos) -> Result<Value, Error> {
        Ok(match ty {
            Type::Enum(index) => { self.namings[*index].values.first() }
                .map_or(Value::Int(0), |(_, value)| value.clone()),
            Type::Array { len, elem, .. } => {
                Value::Array(vec![self.default_value(elem, pos)?; *len])
            }
            Type::Struct(index) => {
                let found = &self.code.structs[*index];
                if self.building.contains(ty) {
                    return Err(self.error(pos, format!("{} contains itself", found.name)));
                }
                let (fields, overlap) = (found.fields.clone(), found.overlap);
                self.building.push(ty.clone());
                let mut members = Vec::with_capacity(fields.len());
                for field in &fields {
                    let value = match &field.init {
                        Some(value) => value.clone(),
                        None => self.default_value(&field.ty, pos)?,
                    };
                    members.push(if overlap { zeros(value) } else { value });
                }
                self.building.pop();
                Value::Record(members)
            }
            Type::Fb(index) => Value::Record(self.frame(*index, pos)?),
            Type::StdFb(kind) => {
                Value::Record(kind.fields().iter().map(|field| field.ty.zero()).collect())
            }
            elementary => elementary.zero(),
        })
    }

    /// The variables of a POU before its first call.
    pub fn frame(&mut self, index: usize, pos: Pos) -> Result<Vec<Value>, Error> {
        self.ensure_pou(index, pos)?;
        if self.building.contains(&Type::Fb(index)) {
            return Err(self.error(
                pos,
                format!("{} contains itself", self.code.pous[index].label),
            ));
        }
        self.building.push(Type::Fb(index));
        let vars = self.code.pous[index].vars.clone();
        let mut frame = Vec::with_capacity(vars.len());
        for var in &vars {
            frame.push(match &var.init {
                Some(value) => value.clone(),
                None => self.default_value(&var.ty, pos)?,
            });
        }
        self.building.pop();
        Ok(frame)
    }

    /// The member `name` of a structure or a function block: its place among the members, and
    /// its type.
    fn member_index(
        &mut self,
        ty: &Type,
        name: &str,
        pos: Pos,
    ) -> Result<Option<(usize, Type)>, Error> {
        Ok(match ty {
            Type::Struct(index) => {
                let fields = &self.code.structs[*index].fields;
                fields
                    .iter()
                    .position(|field| field.name == name)
                    .map(|at| (at, fields[at].ty.clone()))
            }
            Type::Fb(index) => {
                self.ensure_pou(*index, pos)?;
                let pou = &self.code.pous[*index];
                pou.slots
                    .get(name)
                    .map(|slot| (*slot as usize, pou.vars[*slot as usize].ty.clone()))
            }
            Type::StdFb(kind) => kind
                .field(name)
                .map(|at| (at, kind.fields()[at].ty.clone())),
            _ => None,
        })
    }

    pub(super) fn init_value(&mut self, ty: &Type, init: &Init, pos: Pos) -> Result<Value, Error> {
        match init {
            Init::Value(expr) => {
                let value = match self.value_named_by(ty, expr) {
                    Some(value) => value,
                    None => self.const_value(expr)?,
                };
                ty.coerce(value)
                    .map_err(|message| self.error(expr.pos(), message))
            }
            Init::Array(items) => {
                // The dimensions, outermost first, and what an element is.
                let mut dims = Vec::new();
                let mut elem = ty;
                while let Type::Array {
                    len, elem: inner, ..
                } = elem
                {
                    dims.push(*len);
                    elem = inner;
                }
                if dims.is_empty() {
                    return Err(self.error(
                        pos,
                        format!(
                            "[ ] is the initial value of an array, not of {}",
                            self.name_of(ty)
                        ),
                    ));
                }
                let mut flat = self.init_row(elem, items, &dims, pos)?;
                for len in dims[1..].iter().rev() {
                    flat = flat
                        .chunks(*len)
                        .map(|row| Value::Array(row.to_vec()))
                        .collect();
                }
                Ok(Value::Array(flat))
            }
            Init::Struct(_) if matches!(ty, Type::Struct(index) if self.code.structs[*index].overlap) => {
                Err(self.error(
                    pos,
                    "a structure with OVERLAP starts from zeros: it takes no initial value",
                ))
            }
            Init::Struct(fields) => {
                let Value::Record(mut members) = self.default_value(ty, pos)? else {
                    return Err(self.error(
                        pos,
                        format!(
                            "(name := value) is the initial value of a structure, not of {}",
                            self.name_of(ty)
                        ),
                    ));
                };
                for (name, init, at) in fields {
                    let Some((index, member)) = self.member_index(ty, name, *at)? else {
                        return Err(self.error(*at, format!("there is no {name} in it")));
                    };
                    members[index] = self.init_value(&member, init, *at)?;
                }
                Ok(Value::Record(members))
            }
        }
    }

    /// The elements of an array of these dimensions, one after another: too few values are filled
    /// up, and the last ones of too many are left out.
    fn init_row(
        &mut self,
        elem: &Type,
        items: &[ArrayInit],
        dims: &[usize],
        pos: Pos,
    ) -> Result<Vec<Value>, Error> {
        let mut flat = Vec::new();
        self.init_items(elem, items, &mut flat, dims, pos)?;
        let default = self.default_value(elem, pos)?;
        flat.resize(dims.iter().product(), default);
        Ok(flat)
    }

    fn init_items(
        &mut self,
        elem: &Type,
        items: &[ArrayInit],
        flat: &mut Vec<Value>,
        dims: &[usize],
        pos: Pos,
    ) -> Result<(), Error> {
        let room = dims.iter().product();
        for item in items {
            match item {
                // Rows of a table written as arrays in an array.
                ArrayInit::One(Init::Array(row)) if dims.len() > 1 => {
                    flat.extend(self.init_row(elem, row, &dims[1..], pos)?);
                }
                // N(7) with a constant N: 7, so many times over.
                ArrayInit::One(Init::Value(Expr::Call(count, group, at)))
                    if matches!(&**count, Expr::Name(name, at)
                        if self.lookup(name, *at).is_some_and(|found| found.value.is_some())) =>
                {
                    let count = self.const_int(count)?;
                    let mut once = Vec::new();
                    for arg in group {
                        match (&arg.name, &arg.value) {
                            (None, Some(value)) if !arg.output => once.push(self.init_value(
                                elem,
                                &Init::Value(value.clone()),
                                arg.pos,
                            )?),
                            _ => {
                                return Err(self.error(*at, "N(...) repeats values, so many times"));
                            }
                        }
                    }
                    Self::repeat(flat, &once, count, room);
                }
                ArrayInit::One(init) => flat.push(self.init_value(elem, init, pos)?),
                ArrayInit::Repeat(count, group) => {
                    let count = self.const_int(count)?;
                    let mut once = Vec::new();
                    if group.is_empty() {
                        once.push(self.default_value(elem, pos)?);
                    } else {
                        self.init_items(elem, group, &mut once, dims, pos)?;
                    }
                    Self::repeat(flat, &once, count, room);
                }
            }
        }
        Ok(())
    }

    /// `once` added to `flat` `count` times, or until it has more than `room`.
    fn repeat(flat: &mut Vec<Value>, once: &[Value], count: i64, room: usize) {
        for _ in 0..count.max(0) {
            flat.extend(once.iter().cloned());
            if flat.len() > room {
                break;
            }
        }
    }
}
