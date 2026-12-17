//! Programs run: the statements of the code, on the cells of the memory.

use crate::{
    Error, Pos,
    ast::BinOp,
    builtins::{self, Builtin, StdFb},
    code::{
        Assert, Base, Bound, BuiltinCall, Call, Callee, Check, Code, Ir, Link, Move, Part, Pass,
        Place, Program, Root, Step, Stmt,
    },
    machine::{Host, Instructions, Trigger},
    value::{self, Address, Reference, Type, Value},
};

/// How deep calls may nest.
const DEPTH_LIMIT: u32 = 64;
/// The instructions a standard function block's body counts for.
const STD_FB_INSTRUCTIONS: u64 = 4;

/// What stopped a program.
pub(crate) struct Fault {
    pub pos: Pos,
    pub message: String,
    pub file: Option<String>,
}

impl Fault {
    pub fn new(pos: Pos, message: impl Into<String>) -> Fault {
        Fault {
            pos,
            message: message.into(),
            file: None,
        }
    }

    pub fn into_error(self) -> Error {
        Error::new(self.file.as_deref().unwrap_or(""), self.pos, self.message)
    }
}

enum Flow {
    Next,
    Exit,
    Continue,
    Return,
}

/// Where a variable is.
#[derive(Debug, Clone)]
enum Spot {
    Cell(usize),
    /// The host's, by its number; the path leads to an element of an array.
    Host(u32, Vec<usize>),
}

#[derive(Debug, Clone)]
struct Located {
    spot: Spot,
    /// The class of the object there, as the reference it was reached by says.
    class: Option<usize>,
    /// The array it is an element of, where a pointer to it may move: its cells, or the
    /// indexes of the host's array.
    range: Option<(usize, usize)>,
}

/// What a program keeps from one run to the next.
#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    pub last_ms: Option<i64>,
    /// What the `SINGLE` variable of its task was when it was last looked at.
    pub was_on: bool,
    /// The mutexes it holds.
    pub locks: u32,
    /// What it acquired of semaphores in this run: a semaphore is nobody's once the run ends.
    pub acquired: u32,
}

/// What a call gives back.
struct Results {
    outputs: Vec<Value>,
    /// The in-outs passed by copy, in the order of the call's.
    copies: Vec<Option<Value>>,
    returned: Option<Value>,
}

/// The call of a function or a method that runs.
struct Frame {
    /// The first cell of its variables.
    at: usize,
    number: u64,
    pou: usize,
}

/// The code that runs: its object, and the variables of its call.
#[derive(Debug, Clone, Copy)]
struct Here {
    this: usize,
    class: Option<usize>,
    frame: usize,
}

/// A number from 0 up to 1, and the generator's next state.
fn random(state: &mut u64) -> f64 {
    let mut x = *state;
    x ^= x >> 12;
    x ^= x << 25;
    x ^= x >> 27;
    *state = x;
    (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
}

/// Whether a value of this type takes more than one cell, or a structure or block's.
fn is_composite(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Array { .. } | Type::Struct(_) | Type::Fb(_) | Type::StdFb(_)
    )
}

fn at_cell(cell: usize) -> Located {
    Located {
        spot: Spot::Cell(cell),
        class: None,
        range: None,
    }
}

/// The trigger a `SINGLE` variable makes, from what it was and what it is.
pub(crate) fn edge(was_on: bool, on: bool) -> Trigger {
    match (was_on, on) {
        (_, false) => Trigger::Off,
        (false, true) => Trigger::Rose,
        (true, true) => Trigger::On,
    }
}

