//# steps, transitions and actions, one scan after another
PROGRAM P
VAR
    go, stopped : BOOL := TRUE;
    runs, starts : INT;
    lamp : BOOL;
END_VAR
    INITIAL_STEP Wait :
    END_STEP
    STEP Work :
        Count(N);
        Begin(P1);
        lamp(S);
    END_STEP
    STEP Rest :
        lamp(R);
    END_STEP
    TRANSITION Start FROM Wait TO Work := go; END_TRANSITION
    TRANSITION FROM Work TO Rest := Work.T >= T#200ms; END_TRANSITION
    TRANSITION FROM Rest TO Wait := FALSE; END_TRANSITION
    ACTION Count :
        runs := runs + 1;
    END_ACTION
    ACTION Begin :
        starts := starts + 1;
    END_ACTION
//! TRANSITION FROM Rest TO Nowhere := TRUE; END_TRANSITION -> NOWHERE is no step of this chart
//! TRANSITION FROM Rest TO Wait := 'x'; END_TRANSITION -> CHAR does not go into BOOL
//! STEP Work : END_STEP -> two steps are named Work
END_PROGRAM
//> 5
//= P.runs = 2
//= P.starts = 1
//= P.lamp = FALSE
//= P.Rest.X = TRUE
//= P.Work.X = FALSE

//# actions that wait, last and stay
PROGRAM P
VAR
    limited, delayed, stored, kept, pulse, last : BOOL;
    early, late : BOOL;
    n : INT;
END_VAR
    INITIAL_STEP One :
        limited(L, T#200ms);
        delayed(D, T#200ms);
        stored(SD, T#400ms);
        kept(DS, T#400ms);
        pulse(P0);
    END_STEP
    STEP Two :
        Look();
    END_STEP
    TRANSITION FROM One TO Two := One.T >= T#300ms; END_TRANSITION
    TRANSITION FROM Two TO One := FALSE; END_TRANSITION
    ACTION Look :
        n := n + 1;
    END_ACTION
END_PROGRAM
//> 8
//= P.limited = FALSE
//= P.delayed = FALSE
//= P.stored = TRUE
//= P.kept = FALSE
//= P.n = 5

//# steps at the same time, and ways that exclude one another
PROGRAM P
VAR
    a, b, c : BOOL;
    joined : BOOL;
END_VAR
    INITIAL_STEP Start : END_STEP
    STEP Left : a(S); END_STEP
    STEP Right : b(S); END_STEP
    STEP Plan1 : c(S); END_STEP
    STEP Plan2 : joined(S); END_STEP
    TRANSITION FROM Start TO (Left, Right) := TRUE; END_TRANSITION
    TRANSITION (PRIORITY := 2) FROM (Left, Right) TO Plan1 := a AND b; END_TRANSITION
    TRANSITION (PRIORITY := 1) FROM (Left, Right) TO Plan2 := a AND b; END_TRANSITION
    TRANSITION FROM Plan1 TO Start := FALSE; END_TRANSITION
    TRANSITION FROM Plan2 TO Start := FALSE; END_TRANSITION
END_PROGRAM
//> 4
//= P.a = TRUE
//= P.b = TRUE
//= P.c = FALSE
//= P.joined = TRUE
//= P.Left.X = FALSE
//= P.Plan2.X = TRUE

//# conditions and actions in Instruction List
PROGRAM P
VAR
    n : INT;
    ready : BOOL := TRUE;
END_VAR
    INITIAL_STEP Wait : END_STEP
    STEP Work : Count(N); END_STEP
    TRANSITION FROM Wait TO Work :
        LD ready
        ANDN FALSE
    END_TRANSITION
    TRANSITION FROM Work TO Wait := FALSE; END_TRANSITION
    ACTION Count :
        LD n
        ADD 2
        ST n
    END_ACTION
END_PROGRAM
//> 3
//= P.n = 4

//# a chart in a function block, once for each of them
FUNCTION_BLOCK Blink
VAR_INPUT
    go : BOOL;
END_VAR
VAR_OUTPUT
    on : BOOL;
END_VAR
    INITIAL_STEP Dark : END_STEP
    STEP Light : on(N); END_STEP
    TRANSITION FROM Dark TO Light := go; END_TRANSITION
    TRANSITION FROM Light TO Dark := NOT go; END_TRANSITION
END_FUNCTION_BLOCK
PROGRAM P
VAR
    a, b : Blink;
END_VAR
    a(go := TRUE);
    b(go := FALSE);
END_PROGRAM
//> 3
//= P.a.on = TRUE
//= P.b.on = FALSE
