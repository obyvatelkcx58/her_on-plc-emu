use crate::{
    Pos,
    code::Code,
    exec::{Fault, Frame, Here, State, edge},
    machine::{Host, Instructions, Trigger},
    value::Value,
};

/// How deep calls may nest.
pub(super) const DEPTH_LIMIT: u32 = 64;
/// The instructions a standard function block's body counts for.
pub(super) const STD_FB_INSTRUCTIONS: u64 = 4;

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
    pub(super) frames: Vec<Frame>,
    /// The time of this run: it stands still while the program runs.
    pub(super) now_ms: i64,
    /// The seconds since the program's run before.
    pub(super) dt: f64,
    budget: u64,
    pub(super) depth: u32,
    pub(super) here: Here,
    /// Where the resource's cells for [`Base::Own`](crate::code::Base::Own) begin.
    pub own: usize,
    /// The program that runs, if one does.
    pub(super) program: Option<usize>,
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
    pub(super) fn interrupt(&mut self, program: usize) -> Result<(), Fault> {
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

    pub(super) fn tick(&mut self, pos: Pos) -> Result<(), Fault> {
        if self.budget == 0 {
            return Err(Fault::new(
                pos,
                "the scan does not end: a loop that never stops?",
            ));
        }
        self.budget -= 1;
        Ok(())
    }
}
