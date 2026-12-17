//! The standard functions and function blocks.

use crate::{
    ast::{
        BinOp, UnOp,
        VarClass::{self, Input, Local, Output},
    },
    value::{self, Type, Value, wrap},
};

/// A standard function block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdFb {
    /// `TON`: on delay.
    Ton,
    /// `TOF`: off delay.
    Tof,
    /// `TP`: pulse.
    Tp,
    /// `R_TRIG`: rising edge.
    RTrig,
    /// `F_TRIG`: falling edge.
    FTrig,
    /// `CTU`: up counter.
    Ctu,
    /// `CTD`: down counter.
    Ctd,
    /// `CTUD`: up and down counter.
    Ctud,
    /// `SR`: set dominant latch.
    Sr,
    /// `RS`: reset dominant latch.
    Rs,
    /// `RTC`: a clock, set to `PDT` when `IN` comes on.
    Rtc,
    /// `SEMA`: a semaphore that one of several claims.
    Sema,
}

/// A variable of a standard function block.
#[derive(Debug)]
pub struct Field {
    /// Its name.
    pub name: &'static str,
    /// Its type.
    pub ty: Type,
    /// Input, output, or the block's own.
    pub class: VarClass,
}

const fn field(name: &'static str, ty: Type, class: VarClass) -> Field {
    Field { name, ty, class }
}

static TIMER: [Field; 7] = [
    field("IN", Type::Bool, Input),
    field("PT", Type::Time, Input),
    field("Q", Type::Bool, Output),
    field("ET", Type::Time, Output),
    field("START", Type::Time, Local),
    field("RUN", Type::Bool, Local),
    field("M", Type::Bool, Local),
];
static EDGE: [Field; 3] = [
    field("CLK", Type::Bool, Input),
    field("Q", Type::Bool, Output),
    field("M", Type::Bool, Local),
];
static CTU: [Field; 6] = [
    field("CU", Type::Bool, Input),
    field("R", Type::Bool, Input),
    field("PV", Type::INT, Input),
    field("Q", Type::Bool, Output),
    field("CV", Type::INT, Output),
    field("M", Type::Bool, Local),
];
static CTD: [Field; 6] = [
    field("CD", Type::Bool, Input),
    field("LD", Type::Bool, Input),
    field("PV", Type::INT, Input),
    field("Q", Type::Bool, Output),
    field("CV", Type::INT, Output),
    field("M", Type::Bool, Local),
];
static CTUD: [Field; 10] = [
    field("CU", Type::Bool, Input),
    field("CD", Type::Bool, Input),
    field("R", Type::Bool, Input),
    field("LD", Type::Bool, Input),
    field("PV", Type::INT, Input),
    field("QU", Type::Bool, Output),
    field("QD", Type::Bool, Output),
    field("CV", Type::INT, Output),
    field("MU", Type::Bool, Local),
    field("MD", Type::Bool, Local),
];
static SR: [Field; 3] = [
    field("S1", Type::Bool, Input),
    field("R", Type::Bool, Input),
    field("Q1", Type::Bool, Output),
];
static RS: [Field; 3] = [
    field("S", Type::Bool, Input),
    field("R1", Type::Bool, Input),
    field("Q1", Type::Bool, Output),
];
static RTC: [Field; 6] = [
    field("IN", Type::Bool, Input),
    field("PDT", Type::Dt, Input),
    field("Q", Type::Bool, Output),
    field("CDT", Type::Dt, Output),
    field("OFFSET", Type::Time, Local),
    field("M", Type::Bool, Local),
];
static SEMA: [Field; 4] = [
    field("CLAIM", Type::Bool, Input),
    field("RELEASE", Type::Bool, Input),
    field("BUSY", Type::Bool, Output),
    field("X", Type::Bool, Local),
];

