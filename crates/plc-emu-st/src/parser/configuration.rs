use crate::{
    Error,
    ast::{AccessPath, Arg, Expr, Instance, Resource, Setting, Task, Unit},
    lexer::Tok,
    parser::Parser,
    value::{Type, Value},
};

impl<'a> Parser<'a> {
    /// `CONFIGURATION`: its global variables, and its resources with theirs, their tasks and the
    /// programs they run.
    pub(super) fn configuration(&mut self, unit: &mut Unit) -> Result<(), Error> {
        self.next();
        unit.configurations.push(self.name()?.0);
        // What it has outside of any resource comes first.
        let outer = unit.resources.len();
        unit.resources.push(Resource::default());
        let mut at = outer;
        loop {
            let word = match self.peek() {
                Tok::Semi => {
                    self.next();
                    continue;
                }
                Tok::Word(word) => word.clone(),
                other => {
                    return Err(self.error(format!(
                        "unexpected {} in a CONFIGURATION",
                        other.describe()
                    )));
                }
            };
            let in_resource = at != outer;
            match word.as_str() {
                "END_CONFIGURATION" if !in_resource => {
                    self.next();
                    return Ok(());
                }
                "VAR_GLOBAL" => {
                    let block = self.var_block()?;
                    match in_resource {
                        true => unit.resources[at].globals.push(block),
                        false => unit.globals.push(block),
                    }
                }
                "VAR_EXTERNAL" if in_resource => {
                    let block = self.var_block()?;
                    unit.resources[at].externals.push(block);
                }
                "VAR_ACCESS" => {
                    self.next();
                    while !self.eat_word("END_VAR") {
                        unit.access.push(self.access_path()?);
                    }
                }
                "VAR_CONFIG" => {
                    self.next();
                    while !self.eat_word("END_VAR") {
                        unit.settings.push(self.setting()?);
                    }
                }
                "RESOURCE" if !in_resource => {
                    self.next();
                    let (_, name, pos) = self.name()?;
                    let mut known = unit.resources[outer..].iter();
                    if known.any(|known| known.name.eq_ignore_ascii_case(&name)) {
                        let problem = format!("RESOURCE {name} is declared twice");
                        return Err(Error::new(self.file, pos, problem));
                    }
                    if self.eat_word("ON") {
                        self.name()?;
                    }
                    at = unit.resources.len();
                    unit.resources.push(Resource {
                        name,
                        ..Resource::default()
                    });
                }
                "END_RESOURCE" if in_resource => {
                    self.next();
                    at = outer;
                }
                "TASK" => {
                    self.next();
                    let (name, label, pos) = self.name()?;
                    if { unit.resources[at].tasks.iter() }.any(|known| known.name == name) {
                        let problem = format!("TASK {label} is declared twice");
                        return Err(Error::new(self.file, pos, problem));
                    }
                    let mut interval_ms = None;
                    let mut priority = None;
                    let mut single = None;
                    if self.eat(&Tok::LParen) {
                        loop {
                            let (key, _, _) = self.name()?;
                            self.expect(Tok::Assign)?;
                            match (key.as_str(), self.peek()) {
                                ("INTERVAL", Tok::Time(value)) => {
                                    interval_ms = match Type::Time.coerce(value.clone()) {
                                        Ok(Value::Time(ms)) => Some(ms),
                                        _ => return Err(self.error("INTERVAL takes a duration")),
                                    };
                                    self.next();
                                }
                                ("PRIORITY", Tok::Int(value)) => {
                                    priority = Some(*value);
                                    self.next();
                                }
                                ("SINGLE", _) => single = Some(self.expr()?),
                                _ => {
                                    self.expr()?;
                                }
                            }
                            if !self.eat(&Tok::Comma) {
                                break;
                            }
                        }
                        self.expect(Tok::RParen)?;
                    }
                    self.expect(Tok::Semi)?;
                    unit.resources[at].tasks.push(Task {
                        name,
                        interval_ms,
                        priority,
                        single,
                    });
                }
                "PROGRAM" => {
                    self.next();
                    let retain = if self.eat_word("RETAIN") {
                        Some(true)
                    } else {
                        self.eat_clause("NON_RETAIN").then_some(false)
                    };
                    let (_, label, pos) = self.name()?;
                    let task = if self.eat_word("WITH") {
                        Some(self.name()?.0)
                    } else {
                        None
                    };
                    self.expect(Tok::Colon)?;
                    let (program, _, _) = self.name()?;
                    let mut blocks = Vec::new();
                    let args = if self.eat(&Tok::LParen) {
                        self.connections(&mut blocks)?
                    } else {
                        Vec::new()
                    };
                    self.expect(Tok::Semi)?;
                    unit.resources[at].instances.push(Instance {
                        name: label,
                        task,
                        program,
                        args,
                        blocks,
                        retain,
                        pos,
                    });
                }
                other => {
                    let place = ["CONFIGURATION", "RESOURCE"][usize::from(in_resource)];
                    return Err(self.error(format!("unexpected {other} in a {place}")));
                }
            }
        }
    }

