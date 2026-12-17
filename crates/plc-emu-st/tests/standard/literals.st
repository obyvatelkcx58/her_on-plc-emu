//# a name begins with a letter or an underscore, in capitals or not
PROGRAM P
VAR
    _level, Pump2, tank_North : INT;
END_VAR
    _LEVEL := 1;
    pump2 := _level + 1;
    Tank_North := PUMP2 + 1;
//! 2nd := 1; -> expected := or a call, found ND
END_PROGRAM
//= P._level = 1
//= P.tank_north = 3

//# comments of three kinds, one inside another
PROGRAM P
VAR
    n : INT;
    s : STRING;
END_VAR
    n := n + 1; // to the end of the line (* opens nothing
    (* one (* in another *) and on *)
    /* the other /* kind */ as well */
    n := n + (* between two words *) 1;
    s := '(* a text *) // is /* none */';
END_PROGRAM
//= P.n = 2
//= P.s = (* a text *) // is /* none */

//# pragmas are read over
{north 'side'}
PROGRAM P
VAR
    {hidden} n : INT;
END_VAR
    n := {here too} 4;
END_PROGRAM
//= P.n = 4

//# numbers of every base, with underscores
PROGRAM P
VAR
    a, b, c, d, e : DINT;
    x, y, z : LREAL;
END_VAR
    a := -40_000;
    b := 2#1010_1010;
    c := 8#17;
    d := 16#Ff;
    e := +7;
    x := 2.5;
    y := -4.0E-2;
    z := 1.5e3;
//! b := 2#12; -> "12" is not a number in base 2
//! c := 8#9; -> "9" is not a number in base 8
END_PROGRAM
//= P.a = -40000
//= P.b = 170
//= P.c = 15
//= P.d = 255
//= P.e = 7
//= P.x = 2.5
//= P.y = -0.04
//= P.z = 1500

//# numbers with the name of their type
PROGRAM P
VAR
    a : INT;
    b : WORD;
    c, d : BOOL;
    e : REAL;
    f : USINT;
    g : BYTE;
END_VAR
    a := INT#-7;
    b := WORD#16#BEEF;
    c := BOOL#1;
    d := BOOL#FALSE;
    e := REAL#2.5;
    f := USINT#2#101;
    g := BYTE#8#17;
//! a := INT#32768; -> INT has no value 32768
//! f := USINT#-1; -> USINT has no value -1
//! g := BYTE#256; -> BYTE has no value 256
END_PROGRAM
//= P.a = -7
//= P.b = 48879
//= P.c = TRUE
//= P.d = FALSE
//= P.e = 2.5
//= P.f = 5
//= P.g = 15

//# strings and characters, with what a dollar stands for
PROGRAM P
VAR
    a, b, c, d : STRING;
    w : WSTRING;
    x : CHAR;
    y : WCHAR;
    n, m : INT;
END_VAR
    a := 'it$'s';
    b := '$48i$21';
    c := 'a "quote"';
    d := STRING#'typed';
    w := WSTRING#"$03A9 $"";
    x := CHAR#'k';
    y := WCHAR#"$03B1";
    n := LEN('$$ $N $P $T $L $R');
    m := LEN('');
//! a := 'open; -> this string never ends
END_PROGRAM
//= P.a = it's
//= P.b = Hi!
//= P.c = a "quote"
//= P.d = typed
//= P.w = Ω "
//= P.x = k
//= P.y = α
//= P.n = 11
//= P.m = 0

//# durations
PROGRAM P
VAR
    a, b, c, d, e : TIME;
    f, g : LTIME;
END_VAR
    a := T#90s;
    b := TIME#1m_30s500ms;
    c := t#-1.5s;
    d := T#2h30m;
    e := T#0.5d;
    f := LT#1us250ns;
    g := LTIME#2s_3ms;
//! a := T#90; -> T#90 is not a duration such as T#1h2m3s4ms
//! a := T#; -> T# is not a duration such as T#1h2m3s4ms
END_PROGRAM
//= P.a = T#90000ms
//= P.b = T#90500ms
//= P.c = T#-1500ms
//= P.d = T#9000000ms
//= P.e = T#43200000ms
//= P.f = LT#1250ns
//= P.g = LT#2003000000ns

//# dates and times of day
PROGRAM P
VAR
    a : DATE;
    b : LDATE;
    c : TOD;
    d : LTOD;
    e : DT;
    f : LDT;
END_VAR
    a := D#2026-12-17;
    b := LDATE#1999-01-31;
    c := TIME_OF_DAY#06:05:04.5;
    d := LTOD#23:59:59.000_001;
    e := DT#2024-02-29-12:30:00;
    f := LDATE_AND_TIME#2024-02-29-12:30:00.25;
//! a := D#2026-13-01; -> D#2026-13-01 is not a literal such as D#2026-12-16
//! a := DATE#2025-02-29; -> DATE#2025-02-29 is not a literal such as D#2026-12-16
//! c := TOD#25:00:00; -> TOD#25:00:00 is not a literal such as TOD#14:30:00
END_PROGRAM
//= P.a = D#2026-12-17
//= P.b = D#1999-01-31
//= P.c = TOD#06:05:04.500
//= P.d = LTOD#23:59:59.000001000
//= P.e = DT#2024-02-29-12:30:00
//= P.f = LDT#2024-02-29-12:30:00.250000000

//# literals that a sign or a range follows without a space
PROGRAM P
VAR
    a, b : TIME;
    n, m : INT;
    day : DATE := D#2026-12-17;
END_VAR
    a := T#1m_30s-T#30s;
    b := T#-5s+T#1s;
    CASE day OF
        D#2026-12-01..D#2026-12-31: n := 1;
    END_CASE;
    CASE a OF
        T#0s..T#59s: m := 1;
        T#60s..T#2m: m := 2;
    END_CASE;
END_PROGRAM
//= P.a = T#60000ms
//= P.b = T#-4000ms
//= P.n = 1
//= P.m = 2
