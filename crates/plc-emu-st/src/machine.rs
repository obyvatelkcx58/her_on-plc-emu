//! Programs built into a machine, and run a scan at a time.

use std::{collections::HashMap, ops::Range};

use crate::{
    Direct, Error, Pos,
    ast::Unit,
    code::{Base, Code, Place, Program, Root, Step, Var},
    compiler,
    exec::{self, Exec, State},
    value::{Address, Type, Value},
};

/// How many loop turns and calls one scan may take before it counts as stuck.
const DEFAULT_BUDGET: u64 = 5_000_000;
/// How many variables [`Machine::variables`] lists at most.
const WATCH_LIMIT: usize = 50_000;
/// How deep [`Machine::variables`] goes into the variables that `VAR_IN_OUT` links blocks to.
const LINKS_DEEP: u32 = 8;

/// Says, while a machine is built, what the names a program does not declare are.
pub trait Resolver {
    /// What `name`, in upper case, is outside the program: its number, for [`Host`], and its
    /// type, which is elementary or an array of elementary values.
    fn name(&mut self, name: &str) -> Option<(u32, Type)>;

    /// What a direct address is: its number and type. `ty` is the type the program declares
    /// it with (`x AT %MW10 : REAL`), if it does. The error says why the address is no good.
    fn direct(&mut self, address: &Direct, ty: Option<&Type>) -> Result<(u32, Type), String>;
}

/// What a running program reaches outside itself.
pub trait Host {
    /// The value of what [`Resolver`] numbered `id`; `path` leads to an element of an array.
    fn load(&mut self, id: u32, path: &[usize]) -> Value;

    /// Stores `value` there.
    fn store(&mut self, id: u32, path: &[usize], value: Value);

    /// The time, in milliseconds from any fixed moment: timers and `EMU_DT()` go by it.
    fn now_ms(&mut self) -> i64;

    /// The wall clock, in milliseconds since 1970.
    fn unix_ms(&mut self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as i64)
    }

    /// Takes a line a program logs with `EMU_LOG`.
    fn log(&mut self, text: &str) {
        let _ = text;
    }

    /// The seconds since a client last asked the device anything.
    fn idle(&mut self) -> f64 {
        0.0
    }

    /// Whether the task of program `program`, of a higher priority than the one that runs, is
    /// due between two of that one's statements; the moment it starts if it is. `spent` is
    /// what the machine has run since [`Machine::take_instructions`] was last asked. By
    /// default the rising edge of the task's `SINGLE` variable starts it at once.
    fn due(&mut self, program: usize, trigger: Trigger, spent: &Instructions) -> Option<i64> {
        let _ = (program, spent);
        (trigger == Trigger::Rose).then(|| self.now_ms())
    }

    /// Takes an `ASSERT` whose condition is false, where it is and what it says; the program
    /// goes on. By default it is logged.
    fn assertion(&mut self, failed: &Error) {
        self.log(&failed.to_string());
    }

    /// Takes the error that stopped program `program`, which had interrupted another: whether
    /// that one goes on. By default it does not, and stops with the error.
    fn faulted(&mut self, program: usize, error: &Error) -> bool {
        let _ = (program, error);
        false
    }
}

/// A host with nothing behind it, and a clock that stands still until `now_ms` is changed.
#[derive(Debug, Default)]
pub struct NoHost {
    /// What the clock shows.
    pub now_ms: i64,
    /// What programs logged.
    pub log: Vec<String>,
}

impl Resolver for NoHost {
    fn name(&mut self, _: &str) -> Option<(u32, Type)> {
        None
    }

    fn direct(&mut self, _: &Direct, _: Option<&Type>) -> Result<(u32, Type), String> {
        Err("there is no device behind this program for a direct address".into())
    }
}

impl Host for NoHost {
    fn load(&mut self, _: u32, _: &[usize]) -> Value {
        Value::default()
    }

    fn store(&mut self, _: u32, _: &[usize], _: Value) {}

    fn now_ms(&mut self) -> i64 {
        self.now_ms
    }

    fn unix_ms(&mut self) -> i64 {
        self.now_ms
    }

    fn log(&mut self, text: &str) {
        self.log.push(text.to_owned());
    }
}