    /// What a program instance is connected to, up to the `)`: its arguments, and the function
    /// blocks in it that a task of their own runs, `pump WITH Fast`, which go to `blocks`.
    fn connections(&mut self, blocks: &mut Vec<(Expr, String)>) -> Result<Vec<Arg>, Error> {
        let mut args = Vec::new();
        loop {
            let mut end = 1;
            while matches!(
                (self.peek_at(end), self.peek_at(end + 1)),
                (Tok::Dot, Tok::Word(_))
            ) {
                end += 2;
            }
            if matches!(self.peek_at(end), Tok::Word(with) if with == "WITH") {
                let block = self.postfix()?;
                self.expect_word("WITH")?;
                blocks.push((block, self.name()?.0));
            } else if !matches!(self.peek(), Tok::RParen) {
                args.push(self.arg()?);
            }
            if self.eat(&Tok::RParen) {
                return Ok(args);
            }
            self.expect(Tok::Comma)?;
        }
    }

    /// `name : path : type READ_WRITE;`
    pub(super) fn access_path(&mut self) -> Result<AccessPath, Error> {
        let (_, label, pos) = self.name()?;
        self.expect(Tok::Colon)?;
        let path = self.path()?;
        self.expect(Tok::Colon)?;
        let ty = self.type_ref()?;
        let writable = self.eat_word("READ_WRITE");
        if !writable {
            self.eat_word("READ_ONLY");
        }
        self.expect(Tok::Semi)?;
        Ok(AccessPath {
            label,
            path,
            ty,
            writable,
            pos,
        })
    }

    /// `path AT %QX0.1 : type := value;`
    fn setting(&mut self) -> Result<Setting, Error> {
        let pos = self.pos();
        let path = self.path()?;
        let at = match (self.eat_word("AT"), self.peek()) {
            (false, _) => None,
            (true, Tok::Direct(direct)) => {
                let direct = direct.clone();
                self.next();
                Some(direct)
            }
            (true, other) => {
                return Err(self.error(format!(
                    "AT takes a direct address such as %MW100 here, not {}",
                    other.describe()
                )));
            }
        };
        let ty = if self.eat(&Tok::Colon) {
            Some(self.type_ref()?)
        } else {
            None
        };
        let init = self.initial()?;
        self.expect(Tok::Semi)?;
        Ok(Setting {
            path,
            at,
            ty,
            init,
            pos,
        })
    }

    /// The way to a variable from outside of its program. The resource that an address is of
    /// makes no difference: every resource runs in one machine.
    fn path(&mut self) -> Result<Expr, Error> {
        if matches!(
            (self.peek(), self.peek_at(1), self.peek_at(2)),
            (Tok::Word(_), Tok::Dot, Tok::Direct(_))
        ) {
            self.next();
            self.next();
        }
        self.postfix()
    }
}
