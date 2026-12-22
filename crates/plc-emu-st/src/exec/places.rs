use crate::{
    Pos,
    code::{Base, Ir, Link, Part, Place, Root, Step},
    exec::{Exec, Fault, Frame, Located, Spot},
    value::{Address, Reference, Type, Value},
};

/// Whether a value of this type takes more than one cell, or a structure or block's.
pub(super) fn is_composite(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Array { .. } | Type::Struct(_) | Type::Fb(_) | Type::StdFb(_)
    )
}

pub(super) fn at_cell(cell: usize) -> Located {
    Located {
        spot: Spot::Cell(cell),
        class: None,
        range: None,
    }
}

impl<'a> Exec<'a> {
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
    pub(super) fn is_alive(&self, reference: &Reference) -> bool {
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
    pub(super) fn locate(&mut self, place: &Place) -> Result<Located, Fault> {
        let pos = place.pos;
        let mut at = match &place.base {
            Base::Cell(Root::Global, offset) => at_cell(*offset),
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
            Base::Own(number) => {
                let value = self.cells.get(self.own + number).cloned();
                self.follow(&value.unwrap_or_default(), pos)?
            }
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
    pub(super) fn read_cell(&mut self, at: &Located, pos: Pos) -> Result<Value, Fault> {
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
    pub(super) fn read(&mut self, at: &Located, ty: &Type, pos: Pos) -> Result<Value, Fault> {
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

    pub(super) fn write(
        &mut self,
        at: &Located,
        ty: &Type,
        value: Value,
        pos: Pos,
    ) -> Result<(), Fault> {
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

    pub(super) fn load(&mut self, place: &Place) -> Result<Value, Fault> {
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
    pub(super) fn part_of(&mut self, value: Value, place: &Place) -> Result<Value, Fault> {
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

    pub(super) fn store(&mut self, place: &Place, value: Value) -> Result<(), Fault> {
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
    pub(super) fn reference(&self, at: Located, ty: &Type) -> Value {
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

    pub(super) fn refer(&mut self, place: &Place) -> Result<Value, Fault> {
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
}
