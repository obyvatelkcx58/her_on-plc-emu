//# loads and stores, and what the modifiers do to them
PROGRAM P
VAR
    a : BOOL := TRUE;
    b, c, d, e : BOOL;
    w : WORD := 16#00FF;
    inverted : WORD;
    n : INT;
END_VAR
    LD a
    ST b
    STN c
    LDN a
    ST d
    LDN w
    ST inverted
    LD 5
    ST n
    LD a
    S e
    LD a
    R b
END_PROGRAM
//= P.b = FALSE
//= P.c = FALSE
//= P.d = FALSE
//= P.e = TRUE
//= P.inverted = 65280
//= P.n = 5

//# logic, with the second operand inverted and kept for later
PROGRAM P
VAR
    t : BOOL := TRUE;
    f : BOOL;
    r : ARRAY[1..9] OF BOOL;
    w : WORD;
END_VAR
    LD t
    AND f
    ST r[1]
    LD t
    ANDN f
    ST r[2]
    LD f
    OR t
    ST r[3]
    LD f
    ORN t
    ST r[4]
    LD t
    XOR t
    ST r[5]
    LD t
    XORN t
    ST r[6]
    LD f
    NOT
    ST r[7]
    LD t
    AND( f
    OR t
    )
    ST r[8]
    LD t
    ANDN( t
    AND( t
    XOR f
    )
    )
    ST r[9]
    LD WORD#16#0F0F
    & 16#00FF
    ST w
END_PROGRAM
//= P.r[1] = FALSE
//= P.r[2] = TRUE
//= P.r[3] = TRUE
//= P.r[4] = FALSE
//= P.r[5] = FALSE
//= P.r[6] = TRUE
//= P.r[7] = TRUE
//= P.r[8] = TRUE
//= P.r[9] = FALSE
//= P.w = 15

//# arithmetic and comparisons, from the first line to the last
PROGRAM P
VAR
    n, rest, deep : INT;
    x : REAL;
    t : TIME;
    gt, ge, eq, ne, le, lt : BOOL;
END_VAR
    LD 10
    ADD 5
    SUB 3
    MUL 4
    DIV 5
    ST n
    LD 17
    MOD 5
    ST rest
    LD 100
    SUB( 20
    MUL( 2
    ADD 1
    )
    )
    ST deep
    LD 1.5
    MUL 2.0
    ST x
    LD T#1s
    ADD T#500ms
    ST t
    LD n
    GT 8
    ST gt
    LD n
    GE 9
    ST ge
    LD n
    EQ 9
    ST eq
    LD n
    NE 9
    ST ne
    LD n
    LE 8
    ST le
    LD n
    LT 10
    ST lt
END_PROGRAM
//= P.n = 9
//= P.rest = 2
//= P.deep = 40
//= P.x = 3
//= P.t = T#1500ms
//= P.gt = TRUE
//= P.ge = TRUE
//= P.eq = TRUE
//= P.ne = FALSE
//= P.le = FALSE
//= P.lt = TRUE

//# jumps to labels, and the way out of a function
FUNCTION Sign : INT
VAR_INPUT
    n : INT;
END_VAR
    LD 0
    ST Sign
    LD n
    EQ 0
    RETC
    LD 1
    ST Sign
    LD n
    GT 0
    RETC
    LD -1
    ST Sign
    RET
    LD 99
    ST Sign
END_FUNCTION
PROGRAM P
VAR
    n, sum, up, down, zero : INT;
END_VAR
    LD 5
    ST n
again:
    LD sum
    ADD n
    ST sum
    LD n
    SUB 1
    ST n
    GT 0
    JMPC again
    LD n
    EQ 0
    JMPCN over
    JMP done
over: LD 1000
    ST sum
done:
    LD 7
    Sign
    ST up
    LD -7
    Sign
    ST down
    LD 0
    Sign
    ST zero
//! JMP nowhere -> there is no label nowhere
//! FOO up -> FOO is not a function
END_PROGRAM
//= P.n = 0
//= P.sum = 15
//= P.up = 1
//= P.down = -1
//= P.zero = 0

//# calls of function blocks, in each of their forms
PROGRAM P
VAR
    start : BOOL := TRUE;
    preset : TIME := T#200ms;
    t1, t2, t3 : TON;
    c1, c2 : CTU;
    cl : SR;
    q1, q2, q3, never, full, r : BOOL;
    count : INT;
    gone : TIME;