impl StdFb {
    /// The standard function block of this name, in upper case.
    pub fn lookup(name: &str) -> Option<StdFb> {
        Some(match name {
            "TON" => StdFb::Ton,
            "TOF" => StdFb::Tof,
            "TP" => StdFb::Tp,
            "R_TRIG" => StdFb::RTrig,
            "F_TRIG" => StdFb::FTrig,
            "CTU" => StdFb::Ctu,
            "CTD" => StdFb::Ctd,
            "CTUD" => StdFb::Ctud,
            "SR" => StdFb::Sr,
            "RS" => StdFb::Rs,
            "RTC" => StdFb::Rtc,
            "SEMA" => StdFb::Sema,
            _ => return None,
        })
    }

    /// Its name.
    pub fn name(self) -> &'static str {
        match self {
            StdFb::Ton => "TON",
            StdFb::Tof => "TOF",
            StdFb::Tp => "TP",
            StdFb::RTrig => "R_TRIG",
            StdFb::FTrig => "F_TRIG",
            StdFb::Ctu => "CTU",
            StdFb::Ctd => "CTD",
            StdFb::Ctud => "CTUD",
            StdFb::Sr => "SR",
            StdFb::Rs => "RS",
            StdFb::Rtc => "RTC",
            StdFb::Sema => "SEMA",
        }
    }

    /// Its variables, in the order an instance holds them.
    pub fn fields(self) -> &'static [Field] {
        match self {
            StdFb::Ton | StdFb::Tof | StdFb::Tp => &TIMER,
            StdFb::RTrig | StdFb::FTrig => &EDGE,
            StdFb::Ctu => &CTU,
            StdFb::Ctd => &CTD,
            StdFb::Ctud => &CTUD,
            StdFb::Sr => &SR,
            StdFb::Rs => &RS,
            StdFb::Rtc => &RTC,
            StdFb::Sema => &SEMA,
        }
    }
}

