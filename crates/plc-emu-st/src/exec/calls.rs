use crate::{
    builtins::{self, StdFb},
    code::{Bound, Call, Callee, Pass, Program},
    exec::{
        DEPTH_LIMIT, Exec, Fault, Frame, Here, Results, STD_FB_INSTRUCTIONS, Spot, at_cell,
        is_composite,
    },
    value::{Type, Value},
};

impl<'a> Exec<'a> {
    /// Counts what moving a value of this type so many times takes.
    fn moves(&mut self, ty: &Type, times: u64) {
        if *ty == Type::Bool {
            self.count.bit += times;
        } else {
            self.count.word += times;
        }
    }

    /// The result of a function or a method that `EN` kept from running: what it would begin
    /// with.
    pub(super) fn result_unset(&self, call: &Call) -> Value {
        let (Callee::Function(index) | Callee::Method(_, Bound::To(index) | Bound::Name(_, index))) =
            &call.callee
        else {
            return Value::default();
        };
        let pou = &self.code.pous[*index];
        pou.ret.map_or_else(Value::default, |slot| {
            let var = &pou.vars[slot as usize];
            self.code.gather(&var.ty, &pou.frame, var.offset)
        })
    }

    /// Calls a function, a method or a function block: arguments in, the body, outputs out.
    pub(super) fn call(&mut self, call: &Call) -> Result<Option<Value>, Fault> {
        if !self.enabled(&call.en, &call.eno, call.pos)? {
            return Ok(None);
        }
        let mut inputs = Vec::with_capacity(call.inputs.len());
        for (slot, ir) in &call.inputs {
            inputs.push((*slot, self.eval(ir)?));
        }
        let mut in_outs = Vec::with_capacity(call.in_outs.len());
        for (slot, place, pass) in &call.in_outs {
            let value = match pass {
                Pass::Copy => self.load(place)?,
                Pass::Link => {
                    // Loaded and stored in the callee, as a copy would be.
                    self.moves(&place.ty, 1);
                    let at = self.locate(place)?;
                    self.reference(at, &place.ty)
                }
                Pass::Open(bounds) => {
                    self.moves(&place.ty, 1);
                    let at = self.locate(place)?;
                    match bounds {
                        Some(bounds) => {
                            let mut value = self.reference(at, &place.ty);
                            if let Value::Ref(Some(reference)) = &mut value {
                                reference.bounds = bounds.clone();
                            }
                            value
                        }
                        None => self.read_cell(&at, place.pos)?,
                    }
                }
            };
            in_outs.push((*slot, value));
        }
        // The call, and each argument stored in the callee.
        self.count.word += 1;
        for (_, value) in &inputs {
            self.count.moved(value);
        }
        for ((_, place, _), (_, value)) in call.in_outs.iter().zip(&in_outs) {
            match value {
                Value::Ref(_) => self.moves(&place.ty, 1),
                value => self.count.moved(value),
            }
        }
        let code = self.code;
        let results = match &call.callee {
            Callee::Function(index) => {
                let object = (self.here.this, self.here.class);
                self.call_frame(*index, object, call, inputs, in_outs, false)?
            }
            Callee::Method(object, bound) => {
                let (this, class) = match object {
                    Some(place) => {
                        let at = self.locate(place)?;
                        let Spot::Cell(cell) = at.spot else {
                            return Err(Fault::new(call.pos, "the host's value has no methods"));
                        };
                        let class = at.class.or(match place.ty {
                            Type::Fb(class) => Some(class),
                            _ => None,
                        });
                        (cell, class)
                    }
                    None => (self.here.this, self.here.class),
                };
                let method = match bound {
                    Bound::To(method) => *method,
                    Bound::Name(name, known) => class
                        .and_then(|class| code.pous[class].methods.get(name).copied())
                        .unwrap_or(*known),
                };
                let pou = &code.pous[method];
                if pou.is_abstract {
                    return Err(Fault::new(
                        call.pos,
                        format!(
                            "{} is ABSTRACT: the object has no statements for it",
                            pou.label
                        ),
                    ));
                }
                self.call_frame(method, (this, class), call, inputs, in_outs, true)?
            }
            Callee::Block(place) => {
                let at = self.locate(place)?;
                let Spot::Cell(cell) = at.spot else {
                    return Err(Fault::new(call.pos, "the host's value cannot be called"));
                };
                let declared = match place.ty {
                    Type::Fb(index) => index,
                    _ => return Err(Fault::new(call.pos, "this cannot be called")),
                };
                let class = at.class.unwrap_or(declared);
                self.call_block(declared, class, cell, call, inputs, in_outs)?
            }
            Callee::Super(base) => {
                let (this, class) = (self.here.this, self.here.class.unwrap_or(*base));
                self.call_block(*base, class, this, call, inputs, in_outs)?
            }
            Callee::Std(kind, place) => {
                let at = self.locate(place)?;
                let Spot::Cell(cell) = at.spot else {
                    return Err(Fault::new(call.pos, "the host's value cannot be called"));
                };
                let fields = kind.fields();
                if cell + fields.len() > self.cells.len() {
                    return Err(Fault::new(call.pos, "this variable is not there"));
                }
                for (slot, value) in inputs {
                    let field = &fields[slot as usize];
                    self.cells[cell + slot as usize] =
                        field.ty.coerce(value).map_err(|message| {
                            Fault::new(call.pos, format!("{}: {message}", field.name))
                        })?;
                }
                builtins::step(
                    *kind,
                    &mut self.cells[cell..cell + fields.len()],
                    self.now_ms,
                );
                // The body of a timer, a counter, an edge or a flip-flop: a few instructions.
                self.count.word += STD_FB_INSTRUCTIONS;
                let outputs = call
                    .outputs
                    .iter()
                    .map(|(slot, ..)| self.cells[cell + *slot as usize].clone())
                    .collect();
                Results {
                    outputs,
                    copies: Vec::new(),
                    returned: None,
                }
            }
            Callee::StdMethod(kind, op, place) => {
                let at = self.locate(place)?;
                let Spot::Cell(cell) = at.spot else {
                    return Err(Fault::new(call.pos, "the host's value has no methods"));
                };
                let size = kind.fields().len();
                if cell + size > self.cells.len() {
                    return Err(Fault::new(call.pos, "this variable is not there"));
                }
                let me = self.program.map_or(1, |program| program as i64 + 1);
                self.count.word += STD_FB_INSTRUCTIONS;
                let vars = &mut self.cells[cell..cell + size];
                let (done, change) = builtins::operate(*op, vars, me)
                    .map_err(|holder| Fault::new(call.pos, self.waits(*kind, holder)))?;
                if let Some(program) = self.program {
                    let state = &mut self.states[program];
                    let held = match kind {
                        StdFb::Mutex => &mut state.locks,
                        _ => &mut state.acquired,
                    };
                    *held = held.saturating_add_signed(change);
                }
                Results {
                    outputs: Vec::new(),
                    copies: Vec::new(),
                    returned: Some(Value::Bool(done)),
                }
            }
        };
        for ((_, place, negated), value) in call.outputs.iter().zip(results.outputs) {
            // Loaded from the callee, then stored where the caller wants it.
            self.count.moved(&value);
            let value = match (negated, value) {
                (true, Value::Bool(on)) => Value::Bool(!on),
                (_, value) => value,
            };
            self.store(place, value)?;
        }
        self.copy_back(call, results.copies)?;
        Ok(results.returned)
    }

