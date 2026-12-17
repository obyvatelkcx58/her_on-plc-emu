//! The standard functions and function blocks.

use crate::{
    ast::{
        BinOp, UnOp,
        VarClass::{self, Input, Local, Output},
    },
    value::{self, Coding, Type, Value, fit, unsigned},
};

/// The integer type a counter counts in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Count {
    /// `INT`: `CTU`, `CTU_INT`.
    Int,
    /// `DINT`.
    Dint,
    /// `LINT`.
    Lint,
    /// `UDINT`.
    Udint,
    /// `ULINT`.
    Ulint,
}

impl Count {
    const ALL: [(&'static str, Count); 5] = [
        ("INT", Count::Int),
        ("DINT", Count::Dint),
        ("LINT", Count::Lint),
        ("UDINT", Count::Udint),
        ("ULINT", Count::Ulint),
    ];

    /// The least and the most it counts to.
    fn range(self) -> (i128, i128) {
        match self {
            Count::Int => (i16::MIN.into(), i16::MAX.into()),
            Count::Dint => (i32::MIN.into(), i32::MAX.into()),
            Count::Lint => (i64::MIN.into(), i64::MAX.into()),
            Count::Udint => (0, u32::MAX.into()),
            Count::Ulint => (0, u64::MAX.into()),
        }
    }
}

/// A standard function block.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StdFb {
    /// `TON`: on delay; in `LTIME` when it is a `TON_LTIME`.
    Ton(bool),
    /// `TOF`: off delay.
    Tof(bool),
    /// `TP`: pulse.
    Tp(bool),
    /// `R_TRIG`: rising edge.
    RTrig,
    /// `F_TRIG`: falling edge.
    FTrig,
    /// `CTU`: up counter.
    Ctu(Count),
    /// `CTD`: down counter.
    Ctd(Count),
    /// `CTUD`: up and down counter.
    Ctud(Count),
    /// `SR`: set dominant latch.
    Sr,
    /// `RS`: reset dominant latch.
    Rs,
    /// `RTC`: a clock, set to `PDT` when `IN` comes on.
    Rtc,
    /// `SEMA`: a semaphore. Called, as the first editions of the standard have it, one of
    /// several claims it; its methods count, as the fourth has it.
    Sema,
    /// `MUTEX`: what one task holds at a time.
    Mutex,
    /// A step of a chart: `X` says it is active, `T` for how long.
    Step,
}

/// What is done to a `MUTEX` or a `SEMA`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Operation {
    /// `LOCK`.
    Lock,
    /// `TRYLOCK`.
    TryLock,
    /// `UNLOCK`.
    Unlock,
    /// `ACQUIRE`.
    Acquire,
    /// `TRY_ACQUIRE`.
    TryAcquire,
    /// `RELEASE`.
    Release,
}

