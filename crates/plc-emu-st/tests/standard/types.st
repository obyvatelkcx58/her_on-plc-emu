//# what a variable is before anything is stored in it
PROGRAM P
VAR
    a : BOOL; b : SINT; c : ULINT; d : REAL; e : LREAL; f : LWORD;
    g : TIME; h : LTIME; i : DATE; j : TOD; k : DT; l : STRING; m : WSTRING;
    n : ARRAY[1..2] OF INT;
END_VAR
END_PROGRAM
//= P.a = FALSE
//= P.b = 0
//= P.c = 0
//= P.d = 0
//= P.e = 0
//= P.f = 0
//= P.g = T#0ms
//= P.h = LT#0ns
//= P.i = D#1970-01-01
//= P.j = TOD#00:00:00
//= P.k = DT#1970-01-01-00:00:00
//= P.l =
//= P.m =
//= P.n[2] = 0

//# enumerations, with the value they start from and values of one's own
TYPE
    Mode : (Idle, Fill, Drain := 7, Rinse) := Fill;
    Light : (Red, Idle, Green);
END_TYPE
PROGRAM P
VAR
    start, m : Mode;
    l : Light := Green;
    n : INT;
    a, b : BOOL;
END_VAR
    m := Rinse;
    a := l = Light#Green;
    b := m > Mode#Drain;
    CASE m OF
        Fill, Drain: n := 1;
        Mode#Rinse: n := 2;
    END_CASE;
//! m := Light#Red; -> an enumeration does not go into an enumeration
//! a := m = l; -> an enumeration = an enumeration makes no sense
//! a := Idle = Idle; -> IDLE is a value of MODE and of LIGHT: say which, as MODE#IDLE
//! l := Purple; -> PURPLE is not declared
END_PROGRAM
//= P.start = 1
//= P.m = 8
//= P.a = TRUE
//= P.b = TRUE
//= P.n = 2

