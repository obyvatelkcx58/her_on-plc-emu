use crate::{
    Error, Pos,
    ast::{Expr, VarClass},
    builtins::Builtin,
    code::{Base, Ir, Part, Place, Step},
    compiler::{Compiler, Object},
    parser::dotted,
    value::{Type, Value},
    visitor::Visitor,
};

/// Whether a place reaches its variable through a reference: what is there may be of a block
/// that extends the one it is declared with.
pub(super) fn is_indirect(place: &Place) -> bool {
    matches!(place.base, Base::Deref(_))
        || place
            .steps
            .iter()
            .any(|step| !matches!(step, Step::Field(_) | Step::Index { .. }))
}

/// What a message calls a part of an integer.
fn part_name(width: u8) -> &'static str {
    match width {
        1 => "bit",
        8 => "byte",
        16 => "word",
        _ => "double word",
    }
}

pub(super) fn of_this(expr: &Expr, word: &str) -> bool {
    match expr {
        Expr::Name(name, _) => name == word,
        Expr::Deref(inner, _) => matches!(&**inner, Expr::Name(name, _) if name == word),
        _ => false,
    }
}

impl<'u, 'r> Compiler<'u, 'r> {
    /// Where an expression that names a variable lives, and whether it is a constant.
    pub fn place(&mut self, expr: &Expr) -> Result<(Place, bool), Error> {
        match expr {
            Expr::Name(name, pos) => match self.lookup(name, *pos) {
                Some(found) => {
                    self.hidden(name, *pos)?;
                    Ok((found.place, found.constant))
                }
                None => Err(self.unknown(name, *pos)),
            },
            Expr::Direct(direct, pos) => {
                // VAR AT %MW6 : INT; END_VAR: the address is the variable's name.
                if let Some(found) = self.lookup(&direct.to_string(), *pos) {
                    return Ok((found.place, found.constant));
                }
                let (id, ty) = self
                    .resolver
                    .direct(direct, None)
                    .map_err(|message| self.error(*pos, format!("{direct}: {message}")))?;
                self.code
                    .names
                    .entry(id)
                    .or_insert_with(|| direct.to_string());
                Ok((Place::new(Base::Ext(id), ty, *pos), false))
            }
            Expr::Member(base, field, pos) => {
                // A name of the host's with dots in it, such as MOTOR.SPEED or TANK.PUMP.Q.
                if let Some(name) = dotted(expr)
                    && let Some((first, _)) = name.split_once('.')
                    && self.lookup(first, *pos).is_none()
                    && let Some(found) = self.lookup(&name, *pos)
                {
                    return Ok((found.place, false));
                }
                let (mut place, constant) = match self.object(base)? {
                    Object::This(class) | Object::Super(class) => {
                        let place = Place::new(Base::Object, Type::Fb(class), *pos);
                        (place, false)
                    }
                    Object::Place(place, constant) => (place, constant),
                    Object::None => {
                        let name = dotted(base).unwrap_or_default();
                        return Err(self.unknown(&name, base.pos()));
                    }
                };
                let itself = self.member(&mut place, field, *pos)?;
                // What a member refers to is not of what it is a member of.
                let elsewhere = matches!(place.steps.last(), Some(Step::Through));
                Ok((place, itself || (constant && !elsewhere)))
            }
            Expr::Part(base, width, index, pos) => {
                let (mut place, constant) = self.place(base)?;
                let (from, room) = match (&place.part, &place.ty) {
                    (Some(Part::Bits { from, width }), _) => (*from, *width),
                    (None, Type::Int { bits, .. }) => (0, *bits),
                    _ => (0, 0),
                };
                let fits = u16::from(*index + 1) * u16::from(*width) <= u16::from(room);
                if !fits {
                    return Err(self.error(
                        *pos,
                        format!(
                            "{} has no {} {index}",
                            self.name_of(&place.value_type()),
                            part_name(*width)
                        ),
                    ));
                }
                place.part = Some(Part::Bits {
                    from: from + index * width,
                    width: *width,
                });
                place.pos = *pos;
                Ok((place, constant))
            }
            Expr::Index(base, indices, pos) => {
                let (mut place, constant) = self.place(base)?;
                if let Type::Open { dims, elem } = place.ty.clone() {
                    if indices.len() != dims {
                        return Err(self.error(
                            *pos,
                            format!("this ARRAY[*] takes {dims} indices, not {}", indices.len()),
                        ));
                    }
                    let mut irs = Vec::with_capacity(dims);
                    for index in indices {
                        irs.push(self.subscript(index, i64::MIN, i64::MAX)?);
                    }
                    let size = self.code.size(&elem);
                    place.steps.push(Step::Open { size, indices: irs });
                    place.ty = *elem;
                    place.pos = *pos;
                    return Ok((place, constant));
                }
                for index in indices {
                    match place.value_type() {
                        Type::Str(text) => {
                            let room = text.max.map_or(i64::MAX, i64::from);
                            let index = self.subscript(index, 1, room)?;
                            place.part = Some(Part::Char(Box::new(index)));
                        }
                        Type::Array { low, len, elem } => {
                            let index = self.subscript(index, low, low + len as i64 - 1)?;
                            let size = self.code.size(&elem);
                            place.steps.push(Step::Index {
                                low,
                                len,
                                size,
                                index,
                            });
                            place.ty = *elem;
                        }
                        Type::Ref(to) => {
                            let index = self.subscript(index, i64::MIN, i64::MAX)?;
                            let size = self.code.size(&to);
                            place.steps.push(Step::Nth { size, index });
                            place.ty = *to;
                        }
                        _ => {
                            return Err(self.error(
                                *pos,
                                format!("{} has no elements", self.name_of(&place.value_type())),
                            ));
                        }
                    }
                }
                place.pos = *pos;
                Ok((place, constant))
            }
            Expr::Deref(base, pos) => {
                if let Some(class) = self.this_class(base) {
                    return Ok((Place::new(Base::Object, Type::Fb(class), *pos), false));
                }
                let follows = matches!(
                    &**base,
                    Expr::Name(..) | Expr::Member(..) | Expr::Index(..) | Expr::Deref(..)
                );
                let mut place = if follows {
                    let (mut place, _) = self.place(base)?;
                    place.steps.push(Step::Follow);
                    place
                } else {
                    let (ir, ty) = self.visit_expr(base)?;
                    let mut place = Place::new(Base::Deref(Box::new(ir)), Type::Bool, *pos);
                    place.ty = ty.unwrap_or(Type::Bool);
                    place
                };
                place.ty = match &place.ty {
                    Type::Ref(to) => (**to).clone(),
                    Type::Interface(_) => {
                        return Err(self.error(
                            *pos,
                            "an interface is used through its methods, not followed with ^",
                        ));
                    }
                    other => {
                        return Err(self.error(
                            *pos,
                            format!("{} is not a reference: ^ follows one", self.name_of(other)),
                        ));
                    }
                };
                place.pos = *pos;
                Ok((place, false))
            }
            other => Err(self.error(other.pos(), "this is not a variable")),
        }
    }

