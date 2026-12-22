use crate::{
    Error, Pos,
    ast::{self, At, Expr, Init, PouKind, TypeKind, TypeRef, VarClass},
    builtins::StdFb,
    code::{Struct, Var},
    compiler::{Compiler, Naming, filled, is_newer},
    value::{self, Declared, Text, Type, Value},
};

/// The number of the type that gives the values of `ty` names, if one does.
pub(super) fn naming_of(ty: &Type) -> Option<usize> {
    match ty {
        Type::Enum(index) => Some(*index),
        Type::Int { declared, .. } => declared.names,
        _ => None,
    }
}

impl<'u, 'r> Compiler<'u, 'r> {
    pub fn declare_enum(
        &mut self,
        name: &str,
        values: &[(String, Option<Expr>)],
        base: Option<&TypeRef>,
        default: Option<&Expr>,
        pos: Pos,
    ) -> Result<(), Error> {
        let kept = match base {
            Some(base) => self.resolve_type(base)?,
            None => Type::INT,
        };
        if !matches!(kept, Type::Int { .. }) {
            return Err(self.error(
                pos,
                "the values of an enumeration are kept in an integer type",
            ));
        }
        let index = self.namings.len();
        self.namings.push(Naming {
            full: name.to_owned(),
            ty: Type::Enum(index),
            kept,
            values: Vec::new(),
        });
        self.types.insert(name.to_owned(), Type::Enum(index));
        let mut next = 0i64;
        for (value, number) in values {
            let at = number.as_ref().map_or(pos, Expr::pos);
            if let Some(number) = number {
                next = self.const_int(number)?;
            }
            self.name_value(index, value, Value::Int(next), at)?;
            next += 1;
        }
        if let Some(default) = default {
            let value = match self.value_named_by(&Type::Enum(index), default) {
                Some(value) => value,
                None => Value::Int(self.const_int(default)?),
            };
            self.type_defaults.insert(name.to_owned(), value);
        }
        Ok(())
    }

    /// Gives a value of a type with names one of them.
    fn name_value(
        &mut self,
        index: usize,
        name: &str,
        value: Value,
        pos: Pos,
    ) -> Result<(), Error> {
        let naming = &mut self.namings[index];
        let problem = if naming.value(name).is_some() {
            format!("{} has {name} twice", naming.full)
        } else if { naming.kept.limits().zip(value::exact(&value)) }
            .is_some_and(|((low, high), n)| !(low..=high).contains(&n))
        {
            format!("{name}: {} has no value {value}", naming.kept.name())
        } else {
            naming.values.push((name.to_owned(), value));
            self.named.entry(name.to_owned()).or_default().push(index);
            return Ok(());
        };
        Err(self.error(pos, problem))
    }

    fn declare_type(&mut self, decl: &'u ast::TypeDecl) -> Result<Type, Error> {
        match &decl.kind {
            TypeKind::Struct(fields) | TypeKind::Overlap(fields) => {
                let index = self.code.structs.len();
                let overlap = matches!(decl.kind, TypeKind::Overlap(_));
                let within = fields.iter().map(|field| match field.at {
                    Some(At::Within(bits)) => Some(bits),
                    _ => None,
                });
                self.code.structs.push(Struct {
                    name: decl.name.clone(),
                    file: self.file.clone(),
                    pos: decl.pos,
                    fields: Vec::new(),
                    size: 0,
                    within: within.collect(),
                    overlap,
                    leaves: Vec::new(),
                });
                self.types.insert(decl.name.clone(), Type::Struct(index));
                let mut vars: Vec<Var> = Vec::new();
                for field in fields {
                    if vars.iter().any(|var| var.name == field.name) {
                        return Err(
                            self.error(field.pos, format!("{} is declared twice", field.label))
                        );
                    }
                    if overlap && field.init.is_some() {
                        return Err(self.error(
                            field.pos,
                            "a structure with OVERLAP starts from zeros: its members take no \
                             initial values",
                        ));
                    }
                    if field.edge.is_some() {
                        return Err(self.error(
                            field.pos,
                            "R_EDGE and F_EDGE are for an input of a function block",
                        ));
                    }
                    let (var, link) = self.variable(field, VarClass::Local, false)?;
                    if link.is_some() {
                        return Err(self.error(
                            field.pos,
                            "a member of a structure takes no reference as its initial value: \
                             the variable of the structure may",
                        ));
                    }
                    vars.push(var);
                }
                self.code.structs[index].fields = vars;
                Ok(Type::Struct(index))
            }
            TypeKind::Alias(ty, init) => {
                let resolved = self.resolve_type(ty)?;
                self.types.insert(decl.name.clone(), resolved.clone());
                let default = match init {
                    Some(init) => Some(self.init_value(&resolved, init, decl.pos)?),
                    None => self.declared_default(ty)?,
                };
                if let Some(value) = default {
                    self.type_defaults.insert(decl.name.clone(), value);
                }
                Ok(resolved)
            }
            TypeKind::Named(ty, values, default) => {
                let kept = self.resolve_type(ty)?;
                let index = self.namings.len();
                let Type::Int {
                    bits,
                    signed,
                    declared,
                } = &kept
                else {
                    return Err(self.error(
                        decl.pos,
                        format!(
                            "names are given to the values of an integer type, not of {}",
                            self.name_of(&kept)
                        ),
                    ));
                };
                let ty = Type::Int {
                    bits: *bits,
                    signed: *signed,
                    declared: Declared {
                        names: Some(index),
                        ..declared.clone()
                    },
                };
                self.types.insert(decl.name.clone(), ty.clone());
                self.namings.push(Naming {
                    full: decl.name.clone(),
                    ty: ty.clone(),
                    kept,
                    values: Vec::new(),
                });
                for (value, expr) in values {
                    let number = value::whole(self.const_whole(expr, &ty)?);
                    self.name_value(index, value, number, expr.pos())?;
                }
                let default = match default {
                    Some(expr) => {
                        Some(self.init_value(&ty, &Init::Value(expr.clone()), expr.pos())?)
                    }
                    None => { self.namings[index].values.first() }.map(|(_, value)| value.clone()),
                };
                if let Some(value) = default {
                    self.type_defaults.insert(decl.name.clone(), value);
                }
                Ok(ty)
            }
            TypeKind::Enum { .. } => {
                Err(self.error(decl.pos, "this enumeration is already declared"))
            }
        }
    }

