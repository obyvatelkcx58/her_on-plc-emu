//# calls of a function block, with inputs set before and kept from one call to the next
FUNCTION_BLOCK Mixer
VAR_INPUT
    hot, cold : INT := 5;
END_VAR
VAR_OUTPUT
    sum : INT;
    warm : BOOL;
END_VAR
VAR_IN_OUT
    used : INT;
END_VAR
    sum := hot + cold;
    warm := hot > cold;
    used := used + sum;
END_FUNCTION_BLOCK
PROGRAM P
VAR
    m : Mixer;
    row : ARRAY[1..2] OF Mixer := [2((hot := 1))];
    a, b, c, d, used : INT;
    cool, warm : BOOL;
END_VAR
    m(used := used, hot := 4, sum => a, NOT warm => cool);
    m.cold := 2;
    m(used := used);
    b := m.sum;
    row[2](3, 4, c, warm, used);
    d := row[1].hot;
//! m(hot := 1); -> the function block needs USED: a VAR_IN_OUT is a variable of the caller
//! m(used := used, hot := 'x'); -> HOT: CHAR does not go into INT
//! m(4, 5); -> the function block needs USED: a VAR_IN_OUT is a variable of the caller
//! m(used := used, lukewarm := 1); -> the function block has no parameter LUKEWARM
//! a := m(used := used); -> a function block has no value: call it in a statement of its own, then read its outputs
//! m.sum(used := used); -> INT cannot be called
//! Mixer(used := used); -> MIXER is not a function
END_PROGRAM
//= P.a = 9
//= P.b = 6
//= P.c = 7
//= P.d = 1
//= P.used = 22
//= P.cool = TRUE

//# outputs that go into elements, members, parts and through references
TYPE
    Panel : STRUCT shown : INT; lamps : WORD; END_STRUCT;
END_TYPE
FUNCTION_BLOCK Source
VAR_OUTPUT
    n : INT := 7;
    on : BOOL := TRUE;
END_VAR
    ;
END_FUNCTION_BLOCK
PROGRAM P
VAR
    s : Source;
    row : ARRAY[1..2] OF INT;
    p1 : Panel;
    r : REF_TO INT;
    here : INT;
END_VAR
    r := REF(here);
    s(n => row[2]);
    s(n => p1.shown, on => p1.lamps.%X3);
    s(n => r^);
END_PROGRAM
//= P.row[2] = 7
//= P.p1.shown = 7
//= P.p1.lamps = 8
//= P.here = 7

//# a function block as an input, an output and an in-out of another
FUNCTION_BLOCK Press
VAR_IN_OUT
    counter : CTU;
END_VAR
    counter(CU := TRUE, PV := 1);
END_FUNCTION_BLOCK
FUNCTION_BLOCK Show
VAR_INPUT
    counter : CTU;
END_VAR
VAR_OUTPUT
    n : INT;
    reached : BOOL;
END_VAR
    n := counter.CV;
    reached := counter.Q;
END_FUNCTION_BLOCK
PROGRAM P
VAR
    c, copy : CTU;
    press1 : Press;
    show1 : Show;
END_VAR
    press1(counter := c);
    show1(counter := c);
    copy := c;
    copy(CU := FALSE);
    copy(CU := TRUE);
END_PROGRAM
//= P.c.CV = 1
//= P.copy.CV = 2
//= P.show1.n = 1
//= P.show1.reached = TRUE

//# latches and edges
PROGRAM P
VAR
    set1 : SR;
    reset1 : RS;
    up : R_TRIG;
    down : F_TRIG;
    clock : BOOL;
    ups, downs : INT;
END_VAR
    set1(S1 := TRUE, R := TRUE);
    reset1(S := TRUE, R1 := TRUE);
    clock := NOT clock;
    up(CLK := clock);
    down(CLK := clock);
    IF up.Q THEN ups := ups + 1; END_IF;
    IF down.Q THEN downs := downs + 1; END_IF;
