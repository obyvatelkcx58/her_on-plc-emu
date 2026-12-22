use crate::{
    Error,
    ast::{
        Access, AccessPath, Arg, ArrayInit, At, Edge, Expr, Init, TypeDecl, TypeKind, TypeRef,
        Unit, VarBlock, VarClass, VarDecl,
    },
    lexer::Tok,
    parser::{Parser, RESERVED},
    value::Value,
};

impl<'a> Parser<'a> {
    /// The `VAR` blocks at the head of a program; its `VAR_GLOBAL` ones go to the unit, and its
    /// `VAR_ACCESS` to `shared`.
    pub(super) fn var_blocks(
        &mut self,
        unit: &mut Unit,
        shared: &mut Vec<AccessPath>,
    ) -> Result<Vec<VarBlock>, Error> {
        let mut blocks = Vec::new();
        while let Tok::Word(word) = self.peek() {
            if !word.starts_with("VAR") || !RESERVED.contains(&word.as_str()) {
                break;
            }
            if self.eat_word("VAR_ACCESS") {
                while !self.eat_word("END_VAR") {
                    shared.push(self.access_path()?);
                }
                continue;
            }
            let block = self.var_block()?;
            if block.class == VarClass::Global {
                unit.globals.push(block);
            } else {
                blocks.push(block);
            }
        }
        Ok(blocks)
    }

    pub(super) fn var_block(&mut self) -> Result<VarBlock, Error> {
        let class = match self.next() {
            Tok::Word(word) => match word.as_str() {
                "VAR" => VarClass::Local,
                "VAR_INPUT" => VarClass::Input,
                "VAR_OUTPUT" => VarClass::Output,
                "VAR_IN_OUT" => VarClass::InOut,
                "VAR_TEMP" => VarClass::Temp,
                "VAR_EXTERNAL" => VarClass::External,
                "VAR_GLOBAL" => VarClass::Global,
                other => return Err(self.error(format!("{other} blocks are not supported"))),
            },
            other => return Err(self.error(format!("expected VAR, found {}", other.describe()))),
        };
        let (mut constant, mut retain) = (false, None);
        let mut access = Access::Public;
        loop {
            if self.eat_word("CONSTANT") {
                constant = true;
            } else if self.eat_word("RETAIN") || self.eat_word("PERSISTENT") {
                retain = Some(true);
            } else if self.eat_word("NON_RETAIN") {
                retain = Some(false);
            } else if let Some(found) = self.access() {
                access = found;
            } else {
                break;
            }
        }
        let mut vars = Vec::new();
        while !self.eat_word("END_VAR") {
            if matches!(self.peek(), Tok::Eof) {
                return Err(self.error("END_VAR is missing"));
            }
            vars.extend(self.var_decls(false)?);
        }
        Ok(VarBlock {
            class,
            constant,
            retain,
            access,
            vars,
        })
    }

    /// `a, b : INT := 5;`, `c AT %MW10 : INT;` or `AT %MW10 : INT;`, whose name is its address;
    /// `in_struct`, members of a structure, which may say where they are in it: `AT %B2`,
    /// `AT %X3.0`.
    fn var_decls(&mut self, in_struct: bool) -> Result<Vec<VarDecl>, Error> {
        let pos = self.pos();
        let mut names = Vec::new();
        if in_struct || !self.is_word("AT") {
            names.push(self.name()?);
            while self.eat(&Tok::Comma) {
                names.push(self.name()?);
            }
        }
        let at = if self.eat_word("AT") {
            match self.next() {
                Tok::Direct(direct) => {
                    if names.is_empty() {
                        names.push((direct.to_string(), direct.to_string(), pos));
                    }
                    Some(At::Direct(direct))
                }
                Tok::OpenDirect(location) if !names.is_empty() => Some(At::Open(location)),
                Tok::Part(bits, number) if in_struct => {
                    Some(At::Within(self.offset(bits, number)?))
                }
                other => {
                    return Err(self.error(format!(
                        "AT takes a direct address such as %MW100, not {}",
                        other.describe()
                    )));
                }
            }
        } else {
            None
        };
        if at.is_some() && names.len() > 1 {
            return Err(self.error("one address cannot hold several variables"));
        }
        self.expect(Tok::Colon)?;
        let ty = self.type_ref()?;
        let edge = if self.eat_word("R_EDGE") {
            Some(Edge::Rising)
        } else if self.eat_word("F_EDGE") {
            Some(Edge::Falling)
        } else {
            None
        };
        let init = self.initial()?;
        self.expect(Tok::Semi)?;
        Ok(names
            .into_iter()
            .map(|(name, label, pos)| VarDecl {
                name,
                label,
                ty: ty.clone(),
                init: init.clone(),
                at: at.clone(),
                edge,
                pos,
            })
            .collect())
    }

