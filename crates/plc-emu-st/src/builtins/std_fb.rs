use crate::{
    ast::VarClass::{self, Input, Local, Output},
    builtins::{Count, Field, Operation},
    value::{self, Type, Value},
};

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