    /// Why a method of a `MUTEX` or a `SEMA` stops the program: it would have to wait, which a
    /// program here cannot.
    fn waits(&self, kind: StdFb, holder: i64) -> String {
        if kind != StdFb::Mutex {
            return "ACQUIRE: the semaphore has nothing left, and a program cannot wait here: \
                    TRY_ACQUIRE tries without waiting"
                .into();
        }
        let holder = usize::try_from(holder - 1)
            .ok()
            .and_then(|at| self.code.programs.get(at))
            .map_or("another program", |program| program.info.name.as_str());
        format!(
            "LOCK: {holder} holds the mutex, and a program cannot wait here: TRYLOCK tries \
             without waiting"
        )
    }

    /// Puts the arguments of a call into the variables of a POU, from `base` on.
    fn arguments(
        &mut self,
        pou: usize,
        base: usize,
        call: &Call,
        inputs: Vec<(u32, Value)>,
        in_outs: Vec<(u32, Value)>,
        by_position: bool,
    ) -> Result<(), Fault> {
        let code = self.code;
        let params = &code.pous[pou].params;
        let slot = |number: u32| {
            if by_position {
                params.get(number as usize).copied().unwrap_or(number)
            } else {
                number
            }
        };
        for (number, value) in inputs {
            let var = &code.pous[pou].vars[slot(number) as usize];
            let value = var
                .ty
                .coerce(value)
                .map_err(|message| Fault::new(call.pos, format!("{}: {message}", var.label)))?;
            self.write(&at_cell(base + var.offset), &var.ty, value, call.pos)?;
        }
        for ((number, value), (_, _, pass)) in in_outs.into_iter().zip(&call.in_outs) {
            let var = &code.pous[pou].vars[slot(number) as usize];
            let cell = base + var.offset;
            match pass {
                Pass::Link => self.cells[cell - 1] = value,
                Pass::Open(_) => self.cells[cell] = value,
                Pass::Copy => {
                    let value = var.ty.coerce(value).map_err(|message| {
                        Fault::new(call.pos, format!("{}: {message}", var.label))
                    })?;
                    self.cells[cell - 1] = Value::Ref(None);
                    self.write(&at_cell(cell), &var.ty, value, call.pos)?;
                }
            }
        }
        Ok(())
    }