impl Operation {
    /// What `MUTEX_LOCK`, `SEMA_RELEASE` and their kin do, and to which block.
    pub fn function(name: &str) -> Option<(StdFb, Operation)> {
        let (block, method) = name.split_once('_')?;
        let kind = match block {
            "MUTEX" => StdFb::Mutex,
            "SEMA" => StdFb::Sema,
            _ => return None,
        };
        Some((kind, kind.method(method)?))
    }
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

const fn timer(long: bool) -> [Field; 7] {
    const fn time(long: bool) -> Type {
        if long { Type::LTime } else { Type::Time }
    }
    [
        field("IN", Type::Bool, Input),
        field("PT", time(long), Input),
        field("Q", Type::Bool, Output),
        field("ET", time(long), Output),
        field("START", time(long), Local),
        field("RUN", Type::Bool, Local),
        field("M", Type::Bool, Local),
    ]
}
static TIMERS: [[Field; 7]; 2] = [timer(false), timer(true)];
static EDGE: [Field; 3] = [
    field("CLK", Type::Bool, Input),
    field("Q", Type::Bool, Output),
    field("M", Type::Bool, Local),
];

/// The integer type of each [`Count`], in its order.
const COUNTS: [(u8, bool); 5] = [(16, true), (32, true), (64, true), (32, false), (64, false)];

const fn counter(up: bool, count: usize) -> [Field; 6] {
    let (bits, signed) = COUNTS[count];
    [
        field(if up { "CU" } else { "CD" }, Type::Bool, Input),
        field(if up { "R" } else { "LD" }, Type::Bool, Input),
        field("PV", Type::int(bits, signed), Input),
        field("Q", Type::Bool, Output),
        field("CV", Type::int(bits, signed), Output),
        field("M", Type::Bool, Local),
    ]
}
const fn both_ways(count: usize) -> [Field; 10] {
    let (bits, signed) = COUNTS[count];
    [
        field("CU", Type::Bool, Input),
        field("CD", Type::Bool, Input),
        field("R", Type::Bool, Input),
        field("LD", Type::Bool, Input),
        field("PV", Type::int(bits, signed), Input),
        field("QU", Type::Bool, Output),
        field("QD", Type::Bool, Output),
        field("CV", Type::int(bits, signed), Output),
        field("MU", Type::Bool, Local),
        field("MD", Type::Bool, Local),
    ]
}
static CTU: [[Field; 6]; 5] = [
    counter(true, 0),
    counter(true, 1),
    counter(true, 2),
    counter(true, 3),
    counter(true, 4),
];
static CTD: [[Field; 6]; 5] = [
    counter(false, 0),
    counter(false, 1),
    counter(false, 2),
    counter(false, 3),
    counter(false, 4),
];
static CTUD: [[Field; 10]; 5] = [
    both_ways(0),
    both_ways(1),
    both_ways(2),
    both_ways(3),
    both_ways(4),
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
static SEMA: [Field; 5] = [
    field("CLAIM", Type::Bool, Input),
    field("RELEASE", Type::Bool, Input),
    field("BUSY", Type::Bool, Output),
    field("X", Type::Bool, Local),
    field("COUNT", Type::UDINT, Output),
];
static MUTEX: [Field; 2] = [
    field("LOCK_COUNT", Type::UDINT, Output),
    field("OWNER", Type::UDINT, Output),
];
static STEP: [Field; 2] = [
    field("X", Type::Bool, Output),
    field("T", Type::Time, Output),
];

impl StdFb {
    /// The standard function block of this name, in upper case.
    pub fn lookup(name: &str) -> Option<StdFb> {
        Some(match name {
            "R_TRIG" => StdFb::RTrig,
            "F_TRIG" => StdFb::FTrig,
            "SR" => StdFb::Sr,
            "RS" => StdFb::Rs,
            "RTC" => StdFb::Rtc,
            "SEMA" => StdFb::Sema,
            "MUTEX" => StdFb::Mutex,
            // No program can name it: the steps of a chart are declared with it.
            "SFC STEP" => StdFb::Step,
            _ => {
                let (block, of) = name.split_once('_').unwrap_or((name, ""));
                let count = match of {
                    "" => Some(Count::Int),
                    of => { Count::ALL.iter() }
                        .find(|(known, _)| *known == of)
                        .map(|(_, count)| *count),
                };
                let long = match of {
                    "" | "TIME" => Some(false),
                    "LTIME" => Some(true),
                    _ => None,
                };
                match block {
                    "TON" => StdFb::Ton(long?),
                    "TOF" => StdFb::Tof(long?),
                    "TP" => StdFb::Tp(long?),
                    "CTU" => StdFb::Ctu(count?),
                    "CTD" => StdFb::Ctd(count?),
                    "CTUD" => StdFb::Ctud(count?),
                    _ => return None,
                }
            }
        })
    }

    /// Its name.
    pub fn name(self) -> String {
        let (block, of) = match self {
            StdFb::Ton(long) => ("TON", if long { "LTIME" } else { "" }),
            StdFb::Tof(long) => ("TOF", if long { "LTIME" } else { "" }),
            StdFb::Tp(long) => ("TP", if long { "LTIME" } else { "" }),
            StdFb::Ctu(count) | StdFb::Ctd(count) | StdFb::Ctud(count) => {
                let block = match self {
                    StdFb::Ctu(_) => "CTU",
                    StdFb::Ctd(_) => "CTD",
                    _ => "CTUD",
                };
                let of = match count {
                    Count::Int => "",
                    count => Count::ALL[count as usize].0,
                };
                (block, of)
            }
            StdFb::RTrig => ("R_TRIG", ""),
            StdFb::FTrig => ("F_TRIG", ""),
            StdFb::Sr => ("SR", ""),
            StdFb::Rs => ("RS", ""),
            StdFb::Rtc => ("RTC", ""),
            StdFb::Sema => ("SEMA", ""),
            StdFb::Mutex => ("MUTEX", ""),
            StdFb::Step => ("STEP", ""),
        };
        match of {
            "" => block.to_owned(),
            of => format!("{block}_{of}"),
        }
    }

    /// Its variables, in the order an instance holds them.
    pub fn fields(self) -> &'static [Field] {
        match self {
            StdFb::Ton(long) | StdFb::Tof(long) | StdFb::Tp(long) => &TIMERS[usize::from(long)],
            StdFb::RTrig | StdFb::FTrig => &EDGE,
            StdFb::Ctu(count) => &CTU[count as usize],
            StdFb::Ctd(count) => &CTD[count as usize],
            StdFb::Ctud(count) => &CTUD[count as usize],
            StdFb::Sr => &SR,
            StdFb::Rs => &RS,
            StdFb::Rtc => &RTC,
            StdFb::Sema => &SEMA,
            StdFb::Mutex => &MUTEX,
            StdFb::Step => &STEP,
        }
    }

    /// Where its variable of this name is, by the short name or by the long one: `R` of a
    /// counter is its `RESET` too.
    pub fn field(self, name: &str) -> Option<usize> {
        let fields = self.fields();
        let short = match name {
            "RESET" | "SET" => &name[..1],
            "RESET1" => "R1",
            "SET1" => "S1",
            "LOAD" => "LD",
            name => name,
        };
        let find = |name: &str| fields.iter().position(|field| field.name == name);
        find(name).or_else(|| find(short))
    }

    /// What its method of this name does.
    pub fn method(self, name: &str) -> Option<Operation> {
        Some(match (self, name) {
            (StdFb::Mutex, "LOCK") => Operation::Lock,
            (StdFb::Mutex, "TRYLOCK") => Operation::TryLock,
            (StdFb::Mutex, "UNLOCK") => Operation::Unlock,
            (StdFb::Sema, "ACQUIRE") => Operation::Acquire,
            (StdFb::Sema, "TRY_ACQUIRE") => Operation::TryAcquire,
            (StdFb::Sema, "RELEASE") => Operation::Release,
            _ => return None,
        })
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
    let count = |vars: &[Value], at: usize| value::exact(&vars[at]).unwrap_or(0);
    // A timer goes by the units of its own type.
    let long = matches!(kind, StdFb::Ton(true) | StdFb::Tof(true) | StdFb::Tp(true));
    let time = |n: i64| {
        if long {
            Value::LTime(n)
        } else {
            Value::Time(n)
        }
    };
    let now = if long {
        now_ms.saturating_mul(value::MS_NS)
    } else {
        now_ms
    };
    match kind {
        StdFb::Ton(_) => {
            let preset = number(vars, 1).max(0);
            if flag(vars, 0) {
                if !flag(vars, 5) {
                    vars[4] = time(now);
                    vars[5] = Value::Bool(true);
                }
                let elapsed = (now - number(vars, 4)).clamp(0, preset);
                vars[3] = time(elapsed);
                vars[2] = Value::Bool(elapsed >= preset);
            } else {
                vars[5] = Value::Bool(false);
                vars[3] = time(0);
                vars[2] = Value::Bool(false);
            }
        }
        StdFb::Tof(_) => {
            let preset = number(vars, 1).max(0);
            if flag(vars, 0) {
                vars[2] = Value::Bool(true);
                vars[3] = time(0);
                vars[5] = Value::Bool(false);
            } else if flag(vars, 2) {
                if !flag(vars, 5) {
                    vars[4] = time(now);
                    vars[5] = Value::Bool(true);
                }
                let elapsed = (now - number(vars, 4)).clamp(0, preset);
                vars[3] = time(elapsed);
                if elapsed >= preset {
                    vars[2] = Value::Bool(false);
                    vars[5] = Value::Bool(false);
                }
            }
        }
        StdFb::Tp(_) => {
            let preset = number(vars, 1).max(0);
            let input = flag(vars, 0);
            if flag(vars, 5) {
                let elapsed = now - number(vars, 4);
                if elapsed >= preset {
                    vars[2] = Value::Bool(false);
                    vars[3] = time(preset);
                    vars[5] = Value::Bool(false);
                } else {
                    vars[3] = time(elapsed.max(0));
                }
            }
            if !flag(vars, 5) {
                if input && !flag(vars, 6) {
                    vars[4] = time(now);
                    vars[5] = Value::Bool(true);
                    vars[2] = Value::Bool(true);
                    vars[3] = time(0);
                } else if !input {
                    vars[3] = time(0);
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
        StdFb::Ctu(of) => {
            let up = flag(vars, 0);
            let mut total = count(vars, 4);
            if flag(vars, 1) {
                total = 0;
            } else if up && !flag(vars, 5) && total < of.range().1 {
                total += 1;
            }
            vars[5] = Value::Bool(up);
            vars[4] = value::whole(total);
            vars[3] = Value::Bool(total >= count(vars, 2));
        }
        StdFb::Ctd(of) => {
            let down = flag(vars, 0);
            let mut total = count(vars, 4);
            if flag(vars, 1) {
                total = count(vars, 2);
            } else if down && !flag(vars, 5) && total > of.range().0 {
                total -= 1;
            }
            vars[5] = Value::Bool(down);
            vars[4] = value::whole(total);
            vars[3] = Value::Bool(total <= 0);
        }
        StdFb::Ctud(of) => {
            let (up, down) = (flag(vars, 0), flag(vars, 1));
            let (up_edge, down_edge) = (up && !flag(vars, 8), down && !flag(vars, 9));
            let (least, most) = of.range();
            let mut total = count(vars, 7);
            if flag(vars, 2) {
                total = 0;
            } else if flag(vars, 3) {
                total = count(vars, 4);
            } else if up_edge != down_edge {
                if up_edge && total < most {
                    total += 1;
                } else if down_edge && total > least {
                    total -= 1;
                }
            }
            vars[8] = Value::Bool(up);
            vars[9] = Value::Bool(down);
            vars[7] = value::whole(total);
            vars[5] = Value::Bool(total >= count(vars, 4));
            vars[6] = Value::Bool(total <= 0);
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
        // A mutex is used through its methods; a step is the chart's.
        StdFb::Mutex | StdFb::Step => {}
    }
}

/// What a method of a `MUTEX` or a `SEMA` does to its variables, for the program numbered
/// `me` from 1: its result, and by how much what the program holds grows. The error is the
/// program that holds the mutex, or 0 for a semaphore with nothing left, when the method would
/// have to wait.
pub fn operate(op: Operation, vars: &mut [Value], me: i64) -> Result<(bool, i32), i64> {
    let number = |vars: &[Value], at: usize| vars.get(at).and_then(Value::as_i64).unwrap_or(0);
    match op {
        Operation::Lock | Operation::TryLock => {
            let (count, owner) = (number(vars, 0), number(vars, 1));
            if count > 0 && owner != me {
                return if op == Operation::TryLock {
                    Ok((false, 0))
                } else {
                    Err(owner)
                };
            }
            vars[0] = Value::Int(count + 1);
            vars[1] = Value::Int(me);
            Ok((true, i32::from(count == 0)))
        }
        Operation::Unlock => {
            let (count, owner) = (number(vars, 0), number(vars, 1));
            if count == 0 || owner != me {
                return Ok((false, 0));
            }
            vars[0] = Value::Int(count - 1);
            if count == 1 {
                vars[1] = Value::Int(0);
            }
            Ok((true, -i32::from(count == 1)))
        }
        Operation::Acquire | Operation::TryAcquire => {
            let count = number(vars, 4);
            if count <= 0 {
                return if op == Operation::TryAcquire {
                    Ok((false, 0))
                } else {
                    Err(0)
                };
            }
            vars[4] = Value::Int(count - 1);
            Ok((true, 1))
        }
        Operation::Release => {
            vars[4] = Value::Int(number(vars, 4).saturating_add(1));
            Ok((true, -1))
        }
    }
}

/// What a date and time is put together from and taken apart into.
const PARTS: [&str; 7] = [
    "YEAR",
    "MONTH",
    "DAY",
    "HOUR",
    "MINUTE",
    "SECOND",
    "MILLISECOND",
];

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
    /// `CONCAT_DATE_LTOD(date, ltod)`: the `LDATE_AND_TIME`.
    ConcatDateLtod,
    /// `CONCAT_LTOD(hour, minute, second, millisecond)`.
    ConcatLtod,
    /// `CONCAT_LDT(year, month, day, hour, minute, second, millisecond)`.
    ConcatLdt,
    /// `IS_VALID(real)`: whether it is a number, and a finite one.
    IsValid,
    /// `IS_VALID_BCD(word)`: whether every digit of it is one.
    IsValidBcd,
    /// `LEN_CODE_UNIT(string)`: how many units of its code it takes.
    LenCodeUnit(Coding),
    /// `TO_BIG_ENDIAN` and `FROM_BIG_ENDIAN`: the bytes of a value the other way round.
    Swap,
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
    /// `STRING_TO_ARRAY_OF_BYTE(text)` and its kin: the bytes of a text; as many as a second
    /// argument says, when it says.
    ToBytes(Coding),
    /// `ARRAY_OF_BYTE_TO_STRING(bytes)` and its kin: the text of bytes, up to the first 0.
    FromBytes(Coding),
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

    /// The functions that came after version 0.10: a program's own of the same names take their
    /// place.
    pub fn newer(name: &str) -> Option<Builtin> {
        use Builtin::*;
        let of_type = |text: Option<&str>| text.is_some_and(|of| Type::elementary(of).is_some());
        for (order, function) in [("BIG", Swap), ("LITTLE", Move)] {
            let order = format!("{order}_ENDIAN");
            let found = name.strip_suffix(&order).is_some_and(|before| {
                matches!(before, "TO_" | "FROM_") || of_type(before.strip_suffix("_TO_"))
            }) || name
                .strip_prefix(&order)
                .is_some_and(|after| after == "_TO" || of_type(after.strip_prefix("_TO_")));
            if found {
                return Some(function);
            }
        }
        let coding = |of: &str| match of {
            "STRING" => Some(Coding::Byte),
            "WSTRING" => Some(Coding::Utf16),
            "USTRING" => Some(Coding::Utf8),
            _ => None,
        };
        if let Some(coding) = name.strip_suffix("_TO_ARRAY_OF_BYTE").and_then(coding) {
            return Some(ToBytes(coding));
        }
        if let Some(coding) = name.strip_prefix("ARRAY_OF_BYTE_TO_").and_then(coding) {
            return Some(FromBytes(coding));
        }
        Some(match name {
            "LEN_CODE_UNIT" => LenCodeUnit(Coding::Byte),
            "ADD_LTIME" | "ADD_LTOD_LTIME" | "ADD_LDT_LTIME" => Add,
            "SUB_LTIME" | "SUB_LDATE_LDATE" | "SUB_LTOD_LTIME" | "SUB_LTOD_LTOD"
            | "SUB_LDT_LTIME" | "SUB_LDT_LDT" => Sub,
            "MUL_LTIME" => Mul,
            "DIV_LTIME" => Div,
            "CONCAT_DATE_LTOD" => ConcatDateLtod,
            "CONCAT_LTOD" => ConcatLtod,
            "CONCAT_LDT" => ConcatLdt,
            "SPLIT_LTOD" => SplitTod,
            "SPLIT_LDT" => SplitDt,
            "IS_VALID" => IsValid,
            "IS_VALID_BCD" => IsValidBcd,
            "TO_BCD" => ToBcd,
            _ if of_type(name.strip_prefix("TO_BCD_")) => ToBcd,
            _ => return None,
        })
    }

    /// `ADD_INT`, `SHL_WORD` and the like: a function by its name with the type it works on.
    pub fn typed(name: &str) -> Option<(Builtin, Type)> {
        use Builtin::*;
        let (function, of) = name.split_once('_')?;
        let (function, of) = (Builtin::lookup(function)?, Type::elementary(of)?);
        let overloaded = matches!(
            function,
            Abs | Sqrt
                | Ln
                | Log
                | Exp
                | Sin
                | Cos
                | Tan
                | Asin
                | Acos
                | Atan
                | Atan2
                | Expt
                | Min
                | Max
                | Limit
                | Sel
                | Mux
                | Shl
                | Shr
                | Rol
                | Ror
                | Add
                | Sub
                | Mul
                | Div
                | Mod
                | Gt
                | Ge
                | Eq
                | Le
                | Lt
                | Ne
                | And
                | Or
                | Xor
                | Not
                | Move
        );
        overloaded.then_some((function, of))
    }

    /// Whether the argument at this place is of the type a typed function names: `N` of
    /// `SHL_WORD(IN, N)` is not, nor what `SEL` and `MUX` choose by.
    pub fn is_of_type(self, at: usize) -> bool {
        use Builtin::*;
        match self {
            Shl | Shr | Rol | Ror | Expt => at == 0,
            Sel | Mux => at > 0,
            _ => true,
        }
    }

    /// Whether it compares its arguments.
    pub fn is_comparison(self) -> bool {
        use Builtin::*;
        matches!(self, Gt | Ge | Eq | Le | Lt | Ne)
    }

    /// How many arguments it takes: the fewest and the most.
    pub fn arity(self) -> (usize, usize) {
        use Builtin::*;
        match self {
            EmuDt | EmuTime | EmuUnix | EmuRandom | EmuIdle => (0, 0),
            Abs | Sqrt | Ln | Log | Exp | Sin | Cos | Tan | Asin | Acos | Atan | Trunc | Round
            | Floor | Ceil | Not | Move | Len | FromBcd | ToBcd | SplitDate | SplitTod
            | SplitDt | DayOfWeek | CharCode | IsValid | IsValidBcd | LenCodeUnit(_) | Swap
            | FromBytes(_) => (1, 1),
            ToBytes(_) => (1, 2),
            Atan2 | Expt | Shl | Shr | Rol | Ror | Sub | Div | Mod | Ne | Left | Right | Find
            | ConcatDateTod | ConcatDateLtod => (2, 2),
            Limit | Sel | Mid | Insert | Delete | ConcatDate => (3, 3),
            Replace | ConcatTod | ConcatLtod => (4, 4),
            ConcatDt | ConcatLdt => (7, 7),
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
        // The bytes of a text are as many as the array they go into holds, which the call
        // learns later.
        !matches!(
            self,
            EmuDt | EmuTime | EmuUnix | EmuRandom | EmuLog | EmuIdle | ToBytes(_)
        )
    }

    /// The names of its inputs, for a call that gives it `count`.
    pub fn inputs(self, count: usize) -> Vec<String> {
        use Builtin::*;
        let names: &[&str] = match self {
            Limit => &["MN", "IN", "MX"],
            Sel => &["G", "IN0", "IN1"],
            Shl | Shr | Rol | Ror => &["IN", "N"],
            Left | Right => &["IN", "L"],
            Mid | Delete => &["IN", "L", "P"],
            Insert => &["IN1", "IN2", "P"],
            Replace => &["IN1", "IN2", "L", "P"],
            Atan2 => &["Y", "X"],
            ConcatDateTod | ConcatDateLtod => &["DATE", "TOD"],
            ConcatDate => &PARTS[..3],
            ConcatTod | ConcatLtod => &PARTS[3..],
            ConcatDt | ConcatLdt => &PARTS,
            _ if self.arity().1 == 1 => &["IN"],
            Mux => {
                let values = (0..count.saturating_sub(1)).map(|n| format!("IN{n}"));
                return std::iter::once("K".to_owned()).chain(values).collect();
            }
            _ => return (1..=count).map(|n| format!("IN{n}")).collect(),
        };
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    /// The outputs a call may take besides `ENO`, in the order of the parts its value is made
    /// of.
    pub fn outputs(self) -> &'static [&'static str] {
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
        assert_eq!(call("ROUND", &[real(2.5)]), Ok(int(2)));
        assert_eq!(call("ROUND", &[real(-3.5)]), Ok(int(-4)));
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
        let mut t = timer(StdFb::Ton(false));
        t[1] = Value::Time(1000);
        t[0] = Value::Bool(true);
        step(StdFb::Ton(false), &mut t, 5000);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(false), &Value::Time(0)));
        step(StdFb::Ton(false), &mut t, 5600);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(false), &Value::Time(600)));
        step(StdFb::Ton(false), &mut t, 6000);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(true), &Value::Time(1000)));
        step(StdFb::Ton(false), &mut t, 9000);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(true), &Value::Time(1000)));
        t[0] = Value::Bool(false);
        step(StdFb::Ton(false), &mut t, 9100);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(false), &Value::Time(0)));
    }

    #[test]
    fn off_delay_and_pulse() {
        let mut t = timer(StdFb::Tof(false));
        t[1] = Value::Time(1000);
        step(StdFb::Tof(false), &mut t, 0);
        assert_eq!(t[2], Value::Bool(false));
        t[0] = Value::Bool(true);
        step(StdFb::Tof(false), &mut t, 100);
        assert_eq!(t[2], Value::Bool(true));
        t[0] = Value::Bool(false);
        step(StdFb::Tof(false), &mut t, 200);
        step(StdFb::Tof(false), &mut t, 1100);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(true), &Value::Time(900)));
        step(StdFb::Tof(false), &mut t, 1200);
        assert_eq!((&t[2], &t[3]), (&Value::Bool(false), &Value::Time(1000)));

        let mut p = timer(StdFb::Tp(false));
        p[1] = Value::Time(500);
        p[0] = Value::Bool(true);
        step(StdFb::Tp(false), &mut p, 0);
        assert_eq!(p[2], Value::Bool(true));
        // Letting go of the input does not cut the pulse short.
        p[0] = Value::Bool(false);
        step(StdFb::Tp(false), &mut p, 300);
        assert_eq!((&p[2], &p[3]), (&Value::Bool(true), &Value::Time(300)));
        step(StdFb::Tp(false), &mut p, 500);
        assert_eq!((&p[2], &p[3]), (&Value::Bool(false), &Value::Time(0)));
        p[0] = Value::Bool(true);
        step(StdFb::Tp(false), &mut p, 600);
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

        let mut counter = timer(StdFb::Ctu(Count::Int));
        counter[2] = Value::Int(2);
        for up in [true, true, false, true, false, true] {
            counter[0] = Value::Bool(up);
            step(StdFb::Ctu(Count::Int), &mut counter, 0);
        }
        // Three rising edges: a held input counts once.
        assert_eq!(
            (&counter[3], &counter[4]),
            (&Value::Bool(true), &Value::Int(3))
        );
        counter[1] = Value::Bool(true);
        step(StdFb::Ctu(Count::Int), &mut counter, 0);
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

    #[test]
    fn a_mutex_has_one_owner_and_a_semaphore_counts() {
        let mut mutex = timer(StdFb::Mutex);
        assert_eq!(operate(Operation::Lock, &mut mutex, 1), Ok((true, 1)));
        // Its owner takes it again; another would have to wait.
        assert_eq!(operate(Operation::Lock, &mut mutex, 1), Ok((true, 0)));
        assert_eq!(operate(Operation::Lock, &mut mutex, 2), Err(1));
        assert_eq!(operate(Operation::TryLock, &mut mutex, 2), Ok((false, 0)));
        assert_eq!(operate(Operation::Unlock, &mut mutex, 2), Ok((false, 0)));
        assert_eq!(operate(Operation::Unlock, &mut mutex, 1), Ok((true, 0)));
        assert_eq!(operate(Operation::Unlock, &mut mutex, 1), Ok((true, -1)));
        assert_eq!(mutex, [Value::Int(0), Value::Int(0)]);
        assert_eq!(operate(Operation::TryLock, &mut mutex, 2), Ok((true, 1)));

        let mut sema = timer(StdFb::Sema);
        assert_eq!(operate(Operation::Acquire, &mut sema, 1), Err(0));
        assert_eq!(operate(Operation::Release, &mut sema, 1), Ok((true, -1)));
        assert_eq!(operate(Operation::TryAcquire, &mut sema, 2), Ok((true, 1)));
        assert_eq!(operate(Operation::TryAcquire, &mut sema, 2), Ok((false, 0)));
    }

    #[test]
    fn strings_as_bytes() {
        let bytes = |coding, text: &str, room: Option<i64>| -> Vec<i64> {
            let mut args = vec![Value::Str(text.into())];
            args.extend(room.map(Value::Int));
            match pure(Builtin::ToBytes(coding), &args, None) {
                Ok(Value::Array(items)) => items.iter().filter_map(Value::as_i64).collect(),
                other => panic!("{other:?}"),
            }
        };
        assert_eq!(
            bytes(Coding::Byte, "A\u{e9}\u{263a}", None),
            [65, 0xE9, i64::from(b'?')]
        );
        assert_eq!(bytes(Coding::Utf8, "\u{e9}", Some(3)), [0xC3, 0xA9, 0]);
        assert_eq!(bytes(Coding::Utf16, "AB", Some(3)), [65, 0, 66]);
        let text = |coding, items: &[i64]| {
            let array = Value::Array(items.iter().map(|b| Value::Int(*b)).collect());
            pure(Builtin::FromBytes(coding), &[array], None)
        };
        assert_eq!(
            text(Coding::Byte, &[65, 66, 0, 67]),
            Ok(Value::Str("AB".into()))
        );
        assert_eq!(
            text(Coding::Utf8, &[0xC3, 0xA9]),
            Ok(Value::Str("\u{e9}".into()))
        );
        assert_eq!(
            text(Coding::Utf16, &[65, 0, 0, 0, 66, 0]),
            Ok(Value::Str("A".into()))
        );
    }
}
