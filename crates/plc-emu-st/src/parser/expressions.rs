use crate::{
    Error, Pos,
    ast::{Arg, BinOp, Expr, UnOp},
    lexer::Tok,
    parser::{Parser, RESERVED, dotted},
    value::{self, Type, Value},
};

impl<'a> Parser<'a> {
    pub(super) fn expr(&mut self) -> Result<Expr, Error> {
        self.binary(0)
    }

    /// The operator at the head, if it binds at `level`: `OR` loosest, `**` tightest. A sign and
    /// `NOT` bind tighter than any: `-2 ** 2` is 4.
    fn operator(&self, level: usize) -> Option<BinOp> {
        let word = match self.peek() {
            Tok::Word(word) => word.as_str(),
            _ => "",
        };
        Some(match (level, self.peek(), word) {
            (0, _, "OR") => BinOp::Or,
            (1, _, "XOR") => BinOp::Xor,
            (2, _, "AND") | (2, Tok::Amp, _) => BinOp::And,
            (3, Tok::Eq, _) => BinOp::Eq,
            (3, Tok::Ne, _) => BinOp::Ne,
            (4, Tok::Lt, _) => BinOp::Lt,
            (4, Tok::Le, _) => BinOp::Le,
            (4, Tok::Gt, _) => BinOp::Gt,
            (4, Tok::Ge, _) => BinOp::Ge,
            (5, Tok::Plus, _) => BinOp::Add,
            (5, Tok::Minus, _) => BinOp::Sub,
            (6, Tok::Star, _) => BinOp::Mul,
            (6, Tok::Slash, _) => BinOp::Div,
            (6, _, "MOD") => BinOp::Mod,
            (7, Tok::Power, _) => BinOp::Pow,
            _ => return None,
        })
    }

    fn binary(&mut self, level: usize) -> Result<Expr, Error> {
        if level > 7 {
            return self.unary();
        }
        let mut left = self.binary(level + 1)?;
        while let Some(op) = self.operator(level) {
            let pos = self.pos();
            self.next();
            let right = self.binary(level + 1)?;
            left = Expr::Binary(op, Box::new(left), Box::new(right), pos);
        }
        Ok(left)
    }

    fn negated(operand: Expr, pos: Pos) -> Expr {
        match operand {
            Expr::Lit(Value::Int(n), _) => Expr::Lit(Value::Int(n.wrapping_neg()), pos),
            Expr::Lit(Value::Real(x), _) => Expr::Lit(Value::Real(-x), pos),
            Expr::Lit(Value::Time(ms), _) => Expr::Lit(Value::Time(ms.wrapping_neg()), pos),
            Expr::Lit(Value::LTime(ns), _) => Expr::Lit(Value::LTime(ns.wrapping_neg()), pos),
            other => Expr::Unary(UnOp::Neg, Box::new(other), pos),
        }
    }

    fn unary(&mut self) -> Result<Expr, Error> {
        let pos = self.pos();
        if self.eat(&Tok::Minus) {
            return Ok(Self::negated(self.unary()?, pos));
        }
        if self.eat(&Tok::Plus) {
            return self.unary();
        }
        if self.eat_word("NOT") {
            return Ok(Expr::Unary(UnOp::Not, Box::new(self.unary()?), pos));
        }
        self.postfix()
    }

    pub(super) fn postfix(&mut self) -> Result<Expr, Error> {
        let mut expr = self.primary()?;
        loop {
            let pos = self.pos();
            match self.peek() {
                Tok::Dot => {
                    self.next();
                    expr = match self.next() {
                        Tok::Word(name) => Expr::Member(Box::new(expr), name, pos),
                        Tok::Int(bit) if (0..64).contains(&bit) => {
                            Expr::Part(Box::new(expr), 1, bit as u8, pos)
                        }
                        Tok::Part(bits, index) if index < 64 => {
                            Expr::Part(Box::new(expr), bits, index as u8, pos)
                        }
                        // PLANT.MODE#RUN: a value of an enumeration of a namespace.
                        Tok::Typed(ty)
                            if dotted(&expr).is_some() && matches!(self.peek(), Tok::Word(_)) =>
                        {
                            let namespace = dotted(&expr).unwrap_or_default();
                            let (value, _, _) = self.name()?;
                            Expr::EnumValue(format!("{namespace}.{ty}"), value, pos)
                        }
                        other => {
                            return Err(Error::new(
                                self.file,
                                pos,
                                format!(
                                    "expected a member or a bit number after the dot, found {}",
                                    other.describe()
                                ),
                            ));
                        }
                    };
                }
                Tok::LBracket => {
                    self.next();
                    let mut indices = vec![self.expr()?];
                    while self.eat(&Tok::Comma) {
                        indices.push(self.expr()?);
                    }
                    self.expect(Tok::RBracket)?;
                    expr = Expr::Index(Box::new(expr), indices, pos);
                }
                Tok::Caret => {
                    self.next();
                    expr = Expr::Deref(Box::new(expr), pos);
                }
                Tok::LParen
                    if matches!(
                        expr,
                        Expr::Name(..) | Expr::Member(..) | Expr::Index(..) | Expr::Deref(..)
                    ) =>
                {
                    self.next();
                    expr = Expr::Call(Box::new(expr), self.args()?, pos);
                }
                _ => return Ok(expr),
            }
        }
    }