/// One call of a standard function block: `vars` are the instance's variables, the inputs
/// already stored, and `now_ms` the time of this scan.
pub fn step(kind: StdFb, vars: &mut [Value], now_ms: i64) {
    if vars.len() < kind.fields().len() {
        return;
    }
    let flag = |vars: &[Value], at: usize| matches!(vars[at], Value::Bool(true));
    let number = |vars: &[Value], at: usize| vars[at].as_i64().unwrap_or(0);
    match kind {
        StdFb::Ton => {
            let preset = number(vars, 1).max(0);
            if flag(vars, 0) {
                if !flag(vars, 5) {
                    vars[4] = Value::Time(now_ms);
                    vars[5] = Value::Bool(true);
                }
                let elapsed = (now_ms - number(vars, 4)).clamp(0, preset);
                vars[3] = Value::Time(elapsed);
                vars[2] = Value::Bool(elapsed >= preset);
            } else {
                vars[5] = Value::Bool(false);
                vars[3] = Value::Time(0);
                vars[2] = Value::Bool(false);
            }
        }
        StdFb::Tof => {
            let preset = number(vars, 1).max(0);
            if flag(vars, 0) {
                vars[2] = Value::Bool(true);
                vars[3] = Value::Time(0);
                vars[5] = Value::Bool(false);
            } else if flag(vars, 2) {
                if !flag(vars, 5) {
                    vars[4] = Value::Time(now_ms);
                    vars[5] = Value::Bool(true);
                }
                let elapsed = (now_ms - number(vars, 4)).clamp(0, preset);
                vars[3] = Value::Time(elapsed);
                if elapsed >= preset {
                    vars[2] = Value::Bool(false);
                    vars[5] = Value::Bool(false);
                }
            }
        }
        StdFb::Tp => {
            let preset = number(vars, 1).max(0);
            let input = flag(vars, 0);
            if flag(vars, 5) {
                let elapsed = now_ms - number(vars, 4);
                if elapsed >= preset {
                    vars[2] = Value::Bool(false);
                    vars[3] = Value::Time(preset);
                    vars[5] = Value::Bool(false);
                } else {
                    vars[3] = Value::Time(elapsed.max(0));
                }
            }
            if !flag(vars, 5) {
                if input && !flag(vars, 6) {
                    vars[4] = Value::Time(now_ms);
                    vars[5] = Value::Bool(true);
                    vars[2] = Value::Bool(true);
                    vars[3] = Value::Time(0);
                } else if !input {
                    vars[3] = Value::Time(0);
                }
            }
            vars[6] = Value::Bool(input);
        }
        StdFb::RTrig => {
            let clock = flag(vars, 0);
            vars[1] = Value::Bool(clock && !flag(vars, 2));
            vars[2] = Value::Bool(clock);
        }
        StdFb::FTrig => {
            // The standard's own definition, in which M remembers NOT CLK.
            let clock = flag(vars, 0);
            vars[1] = Value::Bool(!clock && !flag(vars, 2));
            vars[2] = Value::Bool(!clock);
        }
        StdFb::Ctu => {
            let up = flag(vars, 0);
            let mut count = number(vars, 4);
            if flag(vars, 1) {
                count = 0;
            } else if up && !flag(vars, 5) && count < i64::from(i16::MAX) {
                count += 1;
            }
            vars[5] = Value::Bool(up);
            vars[4] = Value::Int(count);
            vars[3] = Value::Bool(count >= number(vars, 2));
        }
        StdFb::Ctd => {
            let down = flag(vars, 0);
            let mut count = number(vars, 4);
            if flag(vars, 1) {
                count = number(vars, 2);
            } else if down && !flag(vars, 5) && count > i64::from(i16::MIN) {
                count -= 1;
            }
            vars[5] = Value::Bool(down);
            vars[4] = Value::Int(count);
            vars[3] = Value::Bool(count <= 0);
        }
        StdFb::Ctud => {
            let (up, down) = (flag(vars, 0), flag(vars, 1));
            let (up_edge, down_edge) = (up && !flag(vars, 8), down && !flag(vars, 9));
            let mut count = number(vars, 7);
            if flag(vars, 2) {
                count = 0;
            } else if flag(vars, 3) {
                count = number(vars, 4);
            } else if up_edge != down_edge {
                if up_edge && count < i64::from(i16::MAX) {
                    count += 1;
                } else if down_edge && count > i64::from(i16::MIN) {
                    count -= 1;
                }
            }
            vars[8] = Value::Bool(up);
            vars[9] = Value::Bool(down);
            vars[7] = Value::Int(count);
            vars[5] = Value::Bool(count >= number(vars, 4));
            vars[6] = Value::Bool(count <= 0);
        }
        StdFb::Sr => {
            vars[2] = Value::Bool(flag(vars, 0) || (!flag(vars, 1) && flag(vars, 2)));
        }
        StdFb::Rs => {
            vars[2] = Value::Bool(!flag(vars, 1) && (flag(vars, 0) || flag(vars, 2)));
        }
        StdFb::Rtc => {
            let on = flag(vars, 0);
            if on
                && !flag(vars, 5)
                && let Value::Dt(preset) = vars[1]
            {
                vars[4] = Value::Time(preset.wrapping_sub(now_ms));
            }
            if on {
                vars[3] = Value::Dt(now_ms.wrapping_add(number(vars, 4)));
            }
            vars[2] = Value::Bool(on);
            vars[5] = Value::Bool(on);
        }
        StdFb::Sema => {
            // The standard's own definition: BUSY tells whoever claims it that it was taken.
            vars[2] = Value::Bool(flag(vars, 3));
            if flag(vars, 0) {
                vars[3] = Value::Bool(true);
            } else if flag(vars, 1) {
                vars[2] = Value::Bool(false);
                vars[3] = Value::Bool(false);
            }
        }
    }
}

