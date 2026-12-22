use crate::{
    Pos,
    ast::BinOp,
    builtins::{self, Builtin},
    code::{BuiltinCall, Ir, Move, Place},
    exec::{Exec, Fault, Located, Spot},
    machine::Trigger,
    value::{self, Address, Type, Value},
};

/// A number from 0 up to 1, and the generator's next state.
fn random(state: &mut u64) -> f64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
}

/// The trigger a `SINGLE` variable makes, from what it was and what it is.
pub(crate) fn edge(was_on: bool, on: bool) -> Trigger {
    match (was_on, on) {
        (_, false) => Trigger::Off,
        (false, true) => Trigger::Rose,
        (true, true) => Trigger::On,
    }
}

impl<'a> Exec<'a> {
    pub(super) fn truth(&mut self, ir: &Ir, pos: Pos) -> Result<bool, Fault> {
        let value = self.eval(ir)?;
        value
            .as_bool()
            .ok_or_else(|| Fault::new(pos, format!("a condition is a BOOL, not {}", value.kind())))
    }

    pub(super) fn eval(&mut self, ir: &Ir) -> Result<Value, Fault> {
        match ir {
            Ir::Const(value) => Ok(value.clone()),
            Ir::Load(place) => self.load(place),
            Ir::Unary(op, operand, width, pos) => {
                let operand = self.eval(operand)?;
                self.count.worked(&operand);
                value::unary(*op, operand, *width).map_err(|message| Fault::new(*pos, message))
            }
            Ir::Binary(op, left, right, pos) => {
                let left = self.eval(left)?;
                self.count.worked(&left);
                // What the left side settles, the right side is not asked.
                match (op, &left) {
                    (BinOp::And, Value::Bool(false)) => return Ok(Value::Bool(false)),
                    (BinOp::Or, Value::Bool(true)) => return Ok(Value::Bool(true)),
                    _ => {}
                }
                let right = self.eval(right)?;
                if matches!(right, Value::Real(_))
                    && !matches!(left, Value::Real(_) | Value::Bool(_))
                {
                    // Integer and floating point meet in floating point.
                    self.count.word = self.count.word.saturating_sub(1);
                    self.count.float += 1;
                }
                value::binary(*op, left, right).map_err(|message| Fault::new(*pos, message))
            }
            Ir::Real(precision, operand) => Ok(value::real(*precision, self.eval(operand)?)),
            Ir::Convert(to, operand, pos) => {
                let operand = self.eval(operand)?;
                match (to, &operand) {
                    (Type::Real | Type::LReal, _) | (_, Value::Real(_)) => self.count.float += 1,
                    _ => self.count.word += 1,
                }
                value::convert(to, operand).map_err(|message| Fault::new(*pos, message))
            }
            Ir::Transfer(types, operand, pos) => {
                let operand = self.eval(operand)?;
                self.count.word += 1;
                value::transfer(&types.0, &types.1, operand)
                    .map_err(|message| Fault::new(*pos, message))
            }
            Ir::Builtin(call) => self.builtin(call),
            Ir::Call(call) => Ok(match self.call(call)? {
                Some(value) => value,
                None => self.result_unset(call),
            }),
            Ir::Refer(place) => {
                self.count.word += 1;
                self.refer(place)
            }
            Ir::This => {
                let this = self.here.this;
                let at = Located {
                    spot: Spot::Cell(this),
                    class: self.here.class,
                    range: None,
                };
                let ty = self.here.class.map_or(Type::Bool, Type::Fb);
                Ok(self.reference(at, &ty))
            }
            Ir::Move(step) => self.move_pointer(step),
            Ir::Attempt(operand, into) => {
                let value = self.eval(operand)?;
                self.count.word += 1;
                let fits = matches!(&value, Value::Ref(Some(reference))
                    if reference.class.is_some_and(|class| self.code.is_a(class, *into))
                        && self.is_alive(reference));
                Ok(if fits { value } else { Value::Ref(None) })
            }
            Ir::Valid(operand) => {
                let value = self.eval(operand)?;
                Ok(Value::Bool(matches!(&value, Value::Ref(Some(reference))
                    if self.is_alive(reference))))
            }
            Ir::First(operand, dims) => match self.eval(operand)? {
                Value::Ref(Some(mut reference)) => {
                    if let Address::Host(_, path) = &mut reference.to {
                        path.extend(std::iter::repeat_n(0, *dims));
                    }
                    Ok(Value::Ref(Some(reference)))
                }
                other => Ok(other),
            },
            Ir::Bound {
                of,
                dimension,
                last,
            } => {
                let at = self.locate(of)?;
                let value = self.read_cell(&at, of.pos)?;
                let bound = match &value {
                    Value::Ref(Some(reference)) => reference.bounds.get(*dimension).copied(),
                    _ => None,
                };
                let Some((low, len)) = bound else {
                    return Err(Fault::new(of.pos, "the ARRAY[*] is connected to nothing"));
                };
                Ok(Value::Int(if *last { low + len as i64 - 1 } else { low }))
            }
        }
    }

