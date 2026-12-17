//# parameters by name in any order, by their place, and left out
FUNCTION Cost : REAL
VAR_INPUT
    count : INT;
    price : REAL := 2.5;
END_VAR
VAR_OUTPUT
    many : BOOL;
END_VAR
VAR_IN_OUT
    sum : REAL;
END_VAR
    Cost := count * price;
    sum := sum + Cost;
    many := count > 10;
END_FUNCTION
PROGRAM P
VAR
    a, b, c, sum : REAL;
    many, few : BOOL;
END_VAR
    a := Cost(sum := sum, price := 2.0, count := 20, many => many);
    b := Cost(4, 1.5, few, sum);
    c := Cost(count := 2, sum := sum, NOT many => few);
//! a := Cost(count := 1, count := 2, sum := sum); -> COST is given COUNT twice
//! a := Cost(number := 1, sum := sum); -> COST has no parameter NUMBER
//! a := Cost(count := 1, sum := 5.0); -> this is not a variable
//! a := Cost(count := 1); -> COST needs SUM: a VAR_IN_OUT is a variable of the caller
//! a := Cost(4, 1.5, few); -> COST needs SUM: a VAR_IN_OUT is a variable of the caller
//! a := Cost(count := 1, sum := ); -> expected a value, found )
//! a := Cost(count := 'one', sum := sum); -> COUNT: STRING does not go into INT
//! a := Cost(count := 1, sum := sum, many => a.x); -> there is no X in it
END_PROGRAM
//= P.a = 40
//= P.b = 6
//= P.c = 5
//= P.sum = 51
//= P.many = TRUE
//= P.few = TRUE

//# functions with no result, or with a result of many values
TYPE
    Point : STRUCT x, y : INT; END_STRUCT;
    Three : ARRAY[0..2] OF INT;
END_TYPE
FUNCTION Place : Point
VAR_INPUT
    n : INT;
END_VAR
    Place.x := n;
    Place.y := -n;
END_FUNCTION
FUNCTION Fill : Three
VAR_INPUT
    middle : INT;
END_VAR
    Fill[1] := middle;
END_FUNCTION
FUNCTION Swap
VAR_IN_OUT
    a, b : INT;
END_VAR
VAR
    old : INT;
END_VAR
    old := a;
    a := b;
    b := old;
END_FUNCTION
PROGRAM P
VAR
    here : Point;
    row : Three;
    a : INT := 1;
    b : INT := 2;
END_VAR
    here := Place(4);
    row := Fill(9);
    Swap(a := a, b := b);
//! a := Swap(a, b); -> Swap has no result: call it in a statement of its own
END_PROGRAM
//= P.here.y = -4
//= P.row[1] = 9
//= P.a = 2
//= P.b = 1

//# EN keeps a function from running, and ENO says whether it ran
VAR_GLOBAL
    calls : INT;
END_VAR
FUNCTION Count : INT
    calls := calls + 1;
    Count := calls;
END_FUNCTION
FUNCTION Half : INT
VAR_INPUT
    n : INT;
END_VAR
    Half := n / 2;
END_FUNCTION
FUNCTION Divide : INT
VAR_INPUT
    EN : BOOL := TRUE;
    a, b : INT;
END_VAR
VAR_OUTPUT
    ENO : BOOL;
END_VAR
    IF b = 0 THEN
        ENO := FALSE;
        RETURN;
    END_IF;
    Divide := a / b;
    ENO := TRUE;
END_FUNCTION
PROGRAM P
VAR
    a, b, c, d, e : INT := 7;
    ran, idle, done, failed, added : BOOL;
END_VAR
    a := Half(EN := TRUE, n := 8, ENO => ran);
    Half(EN := FALSE, n := Count(), ENO => idle);
    b := Divide(a := 9, b := 3, ENO => done);
    c := Divide(a := 9, b := 0, ENO => failed);
    d := ADD(EN := a = 4, IN1 := 1, IN2 := 2, ENO => added);
    e := Divide(8, 4);
