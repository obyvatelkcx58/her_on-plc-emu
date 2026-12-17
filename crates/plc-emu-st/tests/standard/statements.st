//# the order of operators
PROGRAM P
VAR
    a, b, c, d : INT;
    x, y, z : REAL;
    p, q, r, s : BOOL;
    w : WORD;
END_VAR
    a := 2 + 3 * 4;
    b := (2 + 3) * 4;
    c := -3 * 2 - -4;
    d := 20 / 3 * 3 MOD 4;
    x := 2.0 ** 3.0;
    y := -2.0 ** 2;
    z := 2.0 ** 3 ** 2;
    p := TRUE OR FALSE AND FALSE;
    q := TRUE XOR TRUE AND FALSE;
    r := NOT FALSE AND FALSE;
    s := 1 + 1 < 3 = TRUE;
    w := WORD#16#F0 OR 16#0F AND 16#03;
//! a := 2 +; -> expected a value, found ;
//! a := 2 3; -> expected ;, found 3
//! a := (2; -> expected ), found ;
//! a + 2; -> expected := or a call, found +
END_PROGRAM
//= P.a = 14
//= P.b = 20
//= P.c = -2
//= P.d = 2
//= P.x = 8
//= P.y = 4
//= P.z = 64
//= P.p = TRUE
//= P.q = TRUE
//= P.r = FALSE
//= P.s = TRUE
//= P.w = 243

//# operands are worked out from the left
FUNCTION Next : INT
VAR_IN_OUT
    calls : INT;
END_VAR
    calls := calls + 1;
    Next := calls;
END_FUNCTION
PROGRAM P
VAR
    n, a, b, c : INT;
    list : ARRAY[1..9] OF INT;
END_VAR
    a := 100 * Next(n) + 10 * Next(n) + Next(n);
    b := Next(n) - (Next(n) - Next(n));
    list[Next(n)] := Next(n);
    c := MAX(Next(n), 2 * Next(n));
END_PROGRAM
//= P.n = 10
//= P.a = 123
//= P.b = 5
//= P.c = 20

//# division of whole numbers, and what is left of it
PROGRAM P
VAR
    a, b, c, d, e : INT;
    zero : INT;
END_VAR
    a := 7 / 2;
    b := -7 / 2;
    c := 7 MOD -2;
    d := -7 MOD 2;
    e := 7 MOD zero;
END_PROGRAM
//= P.a = 3
//= P.b = -3
//= P.c = 1
//= P.d = -1
//= P.e = 0

//# assignments, also of whole arrays and structures
TYPE
    Point : STRUCT x, y : INT; END_STRUCT;
    Level : (Low, High);
END_TYPE
PROGRAM P
VAR
    a, b : ARRAY[0..1] OF Point := [(x := 1), (x := 2, y := 3)];
    p : Point;
    l : Level;
    n : INT;
    r : REAL;
    s : STRING[3];
END_VAR
VAR CONSTANT
    k : INT := 1;
END_VAR
    a[0].x := 9;
    b := a;
    p := b[0];
    a[0].y := 8;
    l := High;
    r := 2;
    s := 'abcdef';
//! n := 'a'; -> CHAR does not go into INT
//! n := p; -> POINT does not go into INT
//! p := a; -> ARRAY[0..1] OF POINT does not go into POINT
//! k := 2; -> a constant cannot be changed
//! 2 := n; -> this is not a variable
//! nothing := 1; -> NOTHING is not declared
//! p.z := 1; -> there is no Z in it
//! n.x := 1; -> there is no X in it
//! a[2].x := 1; -> index 2 is outside 0..1
END_PROGRAM
//= P.b[0].x = 9
//= P.b[0].y = 0
//= P.p.x = 9
//= P.l = 1
//= P.r = 2
//= P.s = abc

//# IF with each of its parts
PROGRAM P
VAR
    n : INT := 5;
    a, b, c : INT;
END_VAR
    IF n > 5 THEN
        a := 1;
    ELSIF n = 5 THEN
        a := 2;
    ELSIF n > 0 THEN
        a := 3;
    ELSE
        a := 4;
    END_IF;
    IF n < 5 THEN
        b := 1;
    END_IF;
    IF n = 5 THEN
        ;
    ELSE
        c := 1;
    END_IF;
//! IF 'a' THEN b := 1; END_IF; -> a condition is a BOOL, not CHAR
//! IF T#1s THEN b := 1; END_IF; -> a condition is a BOOL, not TIME
//! IF TRUE b := 1; END_IF; -> expected THEN, found B
//! IF TRUE THEN b := 1; -> expected END_IF, found END_PROGRAM
END_PROGRAM
//= P.a = 2
//= P.b = 0
//= P.c = 0

