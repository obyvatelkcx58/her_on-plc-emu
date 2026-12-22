use crate::{
    Error, Pos,
    ast::{Arg, BinOp, Expr},
    builtins::{self, Builtin},
    code::{Base, BuiltinCall, Ir, Place, Precision, Step},
    compiler::{Compiler, binary_type, fold, int_width, is_literal, real_type, rounded, sample},
    value::{self, Coding, Text, Type, Value},
    visitor::Visitor,
};

/// The bits and the sign `TO_BIG_ENDIAN` swaps the bytes of, in a value of this type.
fn byte_width(ty: &Type) -> Option<(u8, bool)> {
    match ty {
        Type::Int { bits, signed, .. } => Some((*bits, *signed)),
        Type::Real => Some((32, true)),
        Type::LReal => Some((64, true)),
        Type::Array { elem, .. } => byte_width(elem),
        _ => None,
    }
}

impl<'u, 'r> Compiler<'u, 'r> {
    /// `operand`, of type `from` where that is known, converted to `to`.
    pub(super) fn converted(operand: Ir, from: Option<&Type>, to: &Type, pos: Pos) -> Ir {
        let operand = Box::new(operand);
        match (from, to) {
            (Some(from), to) if value::copies_bits(from, to) => {
                Ir::Transfer(Box::new((from.clone(), to.clone())), operand, pos)
            }
            (Some(Type::Real), Type::Str(_)) => {
                let decimal = Ir::Real(Precision::Decimal, operand);
                Ir::Convert(to.clone(), Box::new(decimal), pos)
            }
            // The lowest bit of a bit string; a number is true when it is not 0.
            (Some(Type::Int { declared, .. }), Type::Bool) if declared.is_word => {
                let one = Box::new(Ir::Const(Value::Int(1)));
                let lowest = Ir::Binary(BinOp::And, operand, one, pos);
                Ir::Convert(Type::Bool, Box::new(lowest), pos)
            }
            (Some(Type::Real | Type::LReal), Type::Bool) => {
                let zero = Box::new(Ir::Const(Value::Int(0)));
                Ir::Binary(BinOp::Ne, operand, zero, pos)
            }
            // A character as a number is its code.
            (Some(Type::Char(_)), to) if !matches!(to, Type::Str(_) | Type::Char(_)) => {
                let code =
                    Ir::Builtin(Box::new(BuiltinCall::new(Builtin::CharCode, *operand, pos)));
                Ir::Convert(to.clone(), Box::new(code), pos)
            }
            _ => Ir::Convert(to.clone(), operand, pos),
        }
    }

    /// `TRUNC_INT(x)` and `REAL_TRUNC_INT(x)`: `x` without its fraction, as an `INT`.
    pub(super) fn truncation(
        &mut self,
        name: &str,
        args: &[Arg],
        pos: Pos,
    ) -> Result<Option<(Ir, Option<Type>)>, Error> {
        let Some((from, to)) = name.split_once("TRUNC_") else {
            return Ok(None);
        };
        let from = match from.strip_suffix('_').map(Type::elementary) {
            None if from.is_empty() => None,
            Some(Some(ty @ (Type::Real | Type::LReal))) => Some(ty),
            _ => return Ok(None),
        };
        let Some(to @ Type::Int { .. }) = Type::elementary(to) else {
            return Ok(None);
        };
        let value = match args {
            [arg] if !arg.output && arg.name.as_deref().is_none_or(|name| name == "IN") => {
                arg.value.as_ref()
            }
            _ => None,
        };
        let Some(value) = value else {
            return Err(self.error(pos, format!("{name} takes one argument")));
        };
        let operand = match &from {
            Some(ty) => self.value_for(ty, value, value.pos())?,
            None => self.visit_expr(value)?.0,
        };
        let truncated = Ir::Builtin(Box::new(BuiltinCall::new(Builtin::Trunc, operand, pos)));
        let ir = Ir::Convert(to.clone(), Box::new(truncated), pos);
        Ok(Some((fold(&ir).map_or(ir, Ir::Const), Some(to))))
    }