END_VAR
    CAL t1(IN := start, PT := preset, Q => q1, ET => gone)
    CAL t2(
        IN := start,
        PT := preset,
        Q => q2
    )
    LD start
    ST t3.IN
    LD preset
    ST t3.PT
    CAL t3
    LD t3.Q
    ST q3
    LD FALSE
    CALC t1(Q => never)
    LD TRUE
    CALCN t1(Q => never)
    LD 1
    PV c1
    LD start
    CU c1
    LD c1.Q
    ST full
    LD c1.CV
    ST count
    LD TRUE
    S1 cl
    LD cl.Q1
    ST r
END_PROGRAM
//> 4
//= P.q1 = TRUE
//= P.q2 = TRUE
//= P.q3 = TRUE
//= P.never = FALSE
//= P.full = TRUE
//= P.count = 1
//= P.r = TRUE
//= P.gone = T#200ms

//# calls of functions, with the result so far as the first argument
FUNCTION Mix : INT
VAR_INPUT
    a, b : INT;
    c : INT := 3;
END_VAR
VAR_OUTPUT
    rest : INT;
END_VAR
    Mix := 100 * a + 10 * b + c;
    rest := a - b;
END_FUNCTION
PROGRAM P
VAR
    n1, n2, n3, n4, n5, left : INT;
    x : REAL;
    big : INT;
    s : STRING;
END_VAR
    LD 1
    Mix 2, 4
    ST n1
    Mix(
        b := 5,
        a := 6,
        rest => left
    )
    ST n2
    LD 7
    ADD( 1
    Mix 2, 3
    )
    ST n3
    LD 16.0
    SQRT
    ST x
    LD 4
    MAX 9, 2
    ST big
    LD 1
    LIMIT 20, 10
    ST n4
    SEL(
        G := TRUE,
        IN0 := 1,
        IN1 := 2
    )
    ST n5
    LD 'abcdef'
    MID 2, 3
    ST s
END_PROGRAM
//= P.n1 = 124
//= P.n2 = 653
//= P.n3 = 130
//= P.left = 1
//= P.x = 4
//= P.big = 9
//= P.n4 = 10
//= P.n5 = 2
//= P.s = cd

//# methods of a class, and references that are tried
CLASS Counter
    VAR
        n : INT;
    END_VAR
    METHOD PUBLIC Add2 : INT
    VAR_INPUT
        step : INT;
    END_VAR
        LD n
        ADD step
        ST n
        ST Add2
    END_METHOD
END_CLASS
CLASS Twice EXTENDS Counter
    METHOD PUBLIC OVERRIDE Add2 : INT
    VAR_INPUT
        step : INT;
    END_VAR
        Add2 := SUPER.Add2(step := 2 * step);
    END_METHOD
END_CLASS
PROGRAM P
VAR
    c : Twice;
    base : REF_TO Counter;
    back : REF_TO Twice;
    n, m : INT;
    ok : BOOL;
END_VAR
    c.Add2(
        step := 4
    )
    ST n
    LD 3
    c.Add2
    ST m
    LD REF(c)
    ST base
    LD base
    ST? back
    LD back
    NE NULL
    ST ok
END_PROGRAM
//= P.n = 8
//= P.m = 14
//= P.ok = TRUE

//# one instruction a line, comments between them, and parts of variables
PROGRAM P
VAR
    w : WORD := 16#1234;
    low, high : BYTE;
    bit3 : BOOL;
    d : DWORD;
END_VAR
    LD w.%B0 (* the lower half *)
    ST low

    LD w.%B1 // and the upper one
    ST high
    LD TRUE
    ST w.%X0
    LD w.%X2
    ST bit3
    LD 16#ABCD
    ST d.%W1
//! LD low ST high -> ST belongs in a line of its own
END_PROGRAM
//= P.low = 52
//= P.high = 18
//= P.bit3 = TRUE
//= P.w = 4661
//= P.d = 2882338816

//# what an instruction does not take
PROGRAM P
VAR
    n : INT;
    b : BOOL;
    s : STRING;
END_VAR
    LD n
    ST n
//! LD s ADD 1 -> ADD belongs in a line of its own
END_PROGRAM
//= P.n = 0