//! a := Half(EN := 'yes', n := 1); -> a condition is a BOOL, not STRING
//! a := Divide(8); -> DIVIDE needs B: a call without names gives every input
END_PROGRAM
//= P.a = 4
//= P.b = 3
//= P.d = 3
//= P.e = 2
//= P.ran = TRUE
//= P.idle = FALSE
//= P.done = TRUE
//= P.failed = FALSE
//= P.added = TRUE
//= calls = 0

//# conversions round to the nearest, a half to the even one, or cut
PROGRAM P
VAR
    a, b, c, d, e, f, g : INT;
    r : REAL := 4.5;
END_VAR
    a := REAL_TO_INT(1.6);
    b := REAL_TO_INT(-3.5);
    c := TO_INT(r);
    d := LREAL_TO_INT(5.5);
    e := REAL_TRUNC_INT(-1.6);
    f := TRUNC_INT(1.9);
    g := TRUNC(r);
//! a := DATE_TO_INT('x'); -> DATE_TO_INT takes DATE, not CHAR
//! a := INT_TO_NOTHING(1); -> INT_TO_NOTHING is not a function
END_PROGRAM
//= P.a = 2
//= P.b = -4
//= P.c = 4
//= P.d = 6
//= P.e = -1
//= P.f = 1
//= P.g = 4

//# conversions of bit strings, numbers and texts
PROGRAM P
VAR
    a : SINT; b : USINT; c : INT; d : WORD; e : BYTE; f : DWORD; g : BOOL;
    h : CHAR; i : WORD; j : BYTE; s, t : STRING; n : INT; x : REAL;