    /// The value a variable of a declared type starts with, where its type says one: `TYPE
    /// Level : INT := 5; END_TYPE`, and the elements of an array of it.
    pub(super) fn declared_default(&mut self, ty: &TypeRef) -> Result<Option<Value>, Error> {
        match ty {
            TypeRef::Named(name, pos) => {
                self.named_type(name, *pos)?;
                for full in self.full_names(name) {
                    if let Some(value) = self.type_defaults.get(&full) {
                        return Ok(Some(value.clone()));
                    }
                    if self.types.contains_key(&full) {
                        break;
                    }
                }
                Ok(None)
            }
            TypeRef::Array(_, elem) => match self.declared_default(elem)? {
                Some(value) => Ok(Some(filled(&self.resolve_type(ty)?, value))),
                None => Ok(None),
            },
            _ => Ok(None),
        }
    }

    pub fn named_type(&mut self, name: &str, pos: Pos) -> Result<Type, Error> {
        if !is_newer(name)
            && let Some(ty) = Type::elementary(name)
        {
            return Ok(ty);
        }
        self.unambiguous(name, pos)?;
        for full in self.full_names(name) {
            if let Some(ty) = self.types.get(&full) {
                return Ok(ty.clone());
            }
            if let Some((decl, file)) = self.pending.remove(&full) {
                // A type sees no program's variables, and its errors are its own file's.
                let file = std::mem::replace(&mut self.file, file.to_owned());
                let current = self.current.take();
                let within = self.within.take();
                let scope = std::mem::replace(&mut self.scope, decl.scope.clone());
                let result = self.declare_type(decl);
                self.file = file;
                self.current = current;
                self.within = within;
                self.scope = scope;
                return result;
            }
            if let Some(&index) = self.pou_index.get(&full) {
                return match self.code.pous[index].kind {
                    PouKind::FunctionBlock | PouKind::Class => Ok(Type::Fb(index)),
                    PouKind::Interface => Ok(Type::Interface(index)),
                    _ => Err(self.error(
                        pos,
                        format!(
                            "{name} is not a type: only a function block or a class makes a \
                             variable"
                        ),
                    )),
                };
            }
        }
        if let Some(ty) = Type::elementary(name) {
            return Ok(ty);
        }
        if let Some(kind) = StdFb::lookup(name) {
            return Ok(Type::StdFb(kind));
        }
        Err(self.error(pos, format!("{name} is not a type")))
    }