//# names for values of a type
TYPE
    Lamp : BYTE (Off := 0, Dim := 16#40, Full := 16#C0, Flash := Dim OR 16#01) := Dim;
END_TYPE
PROGRAM P
VAR
    a, b : Lamp;
    c : BYTE;
END_VAR
    b := Flash;
    c := Lamp#Full;
END_PROGRAM
//= P.a = 64
//= P.b = 65
//= P.c = 192

//# subranges start at their lowest value, and keep their limits
VAR_GLOBAL CONSTANT
    top : INT := 12;
END_VAR
TYPE
    Percent : USINT (0 .. 100) := 50;
    Floor : INT (-2 .. top);
    Lift : STRUCT
        stop : Floor;
        door : ARRAY[0..1] OF Percent;
    END_STRUCT;
END_TYPE
FUNCTION Above : Floor
VAR_INPUT
    base : Floor;
END_VAR
    Above := base + 1;
END_FUNCTION
PROGRAM P
VAR
    l : Lift;
    f : Floor;
    n : INT := 13;
    here : INT (5 .. 9);
//! bad : INT (12 .. -2); -> INT has no subrange 12..-2
//! bad : Percent := 101; -> 101 is outside 0..100
//! bad : REAL (0 .. 5); -> a subrange is of an integer type, not of REAL
END_VAR
    f := Above(3);
//! f := 13; -> 13 is outside -2..12
//! f := n; -> 13 is outside -2..12
//! n := Above(12); -> 13 is outside -2..12
//! l.door[1] := 200; -> 200 is outside 0..100
END_PROGRAM
//= P.l.stop = -2
//= P.l.door[1] = 50
//= P.f = 4
//= P.here = 5

//# arrays, and the values they start from
TYPE
    Row : ARRAY[1..4] OF INT := [2(5), 9];
END_TYPE
PROGRAM P
VAR
    a : Row;
    b : ARRAY[0..1, 1..3] OF INT := [1, 2, 3, 3(8)];
    c : ARRAY[0..1] OF ARRAY[-1..1] OF INT := [[1, 2, 3], [4, 5, 6]];
    d : ARRAY[1..5] OF INT := [1, 2(), 4];
    i, x, y : INT;
END_VAR
    i := 1;
    x := b[i, 1];
    y := c[i][0] + c[0, -1];
    c[0] := c[1];
//! a[5] := 1; -> index 5 is outside 1..4
//! a[i + 4] := 1; -> index 5 is outside 1..4
//! b[0] := 1; -> an integer does not go into ARRAY OF INT
//! a[1.5] := 1; -> an index is an integer
//! x[1] := 1; -> INT has no elements
END_PROGRAM
//= P.a[2] = 5
//= P.a[3] = 9
//= P.a[4] = 0
//= P.x = 8
//= P.y = 6
//= P.c[0][1] = 6
//= P.d[3] = 0
//= P.d[4] = 4

//# structures, one in another, with blocks in them
TYPE
    Limits : STRUCT
        low : INT := 10;
        high : INT := 90;
    END_STRUCT;
    Narrow : Limits := (low := 40);
    Tank : STRUCT
        level : INT;
        alarm : Limits := (high := 80);
        filled : TON := (PT := T#2s);
    END_STRUCT;
END_TYPE
PROGRAM P
VAR
    a : Tank;
    b, c : Tank := (level := 5, alarm := (low := 1));
    n : Narrow;
    row : ARRAY[1..3] OF Limits := [2((low := 7)), (high := 8)];
    t : TIME;
    same : BOOL;
END_VAR
    same := b.alarm = c.alarm;
    b.level := 6;
    c := b;
    t := a.filled.PT;
//! a.depth := 1; -> there is no DEPTH in it
//! a := n; -> a structure does not go into a structure
//! a := 5; -> an integer does not go into a structure
END_PROGRAM
//= P.a.alarm.low = 10
//= P.a.alarm.high = 80
//= P.b.alarm.low = 1
//= P.b.alarm.high = 90
//= P.c.level = 6
//= P.n.low = 40
//= P.n.high = 90
//= P.row[2].low = 7
//= P.row[3].low = 10
//= P.row[3].high = 8
//= P.t = T#2000ms
//= P.same = TRUE

//# structures that say where their members are
TYPE
    Frame : STRUCT
        id AT %B0 : UINT := 3;
        valid AT %X2.0 : BOOL := TRUE;
        data AT %B4 : DINT;
    END_STRUCT;
//! Bad : STRUCT a AT %B0 : UINT; b AT %B1 : UINT; END_STRUCT; -> BAD: a and b share bytes, which STRUCT OVERLAP allows
END_TYPE
PROGRAM P
VAR
    f : Frame;
END_VAR
    f.data := -1;
END_PROGRAM
//= P.f.id = 3
//= P.f.valid = TRUE
//= P.f.data = -1

//# structures whose members share their bytes
TYPE
    Mixed : STRUCT OVERLAP
        whole : DWORD;
        number : REAL;
        first : BYTE;
    END_STRUCT;
    Split : STRUCT OVERLAP
        word AT %B0 : WORD;
        low AT %B0 : BYTE;
        high AT %B1 : BYTE;
        sign AT %X1.7 : BOOL;
    END_STRUCT;
END_TYPE
PROGRAM P
VAR
    a : Mixed;
    b : Split;
    c : ARRAY[0..1] OF Split;
END_VAR
    a.number := 1.0;
    b.word := 16#8102;
    b.low := 16#FF;
    c[1].sign := TRUE;
END_PROGRAM
//= P.a.whole = 1065353216
//= P.a.first = 0
//= P.b.word = 33279
//= P.b.high = 129
//= P.b.sign = TRUE
//= P.c[1].word = 32768
//= P.c[0].word = 0

//# types named after other types
TYPE
    Level : REAL := 1.5;
    High : Level := 9.0;
    Clock : TON;
END_TYPE
PROGRAM P
VAR
    a : Level;
    b : High;
    t : Clock;
END_VAR
    t(IN := TRUE, PT := T#0s);
END_PROGRAM
//= P.a = 1.5
//= P.b = 9
//= P.t.Q = TRUE

//# references
TYPE
    Part : STRUCT
        n : INT;
        next : REF_TO Part;
    END_STRUCT;
    ToInt : REF_TO INT;
END_TYPE
FUNCTION Raise : INT
VAR_INPUT
    what : ToInt;
END_VAR
    IF what <> NULL THEN
        what^ := what^ + 1;
        Raise := what^;
    END_IF;
END_FUNCTION
PROGRAM P
VAR
    n : INT := 3;
    r : REF_TO INT := REF(n);
    s : ToInt;
    rr : REF_TO REF_TO INT;
    l : REAL;
    row : ARRAY[1..3] OF INT;
    all : REF_TO ARRAY[1..3] OF INT;
    a, b : Part;
    x, y, z, i : INT;
    same, none : BOOL;
END_VAR
    none := s = NULL;
    x := Raise(r);
    s := r;
    same := r = s;
    rr := REF(s);
    rr^^ := rr^^ * 2;
    i := 2;
    s := REF(row[i]);
    i := 3;
    s^ := 11;
    all := REF(row);
    y := all^[2];
    a.next := REF(b);
    b.next := REF(a);
    b.n := 5;
    z := a.next^.next^.next^.n;
//! r := REF(l); -> REF_TO REAL does not go into REF_TO INT
//! r := REF(5); -> this is not a variable
//! r := n; -> INT does not go into REF_TO INT
//! all^[4] := 1; -> index 4 is outside 1..3
//! s := NULL; s^ := 1; -> a reference that refers to nothing (NULL) is followed
END_PROGRAM
//= P.n = 8
//= P.x = 4
//= P.y = 11
//= P.z = 5
//= P.none = TRUE
//= P.same = TRUE

//# strings of a length
FUNCTION Short : STRING[3]
VAR_INPUT
    s : STRING[10];
END_VAR
    Short := s;
END_FUNCTION
PROGRAM P
VAR
    a : ARRAY[0..1] OF STRING[4] := ['longer', 'x'];
    b : STRING;
    c : STRING[2];
END_VAR
    b := Short('harbour');
    c := CONCAT(a[0], b);
END_PROGRAM
//= P.a[0] = long
//= P.a[1] = x
//= P.b = har
//= P.c = lo

//# the characters of a string, the first being 1
PROGRAM P
VAR
    s : STRING[5] := 'cat';
    w : ARRAY[0..1] OF WSTRING := ["north", "south"];
    c : CHAR;
    d : WCHAR;
    i, digits : INT;
    t : STRING := '4b2';
END_VAR
    c := s[2];
    s[1] := 'b';
    s[4] := 's';
    d := w[1][5];
    w[0][1] := d;
    FOR i := 1 TO LEN(t) DO
        IF t[i] >= '0' AND t[i] <= '9' THEN
            digits := digits + 1;
        END_IF;
    END_FOR;
//! s[0] := 'x'; -> index 0 is outside 1..5
//! s[6] := 'x'; -> index 6 is outside 1..5
//! i := 5; c := t[i]; -> there is no character 5 in a string of 3
//! c := t[1.5]; -> an index is an integer
END_PROGRAM
//= P.c = a
//= P.s = bats
//= P.d = h
//= P.w[0] = horth
//= P.digits = 2

//# types that cannot be
TYPE
    Fine : INT;
//! A : STRUCT b : B; END_STRUCT; B : STRUCT a : ARRAY[0..1] OF A; END_STRUCT; -> A contains itself
//! Fine : REAL; -> the name FINE is taken
//! C : ARRAY[5..1] OF INT; -> an array cannot run from 5 to 1
//! D : Nothing; -> NOTHING is not a type
END_TYPE
PROGRAM P
VAR
    n : Fine;
END_VAR
END_PROGRAM