/// A program a machine runs.
#[derive(Debug, Clone, PartialEq)]
pub struct ProgramInfo {
    /// The instance's name: the configuration's, or the program's own. Where two resources have
    /// one of the same name, that of the resource is in front, `Cpu1.main`.
    pub name: String,
    /// The `PROGRAM` it is an instance of.
    pub program: String,
    /// How often its task runs, if a configuration says.
    pub interval_ms: Option<i64>,
    /// The priority of its task, if the task states one: 0 is the highest.
    pub priority: Option<i64>,
    /// Whether its task has a `SINGLE` variable, whose rising edge runs it.
    pub event: bool,
}

/// What the `SINGLE` variable of a program's task says in a scan.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trigger {
    /// The task has none: its interval alone counts.
    None,
    /// It is off: the program runs at the interval of its task, if that has one.
    Off,
    /// It came on since the scan before: the program runs.
    Rose,
    /// It is still on: the program waits.
    On,
}

/// The instructions of a scan, counted as a controller's data sheet counts them: each load,
/// store, operation, call and jump of the program, by what it works on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Instructions {
    /// On bits: loads and stores of `BOOL` values, logic on them, conditional jumps.
    pub bit: u64,
    /// On words: loads and stores of other values, integer arithmetic and comparisons, calls,
    /// the steps of loops.
    pub word: u64,
    /// In floating point: arithmetic, comparisons and conversions of `REAL` and `LREAL` values.
    pub float: u64,
}

impl Instructions {
    /// A load or a store of `value`: a move of a bit or of a word, whatever the word holds.
    pub(crate) fn moved(&mut self, value: &Value) {
        match value {
            Value::Bool(_) => self.bit += 1,
            _ => self.word += 1,
        }
    }

    /// An operation on `value`.
    pub(crate) fn worked(&mut self, value: &Value) {
        match value {
            Value::Bool(_) => self.bit += 1,
            Value::Real(_) => self.float += 1,
            _ => self.word += 1,
        }
    }

    /// All of them.
    pub fn total(&self) -> u64 {
        self.bit + self.word + self.float
    }
}

/// Whether a value of this type means the same in another machine: one that shares a global
/// variable of it.
fn is_portable(ty: &Type) -> bool {
    match ty {
        Type::Array { elem, .. } => is_portable(elem),
        ty => ty.is_elementary() && !ty.is_reference(),
    }
}

/// The cells of variables that a warm restart gives their initial values again. What says
/// neither `RETAIN` nor `NON_RETAIN` does as what it is in: `keeps`.
fn forgotten(code: &Code, vars: &[Var], base: usize, keeps: bool, out: &mut Vec<Range<usize>>) {
    for var in vars {
        let (keeps, at) = (var.retain.unwrap_or(keeps), base + var.offset);
        if var.is_linked() && !keeps {
            out.push(at - 1..at);
        }
        forgotten_in(code, &var.ty, at, keeps, out);
    }
}

fn forgotten_in(code: &Code, ty: &Type, at: usize, keeps: bool, out: &mut Vec<Range<usize>>) {
    match ty {
        Type::Array { len, elem, .. } if !elem.is_elementary() => {
            let size = code.size(elem);
            for number in 0..*len {
                forgotten_in(code, elem, at + number * size, keeps, out);
            }
        }
        Type::Struct(index) => forgotten(code, &code.structs[*index].fields, at, keeps, out),
        Type::Fb(index) => forgotten(code, &code.pous[*index].vars, at, keeps, out),
        _ if keeps => {}
        _ => out.push(at..at + code.size(ty)),
    }
}

/// The variables at a cell, the outermost first, by name and type: what a reference that
/// refers there is shown as.
type Targets = HashMap<usize, Vec<(String, Type)>>;

/// Programs ready to run, with their variables.
#[derive(Debug)]
pub struct Machine {
    code: Code,
    cells: Vec<Value>,
    initial: Vec<Value>,
    states: Vec<State>,
    calls: u64,
    rng: u64,
    budget: u64,
    count: Instructions,
}

impl Machine {
    /// Compiles source files into one machine.
    ///
    /// `overrides` replace the initial values of global variables, by name: the way a site
    /// sets a program's parameters without editing it. `resolver` says what the names the
    /// programs do not declare are, and their direct addresses.
    ///
    /// The machine runs the program instances of a `CONFIGURATION`, if the sources have one,
    /// and each `PROGRAM` otherwise.
    pub fn build(
        units: &[&Unit],
        overrides: &[(String, Value)],
        resolver: &mut dyn Resolver,
    ) -> Result<Machine, Error> {
        let (code, cells) = compiler::compile(units, overrides, resolver)?;
        Ok(Machine {
            states: vec![State::default(); code.programs.len()],
            initial: cells.clone(),
            cells,
            code,
            calls: 0,
            rng: 0x9E37_79B9_7F4A_7C15,
            budget: DEFAULT_BUDGET,
            count: Instructions::default(),
        })
    }