/// A function the language or the emulator provides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[allow(missing_docs)]
pub enum Builtin {
    Abs,
    Sqrt,
    Ln,
    Log,
    Exp,
    Sin,
    Cos,
    Tan,
    Asin,
    Acos,
    Atan,
    Atan2,
    Expt,
    Min,
    Max,
    Limit,
    Sel,
    Mux,
    Shl,
    Shr,
    Rol,
    Ror,
    Trunc,
    Round,
    Floor,
    Ceil,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Gt,
    Ge,
    Eq,
    Le,
    Lt,
    Ne,
    And,
    Or,
    Xor,
    Not,
    Move,
    Len,
    Concat,
    Left,
    Right,
    Mid,
    Find,
    Insert,
    Delete,
    Replace,
    /// `BCD_TO_INT`, `WORD_BCD_TO_INT` and the like: binary coded decimal to a number.
    FromBcd,
    /// `INT_TO_BCD`, `INT_TO_BCD_WORD` and the like.
    ToBcd,
    /// `CONCAT_DATE_TOD(date, tod)`: the date and time.
    ConcatDateTod,
    /// `CONCAT_DATE(year, month, day)`.
    ConcatDate,
    /// `CONCAT_TOD(hour, minute, second, millisecond)`.
    ConcatTod,
    /// `CONCAT_DT(year, month, day, hour, minute, second, millisecond)`.
    ConcatDt,
    /// `SPLIT_DATE(IN, YEAR => y, MONTH => m, DAY => d)`: its value is the parts, in an array.
    SplitDate,
    /// `SPLIT_TOD(IN, HOUR => h, MINUTE => m, SECOND => s, MILLISECOND => ms)`.
    SplitTod,
    /// `SPLIT_DT`, with the outputs of both.
    SplitDt,
    /// `DAY_OF_WEEK(date)`: 0 for Sunday to 6 for Saturday.
    DayOfWeek,
    /// The code of a character: the first step of `CHAR_TO_BYTE` and its kin.
    CharCode,
    /// `EMU_DT()`: the seconds since the program's previous scan, a `REAL`.
    EmuDt,
    /// `EMU_TIME()`: the time since the emulator started, a `TIME`.
    EmuTime,
    /// `EMU_UNIX()`: the seconds since 1970.
    EmuUnix,
    /// `EMU_RANDOM()`: a `REAL` from 0 up to 1.
    EmuRandom,
    /// `EMU_LOG(...)`: writes its arguments to the emulator's event log.
    EmuLog,
    /// `EMU_IDLE()`: the seconds since a client last asked the device anything.
    EmuIdle,
}

impl Builtin {
    /// The function of this name, in upper case.
    pub fn lookup(name: &str) -> Option<Builtin> {
        use Builtin::*;
        if let Some((from, to)) = name.split_once("_TO_") {
            if from == "BCD" || from.ends_with("_BCD") {
                return Some(FromBcd);
            }
            if to == "BCD" || to.starts_with("BCD_") {
                return Some(ToBcd);
            }
        }
        Some(match name {
            "ABS" => Abs,
            "SQRT" => Sqrt,
            "LN" => Ln,
            "LOG" => Log,
            "EXP" => Exp,
            "SIN" => Sin,
            "COS" => Cos,
            "TAN" => Tan,
            "ASIN" => Asin,
            "ACOS" => Acos,
            "ATAN" => Atan,
            "ATAN2" => Atan2,
            "EXPT" => Expt,
            "MIN" => Min,
            "MAX" => Max,
            "LIMIT" => Limit,
            "SEL" => Sel,
            "MUX" => Mux,
            "SHL" => Shl,
            "SHR" => Shr,
            "ROL" => Rol,
            "ROR" => Ror,
            "TRUNC" => Trunc,
            "ROUND" => Round,
            "FLOOR" => Floor,
            "CEIL" => Ceil,
            "ADD" | "ADD_TIME" | "ADD_TOD_TIME" | "ADD_DT_TIME" => Add,
            "SUB" | "SUB_TIME" | "SUB_DATE_DATE" | "SUB_TOD_TIME" | "SUB_TOD_TOD"
            | "SUB_DT_TIME" | "SUB_DT_DT" => Sub,
            "MUL" | "MUL_TIME" | "MULTIME" => Mul,
            "DIV" | "DIV_TIME" | "DIVTIME" => Div,
            "MOD" => Mod,
            "GT" => Gt,
            "GE" => Ge,
            "EQ" => Eq,
            "LE" => Le,
            "LT" => Lt,
            "NE" => Ne,
            "AND" => And,
            "OR" => Or,
            "XOR" => Xor,
            "NOT" => Not,
            "MOVE" => Move,
            "LEN" => Len,
            "CONCAT" => Concat,
            "LEFT" => Left,
            "RIGHT" => Right,
            "MID" => Mid,
            "FIND" => Find,
            "INSERT" => Insert,
            "DELETE" => Delete,
            "REPLACE" => Replace,
            "CONCAT_DATE_TOD" => ConcatDateTod,
            "CONCAT_DATE" => ConcatDate,
            "CONCAT_TOD" => ConcatTod,
            "CONCAT_DT" => ConcatDt,
            "SPLIT_DATE" => SplitDate,
            "SPLIT_TOD" => SplitTod,
            "SPLIT_DT" => SplitDt,
            "DAY_OF_WEEK" => DayOfWeek,
            "EMU_DT" => EmuDt,
            "EMU_TIME" => EmuTime,
            "EMU_UNIX" => EmuUnix,
            "EMU_RANDOM" => EmuRandom,
            "EMU_LOG" => EmuLog,
            "EMU_IDLE" => EmuIdle,
            _ => return None,
        })
    }

