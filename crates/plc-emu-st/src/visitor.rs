//! The visitor that writes a body in Instruction List.
//!
//! It goes through the tree of the parser, a method for each kind of statement and one for
//! expressions, and gives the lines of the body and the variables they need. [`crate::to_il`]
//! puts them in the file; what each statement becomes is described there.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, HashMap, HashSet},
    fmt,
};

use crate::{
    Pos,
    ast::{
        Arg, BinOp, CaseLabel, Expr, Pou, PouKind, Stmt, TypeRef, UnOp, Unit, VarBlock, VarClass,
        VarDecl,
    },
    builtins::{Builtin, StdFb},
    il,
    value::{Type, Value},
};

// ------------------------------------------------------------------------- the instructions

/// A line of IL.
#[derive(Debug, Clone)]
enum Item {
    /// An instruction, or a part of one, inside so many parentheses.
    Code(usize, String),
    Label(String),
    /// `JMP`, `JMPC` or `JMPCN`, and the label it goes to.
    Jump(&'static str, String),
}

impl Item {
    fn deeper(self, by: usize) -> Item {
        match self {
            Item::Code(depth, code) => Item::Code(depth + by, code),
            item => item,
        }
    }

    /// Whether what follows runs only when something jumps to it.
    fn leaves(&self) -> bool {
        match self {
            Item::Jump(op, _) => *op == "JMP",
            Item::Code(_, code) => code == "RET",
            Item::Label(_) => false,
        }
    }
}

impl fmt::Display for Item {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Item::Code(depth, code) => write!(f, "{}{code}", "    ".repeat(*depth)),
            Item::Label(label) => write!(f, "{label}:"),
            Item::Jump(op, label) => write!(f, "{op:<6} {label}"),
        }
    }
}

/// A parameter of a call: its text, up to its value when that has to be worked out, and the
/// instructions that do it.
type Param = (String, Vec<Item>);

/// What a visit comes to, or why the body stays Structured Text.
type Done<T = ()> = Result<T, String>;

/// A body in IL.
#[derive(Debug)]
pub struct Body {
    /// Its lines.
    pub lines: Vec<String>,
    /// The variables it needs besides those that it has: name and type.
    pub vars: Vec<(String, String)>,
    /// What stayed Structured Text in it: where, and why.
    pub warnings: Vec<(Pos, String)>,
}

/// Goes through the tree of one body and writes its instructions.
#[derive(Debug)]
pub struct Visitor<'a> {
    unit: &'a Unit,
    /// The words of the file as it spells them, by their places.
    spelled: &'a BTreeMap<Pos, String>,
    /// The variables the body sees, and whether each is a constant.
    vars: HashMap<&'a str, (&'a VarDecl, bool)>,
    items: Vec<Item>,
    /// How many statements with labels there are so far: each has its number in them.
    number: usize,
    /// The labels of the loops around: where `CONTINUE` goes, and where `EXIT` does.
    loops: Vec<(String, String)>,
    /// The variables the IL needs: name and type.
    temps: Vec<(String, String)>,
    warnings: Vec<(Pos, String)>,
}