    fn exec<'a>(&'a mut self, host: &'a mut dyn Host) -> Exec<'a> {
        Exec::new(
            &self.code,
            &mut self.cells,
            host,
            &mut self.rng,
            &mut self.count,
            &mut self.states,
            &mut self.calls,
            self.budget,
        )
    }

    /// The programs it runs, in the order [`Machine::scan`] runs them.
    pub fn programs(&self) -> Vec<ProgramInfo> {
        { self.code.programs.iter() }
            .map(|program| program.info.clone())
            .collect()
    }

    /// What the `SINGLE` variables say at the start of a scan, for each of
    /// [`Machine::programs`]. To be asked once a scan: an edge is seen once.
    pub fn triggers(&mut self, host: &mut dyn Host) -> Vec<Trigger> {
        let count = self.code.programs.len();
        let mut exec = self.exec(host);
        let ons: Vec<Option<bool>> = (0..count).map(|index| exec.single(index)).collect();
        let states = self.states.iter_mut();
        { ons.into_iter().zip(states) }
            .map(|(on, state)| match on {
                None => Trigger::None,
                Some(on) => exec::edge(std::mem::replace(&mut state.was_on, on), on),
            })
            .collect()
    }

    /// A cold start: gives the host the initial values of the variables declared at direct
    /// addresses (`x AT %MW10 : INT := 5`).
    pub fn start(&self, host: &mut dyn Host) {
        for (id, value) in &self.code.located {
            host.store(*id, &[], value.clone());
        }
    }

    /// Runs one program once. An error stops it where it is; what it stored before stays.
    ///
    /// The programs whose tasks have a higher priority interrupt it, between two of its
    /// statements, when [`Host::due`] says they are due.
    pub fn run(&mut self, index: usize, host: &mut dyn Host) -> Result<(), Error> {
        if index >= self.code.programs.len() {
            return Err(Error::new(
                "",
                Pos::default(),
                format!("there is no program number {index}"),
            ));
        }
        let now_ms = host.now_ms();
        self.exec(host)
            .run_program(index, now_ms)
            .map_err(exec::Fault::into_error)
    }

    /// Runs every program once, in order, stopping at the first error.
    pub fn scan(&mut self, host: &mut dyn Host) -> Result<(), Error> {
        for index in 0..self.code.programs.len() {
            self.run(index, host)?;
        }
        Ok(())
    }

    /// Every variable back to its initial value.
    pub fn reset(&mut self) {
        self.cells = self.initial.clone();
        self.states = vec![State::default(); self.code.programs.len()];
    }

    /// A warm restart: the variables of the programs and the global ones declared `RETAIN` or
    /// `PERSISTENT` keep their values, the others take their initial values again.
    pub fn warm_reset(&mut self) {
        let mut cells = Vec::new();
        forgotten(&self.code, &self.code.globals, 0, false, &mut cells);
        for program in self.instances() {
            let vars = &self.code.pous[program.pou].vars;
            forgotten(&self.code, vars, program.at, program.keeps, &mut cells);
        }
        for range in cells {
            self.cells[range.clone()].clone_from_slice(&self.initial[range]);
        }
        self.states = vec![State::default(); self.code.programs.len()];
    }

    /// The program instances, without the function blocks in them that a task of their own runs.
    fn instances(&self) -> impl Iterator<Item = &Program> {
        { self.code.programs.iter() }.filter(|program| !program.is_block)
    }