    /// The class of the object whose code runs, if `expr` is `THIS` and names no variable.
    pub(super) fn this_class(&mut self, expr: &Expr) -> Option<usize> {
        let Expr::Name(name, pos) = expr else {
            return None;
        };
        if name != "THIS" || self.lookup(name, *pos).is_some() {
            return None;
        }
        self.context_class()
    }

    /// What `base` is, before a dot.
    pub(super) fn object(&mut self, base: &Expr) -> Result<Object, Error> {
        for (word, is_super) in [("THIS", false), ("SUPER", true)] {
            if !of_this(base, word) {
                continue;
            }
            if self.lookup(word, base.pos()).is_some() {
                break;
            }
            let Some(class) = self.context_class() else {
                return Err(self.error(
                    base.pos(),
                    format!("{word} is for the code of a function block or a class"),
                ));
            };
            if !is_super {
                return Ok(Object::This(class));
            }
            return match self.code.pous[class].base {
                Some(parent) => Ok(Object::Super(parent)),
                None => Err(self.error(
                    base.pos(),
                    format!("SUPER: {} extends nothing", self.code.pous[class].label),
                )),
            };
        }
        if let Some(name) = dotted(base) {
            let first = name.split('.').next().unwrap_or_default();
            if self.lookup(first, base.pos()).is_none() && self.lookup(&name, base.pos()).is_none()
            {
                return Ok(Object::None);
            }
        }
        let (place, constant) = self.place(base)?;
        Ok(Object::Place(place, constant))
    }