//# CASE with lists, ranges and what is left
TYPE
    Mode : (Off, Slow, Fast, Broken);
END_TYPE
PROGRAM P
VAR
    n : INT;
    sums : ARRAY[0..4] OF INT;
    m : Mode := Fast;
    speed : INT;
    b : BYTE := 16#1F;
    half : INT;
    none : INT := 7;
END_VAR
VAR CONSTANT
    top : INT := 9;
END_VAR
    FOR n := 0 TO 12 DO
        CASE n OF
            0 :
                sums[0] := sums[0] + 1;
            1, 3, 5 :
                sums[1] := sums[1] + 1;
            2, 6..8, top :
                sums[2] := sums[2] + 1;
            -5..-1 :
                sums[3] := sums[3] + 1;
        ELSE
            sums[4] := sums[4] + 1;
        END_CASE;
    END_FOR;
    CASE m OF
        Off, Mode#Broken :
            speed := 0;
        Slow :
            speed := 1;
        Fast :
            speed := 2;
    END_CASE;
    CASE b OF
        0..16#F :
            half := 1;
        16#10..16#FF :
            half := 2;
    END_CASE;
    CASE none OF
        1 :
            half := 3;
    END_CASE;
//! CASE n OF speed : half := 3; END_CASE; -> this must be a constant
//! CASE n OF 'a' : half := 3; END_CASE; -> this must be an integer, not a string
//! CASE m OF Nothing : half := 3; END_CASE; -> NOTHING is not declared
//! CASE n OF 1 half := 3; END_CASE; -> expected :, found HALF
END_PROGRAM
//= P.sums[0] = 1
//= P.sums[1] = 3
//= P.sums[2] = 5
//= P.sums[3] = 0
//= P.sums[4] = 4
//= P.speed = 2
//= P.half = 2

//# CASE on values of any elementary type
PROGRAM P
VAR
    c : CHAR := 'q';
    t : TIME := T#90s;
    b : BOOL := TRUE;
    r : REAL := 2.5;
    d : DATE := D#2026-02-28;
    s : STRING := 'stop';
    n1, n2, n3, n4, n5, n6 : INT;
END_VAR
    CASE c OF
        'a'..'m' : n1 := 1;
        'n'..'z' : n1 := 2;
    END_CASE;
    CASE t OF
        T#0s..T#1m : n2 := 1;
        T#90s, T#2m : n2 := 2;
    END_CASE;
    CASE b OF
        TRUE : n3 := 1;
        FALSE : n3 := 2;
    END_CASE;
    CASE r OF
        0.0..2.0 : n4 := 1;
    ELSE
        n4 := 2;
    END_CASE;
    CASE d OF
        D#2026-01-01..D#2026-12-31 : n5 := 1;
    END_CASE;
    CASE s OF
        'go' : n6 := 1;
        'stop' : n6 := 2;
    END_CASE;
//! CASE t OF 'x' : n2 := 3; END_CASE; -> CHAR does not go into TIME
END_PROGRAM
//= P.n1 = 2
//= P.n2 = 2
//= P.n3 = 1
//= P.n4 = 2
//= P.n5 = 1
//= P.n6 = 2

//# FOR up, down, by steps, not at all, and to the limit of a type
PROGRAM P
VAR
    i, n1, n2, n3, n4 : INT;
    s, n5 : SINT;
    u : USINT;
    n6 : INT;
    stop : INT := 3;
    n7, n8 : INT;
END_VAR
    FOR i := 1 TO 5 DO
        n1 := n1 + i;
    END_FOR;
    FOR i := 10 TO 1 BY -3 DO
        n2 := n2 + i;
    END_FOR;
    FOR i := 5 TO 1 DO
        n3 := n3 + 1;
    END_FOR;
    FOR i := 1 TO 10 BY 4 DO
        n4 := i;
    END_FOR;
    FOR s := 120 TO 127 DO
        n5 := n5 + 1;
    END_FOR;
    FOR u := 3 TO 0 BY -1 DO
        n6 := n6 + 1;
    END_FOR;
    FOR i := 1 TO stop DO
        stop := 5;
        n7 := n7 + 1;
    END_FOR;
    FOR i := 1 TO 2 * 3 - 1 DO
        n8 := n8 + 1;
    END_FOR;
//! FOR i := 1 TO 'a' DO ; END_FOR; -> FOR counts with integers, not CHAR
//! FOR i := 1.5 TO 3 DO ; END_FOR; -> FOR counts with integers, not LREAL
//! FOR nothing := 1 TO 3 DO ; END_FOR; -> NOTHING is not declared
//! FOR i := 1 TO 3 ; END_FOR; -> expected DO, found ;
END_PROGRAM
//= P.n1 = 15
//= P.n2 = 22
//= P.n3 = 0
//= P.n4 = 9
//= P.n5 = 8
//= P.n6 = 4
//= P.n7 = 3
//= P.n8 = 5