    /// The values a warm restart keeps, by their paths as [`Machine::variables`] gives them:
    /// what [`Machine::poke`] gives back to a machine built anew.
    pub fn retained(&self) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        self.kept("", &self.code.globals, 0, false, &mut out);
        for program in self.instances() {
            let vars = &self.code.pous[program.pou].vars;
            let name = format!("{}.", program.info.name);
            self.kept(&name, vars, program.at, program.keeps, &mut out);
        }
        out
    }

    /// Those of the variables of what begins at cell `base`, which is named `name`.
    fn kept(
        &self,
        name: &str,
        vars: &[Var],
        base: usize,
        keeps: bool,
        out: &mut Vec<(String, Value)>,
    ) {
        for var in vars.iter().filter(|var| var.is_own() && !var.is_hidden()) {
            let keeps = var.retain.unwrap_or(keeps);
            let name = format!("{name}{}", var.label);
            if var.is_linked() {
                if keeps {
                    self.flatten(&name, &var.ty, self.home(var, base), None, 0, out);
                }
                continue;
            }
            self.kept_in(&name, &var.ty, base + var.offset, keeps, out);
        }
    }

    fn kept_in(
        &self,
        name: &str,
        ty: &Type,
        at: usize,
        keeps: bool,
        out: &mut Vec<(String, Value)>,
    ) {
        match ty {
            Type::Array { low, len, elem } if !elem.is_elementary() => {
                let size = self.code.size(elem);
                for number in 0..*len {
                    let name = format!("{name}[{}]", low + number as i64);
                    self.kept_in(&name, elem, at + number * size, keeps, out);
                }
            }
            Type::Struct(index) => {
                let fields = &self.code.structs[*index].fields;
                self.kept(&format!("{name}."), fields, at, keeps, out);
            }
            Type::Fb(index) => {
                let vars = &self.code.pous[*index].vars;
                self.kept(&format!("{name}."), vars, at, keeps, out);
            }
            _ if keeps => self.flatten(name, ty, at, None, 0, out),
            _ => {}
        }
    }

    /// The state `EMU_RANDOM()` starts from; machines with the same one draw the same numbers.
    pub fn seed(&mut self, seed: u64) {
        self.rng = seed | 1;
    }

    /// The instructions the programs have run since this was last asked, and a new count.
    pub fn take_instructions(&mut self) -> Instructions {
        std::mem::take(&mut self.count)
    }

    /// How many loop turns and calls a scan may take before it is stopped as stuck.
    pub fn set_budget(&mut self, steps: u64) {
        self.budget = steps;
    }

    /// The first cell of a variable of what begins at `base`: of what it is linked to, for a
    /// `VAR_IN_OUT` linked to a variable that stays.
    fn home(&self, var: &crate::code::Var, base: usize) -> usize {
        let at = base + var.offset;
        if !var.is_linked() {
            return at;
        }
        match self.cells.get(at - 1) {
            Some(Value::Ref(Some(reference))) => match reference.to {
                Address::Cell(cell) if reference.call == 0 && cell < self.code.memory => cell,
                _ => at,
            },
            _ => at,
        }
    }

    /// The variables in a value of type `ty` at cell `at`, one by one, named from `name`.
    /// References are shown as the names of what they refer to when `targets` is there, and
    /// left out otherwise.
    fn flatten(
        &self,
        name: &str,
        ty: &Type,
        at: usize,
        mut targets: Option<&mut Option<Targets>>,
        depth: u32,
        out: &mut Vec<(String, Value)>,
    ) {
        if out.len() >= WATCH_LIMIT || depth > LINKS_DEEP {
            return;
        }
        match ty {
            Type::Array { low, len, elem } => {
                let size = self.code.size(elem);
                for number in 0..*len {
                    let name = format!("{name}[{}]", low + number as i64);
                    let targets = targets.as_deref_mut();
                    self.flatten(&name, elem, at + number * size, targets, depth, out);
                }
            }
            Type::Struct(index) => {
                for field in &self.code.structs[*index].fields {
                    let name = format!("{name}.{}", field.label);
                    let targets = targets.as_deref_mut();
                    self.flatten(&name, &field.ty, at + field.offset, targets, depth, out);
                }
            }
            Type::Fb(index) => {
                for var in &self.code.pous[*index].vars {
                    if var.is_own() && !var.is_hidden() {
                        let name = format!("{name}.{}", var.label);
                        let home = self.home(var, at);
                        let depth = depth + u32::from(home != at + var.offset);
                        let targets = targets.as_deref_mut();
                        self.flatten(&name, &var.ty, home, targets, depth, out);
                    }
                }
            }
            Type::StdFb(kind) => {
                for (number, field) in kind.fields().iter().enumerate() {
                    let value = self.cells.get(at + number).cloned().unwrap_or_default();
                    out.push((format!("{name}.{}", field.name), value));
                }
            }
            ty if ty.is_reference() => {
                if let Some(targets) = targets {
                    let value = self.cells.get(at).cloned().unwrap_or_default();
                    let shown = self.target(&value, ty, targets);
                    out.push((name.to_owned(), Value::Str(shown)));
                }
            }
            _ => out.push((
                name.to_owned(),
                self.cells.get(at).cloned().unwrap_or_default(),
            )),
        }
    }

    /// What a reference refers to, by name.
    fn target(&self, value: &Value, ty: &Type, targets: &mut Option<Targets>) -> String {
        let Value::Ref(Some(reference)) = value else {
            return "NULL".into();
        };
        match &reference.to {
            Address::Host(id, path) => {
                let name = self.code.names.get(id).cloned().unwrap_or_default();
                match path.as_slice() {
                    [] => name,
                    path => {
                        let path: Vec<String> = path.iter().map(usize::to_string).collect();
                        format!("{name}[{}]", path.join(","))
                    }
                }
            }
            Address::Cell(cell) if reference.call != 0 || *cell >= self.code.memory => {
                "a variable of a call that has ended".into()
            }
            Address::Cell(cell) => {
                let targets = targets.get_or_insert_with(|| self.targets());
                let class = |ty: &Type| match ty {
                    Type::Fb(class) => Some(*class),
                    _ => None,
                };
                let fits = |(_, found): &&(String, Type)| match ty {
                    Type::Interface(interface) => {
                        class(found).is_some_and(|found| self.code.is_a(found, *interface))
                    }
                    Type::Ref(to) | Type::Alias(to) => match (class(to), class(found)) {
                        (Some(to), Some(found)) => self.code.is_a(found, to),
                        _ => found == &**to,
                    },
                    _ => false,
                };
                let names = targets.get(cell).map(Vec::as_slice).unwrap_or_default();
                { names.iter().find(fits).or(names.first()) }
                    .map_or_else(|| format!("cell {cell}"), |(name, _)| name.clone())
            }
        }
    }

    /// Every variable of the memory, by the first cell of it.
    fn targets(&self) -> Targets {
        let mut out = Targets::new();
        for var in &self.code.globals {
            if var.is_own() {
                self.mark(&var.label, &var.ty, var.offset, &mut out);
            }
        }
        for program in self.instances() {
            let ty = Type::Fb(program.pou);
            self.mark(&program.info.name, &ty, program.at, &mut out);
        }
        out
    }

    fn mark(&self, name: &str, ty: &Type, at: usize, out: &mut Targets) {
        out.entry(at)
            .or_default()
            .push((name.to_owned(), ty.clone()));
        match ty {
            Type::Array { low, len, elem } => {
                let size = self.code.size(elem);
                for number in 0..*len {
                    let name = format!("{name}[{}]", low + number as i64);
                    self.mark(&name, elem, at + number * size, out);
                }
            }
            Type::Struct(index) => {
                for field in &self.code.structs[*index].fields {
                    self.mark(
                        &format!("{name}.{}", field.label),
                        &field.ty,
                        at + field.offset,
                        out,
                    );
                }
            }
            Type::Fb(index) => {
                for var in &self.code.pous[*index].vars {
                    if var.is_own() && !var.is_hidden() {
                        self.mark(
                            &format!("{name}.{}", var.label),
                            &var.ty,
                            at + var.offset,
                            out,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    /// The global variables with their values, named as [`Machine::variables`] names them.
    /// References are left out: they mean something only in this machine.
    pub fn global_variables(&self) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        for var in &self.code.globals {
            if var.is_own() {
                self.flatten(&var.label, &var.ty, var.offset, None, 0, &mut out);
            }
        }
        out
    }

    /// Every variable with its value: global ones by name, a program's as `Program.name`,
    /// members and elements as `Program.timer.Q` and `Program.table[3]`, and last the names
    /// `VAR_ACCESS` gives. A reference is shown as the name of what it refers to, or `NULL`.
    /// Variables located at direct addresses are the host's and are not listed.
    pub fn variables(&self) -> Vec<(String, Value)> {
        let mut out = Vec::new();
        let mut targets = None;
        for var in &self.code.globals {
            if var.is_own() {
                let targets = Some(&mut targets);
                self.flatten(&var.label, &var.ty, var.offset, targets, 0, &mut out);
            }
        }
        for program in self.instances() {
            for var in &self.code.pous[program.pou].vars {
                if var.is_own() && !var.is_hidden() {
                    let name = format!("{}.{}", program.info.name, var.label);
                    let at = self.home(var, program.at);
                    let targets = Some(&mut targets);
                    self.flatten(&name, &var.ty, at, targets, 0, &mut out);
                }
            }
        }
        for shared in &self.code.shared {
            if let Some(at) = self.fixed(&shared.place) {
                let Some(part) = &shared.place.part else {
                    let targets = Some(&mut targets);
                    self.flatten(&shared.label, &shared.place.ty, at, targets, 0, &mut out);
                    continue;
                };
                // A string may have no such character now.
                let whole = self.cells.get(at).cloned().unwrap_or_default();
                let value = part.of(&whole, part.number());
                let value = value.unwrap_or_else(|_| Value::Str(String::new()));
                out.push((shared.label.clone(), value));
            }
        }
        out
    }

    /// The value of one variable, named as [`Machine::variables`] names it, in any case.
    pub fn watch(&self, path: &str) -> Option<Value> {
        self.variables()
            .into_iter()
            .find(|(name, _)| name.eq_ignore_ascii_case(path))
            .map(|(_, value)| value)
    }

    /// The cell of a place that is the same whenever it is asked for, and in the memory.
    fn fixed(&self, place: &Place) -> Option<usize> {
        let Base::Cell(Root::Global, mut at) = place.base else {
            return None;
        };
        for step in &place.steps {
            match step {
                Step::Field(offset) => at += offset,
                Step::Index {
                    low,
                    len,
                    size,
                    index: crate::code::Ir::Const(index),
                } => {
                    let offset = index.as_i64()?.checked_sub(*low)?;
                    if offset < 0 || offset >= *len as i64 {
                        return None;
                    }
                    at += offset as usize * size;
                }
                Step::Home => match self.cells.get(at)? {
                    Value::Ref(Some(reference)) => match reference.to {
                        Address::Cell(cell) if reference.call == 0 => at = cell,
                        _ => return None,
                    },
                    _ => at += 1,
                },
                _ => return None,
            }
        }
        (at < self.cells.len()).then_some(at)
    }

    /// The cell and type of the variable named `wanted`, inside a value of type `ty` at `at`
    /// named `name`.
    fn find(&self, name: &str, ty: &Type, at: usize, wanted: &str) -> Option<(usize, Type)> {
        if name.eq_ignore_ascii_case(wanted) {
            return ty.is_elementary().then(|| (at, ty.clone()));
        }
        // Only into what the wanted name goes on from.
        let goes_on = wanted.len() > name.len()
            && wanted.is_char_boundary(name.len())
            && wanted[..name.len()].eq_ignore_ascii_case(name)
            && matches!(wanted.as_bytes()[name.len()], b'.' | b'[');
        if !goes_on {
            return None;
        }
        match ty {
            Type::Array { low, len, elem } => {
                let size = self.code.size(elem);
                (0..*len).find_map(|number| {
                    let name = format!("{name}[{}]", low + number as i64);
                    self.find(&name, elem, at + number * size, wanted)
                })
            }
            Type::Struct(index) => self.code.structs[*index].fields.iter().find_map(|field| {
                let name = format!("{name}.{}", field.label);
                self.find(&name, &field.ty, at + field.offset, wanted)
            }),
            Type::Fb(index) => { self.code.pous[*index].vars.iter() }
                .filter(|var| var.is_own() && !var.is_hidden())
                .find_map(|var| {
                    let name = format!("{name}.{}", var.label);
                    self.find(&name, &var.ty, self.home(var, at), wanted)
                }),
            Type::StdFb(kind) => {
                { kind.fields().iter().enumerate() }.find_map(|(number, field)| {
                    let name = format!("{name}.{}", field.name);
                    self.find(&name, &field.ty, at + number, wanted)
                })
            }
            _ => None,
        }
    }

    /// Stores a value in one variable, named as [`Machine::variables`] names it. The program
    /// may well overwrite it at its next scan.
    pub fn poke(&mut self, path: &str, value: Value) -> Result<(), String> {
        let mut found = None;
        for var in &self.code.globals {
            if found.is_none() && var.is_own() {
                found = self.find(&var.label, &var.ty, var.offset, path);
            }
        }
        for program in self.instances() {
            for var in &self.code.pous[program.pou].vars {
                if found.is_none() && var.is_own() && !var.is_hidden() {
                    let name = format!("{}.{}", program.info.name, var.label);
                    found = self.find(&name, &var.ty, self.home(var, program.at), path);
                }
            }
        }
        for shared in &self.code.shared {
            if found.is_none() && shared.label.eq_ignore_ascii_case(path) {
                if !shared.writable {
                    return Err(format!("{} is READ_ONLY", shared.label));
                }
                let place = &shared.place;
                let Some(at) = self.fixed(place) else {
                    return Err(format!("{} is not a variable of the memory", shared.label));
                };
                if let Some(part) = &place.part {
                    let value = place.value_type().coerce(value)?;
                    let whole = self.cells[at].clone();
                    let whole = part.put(&place.ty, whole, part.number(), value)?;
                    self.put(at, place.ty.coerce(whole)?);
                    return Ok(());
                }
                found = Some((at, place.ty.clone()));
            }
        }
        let Some((at, ty)) = found else {
            return Err(format!("there is no variable {path}"));
        };
        if ty.is_reference() {
            return Err(format!(
                "{path} is a reference: the program sets what it refers to"
            ));
        }
        self.put(at, ty.coerce(value)?);
        Ok(())
    }

    /// Stores a value in a cell, and what shares its bytes takes it.
    fn put(&mut self, at: usize, value: Value) {
        self.cells[at] = value;
        self.code
            .share(&self.code.overlaps, 0, &mut self.cells, at, 1);
    }

    /// The global variables other machines may share: name as spelled, and type. Where several
    /// resources have one of the same name, that of the resource is in front, `Cpu1.own`.
    pub fn globals(&self) -> Vec<(String, Type)> {
        { self.code.globals.iter() }
            .filter(|var| var.is_own() && is_portable(&var.ty))
            .map(|var| (var.label.clone(), var.ty.clone()))
            .collect()
    }

    /// Where the global variable `name`, in upper case, or a member of one (`PUMP.SPEED`) is,
    /// and its type, if another machine may share it: one of elementary values, or an array of
    /// them.
    pub fn global(&self, name: &str) -> Option<(usize, Type)> {
        let mut globals = self.code.globals.iter().filter(|var| var.is_own());
        let (var, rest) = globals.find_map(|var| {
            let rest = name.strip_prefix(&var.name)?;
            (rest.is_empty() || rest.starts_with('.')).then_some((var, rest))
        })?;
        let (mut at, mut ty) = (var.offset, var.ty.clone());
        for field in rest.split('.').skip(1) {
            let (offset, inner) = self.code.member(&ty, field)?;
            at += offset;
            ty = inner;
        }
        is_portable(&ty).then_some((at, ty))
    }

    /// The cell and type of the element `path` leads to, in what [`Machine::global`] found.
    fn global_cell<'t>(
        &self,
        at: usize,
        ty: &'t Type,
        path: &[usize],
    ) -> Option<(usize, &'t Type)> {
        let (mut at, mut ty) = (at, ty);
        for &number in path {
            let Type::Array { len, elem, .. } = ty else {
                return None;
            };
            if number >= *len {
                return None;
            }
            at += number * self.code.size(elem);
            ty = elem;
        }
        Some((at, ty))
    }

    /// The value of what [`Machine::global`] found at `at`, of type `ty`, or of the element of
    /// it `path` leads to.
    pub fn load_global(&self, at: usize, ty: &Type, path: &[usize]) -> Value {
        match self.global_cell(at, ty, path) {
            Some((at, ty @ Type::Array { .. })) => self.code.gather(ty, &self.cells, at),
            Some((at, _)) => self.cells.get(at).cloned().unwrap_or_default(),
            None => Value::default(),
        }
    }

    /// Stores a value in what [`Machine::global`] found at `at`, of type `ty`, or in the element
    /// of it `path` leads to. What does not fit the variable's type is dropped.
    pub fn store_global(&mut self, at: usize, ty: &Type, path: &[usize], value: Value) {
        let Some((at, ty)) = self.global_cell(at, ty, path) else {
            return;
        };
        let ty = ty.clone();
        if let Ok(value) = ty.coerce(value) {
            match ty {
                Type::Array { .. } => {
                    let size = self.code.size(&ty);
                    self.code.spread(&ty, value, &mut self.cells, at);
                    self.code
                        .share(&self.code.overlaps, 0, &mut self.cells, at, size);
                }
                _ => self.put(at, value),
            }
        }
    }
}
