use crate::{
    Error,
    code::{Code, Var},
    compiler::{Compiler, Stage},
    value::{Type, Value},
};

impl<'u, 'r> Compiler<'u, 'r> {
    /// Gives the variables of every structure and POU their cells, and the global ones theirs
    /// from the first cell of the memory on: how many cells the global ones take.
    pub fn lay_out(&mut self) -> Result<usize, Error> {
        self.sizing = (
            vec![Stage::Todo; self.code.structs.len()],
            vec![Stage::Todo; self.code.pous.len()],
        );
        for index in 0..self.code.structs.len() {
            self.measure(&Type::Struct(index))?;
        }
        for index in 0..self.code.pous.len() {
            self.measure(&Type::Fb(index))?;
        }
        let mut globals = std::mem::take(&mut self.code.globals);
        let size = self.place_vars(&mut globals, 0);
        self.code.globals = globals;
        self.owns = size?;
        Ok(self.own(Some(self.resources.len())))
    }

    /// The first of the cells for [`Base::Own`](crate::code::Base::Own) that a resource has.
    pub(super) fn own(&self, resource: Option<usize>) -> usize {
        self.owns + resource.unwrap_or(0) * self.repeated.len()
    }

    fn measure(&mut self, ty: &Type) -> Result<usize, Error> {
        Ok(match ty {
            Type::Array { len, elem, .. } => len * self.measure(elem)?,
            Type::Struct(index) => match self.sizing.0[*index] {
                Stage::Done => self.code.structs[*index].size,
                Stage::Busy => {
                    let found = &self.code.structs[*index];
                    let message = format!("{} contains itself", found.name);
                    return Err(Error::new(&found.file, found.pos, message));
                }
                Stage::Todo => {
                    self.sizing.0[*index] = Stage::Busy;
                    let mut fields = std::mem::take(&mut self.code.structs[*index].fields);
                    let size = self.place_vars(&mut fields, 0);
                    self.code.structs[*index].fields = fields;
                    self.code.structs[*index].size = size?.max(1);
                    self.sizing.0[*index] = Stage::Done;
                    self.code.structs[*index].size
                }
            },
            Type::Fb(index) => match self.sizing.1[*index] {
                Stage::Done => self.code.pous[*index].size,
                Stage::Busy => {
                    let pou = &self.code.pous[*index];
                    return Err(Error::new(
                        &pou.file,
                        pou.pos,
                        format!("{} contains itself", pou.label),
                    ));
                }
                Stage::Todo => {
                    self.sizing.1[*index] = Stage::Busy;
                    let mut vars = std::mem::take(&mut self.code.pous[*index].vars);
                    let size = self.place_vars(&mut vars, 0);
                    self.code.pous[*index].vars = vars;
                    // A cell even for a block without variables: two of them are two objects.
                    self.code.pous[*index].size = size?.max(1);
                    self.sizing.1[*index] = Stage::Done;
                    self.code.pous[*index].size
                }
            },
            other => self.code.size(other),
        })
    }

    /// Puts variables one after another from a cell on: the cell after the last one.
    fn place_vars(&mut self, vars: &mut [Var], mut at: usize) -> Result<usize, Error> {
        for var in vars {
            at += usize::from(var.is_linked());
            var.offset = at;
            at += self.measure(&var.ty)?;
        }
        Ok(at)
    }

    /// The cells of a POU's variables before its first call.
    pub fn template(&mut self, index: usize) -> Result<Vec<Value>, Error> {
        let pos = self.code.pous[index].pos;
        let values = self.frame(index, pos)?;
        let mut cells = vec![Value::Bool(false); self.code.pous[index].size];
        let pou = &self.code.pous[index];
        self.code.spread_vars(&pou.vars, values, &mut cells, 0);
        Ok(cells)
    }
}

/// Of the types in `ty`, the function blocks.
pub(super) fn blocks_in(code: &Code, ty: &Type, out: &mut Vec<usize>) {
    match ty {
        Type::Array { elem, .. } => blocks_in(code, elem, out),
        Type::Struct(index) => {
            for field in &code.structs[*index].fields {
                blocks_in(code, &field.ty, out);
            }
        }
        Type::Fb(index) => out.push(*index),
        _ => {}
    }
}