impl<'a> Visitor<'a> {
    /// A visitor for a body of `pou`, in the file `unit`; `outer` is the variables of the block
    /// a method is of.
    pub fn new(
        unit: &'a Unit,
        spelled: &'a BTreeMap<Pos, String>,
        pou: &'a Pou,
        outer: &'a [VarBlock],
    ) -> Visitor<'a> {
        let mut vars = HashMap::new();
        for block in pou.blocks.iter().chain(outer).chain(&unit.globals) {
            for var in &block.vars {
                vars.entry(var.name.as_str())
                    .or_insert((var, block.constant));
            }
        }
        Visitor {
            unit,
            spelled,
            vars,
            items: Vec::new(),
            number: 0,
            loops: Vec::new(),
            temps: Vec::new(),
            warnings: Vec::new(),
        }
    }

    /// Writes the body that is `stmts`.
    pub fn body(mut self, stmts: &[Stmt]) -> Done<Body> {
        self.stmts(stmts)?;
        self.tidy();
        Ok(Body {
            lines: self.items.iter().map(Item::to_string).collect(),
            vars: self.temps,
            warnings: self.warnings,
        })
    }

    /// Leaves out the jumps that never run or go to what follows, and the labels no jump goes to.
    fn tidy(&mut self) {
        loop {
            let items = std::mem::take(&mut self.items);
            let targets: HashSet<&String> = { items.iter() }
                .filter_map(|item| match item {
                    Item::Jump(_, to) => Some(to),
                    _ => None,
                })
                .collect();
            let needed = |at: usize| match &items[at] {
                Item::Code(..) => true,
                Item::Label(label) => targets.contains(label),
                Item::Jump(op, to) => {
                    let follows = { items[at + 1..].iter() }
                        .take_while(|item| matches!(item, Item::Label(_)))
                        .any(|item| matches!(item, Item::Label(label) if label == to));
                    !(follows && *op == "JMP") && (at == 0 || !items[at - 1].leaves())
                }
            };
            self.items = { (0..items.len()).filter(|at| needed(*at)) }
                .map(|at| items[at].clone())
                .collect();
            if self.items.len() == items.len() {
                return;
            }
        }
    }

    fn op(&mut self, op: &str, operand: &str) {
        let code = format!("{op:<6} {operand}");
        self.items.push(Item::Code(0, code.trim_end().to_owned()));
    }

    fn label(&mut self, label: &str) {
        self.items.push(Item::Label(label.to_owned()));
    }

    fn jump(&mut self, op: &'static str, to: &str) {
        self.items.push(Item::Jump(op, to.to_owned()));
    }

    /// The instructions that `visit` writes, apart from those so far.
    fn apart(&mut self, visit: impl FnOnce(&mut Self) -> Done) -> Done<Vec<Item>> {
        let items = std::mem::take(&mut self.items);
        let done = visit(self);
        let apart = std::mem::replace(&mut self.items, items);
        done.map(|()| apart)
    }

    /// A call: its parameters on its line when they fit there, else one a line.
    fn calling(&mut self, open: String, params: Vec<Param>) {
        if params.iter().all(|(_, worked)| worked.is_empty()) {
            let texts: Vec<&str> = params.iter().map(|(text, _)| text.as_str()).collect();
            let line = format!("{open}{})", texts.join(", "));
            if line.len() <= 100 {
                self.items.push(Item::Code(0, line));
                return;
            }
        }
        self.items.push(Item::Code(0, open));
        let count = params.len();
        for (at, (text, worked)) in params.into_iter().enumerate() {
            let comma = if at + 1 < count { "," } else { "" };
            if worked.is_empty() {
                self.items.push(Item::Code(1, format!("{text}{comma}")));
                continue;
            }
            self.items.push(Item::Code(1, format!("{text}(")));
            self.items
                .extend(worked.into_iter().map(|item| item.deeper(2)));
            self.items.push(Item::Code(1, format!("){comma}")));
        }
        self.items.push(Item::Code(0, ")".into()));
    }

    // ------------------------------------------------------------------------- statements

    fn stmts(&mut self, stmts: &[Stmt]) -> Done {
        stmts.iter().try_for_each(|stmt| self.stmt(stmt))
    }

    fn stmt(&mut self, stmt: &Stmt) -> Done {
        match stmt {
            Stmt::Assign(target, value, _) => self.assign(target, value)?,
            Stmt::Call(call, _) => self.call(call)?,
            Stmt::If(arms, otherwise) => self.choose(arms, otherwise)?,
            Stmt::Case(selector, arms, otherwise, _) => self.case(selector, arms, otherwise)?,
            Stmt::For {
                var,
                from,
                to,
                by,
                body,
                ..
            } => self.count(var, from, to, by.as_ref(), body)?,
            Stmt::While(condition, body, _) => {
                let [top, end] = self.labels("while", ["", "_end"]);
                self.label(&top);
                self.jump_if(condition, false, &end)?;
                self.looping(&top, &end, body)?;
                self.jump("JMP", &top);
                self.label(&end);
            }
            Stmt::Repeat(body, condition, _) => {
                let [top, next, end] = self.labels("repeat", ["", "_next", "_end"]);
                self.label(&top);
                self.looping(&next, &end, body)?;
                self.label(&next);
                self.jump_if(condition, false, &top)?;
                self.label(&end);
            }
            Stmt::Exit(_) | Stmt::Continue(_) => {
                let to = self.way_out(stmt)?;
                self.jump("JMP", &to);
            }
            Stmt::Return(_) => self.op("RET", ""),
            Stmt::Refer(..) => return Err("IL has no instruction for REF=".into()),
            Stmt::Attempt(..) => return Err("IL has no instruction for ?=".into()),
        }
        Ok(())
    }

    /// The labels of one more statement: `while3`, `while3_end`.
    fn labels<const N: usize>(&mut self, of: &str, parts: [&str; N]) -> [String; N] {
        self.number += 1;
        parts.map(|part| format!("{of}{}{part}", self.number))
    }

    /// The statements of a loop whose `CONTINUE` goes to `next` and whose `EXIT` to `end`.
    fn looping(&mut self, next: &str, end: &str, body: &[Stmt]) -> Done {
        self.loops.push((next.to_owned(), end.to_owned()));
        let done = self.stmts(body);
        self.loops.pop();
        done
    }

    /// Where `EXIT` or `CONTINUE` goes.
    fn way_out(&self, stmt: &Stmt) -> Done<String> {
        let (next, end) = { self.loops.last() }.ok_or("EXIT or CONTINUE is in no loop")?;
        Ok(if matches!(stmt, Stmt::Exit(_)) {
            end
        } else {
            next
        }
        .clone())
    }

    fn assign(&mut self, target: &Expr, value: &Expr) -> Done {
        let place = self.text(target);
        if !is_operand(target) {
            return Err(format!("IL stores into no {place}"));
        }
        match value {
            Expr::Unary(UnOp::Not, opposite, _) if !is_operand(opposite) => {
                self.expr(opposite)?;
                self.op("STN", &place);
            }
            _ => {
                self.expr(value)?;
                self.op("ST", &place);
            }
        }
        Ok(())
    }

    /// A call for what it does. A function is called as it is for its value: the result that
    /// nothing uses is a statement of its own when IL is read.
    fn call(&mut self, call: &Expr) -> Done {
        let Expr::Call(callee, args, _) = call else {
            return Err(format!("{} is not a call", self.text(call)));
        };
        if !self.is_block(callee) {
            return self.expr(call);
        }
        if let Some((input, value)) = self.input(callee, args) {
            self.expr(value)?;
            self.op(&input, &self.text(callee));
            return Ok(());
        }
        self.cal("CAL", callee, args)
    }

    /// A call of a function block or a method.
    fn cal(&mut self, op: &str, callee: &Expr, args: &[Arg]) -> Done {
        let target = self.text(callee);
        if args.is_empty() {
            self.op(op, &target);
            return Ok(());
        }
        let params = self.params(args, &[])?;
        self.calling(format!("{op:<6} {target}("), params);
        Ok(())
    }

    /// Whether `callee` is a function block or a method, not a function.
    fn is_block(&self, callee: &Expr) -> bool {
        match callee {
            Expr::Name(name, _) => self.vars.contains_key(name.as_str()),
            Expr::Member(..) | Expr::Index(..) | Expr::Deref(..) => true,
            _ => false,
        }
    }

    /// `counter(CU := up)` as `CU counter`, the call of a standard function block by the one
    /// input it gives: the input and its value.
    fn input<'e>(&self, callee: &Expr, args: &'e [Arg]) -> Option<(String, &'e Expr)> {
        let (Expr::Name(name, _), [arg]) = (callee, args) else {
            return None;
        };
        let TypeRef::Named(ty, _) = &self.vars.get(name.as_str())?.0.ty else {
            return None;
        };
        let (input, value) = (arg.name.as_ref()?, arg.value.as_ref()?);
        let takes = { StdFb::lookup(ty)?.fields().iter() }
            .any(|field| field.name == input && field.class == VarClass::Input);
        (takes && il::INPUTS.contains(&input.as_str())).then(|| (input.clone(), value))
    }

    /// `IF`: a jump past each arm whose condition does not hold, and from its end past the rest.
    fn choose(&mut self, arms: &[(Expr, Vec<Stmt>)], otherwise: &[Stmt]) -> Done {
        if let ([(condition, body)], []) = (arms, otherwise)
            && let [single] = body.as_slice()
            && self.at_once(condition, single)?
        {
            return Ok(());
        }
        let [arm, other, end] = self.labels("if", ["_", "_else", "_end"]);
        for (at, (condition, body)) in arms.iter().enumerate() {
            let next = match at + 1 < arms.len() {
                true => format!("{arm}{}", at + 2),
                false if otherwise.is_empty() => end.clone(),
                false => other.clone(),
            };
            self.jump_if(condition, false, &next)?;
            self.stmts(body)?;
            if next != end {
                self.jump("JMP", &end);
                self.label(&next);
            }
        }
        self.stmts(otherwise)?;
        self.label(&end);
        Ok(())
    }

    /// `IF c THEN x := TRUE; END_IF;` as one instruction on the current result, `S x`: an `IF`
    /// of one statement that sets or resets a variable, calls a function block, returns or
    /// leaves a loop. Whether it was one.
    fn at_once(&mut self, condition: &Expr, single: &Stmt) -> Done<bool> {
        match single {
            Stmt::Assign(target, Expr::Lit(Value::Bool(set), _), _) if is_operand(target) => {
                self.expr(condition)?;
                self.op(if *set { "S" } else { "R" }, &self.text(target));
            }
            Stmt::Call(Expr::Call(callee, args, _), _) if self.is_block(callee) => {
                let itself = self.condition(condition)?;
                self.cal(if itself { "CALC" } else { "CALCN" }, callee, args)?;
            }
            Stmt::Return(_) => {
                let itself = self.condition(condition)?;
                self.op(if itself { "RETC" } else { "RETCN" }, "");
            }
            Stmt::Exit(_) | Stmt::Continue(_) => {
                let to = self.way_out(single)?;
                self.jump_if(condition, true, &to)?;
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// Leaves a condition, or what it is the opposite of, in the current result: whether it is
    /// the condition itself.
    fn condition(&mut self, condition: &Expr) -> Done<bool> {
        let (condition, itself) = match condition {
            Expr::Unary(UnOp::Not, opposite, _) => (&**opposite, false),
            _ => (condition, true),
        };
        self.expr(condition).map(|()| itself)
    }

    /// A jump to `to` when the condition is `holds`.
    fn jump_if(&mut self, condition: &Expr, holds: bool, to: &str) -> Done {
        let itself = self.condition(condition)?;
        self.jump(if itself == holds { "JMPC" } else { "JMPCN" }, to);
        Ok(())
    }

    /// `CASE`: the selector compared with one label after the other, each a jump to its arm.
    fn case(
        &mut self,
        selector: &Expr,
        arms: &[(Vec<CaseLabel>, Vec<Stmt>)],
        otherwise: &[Stmt],
    ) -> Done {
        let [arm, other, end] = self.labels("case", ["_", "_else", "_end"]);
        let selector = match self.is_pure(selector) {
            true => selector.clone(),
            false => {
                let ty = self.type_of(selector);
                self.kept(selector, ty, &format!("_case{}", self.number))?
            }
        };
        for (at, (labels, _)) in arms.iter().enumerate() {
            for label in labels {
                let chosen = match label {
                    CaseLabel::One(value) => binary(BinOp::Eq, &selector, value),
                    CaseLabel::Range(low, high) => binary(
                        BinOp::And,
                        &binary(BinOp::Ge, &selector, low),
                        &binary(BinOp::Le, &selector, high),
                    ),
                };
                self.jump_if(&chosen, true, &format!("{arm}{}", at + 1))?;
            }
        }
        self.jump("JMP", if otherwise.is_empty() { &end } else { &other });
        for (at, (_, body)) in arms.iter().enumerate() {
            self.label(&format!("{arm}{}", at + 1));
            self.stmts(body)?;
            self.jump("JMP", &end);
        }
        if !otherwise.is_empty() {
            self.label(&other);
            self.stmts(otherwise)?;
        }
        self.label(&end);
        Ok(())
    }

    /// `FOR`: the counter compared with the end before every turn, and moved by the step after
    /// it. The end and the step are what they are when the loop starts.
    fn count(
        &mut self,
        var: &Expr,
        from: &Expr,
        to: &Expr,
        by: Option<&Expr>,
        body: &[Stmt],
    ) -> Done {
        let [top, next, end] = self.labels("for", ["", "_next", "_end"]);
        let number = self.number;
        let one = Expr::Lit(Value::Int(1), var.pos());
        let by = by.unwrap_or(&one);
        // A FOR works out its start, its end and its step, in this order, and then sets the
        // counter. The start has a variable too when one of them may change what another reads.
        let constant = self.is_constant(to) && self.is_constant(by);
        let pure = [from, to, by].iter().all(|value| self.is_pure(value));
        let from = match constant || pure {
            true => from.clone(),
            false => {
                let ty = self.type_of(var);
                self.kept(from, ty, &format!("_for{number}_from"))?
            }
        };
        let ty = self.type_of(to).or_else(|| self.type_of(var));
        let to = self.kept(to, ty, &format!("_for{number}_to"))?;
        let ty = self.type_of(by).or_else(|| self.type_of(var));
        let by = self.kept(by, ty, &format!("_for{number}_by"))?;
        let past = match sign(&by) {
            Some(Ordering::Greater) => binary(BinOp::Gt, var, &to),
            Some(Ordering::Less) => binary(BinOp::Lt, var, &to),
            Some(Ordering::Equal) => return Err("FOR ... BY 0 never ends".into()),
            // by > 0 AND var > to OR by < 0 AND var < to
            None => {
                let zero = Expr::Lit(Value::Int(0), var.pos());
                let [up, down] = [BinOp::Gt, BinOp::Lt].map(|op| {
                    let (moves, past) = (binary(op, &by, &zero), binary(op, var, &to));
                    binary(BinOp::And, &moves, &past)
                });
                binary(BinOp::Or, &up, &down)
            }
        };
        self.assign(var, &from)?;
        self.label(&top);
        self.jump_if(&past, true, &end)?;
        self.looping(&next, &end, body)?;
        self.label(&next);
        self.assign(var, &binary(BinOp::Add, var, &by))?;
        self.jump("JMP", &top);
        self.label(&end);
        Ok(())
    }

    /// What has the value of `value` from now on: a constant itself, else a variable for it.
    fn kept(&mut self, value: &Expr, ty: Option<String>, name: &str) -> Done<Expr> {
        if self.is_constant(value) {
            return Ok(value.clone());
        }
        let Some(ty) = ty else {
            let value = self.text(value);
            return Err(format!(
                "the type of {value} is not known here, for a variable that keeps it"
            ));
        };
        let mut name = name.to_owned();
        while self.vars.contains_key(name.to_uppercase().as_str()) {
            name.push('_');
        }
        self.temps.push((name.clone(), ty));
        let kept = Expr::Name(name, value.pos());
        self.assign(&kept, value)?;
        Ok(kept)
    }

    // ------------------------------------------------------------------------ expressions

    /// Leaves the value of `expr` in the current result.
    fn expr(&mut self, expr: &Expr) -> Done {
        match expr {
            _ if is_operand(expr) => self.op("LD", &self.text(expr)),
            Expr::Unary(UnOp::Not, opposite, _) if is_operand(opposite) => {
                self.op("LDN", &self.text(opposite));
            }
            Expr::Unary(UnOp::Not, opposite, _) => {
                self.expr(opposite)?;
                self.op("NOT", "");
            }
            Expr::Unary(UnOp::Neg, operand, _) => {
                self.expr(operand)?;
                self.op("MUL", "-1");
            }
            // EXPT is a function, and takes no operand in parentheses.
            Expr::Binary(BinOp::Pow, base, exponent, pos) if !is_operand(exponent) => {
                let args = [base, exponent].map(|value| Arg {
                    name: None,
                    output: false,
                    negated: false,
                    value: Some((**value).clone()),
                    pos: *pos,
                });
                let params = self.params(&args, &standard("EXPT", 2))?;
                self.calling("EXPT(".into(), params);
            }
            Expr::Binary(op, left, right, _) => {
                self.expr(left)?;
                self.apply(*op, right)?;
            }
            Expr::Call(callee, args, _) => self.function(expr, callee, args)?,
            _ => self.fragment(expr, "IL takes no part of what a call gives"),
        }
        Ok(())
    }

    /// `op` on the current result and `right`.
    fn apply(&mut self, op: BinOp, right: &Expr) -> Done {
        let logic = matches!(op, BinOp::And | BinOp::Or | BinOp::Xor);
        let (right, not) = match right {
            Expr::Unary(UnOp::Not, opposite, _) if logic => (&**opposite, "N"),
            _ => (right, ""),
        };
        let word = format!("{}{not}", instruction(op));
        if is_operand(right) {
            self.op(&word, &self.text(right));
            return Ok(());
        }
        let worked = self.apart(|visitor| visitor.expr(right))?;
        self.op(&format!("{word}("), "");
        self.items
            .extend(worked.into_iter().map(|item| item.deeper(1)));
        self.op(")", "");
        Ok(())
    }

    /// A call of a function for its value.
    fn function(&mut self, call: &Expr, callee: &Expr, args: &[Arg]) -> Done {
        let Expr::Name(upper, pos) = callee else {
            let why = "IL calls no method, nor a function of a namespace, for its value";
            self.fragment(call, why);
            return Ok(());
        };
        let name = self.word(upper, *pos);
        let values: Vec<&Expr> = args.iter().filter_map(|arg| arg.value.as_ref()).collect();
        let positional = args.iter().all(|arg| arg.name.is_none());
        // ADD(IN1 := a, IN2 := b) is a + b too.
        let in_order = { args.iter().enumerate() }.all(|(at, arg)| match &arg.name {
            Some(name) => upper == "NOT" || *name == format!("IN{}", at + 1),
            None => true,
        });
        match (operator(upper), values.as_slice()) {
            (Some(op), [first, rest @ ..])
                if in_order && (rest.len() == 1 || (is_extensible(op) && !rest.is_empty())) =>
            {
                self.expr(first)?;
                rest.iter().try_for_each(|value| self.apply(op, value))?;
            }
            (None, [value]) if upper == "NOT" && in_order => {
                self.expr(value)?;
                self.op("NOT", "");
            }
            _ if il::is_operator(upper) => {
                self.fragment(call, &format!("{name} is an instruction of IL"));
            }
            (_, [first, rest @ ..]) if positional && rest.iter().all(|value| is_operand(value)) => {
                self.expr(first)?;
                let rest: Vec<String> = rest.iter().map(|value| self.text(value)).collect();
                self.op(&name, &rest.join(", "));
            }
            _ => {
                let names = match positional {
                    true => self.parameters(upper, args.len()),
                    false => Vec::new(),
                };
                let params = self.params(args, &names)?;
                self.calling(format!("{name}("), params);
            }
        }
        Ok(())
    }

    /// The parameters of a call. `names` has the names of those that the call gives by their
    /// order, and whether each is an output.
    fn params(&mut self, args: &[Arg], names: &[(String, bool)]) -> Done<Vec<Param>> {
        let mut params = Vec::with_capacity(args.len());
        for (at, arg) in args.iter().enumerate() {
            let (name, output) = match (&arg.name, names.get(at)) {
                (Some(name), _) => (self.word(name, arg.pos), arg.output),
                (None, Some((name, output))) => (name.clone(), *output),
                (None, None) => (String::new(), false),
            };
            let head = match (name.as_str(), output) {
                ("", _) => String::new(),
                (name, false) => format!("{name} := "),
                (name, true) if arg.negated => format!("NOT {name} => "),
                (name, true) => format!("{name} => "),
            };
            params.push(match &arg.value {
                Some(value) if !output && !is_operand(value) => {
                    (head, self.apart(|visitor| visitor.expr(value))?)
                }
                Some(value) => (format!("{head}{}", self.text(value)), Vec::new()),
                None => (head.trim_end().to_owned(), Vec::new()),
            });
        }
        Ok(params)
    }

    /// The names of the first `count` parameters of a function, and whether each is an output;
    /// none when they are not known here.
    fn parameters(&self, name: &str, count: usize) -> Vec<(String, bool)> {
        let Some(function) = self.declared_function(name) else {
            return standard(name, count);
        };
        let mut names = Vec::new();
        for block in &function.blocks {
            let output = match block.class {
                VarClass::Input | VarClass::InOut => false,
                VarClass::Output => true,
                _ => continue,
            };
            names.extend(block.vars.iter().map(|var| (var.label.clone(), output)));
        }
        names.truncate(count);
        if names.len() < count {
            names.clear();
        }
        names
    }

    /// What IL has no instruction for, as the operand it is in Structured Text.
    fn fragment(&mut self, expr: &Expr, why: &str) {
        let text = self.text(expr);
        let what = format!("{text} stays Structured Text, the operand of LD: {why}");
        self.warnings.push((start(expr), what));
        self.op("LD", &text);
    }

    // ------------------------------------------------------------------------------ names

    fn text(&self, expr: &Expr) -> String {
        expr.text(&|name, pos| self.word(name, pos))
    }

    /// A name as the file spells it at `pos`, or right after a dot or a `NOT` there.
    fn word(&self, name: &str, pos: Pos) -> String {
        { self.spelled.range(pos..).take(2) }
            .map(|(_, word)| word)
            .find(|word| word.to_uppercase() == name)
            .map_or_else(|| name.to_owned(), String::clone)
    }

    fn declared_function(&self, name: &str) -> Option<&'a Pou> {
        { self.unit.pous.iter() }.find(|pou| pou.kind == PouKind::Function && pou.name == name)
    }

    /// The type of the value of `expr`, where the file says it and it has a name.
    fn type_of(&self, expr: &Expr) -> Option<String> {
        let named = |ty: &TypeRef| match ty {
            TypeRef::Named(ty, pos) => Some(self.word(ty, *pos)),
            _ => None,
        };
        match expr {
            Expr::Name(name, _) => named(&self.vars.get(name.as_str())?.0.ty),
            Expr::Call(callee, ..) => {
                let Expr::Name(name, _) = &**callee else {
                    return None;
                };
                if let Some(function) = self.declared_function(name) {
                    return named(function.ret.as_ref()?);
                }
                let (_, to) = name.rsplit_once("_TO_")?;
                Type::elementary(to).map(|_| to.to_owned())
            }
            // An integer on one of its type, or on a number, is of its type.
            Expr::Binary(
                BinOp::Add | BinOp::Sub | BinOp::Mul | BinOp::Div | BinOp::Mod,
                left,
                right,
                _,
            ) => {
                let number = |expr: &Expr| matches!(expr, Expr::Lit(Value::Int(_), _));
                let (of_left, of_right) = (self.type_of(left), self.type_of(right));
                let ty = if of_left == of_right || number(right) {
                    of_left?
                } else if number(left) {
                    of_right?
                } else {
                    return None;
                };
                let known = Type::elementary(&ty.to_uppercase());
                matches!(known, Some(Type::Int { .. })).then_some(ty)
            }
            _ => None,
        }
    }

    /// Whether `expr` is a constant: a literal, or a variable declared `CONSTANT`.
    fn is_constant(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Lit(..) | Expr::Typed(..) | Expr::EnumValue(..) => true,
            Expr::Name(name, _) => { self.vars.get(name.as_str()) }.is_some_and(|var| var.1),
            _ => false,
        }
    }

    /// Whether working `expr` out once more gives the same and changes nothing: it calls no
    /// function but a standard one whose value depends on its arguments alone.
    fn is_pure(&self, expr: &Expr) -> bool {
        match expr {
            Expr::Lit(..)
            | Expr::Typed(..)
            | Expr::Name(..)
            | Expr::Direct(..)
            | Expr::EnumValue(..) => true,
            Expr::Member(base, ..)
            | Expr::Part(base, ..)
            | Expr::Deref(base, _)
            | Expr::Unary(_, base, _) => self.is_pure(base),
            Expr::Index(base, indices, _) => {
                self.is_pure(base) && indices.iter().all(|index| self.is_pure(index))
            }
            Expr::Binary(_, left, right, _) => self.is_pure(left) && self.is_pure(right),
            Expr::Call(callee, args, _) => {
                let Expr::Name(name, _) = &**callee else {
                    return false;
                };
                let standard = name.contains("_TO_")
                    || name.starts_with("TO_")
                    || Builtin::lookup(name).is_some_and(Builtin::is_pure);
                standard
                    && self.declared_function(name).is_none()
                    && args.iter().all(|arg| {
                        !arg.output && arg.value.as_ref().is_some_and(|value| self.is_pure(value))
                    })
            }
        }
    }
}

