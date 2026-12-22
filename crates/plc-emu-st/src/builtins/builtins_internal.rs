use crate::{
    ast::{BinOp, UnOp},
    builtins::Builtin,
    value::{self, Coding, Type, Value, fit, unsigned},
};

/// `function(args)`, for a function that [`Builtin::is_pure`]. `width` is the type of the
/// first argument when it is an integer and the program tells: bits and sign, for shifts.
pub fn pure(function: Builtin, args: &[Value], width: Option<(u8, bool)>) -> Result<Value, String> {
    use Builtin::*;
    let (fewest, most) = function.arity();
    if args.len() < fewest || args.len() > most {
        return Err("the wrong number of arguments".into());
    }
    let real = |at: usize| match &args[at] {
        Value::Int(n) => Ok(*n as f64),
        Value::Big(n) => Ok(*n as f64),
        Value::Real(x) => Ok(*x),
        other => Err(format!(
            "argument {} must be a number, not {}",
            at + 1,
            other.kind()
        )),
    };
    let int = |at: usize| match &args[at] {
        Value::Int(n) => Ok(*n),
        Value::Big(_) => Ok(i64::MAX),
        other => Err(format!(
            "argument {} must be an integer, not {}",
            at + 1,
            other.kind()
        )),
    };
    let bits = |at: usize| {
        args[at].bits().ok_or_else(|| {
            format!(
                "argument {} must be an integer, not {}",
                at + 1,
                args[at].kind()
            )
        })
    };
    let text = |at: usize| match &args[at] {
        Value::Str(s) => Ok(s.as_str()),
        other => Err(format!(
            "argument {} must be a string, not {}",
            at + 1,
            other.kind()
        )),
    };
    let fold = |op: BinOp| -> Result<Value, String> {
        let mut total = args[0].clone();
        for arg in &args[1..] {
            total = value::binary(op, total, arg.clone())?;
        }
        Ok(total)
    };
    let chain = |op: BinOp| -> Result<Value, String> {
        for pair in args.windows(2) {
            if value::binary(op, pair[0].clone(), pair[1].clone())? != Value::Bool(true) {
                return Ok(Value::Bool(false));
            }
        }
        Ok(Value::Bool(true))
    };
    // The smaller of two, or the larger.
    let pick = |a: &Value, b: &Value, larger: bool| -> Result<Value, String> {
        let b_wins = value::binary(
            if larger { BinOp::Gt } else { BinOp::Lt },
            b.clone(),
            a.clone(),
        )?;
        Ok(if b_wins == Value::Bool(true) {
            b.clone()
        } else {
            a.clone()
        })
    };
    Ok(match function {
        Abs => match &args[0] {
            Value::Int(n) => unsigned(n.unsigned_abs()),
            Value::Big(n) => Value::Big(*n),
            Value::Real(x) => Value::Real(x.abs()),
            Value::Time(ms) => Value::Time(ms.wrapping_abs()),
            Value::LTime(ns) => Value::LTime(ns.wrapping_abs()),
            other => return Err(format!("ABS of {} makes no sense", other.kind())),
        },
        Sqrt => Value::Real(real(0)?.sqrt()),
        Ln => Value::Real(real(0)?.ln()),
        Log => Value::Real(real(0)?.log10()),
        Exp => Value::Real(real(0)?.exp()),
        Sin => Value::Real(real(0)?.sin()),
        Cos => Value::Real(real(0)?.cos()),
        Tan => Value::Real(real(0)?.tan()),
        Asin => Value::Real(real(0)?.asin()),
        Acos => Value::Real(real(0)?.acos()),
        Atan => Value::Real(real(0)?.atan()),
        Atan2 => Value::Real(real(0)?.atan2(real(1)?)),
        Expt => Value::Real(real(0)?.powf(real(1)?)),
        Min | Max => {
            let mut best = args[0].clone();
            for arg in &args[1..] {
                best = pick(&best, arg, function == Max)?;
            }
            best
        }
        Limit => pick(&pick(&args[0], &args[1], true)?, &args[2], false)?,
        Sel => match args[0].as_bool() {
            Some(true) => args[2].clone(),
            Some(false) => args[1].clone(),
            None => return Err(format!("SEL chooses by a BOOL, not {}", args[0].kind())),
        },
        Mux => {
            let which = int(0)?;
            match usize::try_from(which)
                .ok()
                .and_then(|which| args.get(which + 1))
            {
                Some(value) => value.clone(),
                None => return Err(format!("MUX has no input {which}")),
            }
        }
        Shl | Shr | Rol | Ror => {
            let (size, signed) = width.unwrap_or((64, true));
            let count = int(1)?;
            if count < 0 {
                return Err("a shift by a negative count".into());
            }
            let mask = if size >= 64 {
                u64::MAX
            } else {
                (1u64 << size) - 1
            };
            let word = bits(0)? & mask;
            let width = u32::from(size);
            let turn = (count % i64::from(size)) as u32;
            let out = match function {
                Shl if count >= i64::from(size) => 0,
                Shl => (word << count) & mask,
                Shr if count >= i64::from(size) => 0,
                Shr => word >> count,
                _ if turn == 0 => word,
                Rol => ((word << turn) | (word >> (width - turn))) & mask,
                _ => ((word >> turn) | (word << (width - turn))) & mask,
            };
            fit(out as i64, size, signed)
        }
        Trunc | Round | Floor | Ceil => match &args[0] {
            Value::Int(_) | Value::Big(_) => args[0].clone(),
            Value::Real(x) => value::nearest(match function {
                Trunc => x.trunc(),
                Round => *x,
                Floor => x.floor(),
                _ => x.ceil(),
            }),
            other => return Err(format!("argument 1 must be a number, not {}", other.kind())),
        },
        Add => fold(BinOp::Add)?,
        Mul => fold(BinOp::Mul)?,
        Sub => fold(BinOp::Sub)?,
        Div => fold(BinOp::Div)?,
        Mod => fold(BinOp::Mod)?,
        And => fold(BinOp::And)?,
        Or => fold(BinOp::Or)?,
        Xor => fold(BinOp::Xor)?,
        Gt => chain(BinOp::Gt)?,
        Ge => chain(BinOp::Ge)?,
        Eq => chain(BinOp::Eq)?,
        Le => chain(BinOp::Le)?,
        Lt => chain(BinOp::Lt)?,
        Ne => chain(BinOp::Ne)?,
        Not => value::unary(UnOp::Not, args[0].clone(), width)?,
        Move => args[0].clone(),
        Len => Value::Int(text(0)?.chars().count() as i64),
        Concat => {
            let mut joined = String::new();
            for at in 0..args.len() {
                joined.push_str(text(at)?);
            }
            Value::Str(joined)
        }
        Left => Value::Str(text(0)?.chars().take(int(1)?.max(0) as usize).collect()),
        Right => {
            let chars: Vec<char> = text(0)?.chars().collect();
            let keep = (int(1)?.max(0) as usize).min(chars.len());
            Value::Str(chars[chars.len() - keep..].iter().collect())
        }
        Mid => {
            let (length, from) = (int(1)?.max(0) as usize, int(2)?.max(1) as usize);
            Value::Str(text(0)?.chars().skip(from - 1).take(length).collect())
        }
        Find => {
            let (hay, needle) = (text(0)?, text(1)?);
            Value::Int(
                hay.find(needle)
                    .map_or(0, |at| hay[..at].chars().count() as i64 + 1),
            )
        }
        // INSERT(IN1, IN2, P): IN2 after the P-th character of IN1.
        Insert => {
            let mut chars: Vec<char> = text(0)?.chars().collect();
            let after = (int(2)?.max(0) as usize).min(chars.len());
            chars.splice(after..after, text(1)?.chars());
            Value::Str(chars.into_iter().collect())
        }
        // DELETE(IN, L, P): L characters of IN from the P-th on.
        Delete => {
            let mut chars: Vec<char> = text(0)?.chars().collect();
            let (length, from) = (int(1)?.max(0) as usize, int(2)?.max(1) as usize);
            let from = (from - 1).min(chars.len());
            chars.drain(from..(from + length).min(chars.len()));
            Value::Str(chars.into_iter().collect())
        }
        // REPLACE(IN1, IN2, L, P): L characters of IN1 from the P-th on become IN2.
        Replace => {
            let mut chars: Vec<char> = text(0)?.chars().collect();
            let (length, from) = (int(2)?.max(0) as usize, int(3)?.max(1) as usize);
            let from = (from - 1).min(chars.len());
            chars.splice(from..(from + length).min(chars.len()), text(1)?.chars());
            Value::Str(chars.into_iter().collect())
        }
        ConcatDateTod => match (&args[0], &args[1]) {
            (Value::Date(date), Value::Tod(tod)) => Value::Dt(date + tod),
            (date, tod) => {
                return Err(format!(
                    "CONCAT_DATE_TOD takes a date and a time of day, not {} and {}",
                    date.kind(),
                    tod.kind()
                ));
            }
        },
        ConcatDateLtod => match (&args[0], Type::LTod.coerce(args[1].clone())) {
            (Value::Date(date), Ok(Value::LTod(ns))) => Value::LDt(
                date.checked_mul(value::MS_NS)
                    .and_then(|date| date.checked_add(ns))
                    .ok_or_else(|| format!("{} is too far away for an LDT", args[0]))?,
            ),
            (date, _) => {
                return Err(format!(
                    "CONCAT_DATE_LTOD takes a date and a time of day, not {} and {}",
                    date.kind(),
                    args[1].kind()
                ));
            }
        },
        ConcatLtod => Type::LTod.coerce(pure(ConcatTod, args, width)?)?,
        ConcatLdt => Type::LDt.coerce(pure(ConcatDt, args, width)?)?,
        IsValid => match &args[0] {
            Value::Real(x) => Value::Bool(x.is_finite()),
            other => {
                return Err(format!(
                    "IS_VALID takes a real number, not {}",
                    other.kind()
                ));
            }
        },
        IsValidBcd => {
            let coded = bits(0)?;
            Value::Bool((0..16).all(|at| (coded >> (4 * at)) & 0xF <= 9))
        }
        LenCodeUnit(coding) => {
            let units = match coding {
                Coding::Byte => text(0)?.chars().count(),
                Coding::Utf16 => text(0)?.encode_utf16().count(),
                Coding::Utf8 => text(0)?.len(),
            };
            Value::Int(units as i64)
        }
        Swap => match (&args[0], width) {
            (Value::Array(items), width) => Value::Array(
                { items.iter() }
                    .map(|item| pure(Swap, std::slice::from_ref(item), width))
                    .collect::<Result<_, _>>()?,
            ),
            (Value::Real(x), Some((32, _))) => {
                let bits = (*x as f32).to_bits().swap_bytes();
                Value::Real(f64::from(f32::from_bits(bits)))
            }
            (Value::Real(x), _) => Value::Real(f64::from_bits(x.to_bits().swap_bytes())),
            (_, width) => {
                let (size, signed) = width.unwrap_or((64, false));
                fit((bits(0)?.swap_bytes() >> (64 - size)) as i64, size, signed)
            }
        },
        ToBytes(coding) => {
            let text = text(0)?;
            let mut bytes: Vec<u8> = match coding {
                Coding::Byte => { text.chars() }
                    .map(|c| u8::try_from(u32::from(c)).unwrap_or(b'?'))
                    .collect(),
                Coding::Utf16 => text.encode_utf16().flat_map(u16::to_le_bytes).collect(),
                Coding::Utf8 => text.as_bytes().to_vec(),
            };
            if let Some(room) = args.get(1).and_then(Value::as_i64) {
                bytes.resize(usize::try_from(room).unwrap_or(0), 0);
            }
            Value::Array(
                bytes
                    .into_iter()
                    .map(|b| Value::Int(i64::from(b)))
                    .collect(),
            )
        }
        FromBytes(coding) => {
            let Value::Array(items) = &args[0] else {
                return Err(format!(
                    "an array of bytes becomes a text, not {}",
                    args[0].kind()
                ));
            };
            let bytes = items.iter().map(|item| item.as_i64().unwrap_or(0) as u8);
            Value::Str(match coding {
                Coding::Byte => bytes.take_while(|b| *b != 0).map(char::from).collect(),
                Coding::Utf8 => {
                    let bytes: Vec<u8> = bytes.take_while(|b| *b != 0).collect();
                    String::from_utf8_lossy(&bytes).into_owned()
                }
                Coding::Utf16 => {
                    let bytes: Vec<u8> = bytes.collect();
                    let units: Vec<u16> = { bytes.chunks(2) }
                        .map(|pair| {
                            u16::from_le_bytes([pair[0], pair.get(1).copied().unwrap_or(0)])
                        })
                        .take_while(|unit| *unit != 0)
                        .collect();
                    String::from_utf16_lossy(&units)
                }
            })
        }
        ConcatDate | ConcatTod | ConcatDt => {
            let mut parts = [0; 7];
            for (at, part) in parts.iter_mut().enumerate().take(args.len()) {
                *part = int(at)?;
            }
            let date = |parts: &[i64]| {
                value::date_of(parts[0], parts[1], parts[2]).ok_or_else(|| {
                    format!("there is no day {}-{}-{}", parts[0], parts[1], parts[2])
                })
            };
            let tod = |parts: &[i64]| {
                value::tod_of(parts[0], parts[1], parts[2], parts[3]).ok_or_else(|| {
                    let [hour, minute, second, ms] = [parts[0], parts[1], parts[2], parts[3]];
                    format!("there is no time of day {hour}:{minute}:{second}.{ms}")
                })
            };
            match function {
                ConcatDate => Value::Date(date(&parts)?),
                ConcatTod => Value::Tod(tod(&parts)?),
                _ => Value::Dt(date(&parts)? + tod(&parts[3..])?),
            }
        }
        SplitDate | SplitTod | SplitDt => {
            let parts: Vec<i64> = match (function, &args[0]) {
                (SplitDate, Value::Date(ms)) => value::date_parts(*ms).to_vec(),
                (SplitTod, Value::Tod(ms)) => value::tod_parts(*ms).to_vec(),
                (SplitTod, Value::LTod(ns)) => value::tod_parts(ns / value::MS_NS).to_vec(),
                (SplitDt, Value::Dt(_) | Value::LDt(_)) => {
                    let ms = match Type::Dt.coerce(args[0].clone())? {
                        Value::Dt(ms) => ms,
                        _ => 0,
                    };
                    let mut parts = value::date_parts(ms).to_vec();
                    parts.extend(value::tod_parts(ms.rem_euclid(value::DAY_MS)));
                    parts
                }
                (_, other) => return Err(format!("{} has no such parts", other.kind())),
            };
            Value::Array(parts.into_iter().map(Value::Int).collect())
        }
        DayOfWeek => match &args[0] {
            // The first day of 1970 was a Thursday.
            Value::Date(ms) | Value::Dt(ms) => {
                Value::Int((ms.div_euclid(value::DAY_MS) + 4).rem_euclid(7))
            }
            Value::LDt(ns) => {
                Value::Int((ns.div_euclid(value::DAY_MS * value::MS_NS) + 4).rem_euclid(7))
            }
            other => return Err(format!("DAY_OF_WEEK of {} makes no sense", other.kind())),
        },
        CharCode => Value::Int(
            text(0)?
                .chars()
                .next()
                .map_or(0, |c| i64::from(u32::from(c))),
        ),
        FromBcd => {
            let coded = bits(0)?;
            let mut number = 0i64;
            for nibble in (0..16).rev().map(|at| (coded >> (4 * at)) & 0xF) {
                if nibble > 9 {
                    return Err(format!("16#{coded:X} is not binary coded decimal"));
                }
                number = number * 10 + nibble as i64;
            }
            Value::Int(number)
        }
        ToBcd => {
            let number = int(0)?;
            let size = width.map_or(64, |(size, _)| size);
            let digits = usize::from(size / 4);
            let text = number.to_string();
            if number < 0 || text.len() > digits {
                return Err(format!(
                    "{number} does not fit in {digits} digits of binary coded decimal"
                ));
            }
            unsigned(
                text.bytes()
                    .fold(0, |coded, digit| coded << 4 | u64::from(digit - b'0')),
            )
        }
        EmuDt | EmuTime | EmuUnix | EmuRandom | EmuLog | EmuIdle => {
            return Err("this function needs a running machine".into());
        }
    })
}
