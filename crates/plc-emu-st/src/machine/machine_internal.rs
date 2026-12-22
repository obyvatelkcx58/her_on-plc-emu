use crate::{
    Error, Pos,
    ast::Unit,
    code::Code,
    compiler,
    exec::{self, Exec, State},
    machine::{Host, Instructions, ProgramInfo, Resolver, Trigger, forgotten},
    value::Value,
};

/// How many loop turns and calls one scan may take before it counts as stuck.
const DEFAULT_BUDGET: u64 = 5_000_000;
/// How many variables [`Machine::variables`] lists at most.
pub(super) const WATCH_LIMIT: usize = 50_000;
/// How deep [`Machine::variables`] goes into the variables that `VAR_IN_OUT` links blocks to.
pub(super) const LINKS_DEEP: u32 = 8;

/// Programs ready to run, with their variables.
#[derive(Debug)]
pub struct Machine {
    pub(super) code: Code,
    pub(super) cells: Vec<Value>,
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
}