    /// How many arguments it takes: the fewest and the most.
    pub fn arity(self) -> (usize, usize) {
        use Builtin::*;
        match self {
            EmuDt | EmuTime | EmuUnix | EmuRandom | EmuIdle => (0, 0),
            Abs | Sqrt | Ln | Log | Exp | Sin | Cos | Tan | Asin | Acos | Atan | Trunc | Round
            | Floor | Ceil | Not | Move | Len | FromBcd | ToBcd | SplitDate | SplitTod
            | SplitDt | DayOfWeek | CharCode => (1, 1),
            Atan2 | Expt | Shl | Shr | Rol | Ror | Sub | Div | Mod | Ne | Left | Right | Find
            | ConcatDateTod => (2, 2),
            Limit | Sel | Mid | Insert | Delete | ConcatDate => (3, 3),
            Replace | ConcatTod => (4, 4),
            ConcatDt => (7, 7),
            Mux => (2, usize::MAX),
            Min | Max | Add | Mul | And | Or | Xor | Concat | Gt | Ge | Eq | Le | Lt => {
                (2, usize::MAX)
            }
            EmuLog => (1, usize::MAX),
        }
    }

    /// Whether its result depends on its arguments alone.
    pub fn is_pure(self) -> bool {
        use Builtin::*;
        !matches!(
            self,
            EmuDt | EmuTime | EmuUnix | EmuRandom | EmuLog | EmuIdle
        )
    }