    /// The value of variable `slot` of a POU whose variables begin at `base`.
    fn var_value(&self, pou: usize, slot: u32, base: usize) -> Value {
        let var = &self.code.pous[pou].vars[slot as usize];
        let cell = base + var.offset;
        if is_composite(&var.ty) && cell + self.code.size(&var.ty) <= self.cells.len() {
            self.code.gather(&var.ty, self.cells, cell)
        } else {
            self.cells.get(cell).cloned().unwrap_or_default()
        }
    }

    /// What a call gives back: its outputs, and the in-outs it took copies of.
    fn results(&self, pou: usize, base: usize, call: &Call, by_position: bool) -> Results {
        let params = &self.code.pous[pou].params;
        let slot = |number: u32| {
            if by_position {
                params.get(number as usize).copied().unwrap_or(number)
            } else {
                number
            }
        };
        let outputs = { call.outputs.iter() }
            .map(|(number, ..)| self.var_value(pou, slot(*number), base))
            .collect();
        let copies = { call.in_outs.iter() }
            .map(|(number, _, pass)| {
                matches!(pass, Pass::Copy).then(|| self.var_value(pou, slot(*number), base))
            })
            .collect();
        Results {
            outputs,
            copies,
            returned: None,
        }
    }

    /// The in-outs a call took copies of, back where they came from.
    fn copy_back(&mut self, call: &Call, copies: Vec<Option<Value>>) -> Result<(), Fault> {
        for ((_, place, _), copy) in call.in_outs.iter().zip(copies) {
            match copy {
                Some(value) => {
                    self.count.moved(&value);
                    self.store(place, value)?;
                }
                // Loaded from the callee and stored back, as a copy would be.
                None => self.moves(&place.ty, 2),
            }
        }
        Ok(())
    }

