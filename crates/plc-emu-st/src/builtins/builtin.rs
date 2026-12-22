use crate::value::{Coding, Type};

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