END_PROGRAM
//> 5
//= P.set1.Q1 = TRUE
//= P.reset1.Q1 = FALSE
//= P.ups = 3
//= P.downs = 2

//# counters
PROGRAM P
VAR
    up : CTU;
    down : CTD;
    both : CTUD;
    full : CTU_INT;
    pulse, first : BOOL;
    n : INT;
END_VAR
    pulse := NOT pulse;
    n := n + 1;
    first := n = 1;
    up(CU := pulse, R := n = 4, PV := 2);
    down(CD := pulse, LD := first, PV := 2);
    both(CU := pulse, CD := FALSE, R := FALSE, LD := FALSE, PV := 3);
    full.CV := 32767;
    full(CU := pulse, PV := 1);
END_PROGRAM
//> 5
//= P.up.CV = 1
//= P.up.Q = FALSE
//= P.down.CV = 0
//= P.down.Q = TRUE
//= P.both.CV = 3
//= P.both.QU = TRUE
//= P.both.QD = FALSE
//= P.full.CV = 32767

//# timers, at 0, 100, 200 and 300 ms
PROGRAM P
VAR
    on1 : TON;
    off1 : TOF;
    pulse : TP;
    long : TON_LTIME;
    n : INT;
    later, held, ended : BOOL;
END_VAR
    n := n + 1;
    on1(IN := TRUE, PT := T#250ms);
    off1(IN := n = 1, PT := T#250ms);
    pulse(IN := n = 1, PT := T#150ms);
    long(IN := TRUE, PT := LT#50ms);
    IF n = 3 THEN
        later := on1.Q;
        held := off1.Q;
        ended := NOT pulse.Q;
    END_IF;
END_PROGRAM
//> 4
//= P.later = FALSE
//= P.on1.Q = TRUE
//= P.on1.ET = T#250ms
//= P.held = TRUE
//= P.off1.Q = TRUE
//= P.ended = TRUE
//= P.long.Q = TRUE

//# a block that extends another has its parameters first
FUNCTION_BLOCK Base
VAR_INPUT
    a, b : INT;
END_VAR
VAR_OUTPUT
    q : INT;
END_VAR
    q := a * 10 + b;
END_FUNCTION_BLOCK
FUNCTION_BLOCK Wider EXTENDS Base
VAR_INPUT
    c : INT;
END_VAR
VAR_OUTPUT
    r : INT;
END_VAR
    SUPER();
    r := q * 10 + c;
END_FUNCTION_BLOCK
PROGRAM P
VAR
    by_name : Wider := (b := 5, c := 6);
    by_order : Wider;
    n, m : INT;
END_VAR
    by_name(a := 4, r => n);
    by_order(1, 2, m, 3);
    m := by_order.r;
END_PROGRAM
//= P.n = 456
//= P.m = 123

//# a program has inputs and outputs, and names for its variables that others may use
PROGRAM P
VAR_INPUT
    gain : INT := 3;
END_VAR
VAR_OUTPUT
    level : INT;
END_VAR
VAR
    c : CTU;
END_VAR
VAR_ACCESS
    Level2 : level : INT READ_WRITE;
    Count : c.CV : INT READ_ONLY;
//! Wrong : level : REAL; -> Wrong: the variable is INT, not REAL
//! Wrong : nothing : INT; -> Wrong: VAR_ACCESS of a program is for the variables it keeps
END_VAR
    level := level + gain;
    c(CU := TRUE, PV := 1);
END_PROGRAM
//> 2
//= P.level = 6
//= P.Level2 = 6
//= P.Count = 1

//# what calls what
PROGRAM P
VAR
    n : INT;
END_VAR
    n := 1;
//! Q(); -> Q is not a function
END_PROGRAM
PROGRAM Q ; END_PROGRAM
//! FUNCTION F : INT VAR t : Nothing; END_VAR t(); END_FUNCTION -> NOTHING is not a type
//= P.n = 1