    fn move_pointer(&mut self, step: &Move) -> Result<Value, Fault> {
        let pointer = self.eval(&step.pointer)?;
        let Some(bytes) = self.eval(&step.bytes)?.as_i64() else {
            return Err(Fault::new(step.pos, "a pointer moves by an integer"));
        };
        self.count.word += 1;
        let Value::Ref(Some(mut reference)) = pointer else {
            return Err(Fault::new(step.pos, "NULL does not move"));
        };
        let (size, cells) = step.stride;
        if size == 0 || bytes % size as i64 != 0 {
            return Err(Fault::new(
                step.pos,
                format!("a pointer moves by whole elements of {size} bytes, not by {bytes}"),
            ));
        }
        let elements = bytes / size as i64 * if step.back { -1 } else { 1 };
        let (from, to) = reference.range;
        let out = || Fault::new(step.pos, "the pointer leaves the array it points into");
        // A pointer may stop right after the last element, and be compared there.
        match &mut reference.to {
            Address::Cell(cell) => {
                let moved = (*cell as i64).wrapping_add(elements.wrapping_mul(cells as i64));
                if moved < from as i64 || moved > to as i64 {
                    return Err(out());
                }
                *cell = moved as usize;
            }
            Address::Host(_, path) => {
                let Some(last) = path.last_mut() else {
                    return Err(out());
                };
                let moved = (*last as i64).wrapping_add(elements);
                if moved < from as i64 || moved > to as i64 {
                    return Err(out());
                }
                *last = moved as usize;
            }
        }
        Ok(Value::Ref(Some(reference)))
    }

    /// `EN` and `ENO` of a call: whether the call is to run.
    pub(super) fn enabled(
        &mut self,
        en: &Option<Ir>,
        eno: &Option<Place>,
        pos: Pos,
    ) -> Result<bool, Fault> {
        let enabled = match en {
            Some(en) => self.truth(en, pos)?,
            None => true,
        };
        if let Some(eno) = eno {
            self.store(eno, Value::Bool(enabled))?;
        }
        Ok(enabled)
    }

    fn builtin(&mut self, call: &BuiltinCall) -> Result<Value, Fault> {
        if !self.enabled(&call.en, &call.eno, call.pos)? {
            return Ok(call.otherwise.clone());
        }
        let mut args = Vec::with_capacity(call.args.len());
        for arg in &call.args {
            args.push(self.eval(arg)?);
        }
        let result = self.builtin_value(call, &args)?;
        self.count.worked(&result);
        if let Value::Array(parts) = &result {
            for (part, place) in &call.outs {
                self.store(place, parts[*part].clone())?;
            }
        }
        Ok(result)
    }

    fn builtin_value(&mut self, call: &BuiltinCall, args: &[Value]) -> Result<Value, Fault> {
        Ok(match call.function {
            Builtin::EmuDt => Value::Real(self.dt),
            Builtin::EmuTime => Value::Time(self.now_ms),
            Builtin::EmuUnix => Value::Int(self.host.unix_ms().div_euclid(1000)),
            Builtin::EmuRandom => Value::Real(random(self.rng)),
            Builtin::EmuIdle => Value::Real(self.host.idle()),
            Builtin::EmuLog => {
                let text: Vec<String> = args.iter().map(Value::to_string).collect();
                self.host.log(&text.join(" "));
                Value::Bool(true)
            }
            function => builtins::pure(function, args, call.width)
                .map_err(|message| Fault::new(call.pos, message))?,
        })
    }
}
