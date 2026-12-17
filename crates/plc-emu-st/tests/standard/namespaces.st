//# names in namespaces, one in another, whole and brought in by USING
NAMESPACE Harbour.Tools
    FUNCTION Half : INT
    VAR_INPUT
        n : INT;
    END_VAR
        Half := n / 2;
    END_FUNCTION
END_NAMESPACE
NAMESPACE Harbour
    NAMESPACE Cranes
        TYPE
            Load : INT := 4;
            State : (Up, Down := 5);
        END_TYPE
        CLASS Hook
            VAR PUBLIC
                load : Load;
            END_VAR
        END_CLASS
    END_NAMESPACE
    FUNCTION_BLOCK Crane
    USING Harbour.Cranes;
    VAR
        h : Hook;
        near : Cranes.Hook;
    END_VAR
    VAR_OUTPUT
        sum : INT;
    END_VAR
        sum := h.load + near.load + Tools.Half(10) + Harbour.Tools.Half(2);
    END_FUNCTION_BLOCK
END_NAMESPACE
USING Harbour;
PROGRAM P
USING Harbour.Tools, Harbour.Cranes;
VAR
    a : Crane;
    b : Harbour.Crane;
    s : State := Down;
    n, m : INT;
END_VAR
    a();
    b(sum => n);
    n := Half(n);
    IF s = Harbour.Cranes.State#Down THEN
        m := 1;
    END_IF;
//! n := Tools.Third(3); -> TOOLS.THIRD is not a function
//! n := Third(3); -> THIRD is not a function
END_PROGRAM
//= P.a.sum = 14
//= P.n = 7
//= P.m = 1

//# one name in two namespaces
NAMESPACE Left
    FUNCTION Turn : INT
        Turn := 1;
    END_FUNCTION
END_NAMESPACE
NAMESPACE Right
    FUNCTION Turn : INT
        Turn := 2;
    END_FUNCTION
END_NAMESPACE
PROGRAM P
USING Left;
//! USING Right; -> TURN is LEFT.TURN and RIGHT.TURN: say which
VAR
    n, m : INT;
END_VAR
    n := Turn();
    m := Right.Turn();
END_PROGRAM
//= P.n = 1
//= P.m = 2

//# what is INTERNAL is for the namespace around it
NAMESPACE Yard
    FUNCTION INTERNAL Secret : INT
        Secret := 3;
    END_FUNCTION
    TYPE INTERNAL
        Hidden : INT := 4;
    END_TYPE
    FUNCTION Open : INT
    VAR
        h : Hidden;
    END_VAR
        Open := Secret() + h;
    END_FUNCTION
    CLASS Box
        VAR INTERNAL
            n : INT := 5;
        END_VAR
        METHOD INTERNAL Peek : INT
            Peek := n;
        END_METHOD
    END_CLASS
    FUNCTION Look : INT
    VAR_IN_OUT
        box : Box;
    END_VAR
        Look := box.Peek() + box.n;
    END_FUNCTION
END_NAMESPACE
NAMESPACE INTERNAL Shed
    FUNCTION F : INT
        F := 1;
    END_FUNCTION
END_NAMESPACE
PROGRAM P
VAR
    b : Yard.Box;
    n, m : INT;
//! h : Yard.Hidden; -> YARD.HIDDEN is not a type
END_VAR
    n := Yard.Open();
    m := Yard.Look(b) + Shed.F();
//! n := Yard.Secret(); -> YARD.SECRET is not a function
//! n := b.n; -> n is INTERNAL to Box
//! n := b.Peek(); -> Box.Peek is INTERNAL to Box
END_PROGRAM
//= P.n = 7
//= P.m = 11

//# a block of one's own with the name of a standard one
NAMESPACE Mine
    FUNCTION_BLOCK TON
    VAR_INPUT
        IN : BOOL;
    END_VAR
    VAR_OUTPUT
        n : INT;
    END_VAR
        n := 42;
    END_FUNCTION_BLOCK
END_NAMESPACE
PROGRAM P
VAR
    a : Mine.TON;
    b : TON;
END_VAR
    a(IN := TRUE);
    b(IN := TRUE, PT := T#0s);
END_PROGRAM
//! FUNCTION_BLOCK TON ; END_FUNCTION_BLOCK -> the name TON is taken
//= P.a.n = 42
//= P.b.Q = TRUE

//# what is inside what has no end to it
NAMESPACE A.B.C.D.E.F.G.H
    TYPE
        T9 : STRUCT v : WORD; END_STRUCT;
        T8 : STRUCT m : ARRAY[0..1] OF T9; END_STRUCT;
        T7 : STRUCT m : T8; END_STRUCT;
        T6 : STRUCT m : T7; END_STRUCT;
        T5 : STRUCT m : T6; END_STRUCT;
        T4 : STRUCT m : T5; END_STRUCT;
        T3 : STRUCT m : T4; END_STRUCT;
        T2 : STRUCT m : T3; END_STRUCT;
        T1 : STRUCT m : T2; END_STRUCT;
    END_TYPE
    FUNCTION_BLOCK Deep
    VAR_OUTPUT
        t : T1;
    END_VAR
        t.m.m.m.m.m.m.m.m[1].v.%X3 := TRUE;
    END_FUNCTION_BLOCK
END_NAMESPACE
PROGRAM P
VAR
    d : A.B.C.D.E.F.G.H.Deep;
    here AT %MW1.2.3.4.5.6.7.8.9 : INT := 3;
    w : WORD;
    n : INT;
END_VAR
    d();
    w := d.t.m.m.m.m.m.m.m.m[1].v;
    n := ((((((((((here + 1))))))))));
    %MW1.2.3.4.5.6.7.8.10 := n;
END_PROGRAM
//= P.w = 8
//= P.n = 4
//= %MW1.2.3.4.5.6.7.8.10 = 4