// ----------------------------------------------------------------------------------- the tree

/// `left op right`
fn binary(op: BinOp, left: &Expr, right: &Expr) -> Expr {
    let pos = left.pos();
    Expr::Binary(op, Box::new(left.clone()), Box::new(right.clone()), pos)
}

/// The place of the first word of `expr`: the tree has that of its operator, or of its dot.
fn start(expr: &Expr) -> Pos {
    match expr {
        Expr::Member(base, ..)
        | Expr::Part(base, ..)
        | Expr::Index(base, ..)
        | Expr::Deref(base, _)
        | Expr::Call(base, ..)
        | Expr::Binary(_, base, ..) => start(base),
        _ => expr.pos(),
    }
}

/// Whether IL takes `expr` as an operand as it is: a literal, or a variable, an element or a
/// member of one.
fn is_operand(expr: &Expr) -> bool {
    match expr {
        Expr::Lit(..)
        | Expr::Typed(..)
        | Expr::Name(..)
        | Expr::Direct(..)
        | Expr::EnumValue(..) => true,
        Expr::Member(base, ..)
        | Expr::Part(base, ..)
        | Expr::Deref(base, _)
        | Expr::Index(base, ..) => is_operand(base),
        Expr::Unary(..) | Expr::Binary(..) | Expr::Call(..) => false,
    }
}