    /// Calls a function or a method: its variables on the stack while it runs.
    fn call_frame(
        &mut self,
        index: usize,
        (this, class): (usize, Option<usize>),
        call: &Call,
        inputs: Vec<(u32, Value)>,
        in_outs: Vec<(u32, Value)>,
        by_position: bool,
    ) -> Result<Results, Fault> {
        let code = self.code;
        let pou = &code.pous[index];
        let base = self.cells.len();
        self.cells.extend_from_slice(&pou.frame);
        *self.calls += 1;
        self.frames.push(Frame {
            at: base,
            number: *self.calls,
            pou: index,
        });
        let saved = self.here;
        self.here = Here {
            this,
            class,
            frame: base,
        };
        let result = self.in_frame(index, base, this, call, inputs, in_outs, by_position);
        self.here = saved;
        self.frames.pop();
        self.cells.truncate(base);
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn in_frame(
        &mut self,
        index: usize,
        base: usize,
        this: usize,
        call: &Call,
        inputs: Vec<(u32, Value)>,
        in_outs: Vec<(u32, Value)>,
        by_position: bool,
    ) -> Result<Results, Fault> {
        let pou = &self.code.pous[index];
        for link in &pou.links {
            self.link(link, base, this)?;
        }
        self.arguments(index, base, call, inputs, in_outs, by_position)?;
        self.run_body(index)?;
        let mut results = self.results(index, base, call, by_position);
        results.returned = pou.ret.map(|slot| self.var_value(index, slot, base));
        Ok(results)
    }

    /// Calls the statements of a function block, or of a program, whose variables begin at
    /// `this`: those of `class`, which extends `declared` or is it.
    fn call_block(
        &mut self,
        declared: usize,
        class: usize,
        this: usize,
        call: &Call,
        inputs: Vec<(u32, Value)>,
        in_outs: Vec<(u32, Value)>,
    ) -> Result<Results, Fault> {
        let code = self.code;
        self.arguments(declared, this, call, inputs, in_outs, false)?;
        // Where a task of its own runs a block, a program that calls it passes its values, and
        // the task runs its statements.
        let runs_it =
            |program: &Program| program.is_block && (program.at, program.pou) == (this, class);
        if code.programs.iter().any(runs_it)
            && !self
                .program
                .is_some_and(|program| runs_it(&code.programs[program]))
        {
            return Ok(self.results(declared, this, call, false));
        }
        // The edges its inputs of R_EDGE and F_EDGE see, once a call.
        if !matches!(call.callee, Callee::Super(_)) {
            for &(input, seen, kind) in &code.pous[class].edges {
                let (input, seen, size) = (this + input, this + seen, kind.fields().len());
                if seen + size <= self.cells.len() && input < self.cells.len() {
                    self.cells[seen] = self.cells[input].clone();
                    builtins::step(kind, &mut self.cells[seen..seen + size], self.now_ms);
                }
            }
        }
        let saved = self.here;
        self.here = Here {
            this,
            class: Some(class),
            frame: saved.frame,
        };
        let body = if matches!(call.callee, Callee::Super(_)) {
            declared
        } else {
            class
        };
        let pou = &code.pous[body];
        for &slot in &pou.temps {
            let var = &pou.vars[slot as usize];
            let size = code.size(&var.ty);
            let from = var.offset;
            if this + from + size <= self.cells.len() && from + size <= pou.frame.len() {
                self.cells[this + from..this + from + size]
                    .clone_from_slice(&pou.frame[from..from + size]);
            }
        }
        let mut result = Ok(());
        for link in &pou.temp_links {
            if result.is_ok() {
                result = self.link(link, this, this);
            }
        }
        let result = result.and_then(|()| self.run_body(body));
        self.here = saved;
        result?;
        Ok(self.results(declared, this, call, false))
    }

    fn run_body(&mut self, index: usize) -> Result<(), Fault> {
        let code = self.code;
        let pou = &code.pous[index];
        if self.depth >= DEPTH_LIMIT {
            return Err(Fault::new(
                pou.pos,
                "calls nest too deep: does a function call itself?",
            ));
        }
        self.tick(pou.pos)?;
        self.depth += 1;
        let result = self.block(&pou.body);
        self.depth -= 1;
        match result {
            Ok(_) => Ok(()),
            Err(mut fault) => {
                fault.file.get_or_insert_with(|| pou.file.clone());
                Err(fault)
            }
        }
    }
}
