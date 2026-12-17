//# conversions that lose something need no function
TYPE
    Mode : (Off, Slow, Fast);
END_TYPE
PROGRAM P
VAR
    n, m, k, e : INT;
    small : SINT;
    w : WORD;
    t : TIME;
    r : REAL := 2.5;
    d : DINT := 70000;
    mode1 : Mode;
END_VAR
    n := r;
    m := d;
    k := TRUE;
    small := 200;
    w := -1;
    t := 1500;
    r := T#2s;
    mode1 := 1;
    e := Fast;
END_PROGRAM
//= P.n = 2
//= P.m = 4464
//= P.k = 1
//= P.small = -56
//= P.w = 65535
//= P.t = T#1500ms
//= P.r = 2000
//= P.mode1 = 1
//= P.e = 2

//# a number as a condition, and operators on types that the standard keeps from them
PROGRAM P
VAR
    n : INT := 6;
    w : WORD := 16#FFFF;
    a, b, c : INT;
    r : REAL;
    same : BOOL;
    wide : WSTRING := "ab";
END_VAR
    IF n THEN
        a := 1;
    END_IF;
    w := w + 2;
    b := n AND 3;
    c := NOT n;
    r := 7.5 MOD 2.0;
    same := 'ab' = wide;
END_PROGRAM
//= P.a = 1
//= P.w = 1
//= P.b = 2
//= P.c = -7
//= P.r = 1.5
//= P.same = TRUE

//# whole arrays, structures and blocks compared
TYPE
    Point : STRUCT x, y : INT; END_STRUCT;
END_TYPE
PROGRAM P
VAR
    a, b : ARRAY[1..3] OF INT := [1, 2, 3];
    p, q : Point := (x := 1);
    t1, t2 : TON;
    same, differ, blocks : BOOL;
END_VAR
    same := a = b;
    q.y := 5;
    differ := p <> q;
    blocks := t1 = t2;
END_PROGRAM
//= P.same = TRUE
//= P.differ = TRUE
//= P.blocks = TRUE

//# the first of two alike labels of CASE, and a FOR whose end is an enumeration
TYPE
    Mode : (Off, Slow, Fast);
END_TYPE
PROGRAM P
VAR
    n : INT := 2;
    a, i, count : INT;
END_VAR
    CASE n OF
        1..3 :
            a := 1;
        2 :
            a := 2;
    END_CASE;
    FOR i := Off TO Fast DO
        count := count + 1;
    END_FOR;
END_PROGRAM
//= P.a = 1
//= P.count = 3

//# variables of a block, from outside and from inside
FUNCTION_BLOCK Step
VAR_INPUT
    n : INT;
END_VAR
VAR_OUTPUT
    sum : INT;
END_VAR
VAR
    hidden : INT := 3;
END_VAR
    n := n + 1;
    sum := sum + n;
END_FUNCTION_BLOCK
PROGRAM P
VAR
    s : Step;
    seen : INT;
END_VAR
    s.sum := 100;
    s(n := 1);
    seen := s.hidden;
END_PROGRAM
//= P.s.sum = 102
//= P.seen = 3

//# functions that call themselves, and blocks in a function
FUNCTION Factorial : DINT
VAR_INPUT
    n : DINT;
END_VAR
    IF n <= 1 THEN
        Factorial := 1;
    ELSE
        Factorial := n * Factorial(n - 1);
    END_IF;
END_FUNCTION
FUNCTION Edge : BOOL
VAR
    r : R_TRIG;
END_VAR
    r(CLK := TRUE);
    Edge := r.Q;
END_FUNCTION
PROGRAM P
VAR
    n : DINT;
    e : BOOL;
END_VAR
    n := Factorial(10);
    e := Edge();
END_PROGRAM
//= P.n = 3628800
//= P.e = TRUE

//# arguments by order and by name in one call, and outputs left out at its end
FUNCTION Share : INT
VAR_INPUT
    a, b : INT;
END_VAR
VAR_OUTPUT
    rest : INT;
END_VAR
    Share := a / b;
    rest := a MOD b;
END_FUNCTION
PROGRAM P
VAR
    t : TON;
    n, m, left : INT;
END_VAR
    n := Share(17, 5);
    m := Share(17, b := 6, rest => left);
    t(TRUE, PT := T#0s);
END_PROGRAM
//= P.n = 3
//= P.m = 2
//= P.left = 5
//= P.t.Q = TRUE

//# a VAR_IN_OUT of another type, which takes the value and gives it back
FUNCTION Grow : BOOL
VAR_IN_OUT
    x : LREAL;
END_VAR
    x := x * 1.5;
END_FUNCTION
PROGRAM P
VAR
    n : INT := 10;
END_VAR
    Grow(n);
END_PROGRAM
//= P.n = 15

//# global variables without VAR_EXTERNAL, and statements of a block without OVERRIDE
VAR_GLOBAL
    total : INT := 5;
END_VAR
FUNCTION_BLOCK Base
    METHOD Run : INT
        Run := 1;
    END_METHOD
END_FUNCTION_BLOCK
FUNCTION_BLOCK Derived EXTENDS Base
    METHOD Run : INT
        Run := SUPER.Run() + total;
    END_METHOD
END_FUNCTION_BLOCK
PROGRAM P
VAR
    d : Derived;
    n : INT;
END_VAR
    total := total + 1;
    n := d.Run();
END_PROGRAM
//= P.n = 7

//# pointers, and the short forms of other tools
FUNCTION_BLOCK Motor
VAR
    speed1 : INT;
END_VAR
    PROPERTY_GET Speed : INT
        Speed := speed1;
    END_PROPERTY
    PROPERTY_SET Speed : INT
        speed1 := 2 * Speed;
    END_PROPERTY
END_FUNCTION_BLOCK
PROGRAM P
VAR
    list : ARRAY[0..3] OF INT := [10, 20, 30, 40];
    p1 : POINTER TO INT;
    r : REF_TO INT;
    m : Motor;
    n, bytes, speed1 : INT;
    ok : BOOL;
END_VAR
    p1 := ADR(list[0]);
    p1 := p1 + 2 * SIZEOF(list[0]);
    n := p1^;
    r REF= list[1];
    r^ := 21;
    ok := __ISVALIDREF(r);
    bytes := SIZEOF(list);
    m.Speed := 4;
    speed1 := m.Speed;
END_PROGRAM
//= P.n = 30
//= P.list[1] = 21
//= P.ok = TRUE
//= P.bytes = 8
//= P.speed1 = 8

//# numbers go round their range, and what has no result stops the program
PROGRAM P
VAR
    s : SINT := 127;
    u : USINT;
    n : INT := -32768;
    a : INT;
    list : ARRAY[0..2] OF INT;
    zero, i : INT;
END_VAR
    s := s + 1;
    u := u - 1;
    n := ABS(n);
    a := a + 1;
    i := a - 1;
//! a := 1 / zero; -> division by zero
//! i := 3; list[i] := 1; -> index 3 is outside 0..2
//! WHILE TRUE DO ; END_WHILE; -> a loop
END_PROGRAM
//= P.s = -128
//= P.u = 255
//= P.n = -32768