    /// The outputs a call may take besides `ENO`, in the order of the parts its value is made
    /// of.
    pub fn outputs(self) -> &'static [&'static str] {
        const PARTS: [&str; 7] = [
            "YEAR",
            "MONTH",
            "DAY",
            "HOUR",
            "MINUTE",
            "SECOND",
            "MILLISECOND",
        ];
        match self {
            Builtin::SplitDate => &PARTS[..3],
            Builtin::SplitTod => &PARTS[3..],
            Builtin::SplitDt => &PARTS,
            _ => &[],
        }
    }

    /// Where a named argument stands among the positional ones: `LIMIT(MN := 0, IN := x,
    /// MX := 9)` is `LIMIT(0, x, 9)`.
    pub fn rank(parameter: &str) -> Option<u32> {
        match parameter {
            "G" | "K" | "MN" | "Y" => Some(0),
            "IN" | "X" => Some(10),
            "N" => Some(500),
            "L" => Some(600),
            "P" => Some(700),
            "MX" => Some(1000),
            "DATE" | "YEAR" => Some(2000),
            "MONTH" => Some(2001),
            "DAY" => Some(2002),
            "TOD" | "HOUR" => Some(2003),
            "MINUTE" => Some(2004),
            "SECOND" => Some(2005),
            "MILLISECOND" => Some(2006),
            _ => parameter
                .strip_prefix("IN")?
                .parse::<u32>()
                .ok()
                .filter(|n| *n < 400)
                .map(|n| 10 + n),
        }
    }
}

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
        Value::Real(x) => Ok(*x),
        other => Err(format!(
            "argument {} must be a number, not {}",
            at + 1,
            other.kind()
        )),
    };
    let int = |at: usize| match &args[at] {
        Value::Int(n) => Ok(*n),
        other => Err(format!(
            "argument {} must be an integer, not {}",
            at + 1,
            other.kind()
        )),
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
            Value::Int(n) => Value::Int(n.wrapping_abs()),
            Value::Real(x) => Value::Real(x.abs()),
            Value::Time(ms) => Value::Time(ms.wrapping_abs()),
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
            let (bits, signed) = width.unwrap_or((64, true));
            let count = int(1)?;
            if count < 0 {
                return Err("a shift by a negative count".into());
            }
            let mask = if bits >= 64 {
                u64::MAX
            } else {
                (1u64 << bits) - 1
            };
            let word = (int(0)? as u64) & mask;
            let width = u32::from(bits);
            let turn = (count % i64::from(bits)) as u32;
            let out = match function {
                Shl if count >= i64::from(bits) => 0,
                Shl => (word << count) & mask,
                Shr if count >= i64::from(bits) => 0,
                Shr => word >> count,
                _ if turn == 0 => word,
                Rol => ((word << turn) | (word >> (width - turn))) & mask,
                _ => ((word >> turn) | (word << (width - turn))) & mask,
            };
            Value::Int(wrap(out as i64, bits, signed))
        }
        Trunc | Round | Floor | Ceil => match &args[0] {
            Value::Int(n) => Value::Int(*n),
            Value::Real(x) if x.is_nan() => Value::Int(0),
            Value::Real(x) => Value::Int(match function {
                Trunc => x.trunc(),
                Round => x.round(),
                Floor => x.floor(),
                _ => x.ceil(),
            } as i64),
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
                (SplitDt, Value::Dt(ms)) => {
                    let mut parts = value::date_parts(*ms).to_vec();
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
            other => return Err(format!("DAY_OF_WEEK of {} makes no sense", other.kind())),
        },
        CharCode => Value::Int(
            text(0)?
                .chars()
                .next()
                .map_or(0, |c| i64::from(u32::from(c))),
        ),
        FromBcd => {
            let coded = int(0)? as u64;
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
            let bits = width.map_or(64, |(bits, _)| bits);
            let digits = usize::from(bits / 4);
            let text = number.to_string();
            if number < 0 || text.len() > digits {
                return Err(format!(
                    "{number} does not fit in {digits} digits of binary coded decimal"
                ));
            }
            Value::Int(
                text.bytes()
                    .fold(0, |coded, digit| coded << 4 | i64::from(digit - b'0')),
            )
        }
        EmuDt | EmuTime | EmuUnix | EmuRandom | EmuLog | EmuIdle => {
            return Err("this function needs a running machine".into());
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: &[Value]) -> Result<Value, String> {
        pure(Builtin::lookup(name).unwrap(), args, None)
    }

    #[test]
    fn numbers() {
        let (int, real) = (Value::Int, Value::Real);
        assert_eq!(call("ABS", &[int(-5)]), Ok(int(5)));
        assert_eq!(call("SQRT", &[real(9.0)]), Ok(real(3.0)));
        assert_eq!(call("MAX", &[int(1), real(2.5), int(2)]), Ok(real(2.5)));
        assert_eq!(call("MIN", &[int(1), real(2.5)]), Ok(int(1)));
        assert_eq!(call("LIMIT", &[int(0), int(15), int(10)]), Ok(int(10)));
        assert_eq!(
            call("LIMIT", &[real(0.0), real(-3.0), real(10.0)]),
            Ok(real(0.0))
        );
        assert_eq!(
            call("SEL", &[Value::Bool(true), int(1), int(2)]),
            Ok(int(2))
        );
        assert_eq!(call("MUX", &[int(1), int(10), int(20)]), Ok(int(20)));
        assert!(call("MUX", &[int(2), int(10), int(20)]).is_err());
        assert_eq!(call("TRUNC", &[real(-2.7)]), Ok(int(-2)));
        assert_eq!(call("ROUND", &[real(2.5)]), Ok(int(3)));
        assert_eq!(call("ADD", &[int(1), int(2), int(3)]), Ok(int(6)));
        assert_eq!(call("GT", &[int(3), int(2), int(1)]), Ok(Value::Bool(true)));
        assert_eq!(
            call("GT", &[int(3), int(2), int(2)]),
            Ok(Value::Bool(false))
        );
        assert!(call("SQRT", &[Value::Str("x".into())]).is_err());
        assert!(call("SQRT", &[]).is_err());
    }

    #[test]
    fn shifts_stay_in_their_width() {
        let word = Some((16, false));
        let shift = |name: &str, x: i64, n: i64| {
            pure(
                Builtin::lookup(name).unwrap(),
                &[Value::Int(x), Value::Int(n)],
                word,
            )
        };
        assert_eq!(shift("SHL", 0x8001, 1), Ok(Value::Int(0x0002)));
        assert_eq!(shift("SHR", 0x8001, 1), Ok(Value::Int(0x4000)));
        assert_eq!(shift("ROL", 0x8001, 1), Ok(Value::Int(0x0003)));
        assert_eq!(shift("ROR", 0x8001, 1), Ok(Value::Int(0xC000)));
        assert_eq!(shift("ROL", 0x1234, 16), Ok(Value::Int(0x1234)));
        assert_eq!(shift("SHL", 1, 16), Ok(Value::Int(0)));
        assert_eq!(
            call("SHL", &[Value::Int(1), Value::Int(40)]),
            Ok(Value::Int(1 << 40))
        );
    }

    #[test]
    fn strings() {
        let s = |text: &str| Value::Str(text.into());
        assert_eq!(call("LEN", &[s("hello")]), Ok(Value::Int(5)));
        assert_eq!(call("CONCAT", &[s("ab"), s("cd"), s("e")]), Ok(s("abcde")));
        assert_eq!(call("LEFT", &[s("hello"), Value::Int(2)]), Ok(s("he")));
        assert_eq!(call("RIGHT", &[s("hello"), Value::Int(2)]), Ok(s("lo")));
        assert_eq!(
            call("MID", &[s("hello"), Value::Int(3), Value::Int(2)]),
            Ok(s("ell"))
        );
        assert_eq!(call("FIND", &[s("hello"), s("ll")]), Ok(Value::Int(3)));
        assert_eq!(call("FIND", &[s("hello"), s("x")]), Ok(Value::Int(0)));
        assert_eq!(
            call("INSERT", &[s("ABC"), s("XY"), Value::Int(2)]),
            Ok(s("ABXYC"))
        );
        assert_eq!(
            call("INSERT", &[s("ABC"), s("XY"), Value::Int(9)]),
            Ok(s("ABCXY"))
        );
        assert_eq!(
            call("DELETE", &[s("ABXYC"), Value::Int(2), Value::Int(3)]),
            Ok(s("ABC"))
        );
        assert_eq!(
            call("DELETE", &[s("ABC"), Value::Int(5), Value::Int(2)]),
            Ok(s("A"))
        );
        assert_eq!(
            call(
                "REPLACE",
                &[s("ABCDE"), s("X"), Value::Int(2), Value::Int(3)]
            ),
            Ok(s("ABXE"))
        );
        assert_eq!(
            call("BCD_TO_INT", &[Value::Int(0x1234)]),
            Ok(Value::Int(1234))
        );
        assert_eq!(
            call("WORD_BCD_TO_INT", &[Value::Int(0x0099)]),
            Ok(Value::Int(99))
        );
        assert!(call("BCD_TO_INT", &[Value::Int(0x12A4)]).is_err());
        assert_eq!(
            call("INT_TO_BCD", &[Value::Int(1234)]),
            Ok(Value::Int(0x1234))
        );
        assert!(call("INT_TO_BCD", &[Value::Int(-1)]).is_err());
        assert_eq!(
            pure(Builtin::ToBcd, &[Value::Int(9999)], Some((16, true))),
            Ok(Value::Int(0x9999))
        );
        assert!(pure(Builtin::ToBcd, &[Value::Int(10_000)], Some((16, true))).is_err());
    }

    fn timer(kind: StdFb) -> Vec<Value> {
        kind.fields().iter().map(|field| field.ty.zero()).collect()
    }

    #[test]
    fn on_delay() {
        let mut t = timer(StdFb::Ton);
        t[1] = Value::Time(1000);
        t[0] = Value::Bool(true);
        step(StdFb::Ton, &mut t, 5000);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(false), &Value::Time(0)));
        step(StdFb::Ton, &mut t, 5600);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(false), &Value::Time(600)));
        step(StdFb::Ton, &mut t, 6000);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(true), &Value::Time(1000)));
        step(StdFb::Ton, &mut t, 9000);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(true), &Value::Time(1000)));
        t[0] = Value::Bool(false);
        step(StdFb::Ton, &mut t, 9100);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(false), &Value::Time(0)));
    }

    #[test]
    fn off_delay_and_pulse() {
        let mut t = timer(StdFb::Tof);
        t[1] = Value::Time(1000);
        step(StdFb::Tof, &mut t, 0);
        assert_eq!(t[2], Value::Bool(false));
        t[0] = Value::Bool(true);
        step(StdFb::Tof, &mut t, 100);
        assert_eq!(t[2], Value::Bool(true));
        t[0] = Value::Bool(false);
        step(StdFb::Tof, &mut t, 200);
        step(StdFb::Tof, &mut t, 1100);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(true), &Value::Time(900)));
        step(StdFb::Tof, &mut t, 1200);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(false), &Value::Time(1000)));

        let mut p = timer(StdFb::Tp);
        p[1] = Value::Time(500);
        p[0] = Value::Bool(true);
        step(StdFb::Tp, &mut p, 0);
        assert_eq!(p[2], Value::Bool(true));
        // Letting go of the input does not cut the pulse short.
        p[0] = Value::Bool(false);
        step(StdFb::Tp, &mut p, 300);
        assert_eq!((&p[2], &p[3]), (&Value::Bool(true), &Value::Time(300)));
        step(StdFb::Tp, &mut p, 500);
        assert_eq!((&p[2], &p[3]), (&Value::Bool(false), &Value::Time(0)));
        p[0] = Value::Bool(true);
        step(StdFb::Tp, &mut p, 600);
        assert_eq!(p[2], Value::Bool(true));
    }

    #[test]
    fn edges_counters_and_latches() {
        let mut edge = timer(StdFb::RTrig);
        let mut seen = Vec::new();
        for clock in [false, true, true, false, true] {
            edge[0] = Value::Bool(clock);
            step(StdFb::RTrig, &mut edge, 0);
            seen.push(edge[1] == Value::Bool(true));
        }
        assert_eq!(seen, [false, true, false, false, true]);

        let mut counter = timer(StdFb::Ctu);
        counter[2] = Value::Int(2);
        for up in [true, true, false, true, false, true] {
            counter[0] = Value::Bool(up);
            step(StdFb::Ctu, &mut counter, 0);
        }
        // Three rising edges: a held input counts once.
        assert_eq!(
            (&counter[3], &counter[4]),
            (&Value::Bool(true), &Value::Int(3))
        );
        counter[1] = Value::Bool(true);
        step(StdFb::Ctu, &mut counter, 0);
        assert_eq!(
            (&counter[3], &counter[4]),
            (&Value::Bool(false), &Value::Int(0))
        );

        let mut latch = timer(StdFb::Rs);
        latch[0] = Value::Bool(true);
        step(StdFb::Rs, &mut latch, 0);
        assert_eq!(latch[2], Value::Bool(true));
        latch[0] = Value::Bool(false);
        step(StdFb::Rs, &mut latch, 0);
        assert_eq!(latch[2], Value::Bool(true));
        latch[1] = Value::Bool(true);
        step(StdFb::Rs, &mut latch, 0);
        assert_eq!(latch[2], Value::Bool(false));
    }
}