    /// `REF`, `ADR`, `SIZEOF`, `LOWER_BOUND`, `UPPER_BOUND`, `__ISVALIDREF`, `LEN_MAX`: what
    /// takes a variable rather than its value.
    pub(super) fn of_variables(
        &mut self,
        name: &str,
        args: &[Arg],
        pos: Pos,
    ) -> Result<Option<(Ir, Option<Type>)>, Error> {
        let takes = match name {
            "REF" | "ADR" | "SIZEOF" | "__ISVALIDREF" | "LEN_MAX" => 1,
            "LOWER_BOUND" | "UPPER_BOUND" => 2,
            _ => return Ok(None),
        };
        let values: Vec<&Expr> = args
            .iter()
            .filter(|arg| !arg.output)
            .filter_map(|arg| arg.value.as_ref())
            .collect();
        if values.len() != takes || args.len() != takes {
            return Err(self.error(pos, format!("{name} takes {takes} arguments")));
        }
        let of = values[0];
        Ok(Some(match name {
            "REF" | "ADR" => {
                if let Some(class) = self.this_class(of) {
                    let place = Place::new(Base::Object, Type::Fb(class), pos);
                    let ty = Type::Ref(Box::new(place.ty.clone()));
                    return Ok(Some((Ir::Refer(Box::new(place)), Some(ty))));
                }
                let (place, constant) = self.place(of)?;
                if constant {
                    return Err(self.error(of.pos(), "a constant has no reference"));
                }
                if place.part.is_some() {
                    return Err(self.error(of.pos(), "a part of a value has no reference"));
                }
                if matches!(place.ty, Type::Open { .. }) {
                    return Err(self.error(
                        of.pos(),
                        "an ARRAY[*] is the caller's array: refer to an element of it",
                    ));
                }
                let ty = Type::Ref(Box::new(place.ty.clone()));
                (Ir::Refer(Box::new(place)), Some(ty))
            }
            "SIZEOF" => {
                let ty = match of {
                    Expr::Name(name, at) if self.lookup(name, *at).is_none() => {
                        self.named_type(name, *at)?
                    }
                    _ => {
                        let (place, _) = self.place(of)?;
                        place.value_type()
                    }
                };
                let (size, _) = self.bytes(&ty, of.pos())?;
                (Ir::Const(Value::Int(size as i64)), Some(Type::UDINT))
            }
            "LEN_MAX" => {
                let named = matches!(
                    of,
                    Expr::Name(..) | Expr::Member(..) | Expr::Index(..) | Expr::Deref(..)
                );
                let ty = if named {
                    self.place(of)?.0.value_type()
                } else {
                    self.visit_expr(of)?.1.unwrap_or(Type::STRING)
                };
                let Type::Str(text) = ty else {
                    return Err(self.error(
                        of.pos(),
                        format!("LEN_MAX takes a string, not {}", self.name_of(&ty)),
                    ));
                };
                let room = text.max.unwrap_or(value::STRING_LIMIT);
                (Ir::Const(Value::Int(i64::from(room))), Some(Type::INT))
            }
            "__ISVALIDREF" => {
                let (mut place, _) = self.place(of)?;
                if matches!(place.steps.last(), Some(Step::Through)) {
                    place.steps.pop();
                    place.ty = Type::Alias(Box::new(place.ty));
                }
                if !place.ty.is_reference() {
                    return Err(self.error(
                        of.pos(),
                        format!("{} is not a reference", self.name_of(&place.ty)),
                    ));
                }
                (
                    Ir::Valid(Box::new(Ir::Load(Box::new(place)))),
                    Some(Type::Bool),
                )
            }
            _ => {
                let (place, _) = self.place(of)?;
                let dimension = self.const_int(values[1])?;
                let last = name == "UPPER_BOUND";
                let bad = |c: &Self| {
                    c.error(
                        values[1].pos(),
                        format!("the array has no dimension {dimension}"),
                    )
                };
                if let Type::Open { dims, .. } = &place.ty {
                    if dimension < 1 || dimension as usize > *dims {
                        return Err(bad(self));
                    }
                    let ir = Ir::Bound {
                        of: Box::new(place),
                        dimension: dimension as usize - 1,
                        last,
                    };
                    (ir, Some(Type::DINT))
                } else {
                    let mut ty = &place.ty;
                    for _ in 1..dimension.max(1) {
                        match ty {
                            Type::Array { elem, .. } => ty = elem,
                            _ => return Err(bad(self)),
                        }
                    }
                    let Type::Array { low, len, .. } = ty else {
                        return Err(if dimension < 1 {
                            bad(self)
                        } else {
                            self.error(
                                of.pos(),
                                format!("{} is not an array", self.name_of(&place.ty)),
                            )
                        });
                    };
                    let bound = if last { low + *len as i64 - 1 } else { *low };
                    if dimension < 1 {
                        return Err(bad(self));
                    }
                    (Ir::Const(Value::Int(bound)), Some(Type::DINT))
                }
            }
        }))
    }