    pub fn resolve_type(&mut self, ty: &TypeRef) -> Result<Type, Error> {
        match ty {
            TypeRef::Named(name, pos) => self.named_type(name, *pos),
            TypeRef::Sized(name, length, pos) => match self.named_type(name, *pos)? {
                Type::Str(text) => {
                    let room = self.const_int(length)?;
                    let limit = i64::from(value::STRING_LIMIT);
                    if !(1..=limit).contains(&room) {
                        return Err(self.error(
                            length.pos(),
                            format!("a string holds 1 to {limit} characters, not {room}"),
                        ));
                    }
                    Ok(Type::Str(Text {
                        max: Some(room as u32),
                        ..text
                    }))
                }
                other => Err(self.error(
                    *pos,
                    format!("{} has no length: a string has", self.name_of(&other)),
                )),
            },
            TypeRef::Subrange(name, low, high, pos) => {
                let base = self.named_type(name, *pos)?;
                let (
                    Some((least, most)),
                    Type::Int {
                        bits,
                        signed,
                        declared,
                    },
                ) = (base.limits(), &base)
                else {
                    return Err(self.error(
                        *pos,
                        format!(
                            "a subrange is of an integer type, not of {}",
                            self.name_of(&base)
                        ),
                    ));
                };
                let (first, last) = (
                    self.const_whole(low, &base)?,
                    self.const_whole(high, &base)?,
                );
                if last < first || first < least || last > most {
                    return Err(self.error(
                        low.pos(),
                        format!("{} has no subrange {first}..{last}", self.name_of(&base)),
                    ));
                }
                Ok(Type::Int {
                    bits: *bits,
                    signed: *signed,
                    declared: Declared {
                        range: Some(Box::new((first, last))),
                        ..declared.clone()
                    },
                })
            }
            TypeRef::Array(dims, elem) => {
                let mut ty = self.resolve_type(elem)?;
                for (low, high) in dims.iter().rev() {
                    let (first, last) = (self.const_int(low)?, self.const_int(high)?);
                    if last < first || last - first >= 1_000_000 {
                        return Err(self.error(
                            low.pos(),
                            format!("an array cannot run from {first} to {last}"),
                        ));
                    }
                    ty = Type::Array {
                        low: first,
                        len: (last - first + 1) as usize,
                        elem: Box::new(ty),
                    };
                }
                Ok(ty)
            }
            TypeRef::Open(dims, elem) => Ok(Type::Open {
                dims: *dims,
                elem: Box::new(self.resolve_type(elem)?),
            }),
            TypeRef::Ref(to) => Ok(Type::Ref(Box::new(self.resolve_type(to)?))),
            TypeRef::Alias(to) => Ok(Type::Alias(Box::new(self.resolve_type(to)?))),
        }
    }

    /// The function block or class that cannot be made a variable of, inside `ty`.
    pub(super) fn abstract_in(&self, ty: &Type) -> Option<usize> {
        match ty {
            Type::Fb(index) if self.code.pous[*index].is_abstract => Some(*index),
            Type::Array { elem, .. } => self.abstract_in(elem),
            _ => None,
        }
    }

    /// Whether a value of type `ty` is, or has in it, a function block.
    pub(super) fn holds_blocks(&self, ty: &Type) -> bool {
        self.holds(ty, &|ty, _| matches!(ty, Type::Fb(_) | Type::StdFb(_)))
    }

    /// Whether a value of type `ty` has a variable `AT %I*` in it: what is at its address is not
    /// in the value.
    pub(super) fn holds_open(&self, ty: &Type) -> bool {
        self.holds(ty, &|_, vars| vars.iter().any(|var| var.open.is_some()))
    }

    /// Whether `wanted` says yes to a composite type and its variables, or to one inside it. The
    /// types may stand in a circle still: that is told where they get their values.
    fn holds(&self, ty: &Type, wanted: &dyn Fn(&Type, &[Var]) -> bool) -> bool {
        let mut types: Vec<&Type> = vec![ty];
        let mut at = 0;
        while let Some(&ty) = types.get(at) {
            let mut inner: Vec<&Type> = Vec::new();
            let vars = match ty {
                Type::Struct(index) => &self.code.structs[*index].fields[..],
                Type::Fb(index) => &self.code.pous[*index].vars[..],
                Type::Array { elem, .. } => {
                    inner.push(elem);
                    &[]
                }
                _ => &[],
            };
            if wanted(ty, vars) {
                return true;
            }
            inner.extend(vars.iter().map(|var| &var.ty));
            for ty in inner {
                if !ty.is_elementary() && !types.contains(&ty) {
                    types.push(ty);
                }
            }
            at += 1;
        }
        false
    }

    pub(super) fn is_null(&mut self, expr: &Expr) -> bool {
        matches!(expr, Expr::Name(name, _) if name == "NULL" && self.lookup("NULL", expr.pos()).is_none())
    }
}