//# FOR to the last value of its counter, given by a variable, a subrange or a named type
TYPE
    Place : INT (1..5);
    Small : SINT;
END_TYPE
PROGRAM P
VAR
    s : SINT;
    top : SINT := 127;
    u, bottom : USINT;
    slot : Place;
    hour : INT (0..23);
    x : Small;
    stride : SINT := 5;
    far : ULINT (18446744073709551610..18446744073709551615);
    n1, n2, n3, n4, n5, n6 : INT;
END_VAR
    FOR s := 120 TO top DO
        n1 := n1 + 1;
    END_FOR;
    FOR u := 4 TO bottom BY -3 DO
        n2 := n2 + 1;
    END_FOR;
    FOR slot := 1 TO 5 DO
        n3 := n3 + 1;
    END_FOR;
    FOR hour := 23 TO 0 BY -6 DO
        n4 := n4 + 1;
    END_FOR;
    FOR x := 117 TO top BY stride DO
        n5 := n5 + 1;
    END_FOR;
    FOR far := 18446744073709551615 TO 18446744073709551610 BY -6 DO
        n6 := n6 + 1;
    END_FOR;
END_PROGRAM
//= P.s = 127
//= P.n1 = 8
//= P.u = 1
//= P.n2 = 2
//= P.slot = 5
//= P.n3 = 5
//= P.hour = 5
//= P.n4 = 4
//= P.x = 127
//= P.n5 = 3
//= P.far = 18446744073709551615
//= P.n6 = 1

//# WHILE and REPEAT, EXIT and CONTINUE
PROGRAM P
VAR
    a, b, c, d, i, j : INT;
END_VAR
    WHILE a < 5 DO
        a := a + 1;
    END_WHILE;
    WHILE a < 5 DO
        a := 100;
    END_WHILE;
    REPEAT
        b := b + 1;
    UNTIL b >= 1
    END_REPEAT;
    FOR i := 1 TO 10 DO
        IF i MOD 2 = 0 THEN
            CONTINUE;
        END_IF;
        IF i > 7 THEN
            EXIT;
        END_IF;
        c := c + i;
    END_FOR;
    FOR i := 1 TO 3 DO
        FOR j := 1 TO 3 DO
            IF j = 2 THEN
                EXIT;
            END_IF;
            d := d + 1;
        END_FOR;
    END_FOR;
//! EXIT; -> EXIT is for the statements of a loop
//! IF TRUE THEN CONTINUE; END_IF; -> CONTINUE is for the statements of a loop
//! WHILE 'a' DO ; END_WHILE; -> a condition is a BOOL, not CHAR
//! REPEAT ; UNTIL T#1s END_REPEAT; -> a condition is a BOOL, not TIME
END_PROGRAM
//= P.a = 5
//= P.b = 1
//= P.c = 16
//= P.d = 3

//# RETURN out of a function, a block and a program
FUNCTION First : INT
VAR_INPUT
    n : INT;
END_VAR
    First := 1;
    IF n > 0 THEN
        RETURN;
    END_IF;
    First := 2;
END_FUNCTION
FUNCTION_BLOCK Skip
VAR_OUTPUT
    n : INT;
END_VAR
    n := n + 1;
    RETURN;
    n := 100;
END_FUNCTION_BLOCK
PROGRAM P
VAR
    s : Skip;
    a, b, after : INT;
END_VAR
    a := First(1);
    b := First(0);
    s();
    IF a = 1 THEN
        RETURN;
    END_IF;
    after := 1;
END_PROGRAM
//> 2
//= P.a = 1
//= P.b = 2
//= P.s.n = 2
//= P.after = 0

//# operands of types that do not go together
PROGRAM P
VAR
    n : INT := 1;
    s : STRING;
    t : TIME;
    w : WORD;
    b : BOOL;
    d : DATE;
END_VAR
    n := n + 1;
//! n := n + s; -> INT + STRING makes no sense
//! b := s > n; -> STRING > INT makes no sense
//! b := NOT s; -> NOT a string makes no sense
//! s := -s; -> - a string makes no sense
//! t := t * t; -> TIME * TIME makes no sense
//! d := d + d; -> DATE + DATE makes no sense
//! t := t + n; -> TIME + INT makes no sense
//! n := n * d; -> INT * DATE makes no sense
//! b := d = t; -> DATE = TIME makes no sense
//! n := n MOD s; -> INT MOD STRING makes no sense
//! n := s ** 2; -> STRING ** an integer makes no sense
END_PROGRAM
//= P.n = 2
