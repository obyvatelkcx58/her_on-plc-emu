use crate::{
    Error, Pos,
    ast::{
        Access, Language, Pou, PouKind, Side, Source, Stmt, TypeRef, Unit, VarBlock, VarClass,
        VarDecl,
    },
    il,
    lexer::Tok,
    parser::{MEMBERS, Parser},
};

impl<'a> Parser<'a> {
    /// `name` as a name of the namespace being read.
    pub(super) fn in_namespace(&self, name: &str) -> String {
        match self.scope.namespace.as_str() {
            "" => name.to_owned(),
            namespace => format!("{namespace}.{name}"),
        }
    }

    pub(super) fn unit(&mut self) -> Result<Unit, Error> {
        let mut unit = Unit {
            file: self.file.to_owned(),
            ..Unit::default()
        };
        loop {
            if self.element(&mut unit)? {
                continue;
            }
            let word = match self.peek() {
                Tok::Eof => {
                    unit.asserts = std::mem::take(&mut self.asserts);
                    return Ok(unit);
                }
                Tok::Word(word) => word.clone(),
                _ => String::new(),
            };
            match word.as_str() {
                "PROGRAM" => {
                    let pou = self.pou(&mut unit, None)?;
                    unit.pous.push(pou);
                }
                "VAR_GLOBAL" => {
                    let block = self.var_block()?;
                    unit.globals.push(block);
                }
                "CONFIGURATION" => self.configuration(&mut unit)?,
                word if MEMBERS.contains(&word) && self.is_clause(word) => {
                    return Err(self.out_of_place(word));
                }
                _ => {
                    let pou = self.bare(&mut unit)?;
                    unit.pous.push(pou);
                }
            }
        }
    }