    /// The bits before the place `%B2`, `%X3.0` in a structure: part `number` of so many bits, or
    /// bit 0 of byte 3.
    fn offset(&mut self, bits: u8, number: u32) -> Result<u32, Error> {
        let bit = match (self.peek(), self.peek_at(1)) {
            (Tok::Dot, Tok::Int(bit @ 0..=7)) if bits == 1 => Some(*bit as u32),
            _ => None,
        };
        let offset = match bit {
            Some(bit) => {
                self.next();
                self.next();
                number.checked_mul(8).and_then(|at| at.checked_add(bit))
            }
            None => number.checked_mul(bits.into()),
        };
        offset.ok_or_else(|| self.error("no structure is as long as that"))
    }

    /// `:= value`, or `REF= variable` of a `REFERENCE TO`, if either comes.
    pub(super) fn initial(&mut self) -> Result<Option<Init>, Error> {
        if self.eat(&Tok::Assign) {
            return self.init().map(Some);
        }
        let pos = self.pos();
        if !self.eat_refers() {
            return Ok(None);
        }
        let arg = Arg {
            name: None,
            output: false,
            negated: false,
            value: Some(self.expr()?),
            pos,
        };
        let function = Expr::Name("REF".into(), pos);
        Ok(Some(Init::Value(Expr::Call(
            Box::new(function),
            vec![arg],
            pos,
        ))))
    }

    /// `REF=`
    pub(super) fn eat_refers(&mut self) -> bool {
        let found = self.is_word("REF") && *self.peek_at(1) == Tok::Eq;
        if found {
            self.next();
            self.next();
        }
        found
    }

