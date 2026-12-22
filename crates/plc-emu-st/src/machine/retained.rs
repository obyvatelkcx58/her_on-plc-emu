use std::ops::Range;

use crate::{
    code::{Code, Program, Var},
    machine::Machine,
    value::{Type, Value},
};

/// Whether a value of this type means the same in another machine: one that shares a global
/// variable of it.
pub(super) fn is_portable(ty: &Type) -> bool {
    match ty {
        Type::Array { elem, .. } => is_portable(elem),
        ty => ty.is_elementary() && !ty.is_reference(),
    }
}

/// The cells of variables that a warm restart gives their initial values again. What says
/// neither `RETAIN` nor `NON_RETAIN` does as what it is in: `keeps`.
pub(super) fn forgotten(
    code: &Code,
    vars: &[Var],
    base: usize,
    keeps: bool,
    out: &mut Vec<Range<usize>>,
) {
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

impl Machine {
    /// The program instances, without the function blocks in them that a task of their own runs.
    pub(super) fn instances(&self) -> impl Iterator<Item = &Program> {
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
}
