//! A visitor of one's own, written as another crate would: it converts a body to C.

use plc_emu_st::{
    Pos, Value,
    ast::{Arg, BinOp, CaseLabel, Expr, Stmt, UnOp},
    parse,
    visitor::Visitor,
};

/// A piece of C, or what there is none for.
type C = Result<String, String>;

struct ToC;

impl ToC {
    fn block(&mut self, stmts: &[Stmt]) -> C {
        let stmts: Result<Vec<String>, String> =
            stmts.iter().map(|stmt| self.visit_stmt(stmt)).collect();
        Ok(format!("{{ {} }}", stmts?.join(" ")))
    }
}

impl Visitor for ToC {
    type StmtOutput = C;
    type ExprOutput = C;

    fn visit_assign(&mut self, target: &Expr, value: &Expr, _: Pos) -> C {
        let (target, value) = (self.visit_expr(target)?, self.visit_expr(value)?);
        Ok(format!("{target} = {value};"))
    }

    fn visit_refer(&mut self, _: &Expr, _: &Expr, pos: Pos) -> C {
        Err(format!("line {}: REF= has no C here", pos.line))
    }

    fn visit_attempt(&mut self, _: &Expr, _: &Expr, pos: Pos) -> C {
        Err(format!("line {}: ?= has no C here", pos.line))
    }

    fn visit_call_stmt(&mut self, call: &Expr, _: Pos) -> C {
        Ok(format!("{};", self.visit_expr(call)?))
    }

    fn visit_if(&mut self, arms: &[(Expr, Vec<Stmt>)], otherwise: &[Stmt]) -> C {
        let mut parts = Vec::new();
        for (condition, body) in arms {
            let (condition, body) = (self.visit_expr(condition)?, self.block(body)?);
            parts.push(format!("if ({condition}) {body}"));
        }
        if !otherwise.is_empty() {
            parts.push(self.block(otherwise)?);
        }
        Ok(parts.join(" else "))
    }

    fn visit_case(
        &mut self,
        selector: &Expr,
        arms: &[(Vec<CaseLabel>, Vec<Stmt>)],
        otherwise: &[Stmt],
        pos: Pos,
    ) -> C {
        let mut out = format!("switch ({}) {{", self.visit_expr(selector)?);
        for (labels, body) in arms {
            for label in labels {
                let CaseLabel::One(value) = label else {
                    return Err(format!("line {}: a range has no C here", pos.line));
                };
                out += &format!(" case {}:", self.visit_expr(value)?);
            }
            out += &format!(" {} break;", self.block(body)?);
        }
        Ok(format!("{out} default: {} }}", self.block(otherwise)?))
    }

    fn visit_for(
        &mut self,
        var: &Expr,
        from: &Expr,
        to: &Expr,
        by: Option<&Expr>,
        body: &[Stmt],
        pos: Pos,
    ) -> C {
        if by.is_some() {
            return Err(format!("line {}: BY has no C here", pos.line));
        }
        let (var, from) = (self.visit_expr(var)?, self.visit_expr(from)?);
        let (to, body) = (self.visit_expr(to)?, self.block(body)?);
        Ok(format!(
            "for ({var} = {from}; {var} <= {to}; {var}++) {body}"
        ))
    }

    fn visit_while(&mut self, condition: &Expr, body: &[Stmt], _: Pos) -> C {
        let (condition, body) = (self.visit_expr(condition)?, self.block(body)?);
        Ok(format!("while ({condition}) {body}"))
    }

    fn visit_repeat(&mut self, body: &[Stmt], condition: &Expr, _: Pos) -> C {
        let (body, condition) = (self.block(body)?, self.visit_expr(condition)?);
        Ok(format!("do {body} while (!{condition});"))
    }

    fn visit_exit(&mut self, _: Pos) -> C {
        Ok("break;".into())
    }

    fn visit_continue(&mut self, _: Pos) -> C {
        Ok("continue;".into())
    }

