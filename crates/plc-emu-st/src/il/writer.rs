use std::collections::{BTreeMap, BTreeSet};

use crate::{
    ast::BinOp,
    builtins::StdFb,
    il::{
        Body, Flow, Join, Kind, Kinds, Op, Operand, Parameter, Result, Shape, Value, When,
        is_logic, prefix, start_of,
    },
    jumps::{self, Line},
    value::Type,
};

pub(super) struct Writer<'a> {
    pub(super) scope: &'a str,
    pub(super) types: &'a dyn Fn(&str) -> Option<String>,
    /// As far as they are found out.
    pub(super) known: &'a Kinds,
    /// Of the instruction being converted.
    pub(super) line: u32,
    pub(super) out: Vec<Line>,
    pub(super) result: Option<Value>,
    /// The hidden variables for results that are used again, with their types.
    pub(super) kept: BTreeMap<String, String>,
    pub(super) joins: BTreeMap<usize, Join>,
}

impl Writer<'_> {
    fn fault<T>(&self, message: impl Into<String>) -> Result<T> {
        Err((start_of(self.line), message.into()))
    }

    fn push(&mut self, statement: String) {
        self.out.push((self.line, statement));
    }

    /// The body, and the type of the result at each label it is still needed at.
    pub(super) fn body(mut self, flow: &Flow) -> Result<(Body, Kinds)> {
        let Flow {
            code,
            targets,
            reached,
            live,
        } = flow;
        // The parts of the body: one begins where a jump leads, and one after every jump.
        let starts: BTreeSet<usize> = [0]
            .into_iter()
            .chain(targets.iter().flat_map(|(from, to)| [from + 1, *to]))
            .filter(|at| *at < code.len())
            .collect();
        let starts: Vec<usize> = starts.into_iter().collect();
        let number = |at: usize| match at {
            at if at == code.len() => starts.len(),
            at => starts.partition_point(|start| *start <= at) - 1,
        };
        let is_label = |at: usize| targets.values().any(|to| *to == at);
        for to in targets.values().filter(|to| live[**to]) {
            if *to == 0 {
                return Err((
                    start_of(code[0].line),
                    "nothing is loaded before this label".into(),
                ));
            }
            self.joins.entry(*to).or_insert(Join {
                name: format!("_il_{}part{}", self.scope, number(*to)),
                line: code[*to].line,
                kinds: Vec::new(),
            });
        }
        let next = format!("_il_{}at", self.scope);

        // Each part after one that leads to it, which says of what type the result is there.
        let mut parts = vec![Vec::new(); starts.len()];
        let mut done = vec![false; starts.len() + 1];
        done[starts.len()] = true;
        let mut ahead = vec![(0, None)];
        while let Some((index, result)) = ahead.pop() {
            if std::mem::replace(&mut done[index], true) {
                continue;
            }
            let start = starts[index];
            let end = starts.get(index + 1).copied().unwrap_or(code.len());
            self.result = match self.joins.get(&start) {
                Some(join) => {
                    let first = || Kind::one_of(join.kinds.iter().cloned());
                    let kind = self.known.get(&start).cloned().unwrap_or_else(first);
                    Some(Value::operand(join.name.clone(), kind))
                }
                None if is_label(start) => None,
                None => result,
            };
            for at in (start..end).filter(|at| reached[*at]) {
                self.line = code[at].line;
                match &code[at].op {
                    Op::Jump(when, _) => {
                        let to = targets[&at];
                        let mut steps = Vec::new();
                        let condition = self.condition(*when, live[at + 1] || live[to])?;
                        if live[to] {
                            steps.push(self.join(to)?);
                        }
                        steps.extend(jumps::jump(&next, index, number(to)));
                        self.when(condition, steps);
                        ahead.push((number(to), None));
                    }
                    Op::Return(when) => {
                        let condition = self.condition(*when, live[at + 1])?;
                        self.when(condition, vec!["RETURN;".into()]);
                    }
                    op => self.operation(op, live[at + 1])?,
                }
            }
            if reached[end - 1] && !code[end - 1].op.leaves() {
                if self.joins.contains_key(&end) {
                    let step = self.join(end)?;
                    self.push(step);
                } else if !live[end] {
                    self.drop_result();
                }
                ahead.push((index + 1, self.result.take()));
            }
            parts[index] = std::mem::take(&mut self.out);
        }

        let jumps: Vec<(usize, usize)> = targets
            .iter()
            .map(|(from, to)| (number(*from), number(*to)))
            .collect();
        let mut hidden = Vec::new();
        let statements = jumps::arrange(&next, parts, &jumps);
        if !jumps.is_empty() {
            hidden.push((next, "INT".to_owned()));
        }
        hidden.extend(self.kept);
        let mut kinds = Kinds::new();
        for (at, join) in self.joins {
            let kind = join
                .kind()
                .map_err(|message| (start_of(join.line), message))?;
            hidden.push((join.name, kind.declared().unwrap_or("").to_owned()));
            kinds.insert(at, kind);
        }
        Ok((Body { statements, hidden }, kinds))
    }

    /// Hands the current result to the label at `to`.
    fn join(&mut self, to: usize) -> Result<String> {
        let value = self.current("the label it comes to")?;
        self.used();
        match self.joins.get_mut(&to) {
            Some(join) => {
                join.kinds.push(value.kind);
                Ok(format!("{} := {};", join.name, value.text))
            }
            None => self.fault("a jump leads nowhere"),
        }
    }

    fn current(&self, what: &str) -> Result<Value> {
        match &self.result {
            Some(value) => Ok(value.clone()),
            None => self.fault(format!("nothing is loaded for {what}")),
        }
    }

    /// The calls in the current result are in a statement now.
    fn used(&mut self) {
        if let Some(value) = &mut self.result {
            value.calls.clear();
        }
    }

    /// Forgets the current result; the calls in it are made all the same.
    fn drop_result(&mut self) {
        if let Some(value) = self.result.take() {
            for call in value.calls {
                self.push(format!("{call};"));
            }
        }
    }

    /// Puts the current result in a hidden variable, where the next statement cannot change it.
    fn keep(&mut self) -> Result<()> {
        let Some(value) = self.result.clone() else {
            return Ok(());
        };
        let hidden = value.shape == Shape::Operand && value.text.starts_with("_il_");
        if hidden || value.is_literal() {
            return Ok(());
        }
        let Some(ty) = value.kind.declared() else {
            return self.fault(unknown("is used again after this instruction"));
        };
        let name = format!("_il_{}{}", self.scope, ty.to_lowercase());
        self.kept.insert(name.clone(), ty.to_owned());
        self.push(format!("{name} := {};", value.text));
        self.result = Some(Value::operand(name, value.kind));
        Ok(())
    }

    /// The condition of a jump, a return or a call; `live` when the result is needed after it.
    fn condition(&mut self, when: When, live: bool) -> Result<Option<String>> {
        if when == When::Always {
            if !live {
                self.drop_result();
            }
            return Ok(None);
        }
        let mut value = self.current("a condition")?.boolean();
        if value.kind.is_integer() {
            value.text = format!("{} <> 0", value.beside(BinOp::Ne, true));
            value.shape = Shape::Binary(BinOp::Ne);
        }
        value.kind = Kind::known("BOOL");
        self.result = Some(value);
        if live {
            self.keep()?;
        }
        let value = self.current("a condition")?;
        self.used();
        Ok(Some(match when {
            When::False => value.negated().text,
            _ => value.text,
        }))
    }

    fn when(&mut self, condition: Option<String>, steps: Vec<String>) {
        match condition {
            Some(condition) => {
                self.push(format!("IF {condition} THEN {} END_IF;", steps.join(" ")))
            }
            None => steps.into_iter().for_each(|step| self.push(step)),
        }
    }

    fn operation(&mut self, op: &Op, live: bool) -> Result<()> {
        match op {
            Op::Load { negated, value } => {
                let value = self.value(value)?;
                self.drop_result();
                self.result = Some(if *negated { value.negated() } else { value });
            }
            Op::Not => {
                let value = self.current("NOT")?;
                self.result = Some(value.negated());
            }
            Op::Binary { op, negated, value } => {
                let mut left = self.current(op.symbol())?;
                let mut right = self.value(value)?;
                if is_logic(*op) && left.kind.is_bool() {
                    right = right.boolean();
                } else if is_logic(*op) && right.kind.is_bool() {
                    left = left.boolean();
                }
                if *negated {
                    right = right.negated();
                }
                self.result = Some(Value {
                    text: format!(
                        "{} {} {}",
                        left.beside(*op, true),
                        op.symbol(),
                        right.beside(*op, false)
                    ),
                    shape: Shape::Binary(*op),
                    kind: left.kind.meet(*op, right.kind),
                    calls: [left.calls, right.calls].concat(),
                });
            }
            Op::Function(name, arguments) => {
                let first = self.result.take();
                let mut texts: Vec<String> = first.iter().map(|v| v.text.clone()).collect();
                texts.extend(arguments.iter().cloned());
                let mut kinds: Vec<Kind> = first.into_iter().map(|v| v.kind).collect();
                kinds.extend(arguments.iter().map(|text| self.kind(text)));
                self.result = Some(self.called(name, &texts, kinds));
            }
            Op::Formal(name, parameters) => {
                let (texts, kinds) = self.arguments(parameters)?;
                self.drop_result();
                self.result = Some(self.called(name, &texts, kinds));
            }
            Op::Store { negated, target } => {
                let value = self.current("ST")?;
                let mut again = None;
                if live && (value.shape != Shape::Operand || value.leans_on(target)) {
                    if value.kind.declared().is_some() || *negated {
                        self.keep()?;
                    } else {
                        // Of a type unknown here: the variable holds the same value now.
                        again = Some(Value::operand(target.clone(), self.kind(target)));
                    }
                }
                let mut value = self.current("ST")?;
                self.used();
                if self.kind(target).is_bool() {
                    value = value.boolean();
                }
                let text = if *negated {
                    value.negated().text
                } else {
                    value.text
                };
                self.push(format!("{target} := {text};"));
                if again.is_some() {
                    self.result = again;
                }
            }
            Op::Attempt(target) => {
                let value = self.current("ST?")?;
                if live && (value.shape != Shape::Operand || value.leans_on(target)) {
                    self.keep()?;
                }
                let value = self.current("ST?")?;
                self.used();
                self.push(format!("{target} ?= {};", value.text));
            }
            Op::Latch(to, target) => {
                let value = self.current("S or R")?;
                let keep = live && (value.shape != Shape::Operand || value.leans_on(target));
                let condition = self.condition(When::True, keep)?;
                let to = if *to { "TRUE" } else { "FALSE" };
                self.when(condition, vec![format!("{target} := {to};")]);
            }
            Op::Call(when, block, parameters) => {
                let (texts, _) = self.arguments(parameters)?;
                if *when == When::Always && live {
                    self.keep()?;
                }
                let condition = self.condition(*when, live)?;
                self.when(condition, vec![format!("{block}({});", texts.join(", "))]);
            }
            Op::Input(block, input) => {
                if live {
                    self.keep()?;
                }
                let value = self.current(input)?;
                self.used();
                self.push(format!("{block}({input} := {});", value.text));
            }
            Op::Jump(..) | Op::Return(_) => {}
        }
        Ok(())
    }

    fn arguments(&mut self, parameters: &[Parameter]) -> Result<(Vec<String>, Vec<Kind>)> {
        let mut texts = Vec::new();
        let mut kinds = Vec::new();
        for (head, value) in parameters {
            let value = self.value(value)?;
            texts.push(format!("{head}{}", value.text));
            kinds.push(value.kind);
        }
        Ok((texts, kinds))
    }

    fn value(&mut self, operand: &Operand) -> Result<Value> {
        match operand {
            Operand::Text(text) => Ok(Value::operand(text.clone(), self.kind(text))),
            Operand::Group(code) => {
                let outer = self.result.take();
                let line = self.line;
                for instruction in code {
                    self.line = instruction.line;
                    self.operation(&instruction.op, true)?;
                }
                self.line = line;
                let value = self.current("the parentheses")?;
                self.result = outer;
                Ok(value)
            }
        }
    }

    fn called(&self, name: &str, arguments: &[String], kinds: Vec<Kind>) -> Value {
        let text = format!("{name}({})", arguments.join(", "));
        let upper = name.to_uppercase();
        let to = upper
            .split_once("_TO_")
            .map(|(_, to)| to)
            .or_else(|| upper.strip_prefix("TO_"))
            .filter(|to| Type::elementary(to).is_some());
        let kind = match (to, upper.as_str()) {
            (Some(to), _) => Kind::known(to),
            (_, "FIND" | "LEN") => Kind::known("INT"),
            (_, "LIMIT" | "MAX" | "MIN") => Kind::one_of(kinds),
            (_, "MUX" | "SEL") => Kind::one_of(kinds.into_iter().skip(1)),
            (
                _,
                "ABS" | "ACOS" | "ASIN" | "ATAN" | "CONCAT" | "COS" | "DELETE" | "EXP" | "INSERT"
                | "LEFT" | "LN" | "LOG" | "MID" | "MOVE" | "REPLACE" | "RIGHT" | "ROL" | "ROR"
                | "SHL" | "SHR" | "SIN" | "SQRT" | "TAN",
            ) => kinds.into_iter().next().unwrap_or(Kind::Unknown),
            _ => (self.types)(&upper).map_or(Kind::Unknown, |ty| Kind::known(&ty)),
        };
        Value {
            calls: vec![text.clone()],
            text,
            shape: Shape::Call,
            kind,
        }
    }

    /// The type of an operand, as far as its spelling and the declarations tell.
    fn kind(&self, operand: &str) -> Kind {
        let text = operand.to_uppercase();
        if text == "TRUE" || text == "FALSE" {
            return Kind::known("BOOL");
        }
        if text.starts_with('\'') {
            return Kind::known("STRING");
        }
        if text.starts_with('"') {
            return Kind::known("WSTRING");
        }
        if let Some(ty) = prefix(&text) {
            return match ty {
                "T" => Kind::known("TIME"),
                "LT" => Kind::known("LTIME"),
                "D" => Kind::known("DATE"),
                "LD" => Kind::known("LDATE"),
                base if base.chars().all(|c| c.is_ascii_digit()) => Kind::Integer,
                ty => Kind::known(ty),
            };
        }
        if text.starts_with(|c: char| c.is_ascii_digit() || c == '-' || c == '+') {
            return if text.contains(['.', 'E']) {
                Kind::Real
            } else {
                Kind::Integer
            };
        }
        if let Some(ty) = (self.types)(&text) {
            return Kind::known(&ty);
        }
        if let Some(address) = text.strip_prefix('%') {
            return match address.chars().nth(1) {
                Some(size) if size == 'X' || size.is_ascii_digit() => Kind::known("BOOL"),
                _ => Kind::Unknown,
            };
        }
        let declared = |name: &str| (self.types)(name).map(|ty| ty.to_uppercase());
        if let Some((array, rest)) = text.split_once('[') {
            let element = declared(array.trim())
                .filter(|_| rest.find(']') == Some(rest.len() - 1))
                .and_then(|ty| ty.split_once("] OF ").map(|(_, of)| of.to_owned()));
            return element.map_or(Kind::Unknown, |ty| Kind::known(&ty));
        }
        match text.split_once('.') {
            None => Kind::Unknown,
            Some((_, bit)) if bit.chars().all(|c| c.is_ascii_digit()) => Kind::known("BOOL"),
            Some((block, output)) => declared(block)
                .and_then(|ty| StdFb::lookup(&ty))
                .and_then(|kind| kind.fields().iter().find(|field| field.name == output))
                .map_or(Kind::Unknown, |field| Kind::Known(field.ty.name())),
        }
    }
}

pub(super) fn unknown(what: &str) -> String {
    format!(
        "the current result {what}, but its type is not known here: store it in a variable and \
         load it again"
    )
}