/// The instruction for `op`.
fn instruction(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "ADD",
        BinOp::Sub => "SUB",
        BinOp::Mul => "MUL",
        BinOp::Div => "DIV",
        BinOp::Mod => "MOD",
        BinOp::Pow => "EXPT",
        BinOp::Eq => "EQ",
        BinOp::Ne => "NE",
        BinOp::Lt => "LT",
        BinOp::Le => "LE",
        BinOp::Gt => "GT",
        BinOp::Ge => "GE",
        BinOp::And => "AND",
        BinOp::Or => "OR",
        BinOp::Xor => "XOR",
    }
}

/// The operator that the function `name` is: `ADD(a, b)` is `a + b`.
fn operator(name: &str) -> Option<BinOp> {
    [
        BinOp::Add,
        BinOp::Sub,
        BinOp::Mul,
        BinOp::Div,
        BinOp::Mod,
        BinOp::Eq,
        BinOp::Ne,
        BinOp::Lt,
        BinOp::Le,
        BinOp::Gt,
        BinOp::Ge,
        BinOp::And,
        BinOp::Or,
        BinOp::Xor,
    ]
    .into_iter()
    .find(|op| instruction(*op) == name)
}

/// Whether the function of `op` takes more than two values, each on the result of those before.
fn is_extensible(op: BinOp) -> bool {
    matches!(
        op,
        BinOp::Add | BinOp::Mul | BinOp::And | BinOp::Or | BinOp::Xor
    )
}