    /// Moves a place to its member `name`: whether that one is declared a constant.
    fn member(&mut self, place: &mut Place, field: &str, pos: Pos) -> Result<bool, Error> {
        let missing = || format!("there is no {field} in it");
        if place.part.is_some() {
            return Err(self.error(pos, missing()));
        }
        match place.ty.clone() {
            Type::Struct(index) => {
                let fields = &self.code.structs[index].fields;
                let Some(var) = fields.iter().find(|var| var.name == field) else {
                    return Err(self.error(pos, missing()));
                };
                place.steps.push(Step::Field(var.offset));
                if var.open.is_some() {
                    place.steps.push(Step::Through);
                }
                place.ty = var.ty.clone();
                if let Type::Alias(to) = &var.ty {
                    place.steps.push(Step::Through);
                    place.ty = (**to).clone();
                }
            }
            Type::Fb(index) => {
                let pou = &self.code.pous[index];
                let Some(&slot) = pou.slots.get(field) else {
                    return Err(self.error(pos, missing()));
                };
                let var = pou.vars[slot as usize].clone();
                self.reach(var.access, var.owner, &var.label, pos)?;
                if let Some(id) = var.ext {
                    // Every instance has it at the same address.
                    *place = Place::new(Base::Ext(id), var.ty, pos);
                    return Ok(var.constant);
                }
                if var.is_linked() {
                    place.steps.push(Step::Field(var.offset - 1));
                    place.steps.push(Step::Home);
                } else {
                    place.steps.push(Step::Field(var.offset));
                }
                if var.open.is_some() {
                    place.steps.push(Step::Through);
                }
                place.ty = var.ty.clone();
                if let Type::Alias(to) = &var.ty {
                    place.steps.push(Step::Through);
                    place.ty = (**to).clone();
                }
                place.pos = pos;
                return Ok(var.constant);
            }
            Type::StdFb(kind) => {
                let Some(at) = kind.field(field) else {
                    return Err(self.error(pos, missing()));
                };
                place.steps.push(Step::Field(at));
                place.ty = kind.fields()[at].ty.clone();
            }
            _ => return Err(self.error(pos, missing())),
        }
        place.pos = pos;
        Ok(false)
    }

    /// Whether what is at a place can be read as one value.
    pub(super) fn is_value(&self, ty: &Type, pos: Pos) -> Result<(), Error> {
        if matches!(ty, Type::Open { .. }) {
            return Err(self.error(
                pos,
                "an ARRAY[*] is used element by element: it is the caller's array",
            ));
        }
        if self.holds_open(ty) {
            return Err(self.error(
                pos,
                "what has a variable AT %I* in it is used member by member: each is at an \
                 address of its own",
            ));
        }
        Ok(())
    }

    /// A place that may be assigned.
    pub fn target(&mut self, expr: &Expr) -> Result<Place, Error> {
        let (place, constant) = self.place(expr)?;
        if constant {
            return Err(self.error(expr.pos(), "a constant cannot be changed"));
        }
        if matches!(place.ty, Type::Open { .. }) {
            return Err(self.error(
                expr.pos(),
                "an ARRAY[*] is used element by element: it is the caller's array",
            ));
        }
        if place
            .steps
            .iter()
            .any(|step| matches!(step, Step::Open { .. }))
            && self.is_open_input(expr)
        {
            return Err(self.error(
                expr.pos(),
                "an ARRAY[*] input is read, not written: VAR_IN_OUT is for one that is",
            ));
        }
        Ok(place)
    }

    /// Whether `expr` is an element of an `ARRAY[*]` that is an input.
    fn is_open_input(&mut self, expr: &Expr) -> bool {
        let mut at = expr;
        while let Expr::Index(base, _, _) | Expr::Member(base, _, _) = at {
            at = base;
        }
        let Expr::Name(name, _) = at else {
            return false;
        };
        let Some(current) = self.current else {
            return false;
        };
        let pou = &self.code.pous[current];
        pou.slots.get(name).is_some_and(|slot| {
            let var = &pou.vars[*slot as usize];
            var.class == VarClass::Input && matches!(var.ty, Type::Open { .. })
        })
    }

    /// Whether a value of type `from` may be stored in a variable of type `to`. Numbers,
    /// conditions and durations convert; the rest must match. A reference to a block goes into
    /// one to a block it extends, and into an interface it implements.
    pub fn assignable(&self, to: &Type, from: &Type) -> bool {
        let number = |ty: &Type| {
            matches!(
                ty,
                Type::Int { .. } | Type::Real | Type::LReal | Type::Enum(_)
            )
        };
        let time = |ty: &Type| matches!(ty, Type::Time | Type::LTime);
        match (to, from) {
            (Type::Bool, Type::Bool | Type::Int { .. } | Type::Enum(_)) => true,
            (to, Type::Bool) if number(to) => true,
            (to, from) if time(to) && time(from) => true,
            (Type::Date, Type::Date)
            | (Type::Tod | Type::LTod, Type::Tod | Type::LTod)
            | (Type::Dt | Type::LDt, Type::Dt | Type::LDt) => true,
            (to, from) if (time(to) && number(from)) || (number(to) && time(from)) => true,
            (Type::Enum(to), Type::Enum(from)) => to == from,
            (to, from) if number(to) && number(from) => true,
            (Type::Str(_), Type::Str(_) | Type::Char(_)) | (Type::Char(_), Type::Char(_)) => true,
            (
                Type::Array {
                    len: a, elem: to, ..
                },
                Type::Array {
                    len: b, elem: from, ..
                },
            ) => a == b && self.assignable(to, from),
            (Type::Struct(a), Type::Struct(b)) | (Type::Fb(a), Type::Fb(b)) => a == b,
            (Type::StdFb(a), Type::StdFb(b)) => a == b,
            (Type::Ref(to), Type::Ref(from)) => self.refers_alike(to, from),
            (Type::Alias(to), Type::Ref(from)) => self.refers_alike(to, from),
            (Type::Interface(i), Type::Interface(j)) => self.code.is_a(*j, *i),
            (Type::Interface(i), Type::Ref(from)) => {
                matches!(**from, Type::Fb(class) if self.code.is_a(class, *i))
            }
            _ => false,
        }
    }

