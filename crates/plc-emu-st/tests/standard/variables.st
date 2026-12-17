//# what keeps its value from scan to scan, and what begins anew
FUNCTION Once : INT
VAR
    n : INT := 1;
END_VAR
    n := n + 1;
    Once := n;
END_FUNCTION
FUNCTION_BLOCK Twice
VAR
    kept : INT;
END_VAR
VAR_TEMP
    fresh : INT;
END_VAR
VAR_OUTPUT
    a, b : INT;
END_VAR
    kept := kept + 1;
    fresh := fresh + 1;
    a := kept;
    b := fresh;
END_FUNCTION_BLOCK
PROGRAM P
VAR
    t : Twice;
    n : INT;
END_VAR
    n := Once();
    t();
END_PROGRAM
//> 3
//= P.n = 2
//= P.t.a = 3
//= P.t.b = 1

//# constants, and variables that keep their values through a warm restart
VAR_GLOBAL CONSTANT
    size : INT := 4;
END_VAR
VAR_GLOBAL RETAIN
    hours : INT := 100;
END_VAR
FUNCTION_BLOCK Meter
VAR_INPUT RETAIN
    step : INT := 2;
END_VAR
VAR_OUTPUT NON_RETAIN
    total : INT;
END_VAR
VAR RETAIN
    sum : INT;
END_VAR
    sum := sum + step;
    total := sum;
END_FUNCTION_BLOCK
PROGRAM P
VAR CONSTANT
    half : INT := size / 2;
    double : REAL := 2.0 * 1.25;
END_VAR
VAR
    row : ARRAY[1..size] OF INT;
    m : Meter;
    n : INT;
END_VAR
    m(step := half + 1);
    n := m.total + hours;
//! half := 3; -> a constant cannot be changed
//! size := 3; -> a constant cannot be changed
END_PROGRAM
//= P.n = 103
//= P.double = 2.5
//= P.row[4] = 0

//# global variables declared where they are used
VAR_GLOBAL
    speed : INT := 5;
    x : INT := 50;
END_VAR
PROGRAM P
VAR_EXTERNAL
    speed : INT;
//! speed2 : INT; -> VAR_EXTERNAL speed2: there is no such global variable
//! x : REAL; -> VAR_EXTERNAL x: the global variable is INT, not REAL
END_VAR
VAR
    x : INT := 1;
    n : INT;
END_VAR
    speed := speed + 1;
    x := x + 1;
    n := speed;
END_PROGRAM
//= P.n = 6
//= speed = 6
//= P.x = 2
//= x = 50

//# a global variable that a program may only read
VAR_GLOBAL
    speed : INT := 5;
END_VAR
PROGRAM P
VAR_EXTERNAL CONSTANT
    speed : INT;
END_VAR
VAR
    n : INT;
END_VAR
    n := speed;
//! speed := 6; -> a constant cannot be changed
END_PROGRAM
//= P.n = 5

//# variables at direct addresses, with names and without
VAR_GLOBAL
    door AT %IX0.3 : BOOL;
END_VAR
PROGRAM P
VAR
    level AT %MW4 : INT := 12;
    long AT %MD10 : DINT;
    row AT %QW20 : ARRAY[0..3] OF INT := [4(1)];
    deep AT %IW2.5.7.1 : INT := 9;
    AT %MW6 : INT := 8;
    n : INT;
END_VAR
    level := level + 1;
    long := 100_000;
    row[2] := 5;
    %MW6 := %MW6 + 1;
    %QX7.5 := NOT door;
    %QW1.2.3 := deep;
    n := row[1] + row[2];
END_PROGRAM
//= %MW4 = 13
//= %MD10 = 100000
//= %MW6 = 9
//= %QX7.5 = TRUE
//= %QW1.2.3 = 9
//= P.n = 6

//# parts of bit strings
PROGRAM P
VAR
    b : BYTE;
    w : WORD;
    d : DWORD;
    l : LWORD;
    row : ARRAY[0..1] OF WORD;
    x, y, z : BOOL;
    n : BYTE;
END_VAR
    b.%X7 := TRUE;
    b.0 := TRUE;
    w.%B1 := b;
    d.%W1 := w;
    l.%D1 := d;
    x := l.%X63;
    n := l.%B7;
    row[1].%X3 := TRUE;
    y := row[1].3;
    %MW8 := 16;
    z := %MW8.%X4;
//! b.%X8 := TRUE; -> BYTE has no bit 8
//! w.%D0 := d; -> WORD has no double word 0
END_PROGRAM
//= P.b = 129
//= P.w = 33024
//= P.d = 2164260864
//= P.x = TRUE
//= P.y = TRUE
//= P.z = TRUE
//= P.n = 129
//= P.row[1] = 8

//# arrays of any length as parameters
FUNCTION Sum : INT
VAR_INPUT
    of_these : ARRAY[*] OF INT;
END_VAR
VAR
    i : DINT;
END_VAR
    FOR i := LOWER_BOUND(of_these, 1) TO UPPER_BOUND(of_these, 1) DO
        Sum := Sum + of_these[i];
    END_FOR;
END_FUNCTION
FUNCTION_BLOCK Corner
VAR_IN_OUT
    grid : ARRAY[*, *] OF INT;
END_VAR
    grid[LOWER_BOUND(grid, 1), UPPER_BOUND(grid, 2)] := 8;
END_FUNCTION_BLOCK
CLASS Reader
    METHOD PUBLIC Last : INT
    VAR_INPUT
        row : ARRAY[*] OF INT;
    END_VAR
        Last := row[UPPER_BOUND(row, 1)];
    END_METHOD
END_CLASS
PROGRAM P
VAR
    a : ARRAY[1..3] OF INT := [1, 2, 3];
    b : ARRAY[-2..-1] OF INT := [10, 20];
    g : ARRAY[2..3, 5..6] OF INT;
    c : Corner;
    r : Reader;
    n, m, k : INT;
END_VAR
    n := Sum(a);
    m := Sum(of_these := b);
    c(grid := g);
    k := r.Last(a);
//! n := Sum(g); -> ARRAY[2..3] OF ARRAY[5..6] OF INT does not go into ARRAY[*] OF INT
//! n := Sum(5); -> this is not a variable
END_PROGRAM
//= P.n = 6
//= P.m = 30
//= P.k = 3
//= P.g[2][6] = 8

//# names declared twice
PROGRAM P
VAR
    n : INT;
//! n : DINT; -> n is declared twice
END_VAR
    n := 1;
END_PROGRAM
//! PROGRAM P ; END_PROGRAM -> the name P is taken
//! VAR_GLOBAL g : INT; g : INT; END_VAR -> g is declared twice
//= P.n = 1