/// Whether a step that is a number counts up or down.
fn sign(by: &Expr) -> Option<Ordering> {
    match by {
        Expr::Lit(Value::Int(n), _) | Expr::Typed(_, Value::Int(n), _) => Some(n.cmp(&0)),
        Expr::Lit(Value::Big(_), _) | Expr::Typed(_, Value::Big(_), _) => Some(Ordering::Greater),
        _ => None,
    }
}

/// The names of the parameters of a standard function called with `count` values, none of them
/// an output; none when they are not known here.
fn standard(name: &str, count: usize) -> Vec<(String, bool)> {
    // LIMIT_INT has the parameters of LIMIT.
    let name = match (Builtin::typed(name), name.split_once('_')) {
        (Some(_), Some((function, _))) => function,
        _ => name,
    };
    let named = |names: &[&str]| names.iter().map(|name| (*name).to_owned()).collect();
    let numbered = |from: usize, to: usize| (from..=to).map(|n| format!("IN{n}")).collect();
    let names: Vec<String> = match name {
        "LIMIT" => named(&["MN", "IN", "MX"]),
        "SEL" => named(&["G", "IN0", "IN1"]),
        "MUX" if count > 1 => {
            let values: Vec<String> = numbered(0, count - 2);
            std::iter::once("K".to_owned()).chain(values).collect()
        }
        "MIN" | "MAX" | "EXPT" | "CONCAT" | "FIND" => numbered(1, count),
        "SHL" | "SHR" | "ROL" | "ROR" => named(&["IN", "N"]),
        "LEFT" | "RIGHT" => named(&["IN", "L"]),
        "MID" | "DELETE" => named(&["IN", "L", "P"]),
        "INSERT" => named(&["IN1", "IN2", "P"]),
        "REPLACE" => named(&["IN1", "IN2", "L", "P"]),
        "ATAN2" => named(&["Y", "X"]),
        _ => Vec::new(),
    };
    match names.len() == count {
        true => names.into_iter().map(|name| (name, false)).collect(),
        false => Vec::new(),
    }
}