    fn args(&mut self) -> Result<Vec<Arg>, Error> {
        let mut args = Vec::new();
        if self.eat(&Tok::RParen) {
            return Ok(args);
        }
        loop {
            args.push(self.arg()?);
            if self.eat(&Tok::RParen) {
                return Ok(args);
            }
            self.expect(Tok::Comma)?;
        }
    }

    /// `expr`, `name := expr`, `name => variable` or `NOT name => variable`.
    pub(super) fn arg(&mut self) -> Result<Arg, Error> {
        let pos = self.pos();
        let negated =
            self.is_word("NOT") && matches!(self.peek_at(2), Tok::Arrow) && self.eat_word("NOT");
        let named = matches!(self.peek(), Tok::Word(_))
            && matches!(self.peek_at(1), Tok::Assign | Tok::Arrow);
        if !named {
            return Ok(Arg {
                name: None,
                output: false,
                negated: false,
                value: Some(self.expr()?),
                pos,
            });
        }
        let name = match self.next() {
            Tok::Word(name) => name,
            _ => String::new(),
        };
        let output = matches!(self.next(), Tok::Arrow);
        // An output may be left unconnected: Q => , or Q => )
        let value = if output && matches!(self.peek(), Tok::Comma | Tok::RParen) {
            None
        } else {
            Some(self.expr()?)
        };
        Ok(Arg {
            name: Some(name),
            output,
            negated,
            value,
            pos,
        })
    }

    fn primary(&mut self) -> Result<Expr, Error> {
        let pos = self.pos();
        let found = |tok: &Tok| {
            Error::new(
                self.file,
                pos,
                format!("expected a value, found {}", tok.describe()),
            )
        };
        match self.next() {
            Tok::Int(n) => Ok(Expr::Lit(Value::Int(n), pos)),
            Tok::Big(n) => Ok(Expr::Lit(Value::Big(n), pos)),
            Tok::Real(x) => Ok(Expr::Lit(Value::Real(x), pos)),
            Tok::Str(s) => Ok(Expr::Lit(Value::Str(s), pos)),
            Tok::Wide(s) => {
                let ty = if s.chars().count() == 1 {
                    "WCHAR"
                } else {
                    "WSTRING"
                };
                Ok(Expr::Typed(ty.into(), Value::Str(s), pos))
            }
            Tok::Time(value) => Ok(Expr::Lit(value, pos)),
            Tok::Direct(direct) => Ok(Expr::Direct(direct, pos)),
            // Mode#RUN: a value of an enumeration. The rest are literals of elementary types.
            Tok::Typed(name) if matches!(self.peek(), Tok::Word(word) if word != "TRUE" && word != "FALSE") =>
            {
                let (value, _, _) = self.name()?;
                Ok(Expr::EnumValue(name, value, pos))
            }
            Tok::Typed(name) => {
                let name = match (name.as_str(), self.peek()) {
                    ("U", Tok::Str(s) | Tok::Wide(s)) if s.chars().count() == 1 => "UCHAR".into(),
                    ("U", Tok::Str(_) | Tok::Wide(_)) => "USTRING".into(),
                    _ => name,
                };
                let ty = Type::elementary(&name)
                    .ok_or_else(|| Error::new(self.file, pos, format!("{name} is not a type")))?;
                let negative = self.eat(&Tok::Minus);
                let bits = self.in_a_base();
                let value = match self.next() {
                    Tok::Int(n) => Value::Int(if negative { n.wrapping_neg() } else { n }),
                    Tok::Big(n) if !negative => Value::Big(n),
                    Tok::Real(x) => Value::Real(if negative { -x } else { x }),
                    Tok::Str(s) | Tok::Wide(s) => Value::Str(s),
                    Tok::Word(word) if word == "TRUE" => Value::Bool(true),
                    Tok::Word(word) if word == "FALSE" => Value::Bool(false),
                    other => return Err(found(&other)),
                };
                let value = value::literal_of(&ty, value, bits)
                    .map_err(|message| Error::new(self.file, pos, message))?;
                Ok(Expr::Typed(name, value, pos))
            }
            Tok::LParen => {
                let inner = self.expr()?;
                self.expect(Tok::RParen)?;
                Ok(inner)
            }
            Tok::Word(word) => match word.as_str() {
                "TRUE" => Ok(Expr::Lit(Value::Bool(true), pos)),
                "FALSE" => Ok(Expr::Lit(Value::Bool(false), pos)),
                // The operators written as functions: AND(a, b, c).
                "AND" | "OR" | "XOR" | "MOD" if matches!(self.peek(), Tok::LParen) => {
                    Ok(Expr::Name(word, pos))
                }
                reserved if RESERVED.contains(&reserved) => Err(found(&Tok::Word(word))),
                _ => Ok(Expr::Name(word, pos)),
            },
            other => Err(found(&other)),
        }
    }
}