    /// A call of a standard function; `typed` is the type that a name such as `ADD_INT` gives
    /// its arguments and its result.
    pub(super) fn builtin_call(
        &mut self,
        function: Builtin,
        name: &str,
        args: &[Arg],
        typed: Option<Type>,
        pos: Pos,
    ) -> Result<(Ir, Option<Type>), Error> {
        self.given_once(args, name)?;
        // Arguments by name fall into the order the positional ones have.
        let mut ordered: Vec<(u32, &Expr)> = Vec::new();
        let (mut en, mut eno) = (None, None);
        let mut outs = Vec::new();
        for (at, arg) in args.iter().enumerate() {
            let part = arg
                .name
                .as_ref()
                .filter(|_| arg.output)
                .and_then(|name| function.outputs().iter().position(|output| output == name));
            match (&arg.name, &arg.value) {
                (_, value) if part.is_some() => {
                    if let (Some(part), Some(value)) = (part, value) {
                        outs.push((part, self.target(value)?));
                    }
                }
                (None, Some(value)) => ordered.push((at as u32, value)),
                (Some(parameter), Some(value)) if parameter == "EN" && !arg.output => {
                    en = Some(self.condition(value)?);
                }
                (Some(parameter), value) if parameter == "ENO" && arg.output => {
                    eno = match value {
                        Some(value) => Some(self.target(value)?),
                        None => None,
                    };
                }
                (Some(parameter), Some(value)) if !arg.output => match Builtin::rank(parameter) {
                    Some(rank) => ordered.push((rank, value)),
                    None => {
                        return Err(
                            self.error(arg.pos, format!("{name} has no parameter {parameter}"))
                        );
                    }
                },
                (parameter, _) => {
                    let parameter = parameter.as_deref().unwrap_or("it");
                    return Err(self.error(arg.pos, format!("{name} has no output {parameter}")));
                }
            }
        }
        let left_out = self.left_out(function, name, args, pos)?;
        ordered.extend(left_out.iter().map(|(rank, value)| (*rank, value)));
        ordered.sort_by_key(|(rank, _)| *rank);
        let (fewest, most) = function.arity();
        if ordered.len() < fewest || ordered.len() > most {
            let takes = match (fewest, most) {
                (fewest, most) if fewest == most => format!("{fewest}"),
                (fewest, usize::MAX) => format!("at least {fewest}"),
                (fewest, most) => format!("{fewest} to {most}"),
            };
            return Err(self.error(
                pos,
                format!("{name} takes {takes} arguments, not {}", ordered.len()),
            ));
        }
        let literals: Vec<bool> = ordered.iter().map(|(_, value)| is_literal(value)).collect();
        let mut irs = Vec::with_capacity(ordered.len());
        let mut types = Vec::with_capacity(ordered.len());
        for (at, (_, value)) in ordered.into_iter().enumerate() {
            match &typed {
                Some(ty) if function.is_of_type(at) => {
                    irs.push(self.value_for(ty, value, value.pos())?);
                    types.push(Some(ty.clone()));
                }
                _ => {
                    let (ir, ty) = self.visit_expr(value)?;
                    irs.push(ir);
                    types.push(ty);
                }
            }
        }
        let has = |ty: Type| {
            { types.iter().zip(&literals) }
                .any(|(of, is_literal)| !is_literal && *of == Some(ty.clone()))
        };
        if has(Type::Real) && !has(Type::LReal) {
            for at in 0..irs.len() {
                if literals[at] && types[at] == Some(Type::LReal) {
                    Self::beside_a_real(&mut irs[at], &mut types[at]);
                }
            }
        }
        use Builtin::*;
        let first = types.first().cloned().flatten();
        let coding = match &first {
            Some(Type::Str(text) | Type::Char(text)) => text.coding,
            _ => Coding::Byte,
        };
        let function = match function {
            LenCodeUnit(_) => LenCodeUnit(coding),
            other => other,
        };
        // BIG_ENDIAN_TO_INT, WORD_BCD_TO_UINT: the type after _TO_.
        let after_to = || {
            name.rsplit_once("_TO_")
                .and_then(|(_, to)| Type::elementary(to))
        };
        let width = match function {
            Swap => match first.as_ref().and_then(byte_width) {
                Some(width) => Some(width),
                None => {
                    return Err(self.error(
                        pos,
                        format!(
                            "{name} turns the bytes of a value of a known type round: a \
                             variable, or a literal such as INT#16#1234"
                        ),
                    ));
                }
            },
            _ => int_width(first.as_ref()),
        };
        self.tried(function, name, &irs, &types, width, pos)?;
        let ty = match function {
            Gt | Ge | Eq | Le | Lt | Ne | EmuLog | IsValid | IsValidBcd => Some(Type::Bool),
            Len | Find => Some(Type::INT),
            LenCodeUnit(_) => Some(Type::DINT),
            Concat | Left | Right | Mid | Insert | Delete | Replace => {
                Some(Type::Str(Text { max: None, coding }))
            }
            FromBytes(coding) => Some(Type::Str(Text { max: None, coding })),
            ToBytes(_) => None,
            ConcatDate => Some(Type::Date),
            ConcatTod => Some(Type::Tod),
            ConcatLtod => Some(Type::LTod),
            ConcatDateTod | ConcatDt => Some(Type::Dt),
            ConcatDateLtod | ConcatLdt => Some(Type::LDt),
            DayOfWeek => Some(Type::INT),
            CharCode => Some(Type::UDINT),
            SplitDate | SplitTod | SplitDt => None,
            FromBcd => after_to(),
            Swap => after_to().or_else(|| first.clone()),
            Move if name.contains("ENDIAN") => after_to().or_else(|| first.clone()),
            // INT_TO_BCD_WORD, TO_BCD_WORD; INT_TO_BCD, the bits of its argument's width.
            ToBcd => name
                .rsplit_once("TO_BCD_")
                .and_then(|(_, to)| Type::elementary(to))
                .or_else(|| match &first {
                    Some(Type::Int { bits, .. }) => Type::elementary(match bits {
                        8 => "BYTE",
                        16 => "WORD",
                        32 => "DWORD",
                        _ => "LWORD",
                    }),
                    _ => None,
                }),
            Sqrt | Ln | Log | Exp | Sin | Cos | Tan | Asin | Acos | Atan | Expt => {
                Some(real_type(first.as_ref()))
            }
            Atan2 => {
                let second = types.get(1).cloned().flatten();
                let both = binary_type(BinOp::Add, first.clone(), second);
                Some(real_type(both.as_ref()))
            }
            EmuDt | EmuRandom | EmuIdle => Some(Type::LReal),
            EmuTime => Some(Type::Time),
            Abs | Move | Not | Shl | Shr | Rol | Ror => first.clone(),
            Min | Max | Limit | Sel | Mux => {
                let given = types
                    .iter()
                    .skip(usize::from(matches!(function, Sel | Mux)));
                given.flatten().cloned().reduce(|a, b| self.common(a, b))
            }
            Add | Mul | Sub | Div | Mod | And | Or | Xor => {
                let op = match function {
                    And | Or | Xor => BinOp::And,
                    _ => BinOp::Add,
                };
                types
                    .iter()
                    .skip(1)
                    .fold(first.clone(), |all, ty| binary_type(op, all, ty.clone()))
            }
            Trunc | Round | Floor | Ceil | EmuUnix => None,
        };
        if function == EmuLog {
            for (ir, ty) in irs.iter_mut().zip(&types) {
                if *ty == Some(Type::Real) {
                    let value = std::mem::replace(ir, Ir::This);
                    *ir = Ir::Real(Precision::Decimal, Box::new(value));
                }
            }
        }
        let pure = en.is_none() && eno.is_none() && outs.is_empty();
        let otherwise = ty
            .as_ref()
            .map_or(Value::Int(0), |ty| ty.unlimited().zero());
        let ir = Ir::Builtin(Box::new(BuiltinCall {
            function,
            args: irs,
            width,
            en,
            eno,
            outs,
            otherwise,
            pos,
        }));
        // An integer among the real numbers that it chooses from is one too.
        let chooses = matches!(function, Min | Max | Limit | Sel | Mux);
        let ir = match &ty {
            Some(Type::LReal) if chooses => Ir::Real(Precision::Double, Box::new(ir)),
            ty => rounded(ir, ty.as_ref()),
        };
        let (ir, ty) = match typed {
            Some(of) if !function.is_comparison() => {
                (Ir::Convert(of.clone(), Box::new(ir), pos), Some(of))
            }
            _ => (ir, ty),
        };
        Ok((
            if pure {
                fold(&ir).map_or(ir, Ir::Const)
            } else {
                ir
            },
            ty,
        ))
    }

