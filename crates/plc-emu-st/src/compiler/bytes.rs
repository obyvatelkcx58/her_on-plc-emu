use crate::{
    Error, Pos,
    code::{Code, Leaf, Var},
    compiler::{Compiler, Layout},
    value::{Coding, Type},
};

impl<'u, 'r> Compiler<'u, 'r> {
    /// The size of a value of type `ty` on a controller, in bytes, and the bytes it is aligned
    /// to.
    pub(super) fn bytes(&self, ty: &Type, pos: Pos) -> Result<(usize, usize), Error> {
        if let Some(size) = ty.bytes() {
            let align = match ty {
                Type::Str(text) if text.coding == Coding::Utf16 => 2,
                Type::Str(_) => 1,
                _ => size,
            };
            return Ok((size, align));
        }
        Ok(match ty {
            Type::Enum(index) => self.bytes(&self.namings[*index].kept, pos)?,
            Type::Array { len, elem, .. } => {
                let (size, align) = self.bytes(elem, pos)?;
                (len * size, align)
            }
            Type::Struct(index) => {
                let layout = self.layout(*index, pos)?;
                (layout.size, layout.align)
            }
            Type::Str(_) => {
                return Err(self.error(
                    pos,
                    format!(
                        "the size of {} without a length is the controller's: the emulator \
                         keeps its text, not its bytes",
                        self.name_of(ty)
                    ),
                ));
            }
            _ => {
                return Err(self.error(
                    pos,
                    format!(
                        "the size of {} is the controller's: the emulator keeps its values, not \
                         its bytes",
                        self.name_of(ty)
                    ),
                ));
            }
        })
    }

    /// Where the members of a structure are on a controller: at the places its declaration gives
    /// them; otherwise one after another, or with `OVERLAP` all at its start.
    fn layout(&self, index: usize, pos: Pos) -> Result<Layout, Error> {
        let found = &self.code.structs[index];
        let is_placed = found.overlap || found.within.iter().any(Option::is_some);
        let mut layout = Layout {
            members: Vec::with_capacity(found.fields.len()),
            size: 0,
            align: 1,
        };
        for (field, within) in found.fields.iter().zip(&found.within) {
            let (size, align) = self.bytes(&field.ty, pos)?;
            let bits = match (&field.ty, within) {
                (Type::Bool, Some(_)) => 1,
                _ => size * 8,
            };
            let first = match within {
                Some(within) => *within as usize,
                None if found.overlap => 0,
                None => layout.size.next_multiple_of(align) * 8,
            };
            layout.members.push((first, bits));
            layout.size = layout.size.max((first + bits).div_ceil(8));
            if !is_placed {
                layout.align = layout.align.max(align);
            }
        }
        layout.size = layout.size.next_multiple_of(layout.align);
        Ok(layout)
    }

    /// The single values in a value of type `ty` that begins at a cell and at a bit of a
    /// structure with `OVERLAP`.
    fn leaves(
        &self,
        ty: &Type,
        cell: usize,
        (bit, bits): (usize, usize),
        pos: Pos,
        out: &mut Vec<Leaf>,
    ) -> Result<(), Error> {
        match ty {
            Type::Enum(index) => {
                self.leaves(&self.namings[*index].kept, cell, (bit, bits), pos, out)?;
            }
            Type::Array { len, elem, .. } => {
                let (size, cells) = (self.bytes(elem, pos)?.0 * 8, self.code.size(elem));
                for number in 0..*len {
                    let bit = bit + number * size;
                    self.leaves(elem, cell + number * cells, (bit, size), pos, out)?;
                }
            }
            Type::Struct(index) => {
                let members = self.layout(*index, pos)?.members;
                for (field, (at, bits)) in self.code.structs[*index].fields.iter().zip(members) {
                    if field.open.is_some() {
                        return Err(self.error(pos, "a member AT %I* shares no bytes: OVERLAP"));
                    }
                    self.leaves(&field.ty, cell + field.offset, (bit + at, bits), pos, out)?;
                }
            }
            _ if ty.is_reference() || matches!(ty, Type::Str(_)) || ty.bytes().is_none() => {
                return Err(self.error(
                    pos,
                    format!(
                        "{} shares its bytes with nothing: OVERLAP",
                        self.name_of(ty)
                    ),
                ));
            }
            _ => out.push(Leaf {
                cell,
                ty: ty.unlimited(),
                bit,
                bits,
            }),
        }
        Ok(())
    }

    /// Finds what shares its bytes in the structures with `OVERLAP`, and whether the members of
    /// the others keep to their own.
    pub fn share_bytes(&mut self) -> Result<(), Error> {
        for index in 0..self.code.structs.len() {
            let found = &self.code.structs[index];
            self.file = found.file.clone();
            if found.overlap {
                let mut leaves = Vec::new();
                self.leaves(&Type::Struct(index), 0, (0, 0), found.pos, &mut leaves)?;
                self.code.structs[index].leaves = leaves;
                continue;
            }
            // A member whose size is the controller's may be as long as it likes.
            let Ok(layout) = self.layout(index, found.pos) else {
                continue;
            };
            let mut members: Vec<((usize, usize), &Var)> =
                layout.members.into_iter().zip(&found.fields).collect();
            members.sort_by_key(|((bit, _), _)| *bit);
            for pair in members.windows(2) {
                let (((bit, bits), first), ((next, _), second)) = (pair[0], pair[1]);
                if bit + bits > next {
                    return Err(self.error(
                        found.pos,
                        format!(
                            "{}: {} and {} share bytes, which STRUCT OVERLAP allows",
                            found.name, first.label, second.label
                        ),
                    ));
                }
            }
        }
        Ok(())
    }
}

/// The structures with `OVERLAP` in variables of what begins at cell `base`, but for those in
/// another such one: the first cell of each, and its number.
pub(super) fn overlaps_in_vars(
    code: &Code,
    vars: &[Var],
    base: usize,
    out: &mut Vec<(usize, usize)>,
) {
    for var in vars.iter().filter(|var| var.is_own()) {
        overlaps_in(code, &var.ty, base + var.offset, out);
    }
}

fn overlaps_in(code: &Code, ty: &Type, at: usize, out: &mut Vec<(usize, usize)>) {
    match ty {
        Type::Array { len, elem, .. } if !elem.is_elementary() => {
            let size = code.size(elem);
            for number in 0..*len {
                overlaps_in(code, elem, at + number * size, out);
            }
        }
        Type::Struct(index) if code.structs[*index].overlap => out.push((at, *index)),
        Type::Struct(index) => overlaps_in_vars(code, &code.structs[*index].fields, at, out),
        Type::Fb(index) => overlaps_in_vars(code, &code.pous[*index].vars, at, out),
        _ => {}
    }
}
