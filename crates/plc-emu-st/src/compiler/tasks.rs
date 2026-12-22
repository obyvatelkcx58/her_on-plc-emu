use std::collections::{HashMap, HashSet};

use crate::{
    Error, Pos,
    ast::{Expr, PouKind, Resource, Unit},
    code::{Base, Call, Callee, Place, Program, Root},
    compiler::{Compiler, TaskOf, fixed_cell},
    machine::ProgramInfo,
    value::{Type, Value},
};

impl<'u> Compiler<'u, '_> {
    /// A program instance, or a function block, that a task runs.
    fn program(
        &self,
        name: String,
        pou: usize,
        at: usize,
        call: Call,
        (interval_ms, priority, single): TaskOf,
    ) -> Program {
        Program {
            info: ProgramInfo {
                name,
                program: self.code.pous[pou].label.clone(),
                interval_ms,
                priority,
                event: single.is_some(),
            },
            pou,
            at,
            call,
            is_block: false,
            keeps: false,
            single,
            interrupts: Vec::new(),
            resource: self.within,
            own: self.own(self.within),
        }
    }

    /// What a configuration says of the task of this name: one of the same resource, or one
    /// outside of the resources.
    fn task(
        &mut self,
        units: &[&'u Unit],
        of: &'u Resource,
        name: &str,
        pos: Pos,
    ) -> Result<TaskOf, Error> {
        let others = units
            .iter()
            .flat_map(|unit| &unit.resources)
            .filter(|other| other.name.is_empty() || other.name.eq_ignore_ascii_case(&of.name));
        let mut tasks = std::iter::once(of)
            .chain(others)
            .flat_map(|found| &found.tasks);
        let Some(task) = tasks.find(|known| known.name == name) else {
            return Err(self.error(pos, format!("there is no task {name}")));
        };
        let single = match &task.single {
            None | Some(Expr::Lit(Value::Bool(false), _)) => None,
            Some(expr) => {
                let (place, _) = self.place(expr)?;
                if place.value_type() != Type::Bool || !place.is_steady() {
                    return Err(self.error(expr.pos(), "SINGLE takes a variable of type BOOL"));
                }
                Some(place)
            }
        };
        Ok((task.interval_ms, task.priority, single))
    }

    /// `block WITH task` of a program instance whose variables begin at cell `at`: the task runs
    /// the function block's statements, and a program that calls it only passes its values.
    fn task_block(
        &mut self,
        instance: &str,
        pou: usize,
        at: usize,
        block: &Expr,
        task: TaskOf,
    ) -> Result<Program, Error> {
        let (place, _) = self.place_in(pou, at, block)?;
        let (Some(cell), Type::Fb(index)) = (fixed_cell(&place), &place.ty) else {
            return Err(self.error(
                block.pos(),
                format!("{block} WITH: a task runs a function block of the program"),
            ));
        };
        let index = *index;
        let vars = || self.code.pous.iter().flat_map(|pou| &pou.vars);
        let path = block.text(&|name, _| {
            let mut known = self.code.pous[pou].vars.iter().chain(vars());
            let known = known.find(|var| var.name == name);
            known.map_or(name, |var| var.label.as_str()).to_owned()
        });
        let home = Place::new(Base::Cell(Root::Global, cell), place.ty, block.pos());
        let call = Call::new(Callee::Block(home), block.pos());
        Ok(Program {
            is_block: true,
            ..self.program(format!("{instance}.{path}"), index, cell, call, task)
        })
    }

    /// The program instances: of the configuration, or else one of every program. Their
    /// variables come after the global ones, from cell `at` on: the cells of the memory.
    pub(super) fn programs(&mut self, units: &[&'u Unit], mut at: usize) -> Result<usize, Error> {
        let mut programs: Vec<Program> = Vec::new();
        let mut named: HashMap<String, HashSet<Option<usize>>> = HashMap::new();
        for found in units.iter().flat_map(|unit| &unit.resources) {
            for instance in &found.instances {
                let name = instance.name.to_uppercase();
                named
                    .entry(name)
                    .or_default()
                    .insert(self.resource(&found.name));
            }
        }
        let placed = units.iter().flat_map(|unit| {
            let of_resource =
                |found: &'u Resource| found.instances.iter().map(move |at| (found, at));
            { unit.resources.iter().flat_map(of_resource) }.map(|found| (*unit, found))
        });
        for (unit, (found, instance)) in placed {
            self.file = unit.file.clone();
            self.within = self.resource(&found.name);
            // Where resources have programs of the same name, theirs is in front of it.
            let others = &named[&instance.name.to_uppercase()];
            let name = match self.within.filter(|_| others.len() > 1) {
                Some(within) => format!("{}.{}", self.resources[within], instance.name),
                None => instance.name.clone(),
            };
            if programs
                .iter()
                .any(|known| known.info.name.eq_ignore_ascii_case(&name))
            {
                let problem = format!("the program {name} is declared twice");
                return Err(self.error(instance.pos, problem));
            }
            let Some(&pou) = self
                .pou_index
                .get(&instance.program)
                .filter(|pou| self.code.pous[**pou].kind == PouKind::Program)
            else {
                return Err(self.error(
                    instance.pos,
                    format!("there is no program {}", instance.program),
                ));
            };
            let task = match &instance.task {
                Some(task) => self.task(units, found, task, instance.pos)?,
                None => (None, None, None),
            };
            let home = Place::new(Base::Cell(Root::Global, at), Type::Fb(pou), instance.pos);
            let call = self.call(
                Callee::Block(home),
                &instance.name,
                &instance.args,
                instance.pos,
            )?;
            let mut program = self.program(name.clone(), pou, at, call, task);
            program.keeps = instance.retain == Some(true);
            programs.push(program);
            for (block, task) in &instance.blocks {
                let task = self.task(units, found, task, instance.pos)?;
                programs.push(self.task_block(&name, pou, at, block, task)?);
            }
            at += self.code.pous[pou].size;
        }
        self.within = None;
        if programs.is_empty() {
            for pou in 0..self.code.pous.len() {
                let found = &self.code.pous[pou];
                if found.kind != PouKind::Program {
                    continue;
                }
                let home = Place::new(Base::Cell(Root::Global, at), Type::Fb(pou), found.pos);
                let call = Call::new(Callee::Block(home), found.pos);
                programs.push(self.program(found.label.clone(), pou, at, call, (None, None, None)));
                at += found.size;
            }
        }
        // Of the programs due in a scan, those of one resource after those of another, the one of
        // the highest priority runs first; those of the same priority, and after them those of
        // none, in the order they are declared.
        let rank = |program: &Program| program.info.priority.unwrap_or(i64::MAX);
        programs.sort_by_key(|program| (program.resource, rank(program)));
        for index in 0..programs.len() {
            programs[index].interrupts = (0..programs.len())
                .filter(|&other| {
                    let task = &programs[other];
                    task.resource == programs[index].resource
                        && rank(task) < rank(&programs[index])
                        && (task.single.is_some() || task.info.interval_ms.is_some())
                })
                .collect();
        }
        self.code.programs = programs;
        self.code.memory = at;
        Ok(at)
    }
}