END_VAR
    a := BYTE_TO_SINT(16#FE);
    b := BYTE_TO_USINT(16#FE);
    c := WORD_TO_INT(16#8001);
    d := INT_TO_WORD(-2);
    e := DWORD_TO_BYTE(16#1234);
    f := BYTE_TO_DWORD(16#80);
    g := WORD_TO_BOOL(16#0002);
    h := BYTE_TO_CHAR(16#4B);
    i := BCD_TO_UINT(16#0250);
    j := UINT_TO_BCD(42);
    s := INT_TO_STRING(-12);
    t := TO_STRING(TRUE);
    n := STRING_TO_INT('34');
    x := STRING_TO_REAL('0.25');
END_PROGRAM
//= P.a = -2
//= P.b = 254
//= P.c = -32767
//= P.d = 65534
//= P.e = 52
//= P.f = 128
//= P.g = FALSE
//= P.h = K
//= P.i = 250
//= P.j = 66
//= P.s = -12
//= P.t = TRUE
//= P.n = 34
//= P.x = 0.25

//# a conversion between REAL and a bit string keeps the bits
PROGRAM P
VAR
    r : REAL := 1.0;
    a, b : DWORD;
    c : REAL;
    d : LWORD;
    e : LREAL;
END_VAR
    a := REAL_TO_DWORD(r);
    b := TO_DWORD(-2.0);
    c := DWORD_TO_REAL(16#40400000);
    d := LREAL_TO_LWORD(1.0);
    e := LWORD_TO_LREAL(d);
END_PROGRAM
//= P.a = 1065353216
//= P.c = 3
//= P.d = 4607182418800017408
//= P.e = 1

//# conversions of dates and times
PROGRAM P
VAR
    moment : DT := DT#2024-02-29-13:14:15;
    a : DATE; b : TOD; c : TIME; d : LTIME; e : DT; f : LDT; g : LTOD; h : LTOD;
END_VAR
    a := DT_TO_DATE(moment);
    b := DT_TO_TOD(moment);
    c := LTIME_TO_TIME(LT#3s);
    d := TIME_TO_LTIME(T#2s);
    f := DT_TO_LDT(moment);
    e := LDT_TO_DT(f);
    g := LDT_TO_LTOD(f);
    h := TOD_TO_LTOD(b);
//! b := DATE_TO_TOD(a); -> DATE does not convert to TIME_OF_DAY
END_PROGRAM
//= P.a = D#2024-02-29
//= P.b = TOD#13:14:15
//= P.c = T#3000ms
//= P.d = LT#2000000000ns
//= P.e = DT#2024-02-29-13:14:15
//= P.g = LTOD#13:14:15
//= P.h = LTOD#13:14:15

//# conversions of characters
PROGRAM P
VAR
    a, b : STRING; c : WSTRING; d : CHAR; e : WCHAR; f : CHAR;
    s : STRING := 'mast';
END_VAR
    a := CHAR_TO_STRING('k');
    b := WSTRING_TO_STRING("deck");
    c := STRING_TO_WSTRING(s);
    d := STRING_TO_CHAR(s);
    e := CHAR_TO_WCHAR('q');
    f := WCHAR_TO_CHAR("r");
END_PROGRAM
//= P.a = k
//= P.b = deck
//= P.c = mast
//= P.d = m
//= P.e = q
//= P.f = r

//# arithmetic by functions
PROGRAM P
VAR
    a, b, c, d, e : INT;
    f : REAL;
    x, y, z, v : LREAL;
END_VAR
    a := ADD(1, 2, 3, 4);
    b := MUL(2, SUB(9, 4), 3);
    c := DIV(-7, 2);
    d := MOD(17, 5);
    e := MOVE(6);
    f := ADD(1, 0.5);
    x := ABS(-2.5);
    y := SQRT(6.25);
    z := EXPT(2.0, -2);
    v := LOG(1000.0);
//! a := ADD(1); -> ADD takes at least 2 arguments, not 1
//! a := ADD('1', 2); -> a string + an integer makes no sense
//! x := SQRT('4'); -> argument 1 must be a number, not a string
END_PROGRAM
//= P.a = 10
//= P.b = 30
//= P.c = -3
//= P.d = 2
//= P.e = 6
//= P.f = 1.5
//= P.x = 2.5
//= P.y = 2.5
//= P.z = 0.25
//= P.v = 3

//# angles and logarithms
PROGRAM P
VAR
    pi : LREAL := 3.14159265358979;
    a, b, c, d, e : BOOL;
END_VAR
    a := ABS(SIN(pi / 6.0) - 0.5) < 1.0E-9;
    b := ABS(ACOS(0.0) - pi / 2.0) < 1.0E-9;
    c := ABS(ATAN2(Y := 1.0, X := -1.0) - 0.75 * pi) < 1.0E-9;
    d := ABS(LN(EXP(2.0)) - 2.0) < 1.0E-9;
    e := ABS(TAN(ATAN(0.3)) - COS(ASIN(0.0)) * 0.3) < 1.0E-9;
END_PROGRAM
//= P.a = TRUE
//= P.b = TRUE
//= P.c = TRUE
//= P.d = TRUE
//= P.e = TRUE

//# a result of REAL values is a REAL, and one of LREAL values an LREAL
PROGRAM P
VAR
    a : REAL := 0.1;
    b : REAL := 0.7;
    c : REAL;
    l : LREAL := 0.1;
    n : INT := 3;
    sum, beside, root, power, whole, long : BOOL;
    widened : LREAL;
END_VAR
    c := a + b;
    sum := c = a + b;
    beside := a = 0.1 AND NOT (a < 0.1);
    c := SQRT(b);
    root := c = SQRT(b);
    c := b ** 2;
    power := c = b ** 2 AND c = EXPT(b, 2);
    c := a * n;
    whole := c = a * n;
    long := l = 0.1 AND l + 0.2 > 0.3;
    widened := a;
END_PROGRAM
//= P.sum = TRUE
//= P.beside = TRUE
//= P.root = TRUE
//= P.power = TRUE
//= P.whole = TRUE
//= P.long = TRUE
//= P.widened = 0.10000000149011612

//# functions on bits
PROGRAM P
VAR
    a, b, c, d : WORD; e, f, g : BYTE; h : BOOL; i : DWORD;
END_VAR
    a := SHL(WORD#16#8003, 1);
    b := SHR(WORD#16#8003, 1);
    c := ROL(WORD#16#8003, 1);
    d := ROR(WORD#16#8003, 17);
    e := SHL(BYTE#1, 8);
    f := NOT BYTE#16#0F;
    g := AND(BYTE#16#3F, BYTE#16#FC, BYTE#16#0C);
    h := XOR(TRUE, TRUE, TRUE);
    i := OR_DWORD(DWORD#1, DWORD#16#80000000);
//! a := SHL(1.5, 1); -> argument 1 must be an integer, not a real number
//! h := h AND 1.5; -> BOOL AND LREAL makes no sense
END_PROGRAM
//= P.a = 6
//= P.b = 16385
//= P.c = 7
//= P.d = 49153
//= P.e = 0
//= P.f = 240
//= P.g = 12
//= P.h = TRUE
//= P.i = 2147483649

//# functions that choose
TYPE
    Size : (Small, Medium, Large);
    Pair : STRUCT a, b : INT; END_STRUCT;
END_TYPE
PROGRAM P
VAR
    a, b, c, d : INT;
    s : STRING; t : TIME; day : DATE; z : Size; p1, p2, p3 : Pair := (a := 1);
    r : REAL := 1.0;
    half, quarter : REAL;
    e : BOOL;
END_VAR
    a := SEL(TRUE, 1, 2);
    b := MUX(2, 10, 20, 30);
    c := LIMIT(0, 12, 10);
    d := MIN(4, 2, 3);
    s := MAX('bow', 'stern', 'mast');
    t := LIMIT(T#1s, T#5s, T#3s);
    day := MIN(D#2026-05-01, D#2025-06-01);
    z := SEL(FALSE, Medium, Large);
    e := EQ(z, MUX(1, Small, Medium, Large)) AND NE(z, Large);
    p2.b := 5;
    p3 := SEL(TRUE, p1, p2);
    half := MAX(1, r) / 2;
    quarter := LIMIT(1, r, 10) / 4;
//! a := SEL(TRUE, 1, 'two'); -> SEL takes values of one type, not an integer and STRING
//! a := SEL('yes', 1, 2); -> SEL chooses by a BOOL, not a string
//! a := MUX(3, 1, 2); -> MUX has no input 3
//! p3 := MAX(p1, p2); -> a structure > a structure makes no sense
END_PROGRAM
//= P.a = 2
//= P.b = 30
//= P.c = 10
//= P.d = 2
//= P.s = stern
//= P.t = T#3000ms
//= P.day = D#2025-06-01
//= P.e = TRUE
//= P.p3.b = 5
//= P.half = 0.5
//= P.quarter = 0.25

//# functions that compare, two values or a row of them
PROGRAM P
VAR
    a, b, c, d, e : BOOL;
END_VAR
    a := GT(3, 2, 1);
    b := LE(1, 2, 2) AND GE(T#2s, T#2s);
    c := EQ(4, 4, 5);
    d := LT('anchor', 'buoy') AND D#2025-01-01 < D#2025-01-02;
    e := NE(1.5, 2.5);
//! a := GT('1', 1); -> GT takes values of one type, not CHAR and an integer
//! a := T#1s > D#2025-01-01; -> TIME > DATE makes no sense
END_PROGRAM
//= P.a = TRUE
//= P.b = TRUE
//= P.c = FALSE
//= P.d = TRUE
//= P.e = TRUE

//# functions on strings, whose first character is 1
PROGRAM P
VAR
    s : STRING := 'lighthouse';
    a, b, c, d, e, f, g, h, i : STRING;
    n, m, k : INT;
END_VAR
    n := LEN(s);
    a := LEFT(s, 5);
    b := RIGHT(IN := s, L := 5);
    c := MID(s, 3, 2);
    d := CONCAT(a, ' ', b);
    e := INSERT('ship', 'ar', 2);
    f := DELETE(s, 5, 1);
    g := REPLACE(s, 'ning', 5, 6);
    m := FIND(s, 'house');
    k := FIND(s, 'boat');
    h := MID('mast', 9, 3);
    i := INSERT('mast', 'top ', 0);
//! n := LEN(5); -> argument 1 must be a string, not an integer
//! a := CONCAT('a', 1); -> argument 2 must be a string, not an integer
END_PROGRAM
//= P.n = 10
//= P.a = light
//= P.b = house
//= P.c = igh
//= P.d = light house
//= P.e = sharip
//= P.f = house
//= P.g = lightning
//= P.m = 6
//= P.k = 0
//= P.h = st
//= P.i = top mast

//# arithmetic with times and dates, by operators and by functions
PROGRAM P
VAR
    a, b, c, d, e, f, g : TIME;
    h, i : TOD; j, k : DT;
END_VAR
    a := T#1s + T#250ms;
    b := SUB_TIME(T#1s, T#2s);
    c := MUL_TIME(T#2s, 2.5);
    d := DIV_TIME(T#9s, 2);
    e := D#2026-03-01 - D#2026-02-27;
    f := SUB_TOD_TOD(TOD#10:00:00, TOD#09:30:00);
    g := SUB_DT_DT(DT#2026-01-01-00:00:00, DT#2025-12-31-23:00:00);
    h := ADD_TOD_TIME(TOD#10:00:00, T#90m);
    i := TOD#10:00:00 - T#1h;
    j := ADD_DT_TIME(DT#2024-02-28-12:00:00, T#1d);
    k := SUB_DT_TIME(DT#2025-01-01-00:00:00, T#1s);
//! a := T#1s * T#1s; -> TIME * TIME makes no sense
//! h := TOD#10:00:00 + TOD#01:00:00; -> TIME_OF_DAY + TIME_OF_DAY makes no sense
END_PROGRAM
//= P.a = T#1250ms
//= P.b = T#-1000ms
//= P.c = T#5000ms
//= P.d = T#4500ms
//= P.e = T#172800000ms
//= P.f = T#1800000ms
//= P.g = T#3600000ms
//= P.h = TOD#11:30:00
//= P.i = TOD#09:00:00
//= P.j = DT#2024-02-29-12:00:00
//= P.k = DT#2024-12-31-23:59:59

//# dates put together and taken apart
PROGRAM P
VAR
    a : DATE; b : TOD; c, d : DT; e : LDT; f : LTOD;
    y, mo, da, h, mi, s, ms : UINT;
    w : USINT;
END_VAR
    a := CONCAT_DATE(2026, 12, 17);
    b := CONCAT_TOD(7, 8, 9, 10);
    c := CONCAT_DATE_TOD(a, b);
    d := CONCAT_DT(2024, 2, 29, 1, 2, 3, 4);
    f := CONCAT_LTOD(1, 2, 3, 4);
    e := CONCAT_DATE_LTOD(a, f);
    SPLIT_DATE(IN := a, YEAR => y, MONTH => mo, DAY => da);
    SPLIT_TOD(IN := b, HOUR => h, MINUTE => mi, SECOND => s, MILLISECOND => ms);
    w := DAY_OF_WEEK(a);
//! w := DAY_OF_WEEK(T#1d); -> DAY_OF_WEEK of a duration makes no sense
END_PROGRAM
//= P.c = DT#2026-12-17-07:08:09.010
//= P.d = DT#2024-02-29-01:02:03.004
//= P.y = 2026
//= P.mo = 12
//= P.da = 17
//= P.h = 7
//= P.ms = 10
//= P.w = 4

//# what a call by name leaves out of a standard function has its first value
PROGRAM P
VAR
    a, b, c : INT; s : STRING; e : WORD; g : TOD; t : TIME;
END_VAR
    a := LIMIT(IN := 9, MX := 5);
    b := SEL(IN0 := 4, IN1 := 5);
    c := SUB(IN1 := 5);
    s := INSERT(IN1 := 'mast', IN2 := 'top ');
    e := SHL(IN := WORD#5);
    g := CONCAT_TOD(HOUR := 12);
    t := LIMIT(IN := T#-5s, MX := T#9s);
//! a := LIMIT(IN1 := 5, MX := 3); -> LIMIT has no parameter IN1
//! a := LIMIT(5, 3); -> LIMIT takes 3 arguments, not 2
END_PROGRAM
//= P.a = 5
//= P.b = 4
//= P.c = 5
//= P.s = top mast
//= P.e = 5
//= P.g = TOD#12:00:00
//= P.t = T#0ms

//# types of any kind are for the standard's own functions
PROGRAM P
VAR
    n : INT;
END_VAR
    n := ABS(-3) + ABS(INT#-4);
END_PROGRAM
//! FUNCTION Twice<T : ANY_NUM> : T VAR_INPUT x : T; END_VAR Twice := x + x; END_FUNCTION -> expected a value, found <
//! FUNCTION Twice : REAL VAR_INPUT x : ANY_NUM; END_VAR Twice := 2.0 * x; END_FUNCTION -> ANY_NUM is not a type
//= P.n = 7