    fn visit_return(&mut self, _: Pos) -> C {
        Ok("return;".into())
    }

    fn visit_operand(&mut self, expr: &Expr) -> C {
        Ok(expr.to_string())
    }

    fn visit_literal(&mut self, expr: &Expr, value: &Value) -> C {
        match value {
            Value::Bool(value) => Ok(value.to_string()),
            _ => self.visit_operand(expr),
        }
    }

    fn visit_unary(&mut self, _: &Expr, op: UnOp, operand: &Expr) -> C {
        let sign = match op {
            UnOp::Neg => '-',
            UnOp::Not => '!',
        };
        Ok(format!("{sign}{}", self.visit_expr(operand)?))
    }

    fn visit_binary(&mut self, expr: &Expr, op: BinOp, left: &Expr, right: &Expr) -> C {
        let op = match op {
            BinOp::Eq => "==",
            BinOp::Ne => "!=",
            BinOp::And => "&&",
            BinOp::Or => "||",
            BinOp::Mod => "%",
            BinOp::Pow => return Err(format!("line {}: ** has no C here", expr.pos().line)),
            op => op.symbol(),
        };
        let (left, right) = (self.visit_expr(left)?, self.visit_expr(right)?);
        Ok(format!("({left} {op} {right})"))
    }

    fn visit_call(&mut self, _: &Expr, callee: &Expr, args: &[Arg]) -> C {
        let callee = self.visit_expr(callee)?;
        let args: Result<Vec<String>, String> = { args.iter() }
            .filter_map(|arg| arg.value.as_ref())
            .map(|value| self.visit_expr(value))
            .collect();
        Ok(format!("{callee}({})", args?.join(", ")))
    }
}

/// The C of a program with these statements, in Structured Text or Instruction List.
fn to_c(body: &str) -> C {
    let vars = "VAR a, b : BOOL; i, n : INT; END_VAR";
    let source = format!("PROGRAM P\n{vars}\n{body}\nEND_PROGRAM\n");
    let unit = parse(&source, "test.st").unwrap_or_else(|error| panic!("{error}"));
    ToC.block(&unit.pous[0].body)
}

#[test]
fn a_visitor_of_ones_own_converts_structured_text() {
    for (st, c) in [
        ("a := NOT b AND i <> 3;", "{ A = (!B && (I != 3)); }"),
        (
            "IF a THEN n := 1; ELSIF b THEN RETURN; ELSE b := TRUE; END_IF;",
            "{ if (A) { N = 1; } else if (B) { return; } else { B = true; } }",
        ),
        (
            "CASE i OF 1, 2: n := MAX(i, 5); ELSE n := -i; END_CASE;",
            "{ switch (I) { case 1: case 2: { N = MAX(I, 5); } break; default: { N = -I; } } }",
        ),
        (
            "FOR i := 0 TO 9 DO IF i MOD 2 = 0 THEN CONTINUE; END_IF; n := n + i; END_FOR;",
            "{ for (I = 0; I <= 9; I++) { if (((I % 2) == 0)) { continue; } N = (N + I); } }",
        ),
        (
            "REPEAT i := i + 1; UNTIL i > 5 END_REPEAT; WHILE a DO EXIT; END_WHILE;",
            "{ do { I = (I + 1); } while (!(I > 5)); while (A) { break; } }",
        ),
    ] {
        assert_eq!(to_c(st).as_deref(), Ok(c), "{st}");
    }
    assert_eq!(
        to_c("n := i ** 2;"),
        Err("line 3: ** has no C here".to_owned())
    );
}

#[test]
fn a_body_in_instruction_list_is_the_same_tree() {
    let il = "LD a\nANDN b\nST a\nLD i\nADD 1\nST n";
    let st = "a := a AND NOT b; n := i + 1;";
    assert_eq!(to_c(il), to_c(st));
    assert_eq!(to_c(il).as_deref(), Ok("{ A = (A && !B); N = (I + 1); }"));
}