    /// Whether a reference to `from` may stand for one to `to`.
    pub(super) fn refers_alike(&self, to: &Type, from: &Type) -> bool {
        match (to, from) {
            (Type::Fb(a), Type::Fb(b)) => self.code.is_a(*b, *a),
            (to, Type::Array { elem, .. }) if !matches!(to, Type::Array { .. }) => {
                self.refers_alike(to, elem)
            }
            (to, from) => to == from,
        }
    }

    /// `value` compiled to go into a variable of type `to`, the error at `pos` if it does not:
    /// an instance into an interface, `NULL` and 0 into a reference.
    pub fn value_for(&mut self, to: &Type, value: &Expr, pos: Pos) -> Result<Ir, Error> {
        let null = self.is_null(value);
        if to.is_reference() && (null || matches!(value, Expr::Lit(Value::Int(0), _))) {
            return Ok(Ir::Const(Value::Ref(None)));
        }
        if null {
            return Err(self.error(
                pos,
                format!(
                    "NULL goes into a reference or an interface, not into {}",
                    self.name_of(to)
                ),
            ));
        }
        if let Type::Interface(interface) = to
            && let Some(place) = self.instance_of(value)?
        {
            let Type::Fb(class) = place.ty else {
                return Err(self.error(pos, "this is not an object"));
            };
            if !self.code.is_a(class, *interface) {
                return Err(self.error(
                    pos,
                    format!(
                        "{} does not implement {}",
                        self.code.pous[class].label, self.code.pous[*interface].label
                    ),
                ));
            }
            return Ok(Ir::Refer(Box::new(place)));
        }
        if let Some(value) = self.value_named_by(to, value) {
            return Ok(Ir::Const(value));
        }
        let (mut ir, ty) = self.visit_expr(value)?;
        if let Some(ty) = &ty
            && !self.assignable(to, ty)
        {
            return Err(self.error(pos, self.mismatch(ty, to)));
        }
        // What is outside of a subrange is told here where it is a constant, and so is a literal
        // of another kind.
        if (to.is_limited() || ty.is_none())
            && let Ir::Const(value) = &ir
        {
            { to.coerce(value.clone()) }.map_err(|message| self.error(pos, message))?;
        }
        // The bytes of a string, as many as the array they go into holds.
        if let (Type::Array { len, .. }, Ir::Builtin(call)) = (to, &mut ir)
            && matches!(call.function, Builtin::ToBytes(_))
            && call.args.len() == 1
        {
            call.args.push(Ir::Const(Value::Int(*len as i64)));
        }
        // A reference to an array, as a pointer to its first element.
        if let (Type::Ref(elem) | Type::Alias(elem), Some(Type::Ref(from))) = (to, &ty)
            && !matches!(**elem, Type::Array { .. })
        {
            let mut dims = 0;
            let mut at = &**from;
            while let Type::Array { elem, .. } = at {
                dims += 1;
                at = elem;
            }
            if dims > 0 {
                return Ok(Ir::First(Box::new(ir), dims));
            }
        }
        Ok(ir)
    }

    /// The place of the function block or class instance `expr` names, if it names one.
    pub(super) fn instance_of(&mut self, expr: &Expr) -> Result<Option<Place>, Error> {
        if let Some(class) = self.this_class(expr) {
            return Ok(Some(Place::new(Base::Object, Type::Fb(class), expr.pos())));
        }
        let named = matches!(
            expr,
            Expr::Name(..) | Expr::Member(..) | Expr::Index(..) | Expr::Deref(..)
        );
        if !named {
            return Ok(None);
        }
        if let Expr::Name(name, pos) = expr
            && self.lookup(name, *pos).is_none()
        {
            return Ok(None);
        }
        let (place, _) = self.place(expr)?;
        Ok(matches!(place.ty, Type::Fb(_)).then_some(place))
    }
}