pub(crate) struct Exec<'a> {
    pub code: &'a Code,
    pub cells: &'a mut Vec<Value>,
    pub host: &'a mut dyn Host,
    pub rng: &'a mut u64,
    pub count: &'a mut Instructions,
    pub states: &'a mut [State],
    /// The number of the last call of a function or a method.
    pub calls: &'a mut u64,
    /// The loop turns and calls a program may take in one run.
    pub limit: u64,
    /// The calls of functions and methods that run, the outermost first.
    frames: Vec<Frame>,
    /// The time of this run: it stands still while the program runs.
    now_ms: i64,
    /// The seconds since the program's run before.
    dt: f64,
    budget: u64,
    depth: u32,
    here: Here,
    /// What the resource has of its own that the program runs in: [`crate::code::Program::own`].
    pub own: usize,
    /// The program that runs, if one does.
    program: Option<usize>,
}

impl<'a> Exec<'a> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        code: &'a Code,
        cells: &'a mut Vec<Value>,
        host: &'a mut dyn Host,
        rng: &'a mut u64,
        count: &'a mut Instructions,
        states: &'a mut [State],
        calls: &'a mut u64,
        limit: u64,
    ) -> Exec<'a> {
        Exec {
            code,
            cells,
            host,
            rng,
            count,
            states,
            calls,
            limit,
            frames: Vec::new(),
            now_ms: 0,
            dt: 0.0,
            budget: limit,
            depth: 0,
            here: Here {
                this: 0,
                class: None,
                frame: 0,
            },
            own: 0,
            program: None,
        }
    }

    /// Runs a program once, at `now_ms`.
    pub fn run_program(&mut self, index: usize, now_ms: i64) -> Result<(), Fault> {
        let code = self.code;
        let program = &code.programs[index];
        let state = &mut self.states[index];
        let dt = state
            .last_ms
            .map_or(0.0, |last| (now_ms - last).max(0) as f64 / 1000.0);
        state.last_ms = Some(now_ms);
        let saved = (self.now_ms, self.dt, self.budget, self.here, self.program);
        let own = std::mem::replace(&mut self.own, program.own);
        self.now_ms = now_ms;
        self.dt = dt;
        self.budget = self.limit;
        self.program = Some(index);
        self.here = Here {
            this: program.at,
            class: Some(program.pou),
            frame: self.cells.len(),
        };
        let (frames, cells) = (self.frames.len(), self.cells.len());
        let result = self.call(&program.call).map(|_| ());
        self.frames.truncate(frames);
        self.cells.truncate(cells);
        self.states[index].acquired = 0;
        (self.now_ms, self.dt, self.budget, self.here, self.program) = saved;
        self.own = own;
        result
    }

    /// Whether the `SINGLE` variable of a program's task is on, without counting the load.
    pub fn single(&mut self, index: usize) -> Option<bool> {
        let place = self.code.programs[index].single.as_ref()?;
        let at = self.locate(place).ok()?;
        let value = self.read(&at, &place.ty, place.pos).ok()?;
        self.part_of(value, place).ok()?.as_bool()
    }

    /// Runs the programs of a higher priority whose tasks are due, between two statements of
    /// the one that runs.
    fn interrupt(&mut self, program: usize) -> Result<(), Fault> {
        // On a controller a task that wants what the program holds would wait for it; here it
        // cannot, so none comes in.
        let state = &self.states[program];
        if state.locks > 0 || state.acquired > 0 {
            return Ok(());
        }
        let code = self.code;
        for &other in &code.programs[program].interrupts {
            let on = self.single(other);
            let trigger = match on {
                None => Trigger::None,
                Some(on) => edge(self.states[other].was_on, on),
            };
            let Some(at) = self.host.due(other, trigger, self.count) else {
                continue;
            };
            if let Some(on) = on {
                self.states[other].was_on = on;
            }
            if let Err(fault) = self.run_program(other, at) {
                let error = fault.into_error();
                if !self.host.faulted(other, &error) {
                    return Err(Fault {
                        pos: error.pos,
                        message: error.message,
                        file: Some(error.file),
                    });
                }
            }
        }
        Ok(())
    }

    fn tick(&mut self, pos: Pos) -> Result<(), Fault> {
        if self.budget == 0 {
            return Err(Fault::new(
                pos,
                "the scan does not end: a loop that never stops?",
            ));
        }
        self.budget -= 1;
        Ok(())
    }

    // ------------------------------------------------------------------------------ places

    /// The number of the call whose variable a cell is, 0 for one that stays.
    fn call_of(&self, cell: usize) -> u64 {
        if cell < self.code.memory {
            return 0;
        }
        self.frame_of(cell).map_or(0, |frame| frame.number)
    }

    /// The call whose variables a cell is among.
    fn frame_of(&self, cell: usize) -> Option<&Frame> {
        let after = self.frames.partition_point(|frame| frame.at <= cell);
        after.checked_sub(1).map(|at| &self.frames[at])
    }

    /// Gives what was stored in `count` cells from `cell` on to what shares their bytes.
    fn share(&mut self, cell: usize, count: usize) {
        let code = self.code;
        let (overlaps, base) = match self.frame_of(cell).filter(|_| cell >= code.memory) {
            Some(frame) => (&code.pous[frame.pou].overlaps, frame.at),
            None => (&code.overlaps, 0),
        };
        if !overlaps.is_empty() {
            code.share(overlaps, base, self.cells, cell, count);
        }
    }

    /// Whether the variable a reference refers to is still there.
    fn is_alive(&self, reference: &Reference) -> bool {
        match reference.to {
            Address::Cell(cell) => {
                cell < self.cells.len()
                    && (reference.call == 0 || self.call_of(cell) == reference.call)
            }
            Address::Host(..) => true,
        }
    }

    /// What a reference refers to.
    fn follow(&self, value: &Value, pos: Pos) -> Result<Located, Fault> {
        let Value::Ref(Some(reference)) = value else {
            return Err(Fault::new(
                pos,
                "a reference that refers to nothing (NULL) is followed",
            ));
        };
        if !self.is_alive(reference) {
            return Err(Fault::new(
                pos,
                "a reference to a variable of a call that has ended is followed",
            ));
        }
        let (from, to) = reference.range;
        let spot = match &reference.to {
            Address::Cell(cell) if *cell >= to && to > from => {
                return Err(Fault::new(
                    pos,
                    "a pointer past the end of its array is followed",
                ));
            }
            Address::Cell(cell) => Spot::Cell(*cell),
            Address::Host(id, path) => Spot::Host(*id, path.clone()),
        };
        Ok(Located {
            spot,
            class: reference.class,
            range: Some(reference.range),
        })
    }

    fn index(&mut self, index: &Ir, pos: Pos) -> Result<i64, Fault> {
        self.eval(index)?
            .as_i64()
            .ok_or_else(|| Fault::new(pos, "an index is an integer"))
    }

    /// The cell of a place that takes no work to find: a variable, or a member of one.
    fn fixed_cell(&self, place: &Place) -> Option<usize> {
        let mut cell = match place.base {
            Base::Cell(Root::Global, offset) => offset,
            Base::Cell(Root::Resource, offset) => self.own + offset,
            Base::Cell(Root::This, offset) => self.here.this + offset,
            Base::Cell(Root::Frame, offset) => self.here.frame + offset,
            _ => return None,
        };
        for step in &place.steps {
            let Step::Field(offset) = step else {
                return None;
            };
            cell += offset;
        }
        Some(cell)
    }

    /// Where a place is now.
    fn locate(&mut self, place: &Place) -> Result<Located, Fault> {
        let pos = place.pos;
        let mut at = match &place.base {
            Base::Cell(Root::Global, offset) => at_cell(*offset),
            Base::Cell(Root::Resource, offset) => at_cell(self.own + offset),
            Base::Cell(Root::This, offset) => at_cell(self.here.this + offset),
            Base::Cell(Root::Frame, offset) => at_cell(self.here.frame + offset),
            Base::Object => Located {
                class: self.here.class,
                ..at_cell(self.here.this)
            },
            Base::Ext(id) => Located {
                spot: Spot::Host(*id, Vec::new()),
                class: None,
                range: None,
            },
            Base::Deref(ir) => {
                let value = self.eval(ir)?;
                self.follow(&value, pos)?
            }
        };
        for step in &place.steps {
            match step {
                Step::Field(offset) => {
                    let Spot::Cell(cell) = &mut at.spot else {
                        return Err(Fault::new(pos, "the host's value has no members"));
                    };
                    *cell += offset;
                    at.class = None;
                    at.range = None;
                }
                Step::Index {
                    low,
                    len,
                    size,
                    index,
                } => {
                    let index = self.index(index, pos)?;
                    let offset = index.wrapping_sub(*low);
                    if offset < 0 || offset >= *len as i64 {
                        let last = low + *len as i64 - 1;
                        return Err(Fault::new(
                            pos,
                            format!("index {index} is outside {low}..{last}"),
                        ));
                    }
                    let offset = offset as usize;
                    match &mut at.spot {
                        Spot::Cell(cell) => {
                            at.range = Some((*cell, *cell + len * size));
                            *cell += offset * size;
                        }
                        Spot::Host(_, path) => {
                            path.push(offset);
                            at.range = Some((0, *len));
                        }
                    }
                    at.class = None;
                }
                Step::Follow | Step::Through => {
                    let value = self.read_cell(&at, pos)?;
                    at = self.follow(&value, pos)?;
                }
                Step::Home => {
                    let Spot::Cell(cell) = at.spot else {
                        return Err(Fault::new(pos, "the host's value has no members"));
                    };
                    match self.cells.get(cell) {
                        Some(value @ Value::Ref(Some(_))) => {
                            let value = value.clone();
                            at = self.follow(&value, pos)?;
                        }
                        _ => at = at_cell(cell + 1),
                    }
                }
                Step::Nth { size, index } => {
                    let value = self.read_cell(&at, pos)?;
                    at = self.follow(&value, pos)?;
                    let index = self.index(index, pos)?;
                    at = self.moved(at, index.wrapping_mul(*size as i64), pos)?;
                }
                Step::Open { size, indices } => {
                    let value = self.read_cell(&at, pos)?;
                    let Value::Ref(Some(reference)) = &value else {
                        return Err(Fault::new(pos, "the ARRAY[*] is connected to nothing"));
                    };
                    let bounds = reference.bounds.clone();
                    let mut offsets = Vec::with_capacity(bounds.len());
                    for ((low, len), index) in bounds.iter().zip(indices) {
                        let index = self.index(index, pos)?;
                        let offset = index.wrapping_sub(*low);
                        if offset < 0 || offset >= *len as i64 {
                            let last = low + *len as i64 - 1;
                            return Err(Fault::new(
                                pos,
                                format!("index {index} is outside {low}..{last}"),
                            ));
                        }
                        offsets.push(offset as usize);
                    }
                    at = self.follow(&value, pos)?;
                    match &mut at.spot {
                        Spot::Cell(cell) => {
                            let mut flat = 0;
                            for (offset, (_, len)) in offsets.iter().zip(&bounds) {
                                flat = flat * len + offset;
                            }
                            *cell += flat * size;
                        }
                        Spot::Host(_, path) => path.extend(offsets),
                    }
                    at.range = None;
                }
            }
        }
        Ok(at)
    }

    /// A pointer so many cells on, in the array it points into.
    fn moved(&self, mut at: Located, by: i64, pos: Pos) -> Result<Located, Fault> {
        let out = || Fault::new(pos, "the pointer leaves the array it points into");
        let (from, to) = at.range.unwrap_or((0, 0));
        match &mut at.spot {
            Spot::Cell(cell) => {
                let moved = (*cell as i64).wrapping_add(by);
                if moved < from as i64 || moved >= to as i64 {
                    return Err(out());
                }
                *cell = moved as usize;
            }
            Spot::Host(_, path) => {
                let Some(last) = path.last_mut() else {
                    return Err(out());
                };
                let moved = (*last as i64).wrapping_add(by);
                if moved < from as i64 || moved >= to as i64 {
                    return Err(out());
                }
                *last = moved as usize;
            }
        }
        Ok(at)
    }

    /// The one value in a cell, or in the host's place: a reference, in the end.
    fn read_cell(&mut self, at: &Located, pos: Pos) -> Result<Value, Fault> {
        match &at.spot {
            Spot::Cell(cell) => self
                .cells
                .get(*cell)
                .cloned()
                .ok_or_else(|| Fault::new(pos, "this variable is not there")),
            Spot::Host(id, path) => Ok(self.host.load(*id, path)),
        }
    }

    /// The value of type `ty` at a place.
    fn read(&mut self, at: &Located, ty: &Type, pos: Pos) -> Result<Value, Fault> {
        match &at.spot {
            Spot::Cell(cell) if is_composite(ty) => {
                if cell + self.code.size(ty) > self.cells.len() {
                    return Err(Fault::new(pos, "this variable is not there"));
                }
                Ok(self.code.gather(ty, self.cells, *cell))
            }
            Spot::Cell(_) => self.read_cell(at, pos),
            Spot::Host(id, path) => {
                let value = self.host.load(*id, path);
                // Who writes there from outside knows nothing of the limits of a subrange.
                let held = match ty.is_limited() {
                    true => ty.unlimited().coerce(value),
                    false => ty.coerce(value),
                };
                held.map_err(|message| Fault::new(pos, message))
            }
        }
    }

    fn write(&mut self, at: &Located, ty: &Type, value: Value, pos: Pos) -> Result<(), Fault> {
        match &at.spot {
            Spot::Host(id, path) => self.host.store(*id, path, value),
            Spot::Cell(cell) => {
                let size = self.code.size(ty);
                if cell + size > self.cells.len() {
                    return Err(Fault::new(pos, "this variable is not there"));
                }
                if is_composite(ty) {
                    self.code.spread(ty, value, self.cells, *cell);
                } else {
                    self.cells[*cell] = value;
                }
                self.share(*cell, size);
            }
        }
        Ok(())
    }

    fn load(&mut self, place: &Place) -> Result<Value, Fault> {
        let value = match self.fixed_cell(place) {
            Some(cell) if !is_composite(&place.ty) => self
                .cells
                .get(cell)
                .cloned()
                .ok_or_else(|| Fault::new(place.pos, "this variable is not there"))?,
            _ => {
                let at = self.locate(place)?;
                self.read(&at, &place.ty, place.pos)?
            }
        };
        self.count.moved(&value);
        self.part_of(value, place)
    }

    /// The part of the value at a place that the place is of, or the value.
    fn part_of(&mut self, value: Value, place: &Place) -> Result<Value, Fault> {
        let Some(part) = &place.part else {
            return Ok(value);
        };
        let number = self.number_of(part, place.pos)?;
        { part.of(&value, number) }.map_err(|message| Fault::new(place.pos, message))
    }

    /// The number of the character that a part of a string is.
    fn number_of(&mut self, part: &Part, pos: Pos) -> Result<i64, Fault> {
        match part {
            Part::Char(number) => self.index(number, pos),
            Part::Bits { .. } => Ok(0),
        }
    }

    fn store(&mut self, place: &Place, value: Value) -> Result<(), Fault> {
        if place.part.is_none()
            && !is_composite(&place.ty)
            && let Some(cell) = self.fixed_cell(place)
        {
            let value = place
                .ty
                .coerce(value)
                .map_err(|message| Fault::new(place.pos, message))?;
            self.count.moved(&value);
            let Some(slot) = self.cells.get_mut(cell) else {
                return Err(Fault::new(place.pos, "this variable is not there"));
            };
            *slot = value;
            self.share(cell, 1);
            return Ok(());
        }
        let at = self.locate(place)?;
        let wrong = |message| Fault::new(place.pos, message);
        let value = match &place.part {
            None => value,
            Some(part) => {
                let value = place.value_type().coerce(value).map_err(wrong)?;
                let number = self.number_of(part, place.pos)?;
                let whole = self.read(&at, &place.ty, place.pos)?;
                { part.put(&place.ty, whole, number, value) }.map_err(wrong)?
            }
        };
        let value = place.ty.coerce(value).map_err(wrong)?;
        self.count.moved(&value);
        self.write(&at, &place.ty, value, place.pos)
    }

    /// A reference to what is at a place.
    fn reference(&self, at: Located, ty: &Type) -> Value {
        let class = at.class.or(match ty {
            Type::Fb(class) => Some(*class),
            _ => None,
        });
        let (to, call, range) = match at.spot {
            Spot::Cell(cell) => (
                Address::Cell(cell),
                self.call_of(cell),
                at.range.unwrap_or((cell, cell + self.code.size(ty))),
            ),
            Spot::Host(id, path) => {
                let range = at.range.unwrap_or_else(|| {
                    let last = path.last().copied().unwrap_or(0);
                    (last, last + 1)
                });
                (Address::Host(id, path), 0, range)
            }
        };
        Value::Ref(Some(Box::new(Reference {
            to,
            call,
            class,
            range,
            bounds: Vec::new(),
        })))
    }

    fn refer(&mut self, place: &Place) -> Result<Value, Fault> {
        let at = self.locate(place)?;
        Ok(self.reference(at, &place.ty))
    }

    /// Stores a value at a place, as a configuration sets it.
    pub fn set(&mut self, place: &Place, value: Value) -> Result<(), Fault> {
        self.store(place, value)
    }

    /// Makes the reference a variable takes as its initial value: `base` is the first cell of
    /// what it is a variable of, `object` that of the object of a method's call.
    pub fn link(&mut self, link: &Link, base: usize, object: usize) -> Result<(), Fault> {
        let saved = self.here;
        self.here.this = link.this.map_or(object, |this| base + this);
        self.here.frame = base;
        let value = self.refer(&link.place);
        self.here = saved;
        let value = value?;
        match self.cells.get_mut(base + link.cell) {
            Some(cell) => *cell = value,
            None => return Err(Fault::new(link.place.pos, "this variable is not there")),
        }
        Ok(())
    }

    // -------------------------------------------------------------------------- expressions

    fn truth(&mut self, ir: &Ir, pos: Pos) -> Result<bool, Fault> {
        let value = self.eval(ir)?;
        value
            .as_bool()
            .ok_or_else(|| Fault::new(pos, format!("a condition is a BOOL, not {}", value.kind())))
    }

    fn eval(&mut self, ir: &Ir) -> Result<Value, Fault> {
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
    fn enabled(&mut self, en: &Option<Ir>, eno: &Option<Place>, pos: Pos) -> Result<bool, Fault> {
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

    // -------------------------------------------------------------------------------- calls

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
    fn result_unset(&self, call: &Call) -> Value {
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
    fn call(&mut self, call: &Call) -> Result<Option<Value>, Fault> {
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

    // ---------------------------------------------------------------------------- statements

    fn block(&mut self, stmts: &[Stmt]) -> Result<Flow, Fault> {
        let interrupted = self
            .program
            .filter(|program| !self.code.programs[*program].interrupts.is_empty());
        for stmt in stmts {
            if let Some(program) = interrupted {
                self.interrupt(program)?;
            }
            match self.stmt(stmt)? {
                Flow::Next => {}
                other => return Ok(other),
            }
        }
        Ok(Flow::Next)
    }

    fn stmt(&mut self, stmt: &Stmt) -> Result<Flow, Fault> {
        match stmt {
            Stmt::Assign(place, ir) => {
                let value = self.eval(ir)?;
                self.store(place, value)?;
            }
            Stmt::Invoke(call) => {
                self.call(call)?;
            }
            Stmt::Eval(ir) => {
                self.eval(ir)?;
            }
            Stmt::If(arms, otherwise) => {
                for (condition, body) in arms {
                    self.count.bit += 1;
                    if self.truth(condition, Pos::default())? {
                        return self.block(body);
                    }
                }
                return self.block(otherwise);
            }
            Stmt::Case(selector, arms, otherwise, pos) => {
                let selector = self.eval(selector)?;
                for (labels, body) in arms {
                    self.count.word += 1;
                    for (low, high) in labels {
                        match value::within(&selector, low, high) {
                            Some(true) => return self.block(body),
                            Some(false) => {}
                            None => {
                                let kind = selector.kind();
                                let problem = format!("CASE has no labels for {kind}");
                                return Err(Fault::new(*pos, problem));
                            }
                        }
                    }
                }
                return self.block(otherwise);
            }
            Stmt::For {
                var,
                from,
                to,
                by,
                body,
                pos,
            } => {
                let integer = |value: Value| {
                    value::exact(&value).ok_or_else(|| Fault::new(*pos, "FOR counts with integers"))
                };
                let from = self.eval(from)?;
                let to = integer(self.eval(to)?)?;
                let by = match by {
                    Some(by) => integer(self.eval(by)?)?,
                    None => 1,
                };
                if by == 0 {
                    return Err(Fault::new(*pos, "FOR ... BY 0 never ends"));
                }
                self.store(var, from)?;
                let limits = var.value_type().limits().unwrap_or((i128::MIN, i128::MAX));
                loop {
                    let at = integer(self.load(var)?)?;
                    // The comparison with the end, the jump, the step.
                    self.count.word += 2;
                    self.count.bit += 1;
                    if (by > 0 && at > to) || (by < 0 && at < to) {
                        break;
                    }
                    self.tick(*pos)?;
                    match self.block(body)? {
                        Flow::Exit => break,
                        Flow::Return => return Ok(Flow::Return),
                        Flow::Next | Flow::Continue => {}
                    }
                    let next = integer(self.load(var)?)? + by;
                    // Past the last value of its type there is none to store: the loop is over.
                    if (by > 0 && next > to.max(limits.1)) || (by < 0 && next < to.min(limits.0)) {
                        break;
                    }
                    self.store(var, value::whole(next))?;
                }
            }
            Stmt::While(condition, body, pos) => {
                while self.truth(condition, *pos)? {
                    self.count.bit += 1;
                    self.tick(*pos)?;
                    match self.block(body)? {
                        Flow::Exit => break,
                        Flow::Return => return Ok(Flow::Return),
                        Flow::Next | Flow::Continue => {}
                    }
                }
            }
            Stmt::Repeat(body, condition, pos) => loop {
                self.count.bit += 1;
                self.tick(*pos)?;
                match self.block(body)? {
                    Flow::Exit => break,
                    Flow::Return => return Ok(Flow::Return),
                    Flow::Next | Flow::Continue => {}
                }
                if self.truth(condition, *pos)? {
                    break;
                }
            },
            Stmt::Exit => return Ok(Flow::Exit),
            Stmt::Continue => return Ok(Flow::Continue),
            Stmt::Return => return Ok(Flow::Return),
            Stmt::Assert(assert) => self.assert(assert)?,
        }
        Ok(Flow::Next)
    }

    /// An `ASSERT`: the host hears of it when it fails, and the program goes on.
    fn assert(&mut self, assert: &Assert) -> Result<(), Fault> {
        self.count.bit += 1;
        let failed = match &assert.check {
            Check::Holds(condition) => (!self.truth(condition, assert.pos)?)
                .then(|| format!("ASSERT {} failed", assert.text)),
            Check::Compare(op, left, right) => {
                let (left, right) = (self.eval(left)?, self.eval(right)?);
                let holds = value::binary(*op, left.clone(), right.clone())
                    .map_err(|message| Fault::new(assert.pos, message))?;
                (holds != Value::Bool(true)).then(|| {
                    format!(
                        "ASSERT {} failed: {left} {} {right}",
                        assert.text,
                        op.symbol()
                    )
                })
            }
        };
        if let Some(message) = failed {
            self.host
                .assertion(&Error::new(&assert.file, assert.pos, message));
        }
        Ok(())
    }
}
