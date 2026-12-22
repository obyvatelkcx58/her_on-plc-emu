use crate::{
    ast::{Arg, BinOp, Expr, UnOp, VarClass},
    builtins::StdFb,
    il_writer::{Done, IlWriter, Params, instruction, is_operand, standard, start},
    names::{self},
    visitor::Visitor,
};

impl<'a> IlWriter<'a> {
    /// `op` on the current result and `right`.
    pub(super) fn apply(&mut self, op: BinOp, right: &Expr) -> Done {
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
        let worked = self.apart(|writer| writer.visit_expr(right))?;
        self.op(&format!("{word}("), "");
        self.items
            .extend(worked.into_iter().map(|item| item.deeper(1)));
        self.op(")", "");
        Ok(())
    }

    /// The parameters of a call. Those it gives by their order have names as well when one of
    /// them has to be worked out: operands stand alone.
    pub(super) fn params(&mut self, callee: &Expr, args: &[Arg]) -> Done<Params> {
        let mut params = Vec::with_capacity(args.len());
        let operands = { args.iter() }.all(|arg| arg.value.as_ref().is_some_and(is_operand));
        let by_name = args.iter().any(|arg| arg.name.is_some());
        let names = match by_name || operands {
            true => Vec::new(),
            false => self.parameters(callee, args.len()),
        };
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
                    (head, self.apart(|writer| writer.visit_expr(value))?)
                }
                Some(value) => (format!("{head}{}", self.text(value)), Vec::new()),
                None => (head.trim_end().to_owned(), Vec::new()),
            });
        }
        Ok((by_name || !names.is_empty(), params))
    }

    /// The names of the first `count` parameters of what `callee` calls, and whether each is an
    /// output; none when they are not known here.
    fn parameters(&self, callee: &Expr, count: usize) -> Vec<(String, bool)> {
        let is_output = |class| match class {
            VarClass::Input | VarClass::InOut => Some(false),
            VarClass::Output => Some(true),
            _ => None,
        };
        let mut names = Vec::new();
        if let Some(pou) = self.names.called(callee) {
            for pou in self.names.line(pou) {
                for block in &pou.blocks {
                    let Some(output) = is_output(block.class) else {
                        continue;
                    };
                    names.extend(block.vars.iter().map(|var| (var.label.clone(), output)));
                }
            }
        } else if let Some(ty) = self.names.type_of(callee) {
            let block = names::named(&ty).and_then(StdFb::lookup);
            let fields = block.map_or(&[][..], StdFb::fields).iter();
            names.extend(fields.filter_map(|f| Some((f.name.to_owned(), is_output(f.class)?))));
        } else if let Expr::Name(name, _) = callee {
            return standard(name, count);
        }
        names.truncate(count);
        if names.len() < count {
            names.clear();
        }
        names
    }

    /// What IL has no instruction for, as the operand it is in Structured Text.
    pub(super) fn fragment(&mut self, expr: &Expr, why: &str) {
        let text = self.text(expr);
        let what = format!("{text} stays Structured Text, the operand of LD: {why}");
        self.warnings.push((start(expr), what));
        self.op("LD", &text);
    }
}