    /// Refuses the arguments of a standard function that its run would fail with, whatever their
    /// values.
    fn tried(
        &self,
        function: Builtin,
        name: &str,
        args: &[Ir],
        types: &[Option<Type>],
        width: Option<(u8, bool)>,
        pos: Pos,
    ) -> Result<(), Error> {
        use Builtin::*;
        // Those of which it compares two, or gives one.
        let alike = match function {
            Gt | Ge | Eq | Le | Lt | Ne | Min | Max | Limit => 0,
            Sel | Mux => 1,
            _ => args.len(),
        };
        for at in alike + 1..args.len() {
            let [a, b] = [at - 1, at].map(|at| (&args[at], types[at].as_ref()));
            if !self.alike(a, b) {
                let [a, b] = [a, b].map(|(ir, ty)| self.type_name(ir, ty));
                let problem = format!("{name} takes values of one type, not {a} and {b}");
                return Err(self.error(pos, problem));
            }
        }
        let samples: Option<Vec<Value>> = { args.iter().zip(types) }
            .map(|(ir, ty)| sample(ir, ty.as_ref()))
            .collect();
        let Some(mut samples) = samples.filter(|samples| {
            let has_reference = samples.iter().any(|value| matches!(value, Value::Ref(_)));
            !has_reference && (function.is_pure() || matches!(function, ToBytes(_)))
        }) else {
            return Ok(());
        };
        // The first input, and a year that the nanoseconds reach.
        if let Some(Value::Int(first)) = samples.first_mut() {
            match function {
                Mux => *first = 0,
                ConcatLdt => *first = 1970,
                _ => {}
            }
        }
        match builtins::pure(function, &samples, width) {
            Ok(_) => Ok(()),
            Err(message) => Err(self.error(pos, message)),
        }
    }
}