    pub(super) fn type_ref(&mut self) -> Result<TypeRef, Error> {
        if self.eat_word("ARRAY") {
            self.expect(Tok::LBracket)?;
            if self.eat(&Tok::Star) {
                let mut count = 1;
                while self.eat(&Tok::Comma) {
                    self.expect(Tok::Star)?;
                    count += 1;
                }
                self.expect(Tok::RBracket)?;
                self.expect_word("OF")?;
                return Ok(TypeRef::Open(count, Box::new(self.type_ref()?)));
            }
            let mut dims = Vec::new();
            loop {
                let low = self.expr()?;
                self.expect(Tok::DotDot)?;
                dims.push((low, self.expr()?));
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(Tok::RBracket)?;
            self.expect_word("OF")?;
            return Ok(TypeRef::Array(dims, Box::new(self.type_ref()?)));
        }
        if self.eat_word("REF_TO") {
            return Ok(TypeRef::Ref(Box::new(self.type_ref()?)));
        }
        if matches!(self.peek_at(1), Tok::Word(to) if to == "TO") {
            if self.eat_word("POINTER") {
                self.next();
                return Ok(TypeRef::Ref(Box::new(self.type_ref()?)));
            }
            if self.eat_word("REFERENCE") {
                self.next();
                return Ok(TypeRef::Alias(Box::new(self.type_ref()?)));
            }
        }
        let (name, pos) = self.full_name()?;
        // STRING[80] and STRING(80) say a length, INT(0..100) a range.
        let close = match (self.peek(), self.peek_at(1), self.peek_at(2)) {
            (Tok::LBracket, ..) => Tok::RBracket,
            // The names of some of its values follow: DWORD (RED := 16#FF0000).
            (Tok::LParen, Tok::Word(_), Tok::Assign) => return Ok(TypeRef::Named(name, pos)),
            (Tok::LParen, ..) => Tok::RParen,
            _ => return Ok(TypeRef::Named(name, pos)),
        };
        self.next();
        let first = Box::new(self.expr()?);
        let last = if self.eat(&Tok::DotDot) {
            Some(Box::new(self.expr()?))
        } else {
            None
        };
        self.expect(close)?;
        Ok(match last {
            Some(last) => TypeRef::Subrange(name, first, last, pos),
            None => TypeRef::Sized(name, first, pos),
        })
    }

    fn init(&mut self) -> Result<Init, Error> {
        if self.eat(&Tok::LBracket) {
            return Ok(Init::Array(self.array_items(&Tok::RBracket)?));
        }
        let fields = matches!(self.peek(), Tok::LParen)
            && matches!(self.peek_at(1), Tok::Word(_))
            && matches!(self.peek_at(2), Tok::Assign);
        if fields {
            self.next();
            let mut fields = Vec::new();
            loop {
                let (name, _, pos) = self.name()?;
                self.expect(Tok::Assign)?;
                fields.push((name, self.init()?, pos));
                if !self.eat(&Tok::Comma) {
                    break;
                }
            }
            self.expect(Tok::RParen)?;
            return Ok(Init::Struct(fields));
        }
        Ok(Init::Value(self.expr()?))
    }

    fn array_items(&mut self, close: &Tok) -> Result<Vec<ArrayInit>, Error> {
        let mut items = Vec::new();
        if self.eat(close) {
            return Ok(items);
        }
        loop {
            // 3(0), and N(0) with a constant N, which the compiler tells from a call: the items
            // in the brackets, so many times over.
            if let (Tok::Int(count), Tok::LParen) = (self.peek(), self.peek_at(1)) {
                let count = Expr::Lit(Value::Int(*count), self.pos());
                self.next();
                // 50(PT := T#100ms): a structure, so many times over.
                let group = if matches!(
                    (self.peek_at(1), self.peek_at(2)),
                    (Tok::Word(_), Tok::Assign)
                ) {
                    vec![ArrayInit::One(self.init()?)]
                } else {
                    self.next();
                    self.array_items(&Tok::RParen)?
                };
                items.push(ArrayInit::Repeat(count, group));
            } else {
                items.push(ArrayInit::One(self.init()?));
            }
            if self.eat(close) {
                return Ok(items);
            }
            self.expect(Tok::Comma)?;
        }
    }

    pub(super) fn types(&mut self, unit: &mut Unit) -> Result<(), Error> {
        self.next();
        let internal = self.eat_clause("INTERNAL");
        while !self.eat_word("END_TYPE") {
            let (name, _, pos) = self.name()?;
            let name = self.in_namespace(&name);
            if internal {
                unit.internal.push(name.clone());
            }
            self.expect(Tok::Colon)?;
            let kind = if self.eat_word("STRUCT") {
                let overlap = self.eat_clause("OVERLAP");
                let mut fields = Vec::new();
                while !self.eat_word("END_STRUCT") {
                    if matches!(self.peek(), Tok::Eof) {
                        return Err(self.error("END_STRUCT is missing"));
                    }
                    fields.extend(self.var_decls(true)?);
                }
                if overlap {
                    TypeKind::Overlap(fields)
                } else {
                    TypeKind::Struct(fields)
                }
            } else if self.eat(&Tok::LParen) {
                let mut values = Vec::new();
                loop {
                    let (value, _, _) = self.name()?;
                    let number = if self.eat(&Tok::Assign) {
                        Some(self.expr()?)
                    } else {
                        None
                    };
                    values.push((value, number));
                    if !self.eat(&Tok::Comma) {
                        break;
                    }
                }
                self.expect(Tok::RParen)?;
                let base = if matches!(self.peek(), Tok::Word(_)) && !self.is_word("END_TYPE") {
                    Some(self.type_ref()?)
                } else {
                    None
                };
                TypeKind::Enum {
                    values,
                    base,
                    default: self.default_value()?,
                }
            } else {
                let ty = self.type_ref()?;
                if self.eat(&Tok::LParen) {
                    let mut values = Vec::new();
                    loop {
                        let (value, _, _) = self.name()?;
                        self.expect(Tok::Assign)?;
                        values.push((value, self.expr()?));
                        if !self.eat(&Tok::Comma) {
                            break;
                        }
                    }
                    self.expect(Tok::RParen)?;
                    TypeKind::Named(ty, values, self.default_value()?)
                } else {
                    TypeKind::Alias(ty, self.initial()?)
                }
            };
            unit.types.push(TypeDecl {
                name,
                kind,
                pos,
                scope: self.scope.clone(),
            });
            self.eat(&Tok::Semi);
        }
        self.eat(&Tok::Semi);
        Ok(())
    }

    /// `:= B` after the values of an enumeration.
    fn default_value(&mut self) -> Result<Option<Expr>, Error> {
        if self.eat(&Tok::Assign) {
            self.expr().map(Some)
        } else {
            Ok(None)
        }
    }
}