    /// Reads what may stand in a namespace as well as outside of any; `false` when something else
    /// comes.
    fn element(&mut self, unit: &mut Unit) -> Result<bool, Error> {
        let word = match self.peek() {
            Tok::Semi => {
                self.next();
                return Ok(true);
            }
            Tok::Word(word) => word.clone(),
            _ => return Ok(false),
        };
        match word.as_str() {
            "FUNCTION_BLOCK" | "FUNCTION" => {
                let pou = self.pou(unit, None)?;
                unit.pous.push(pou);
            }
            "CLASS" | "INTERFACE" if self.is_clause(&word) => {
                let pou = self.pou(unit, None)?;
                unit.pous.push(pou);
            }
            "TYPE" => self.types(unit)?,
            "USING" if self.is_clause("USING") => self.using()?,
            "NAMESPACE" if self.is_clause("NAMESPACE") => {
                self.next();
                let internal = self.eat_clause("INTERNAL");
                let (name, _) = self.full_name()?;
                let mut inner = self.scope.clone();
                inner.namespace = self.in_namespace(&name);
                if internal {
                    unit.internal.push(inner.namespace.clone());
                }
                let outer = std::mem::replace(&mut self.scope, inner);
                while self.element(unit)? {}
                if !self.eat_word("END_NAMESPACE") {
                    return Err(self.error(format!(
                        "expected END_NAMESPACE, found {}: a namespace holds types, functions, \
                         function blocks, classes and interfaces",
                        self.peek().describe()
                    )));
                }
                self.scope = outer;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// `USING PLANT, PLANT.PUMPS;`
    fn using(&mut self) -> Result<(), Error> {
        self.next();
        let names = self.full_names()?;
        self.scope.using.extend(names);
        self.expect(Tok::Semi)
    }

    fn out_of_place(&self, word: &str) -> Error {
        self.error(match word {
            "PROPERTY" => {
                "a property is written as its sides, PROPERTY_GET and PROPERTY_SET".into()
            }
            "ACTION" => "an ACTION belongs to a chart, after its steps: a METHOD does the same \
                         elsewhere"
                .into(),
            _ => format!(
                "{word} belongs to a function block, a class or an interface: it is declared \
                 between its variables and its statements, or after these"
            ),
        })
    }

    /// Statements without a `PROGRAM` around them: a program named after the file.
    fn bare(&mut self, unit: &mut Unit) -> Result<Pou, Error> {
        let pos = self.pos();
        let stem = std::path::Path::new(self.file)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut label: String = stem
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { '_' })
            .collect();
        if label.is_empty() || label.starts_with(|c: char| c.is_ascii_digit()) {
            label.insert_str(0, "PROGRAM_");
        }
        let mut shared = Vec::new();
        let mut blocks = self.var_blocks(unit, &mut shared)?;
        let from = self.pos();
        let (body, language) = if self.chart_ahead() {
            (self.chart(unit, &mut blocks)?, Language::Chart)
        } else {
            self.body(unit, None, None, &mut blocks)?
        };
        match self.peek() {
            Tok::Eof => {}
            other => return Err(self.error(format!("unexpected {}", other.describe()))),
        }
        let mut pou = self.empty_pou(PouKind::Program, pos);
        pou.name = label.to_uppercase();
        pou.label = label;
        pou.blocks = blocks;
        pou.shared = shared;
        pou.body = body;
        pou.source = Source {
            head: from,
            from,
            to: self.pos(),
            language,
        };
        Ok(pou)
    }

    fn empty_pou(&self, kind: PouKind, pos: Pos) -> Pou {
        Pou {
            kind,
            name: String::new(),
            label: String::new(),
            ret: None,
            blocks: Vec::new(),
            body: Vec::new(),
            source: Source::default(),
            pos,
            scope: self.scope.clone(),
            extends: Vec::new(),
            implements: Vec::new(),
            methods: Vec::new(),
            shared: Vec::new(),
            access: Access::Public,
            is_final: false,
            is_abstract: false,
            is_override: false,
            side: None,
        }
    }

    /// A program, a function block, a function, a class, an interface or a method; `class` is the
    /// function block or the class a method is of.
    fn pou(&mut self, unit: &mut Unit, class: Option<&Pou>) -> Result<Pou, Error> {
        let pos = self.pos();
        let word = match self.next() {
            Tok::Word(word) => word,
            _ => String::new(),
        };
        let kind = match word.as_str() {
            "PROGRAM" => PouKind::Program,
            "FUNCTION_BLOCK" => PouKind::FunctionBlock,
            "CLASS" => PouKind::Class,
            "INTERFACE" => PouKind::Interface,
            "METHOD" | "PROPERTY_GET" | "PROPERTY_SET" => PouKind::Method,
            _ => PouKind::Function,
        };
        let mut pou = self.empty_pou(kind, pos);
        pou.side = match word.as_str() {
            "PROPERTY_GET" => Some(Side::Get),
            "PROPERTY_SET" => Some(Side::Set),
            _ => None,
        };
        if matches!(
            kind,
            PouKind::FunctionBlock | PouKind::Class | PouKind::Method
        ) {
            self.modifiers(&mut pou);
        }
        if matches!(kind, PouKind::Function | PouKind::Interface) && self.eat_clause("INTERNAL") {
            pou.access = Access::Internal;
        }
        let (name, label, at) = self.name()?;
        pou.name = if kind == PouKind::Method {
            name.clone()
        } else {
            self.in_namespace(&name)
        };
        if kind != PouKind::Method && pou.access == Access::Internal {
            unit.internal.push(pou.name.clone());
        }
        pou.label = label;
        self.uses(&mut pou)?;
        if self.eat_clause("EXTENDS") {
            pou.extends = self.full_names()?;
        }
        if self.eat_clause("IMPLEMENTS") {
            pou.implements = self.full_names()?;
        }
        let returns = matches!(kind, PouKind::Function | PouKind::Method);
        if returns && self.eat(&Tok::Colon) {
            pou.ret = Some(self.type_ref()?);
            self.uses(&mut pou)?;
        } else if pou.side.is_some() {
            self.expect(Tok::Colon)?;
        }
        self.eat(&Tok::Semi);
        pou.blocks = self.var_blocks(unit, &mut pou.shared)?;
        if !pou.shared.is_empty() && kind != PouKind::Program {
            let pos = pou.shared[0].pos;
            let message = "VAR_ACCESS is for a program or a configuration";
            return Err(Error::new(self.file, pos, message));
        }
        if pou.side == Some(Side::Set)
            && let Some(ty) = pou.ret.take()
        {
            let value = VarDecl {
                name: name.clone(),
                label: pou.label.clone(),
                ty,
                init: None,
                at: None,
                edge: None,
                pos: at,
            };
            pou.blocks.insert(
                0,
                VarBlock {
                    class: VarClass::Input,
                    constant: false,
                    retain: None,
                    access: Access::Public,
                    vars: vec![value],
                },
            );
        }
        pou.source.head = self.pos();
        // Siemens SCL puts BEGIN between the variables and the statements.
        self.eat_word("BEGIN");
        pou.source.from = self.pos();
        pou.source.to = self.pos();
        let mut body = None;
        loop {
            let word = match self.peek() {
                Tok::Word(word) => word.clone(),
                _ => String::new(),
            };
            if MEMBERS.contains(&word.as_str()) && self.is_clause(&word) {
                if returns || matches!(word.as_str(), "PROPERTY" | "ACTION") {
                    return Err(self.out_of_place(&word));
                }
                let method = self.pou(unit, Some(&pou))?;
                pou.methods.push(method);
            } else if body.is_none() && !matches!(kind, PouKind::Class | PouKind::Interface) {
                if self.chart_ahead() {
                    if returns {
                        return Err(self.error(
                            "a function or a method remembers nothing of the call before, so it \
                             cannot be a chart",
                        ));
                    }
                    pou.source.from = self.pos();
                    body = Some(self.chart(unit, &mut pou.blocks)?);
                    pou.source.to = self.pos();
                    pou.source.language = Language::Chart;
                    continue;
                }
                let result = pou.ret.as_ref().map(|ty| (name.as_str(), ty));
                pou.source.from = self.pos();
                let (statements, language) = self.body(unit, result, class, &mut pou.blocks)?;
                body = Some(statements);
                pou.source.to = self.pos();
                pou.source.language = language;
            } else {
                break;
            }
        }
        pou.body = body.unwrap_or_default();
        let end = if pou.side.is_some() {
            "PROPERTY"
        } else {
            &word
        };
        self.expect_word(&format!("END_{end}"))?;
        self.eat(&Tok::Semi);
        Ok(pou)
    }

    /// `USING` in the head of a POU: for its own names only.
    fn uses(&mut self, pou: &mut Pou) -> Result<(), Error> {
        let outer = self.scope.using.len();
        while self.is_clause("USING") {
            self.using()?;
        }
        pou.scope.using.extend(self.scope.using.split_off(outer));
        Ok(())
    }

    /// `PUBLIC`, `FINAL`, `ABSTRACT` and the like, before a name.
    fn modifiers(&mut self, pou: &mut Pou) {
        loop {
            if self.eat_clause("FINAL") {
                pou.is_final = true;
            } else if self.eat_clause("ABSTRACT") {
                pou.is_abstract = true;
            } else if self.eat_clause("OVERRIDE") {
                pou.is_override = true;
            } else if let Some(access) = self.access() {
                pou.access = access;
            } else {
                return;
            }
        }
    }

    pub(super) fn access(&mut self) -> Option<Access> {
        let access = match self.peek() {
            Tok::Word(word) => match word.as_str() {
                "PUBLIC" => Access::Public,
                "PROTECTED" => Access::Protected,
                "PRIVATE" => Access::Private,
                "INTERNAL" => Access::Internal,
                _ => return None,
            },
            _ => return None,
        };
        // VAR private : INT; and VAR private AT %MW1 : INT; declare a variable of that name.
        let before = matches!(self.peek_at(1), Tok::Word(next) if next != "AT");
        before.then(|| {
            self.next();
            access
        })
    }

    /// The statements of a program, function block, function or method, which may be in IL,
    /// and which of the two they are; `result` is the name of a function and the type of its
    /// result, `class` the function block or the class a method is of.
    fn body(
        &mut self,
        unit: &Unit,
        result: Option<(&str, &TypeRef)>,
        class: Option<&Pou>,
        blocks: &mut Vec<VarBlock>,
    ) -> Result<(Vec<Stmt>, Language), Error> {
        if !self.instructions_ahead() {
            return Ok((self.stmts()?, Language::St));
        }
        let body = self.instructions(unit, result, class, blocks, "", il::Exit::Program)?;
        Ok((body, Language::Il))
    }
}
