//# a class has variables and methods, and no statements of its own
CLASS Barrel
    VAR PUBLIC
        litres : INT;
    END_VAR
    VAR PRIVATE
        room : INT := 50;
    END_VAR
    VAR PROTECTED
        taps : INT := 1;
    END_VAR
    METHOD PUBLIC Pour : INT
    VAR_INPUT
        more : INT := 10;
    END_VAR
    VAR_OUTPUT
        full : BOOL;
    END_VAR
        IF litres + more <= room THEN
            litres := litres + more;
        ELSE
            full := TRUE;
        END_IF;
        Pour := litres;
    END_METHOD
    METHOD PUBLIC Empty
        litres := 0;
    END_METHOD
    METHOD PRIVATE Secret : INT
        Secret := 1;
    END_METHOD
END_CLASS
PROGRAM P
VAR
    a : Barrel;
    b : Barrel := (litres := 45);
    row : ARRAY[0..1] OF Barrel;
    n, m, k : INT;
    full : BOOL;
END_VAR
    n := a.Pour(more := 20);
    n := a.Pour();
    m := b.Pour(full => full);
    row[1].Pour(5);
    k := row[1].litres;
    b.Empty();
//! a(); -> a class has no statements of its own: call its methods
//! n := a.room; -> room is PRIVATE to Barrel
//! n := a.taps; -> taps is PROTECTED to Barrel
//! n := a.Secret(); -> Barrel.Secret is PRIVATE to Barrel
//! n := a.Empty(); -> Barrel.Empty has no result: call it in a statement of its own
//! n := a.Pour; -> there is no POUR in it
//! n := a.Spill(); -> A.SPILL is not a method
//! n := a.Pour('x'); -> MORE: CHAR does not go into INT
END_PROGRAM
//! CLASS C VAR n : INT; END_VAR n := 1; END_CLASS -> expected END_CLASS, found N
//! CLASS C VAR_INPUT n : INT; END_VAR END_CLASS -> a class has VAR and VAR_EXTERNAL only: its methods have the parameters
//= P.n = 30
//= P.m = 45
//= P.full = TRUE
//= P.k = 5
//= P.b.litres = 0

//# a class that extends another and overrides its methods, with SUPER and THIS
CLASS ABSTRACT Shape
    VAR PROTECTED
        side : INT := 3;
    END_VAR
    METHOD PUBLIC ABSTRACT Area : INT
    END_METHOD
    METHOD PUBLIC FINAL Twice : INT
        Twice := 2 * Area();
    END_METHOD
    METHOD PUBLIC Grow : INT
        side := side + 1;
        Grow := side;
    END_METHOD
END_CLASS
CLASS Square EXTENDS Shape
    METHOD PUBLIC OVERRIDE Area : INT
        Area := side * side;
    END_METHOD
    METHOD PUBLIC OVERRIDE Grow : INT
        Grow := SUPER.Grow() + SUPER.Grow();
    END_METHOD
END_CLASS
CLASS FINAL Cube EXTENDS Square
    METHOD PUBLIC OVERRIDE Area : INT
        Area := 6 * SUPER.Area();
    END_METHOD
    METHOD PUBLIC Both : INT
        Both := THIS.Twice() + THIS.Grow();
    END_METHOD
END_CLASS
PROGRAM P
VAR
    s : Square;
    c : Cube;
    r : REF_TO Shape;
    n, m, k : INT;
//! bad : Shape; -> Shape is ABSTRACT: only what extends it makes a variable
END_VAR
    n := s.Twice();
    m := c.Both();
    r := REF(c);
    k := r^.Area();
END_PROGRAM
//! CLASS D EXTENDS Cube END_CLASS -> CUBE is FINAL: nothing extends it
//! CLASS D EXTENDS Shape END_CLASS PROGRAM Q VAR d1 : D; END_VAR END_PROGRAM -> D leaves Shape.Area without statements: declare it ABSTRACT, or give them some
//! CLASS D EXTENDS Square METHOD PUBLIC Area : INT Area := 1; END_METHOD END_CLASS -> Area is in what it extends: say OVERRIDE
//! CLASS D EXTENDS Square METHOD PUBLIC OVERRIDE Twice : INT Twice := 1; END_METHOD END_CLASS -> Twice is FINAL: nothing overrides it
//! CLASS D EXTENDS Square METHOD PUBLIC OVERRIDE Depth : INT Depth := 1; END_METHOD END_CLASS -> Depth overrides nothing: no block it extends has it
//! CLASS D EXTENDS Square METHOD PROTECTED OVERRIDE Grow : INT Grow := 1; END_METHOD END_CLASS -> Grow is PUBLIC in what it extends, and stays so
//! CLASS D EXTENDS D END_CLASS -> D extends itself
//= P.n = 18
//= P.m = 117
//= P.k = 150

//# what is PRIVATE to a class stays its own, whatever extends it has of that name
CLASS Lower
    VAR PRIVATE
        n : INT := 1;
    END_VAR
    METHOD PRIVATE Pick : INT
        Pick := n;
    END_METHOD
    METHOD PUBLIC Own : INT
        Own := Pick() + THIS.Pick();
    END_METHOD
END_CLASS
CLASS Upper EXTENDS Lower
    VAR PRIVATE
        n : INT := 20;
    END_VAR
    METHOD PUBLIC Pick : INT
        Pick := n;
    END_METHOD
END_CLASS
PROGRAM P
VAR
    u : Upper;
    r : REF_TO Lower;
    a, b, c : INT;
END_VAR
    a := u.Own();
    b := u.Pick();
    r := REF(u);
    c := r^.Own();
END_PROGRAM
//! CLASS D EXTENDS Lower METHOD PUBLIC Try : INT Try := SUPER.Pick(); END_METHOD END_CLASS -> Lower.Pick is PRIVATE to Lower
//! CLASS D EXTENDS Lower METHOD PUBLIC Try : INT Try := Pick(); END_METHOD END_CLASS -> Lower.Pick is PRIVATE to Lower
//! CLASS D EXTENDS Lower METHOD PUBLIC Try : INT Try := n; END_METHOD END_CLASS -> n is PRIVATE to Lower
//= P.a = 2
//= P.b = 20
//= P.c = 2

//# interfaces, and the objects behind them
INTERFACE Opens
    METHOD Open : INT
    VAR_INPUT
        more : INT;
    END_VAR
    END_METHOD
END_INTERFACE
INTERFACE Closes
    METHOD Close : INT
    END_METHOD
END_INTERFACE
INTERFACE Moves EXTENDS Opens, Closes
END_INTERFACE
CLASS Gate IMPLEMENTS Moves
    VAR
        wide : INT;
    END_VAR
    METHOD PUBLIC Open : INT
    VAR_INPUT
        more : INT;
    END_VAR
        wide := wide + more;
        Open := wide;
    END_METHOD
    METHOD PUBLIC Close : INT
        Close := wide;
        wide := 0;
    END_METHOD
END_CLASS
FUNCTION_BLOCK Valve IMPLEMENTS Opens
VAR_OUTPUT
    turns : INT;
END_VAR
    METHOD PUBLIC Open : INT
    VAR_INPUT
        more : INT;
    END_VAR
        turns := turns + 4 * more;
        Open := turns;
    END_METHOD
    ;
END_FUNCTION_BLOCK
FUNCTION Push : INT
VAR_INPUT
    what : Opens;
END_VAR
    IF what = NULL THEN
        Push := -1;
    ELSE
        Push := what.Open(1);
    END_IF;
END_FUNCTION
PROGRAM P
VAR
    g : Gate;
    v : Valve;
    moves1 : Moves;
    opens1, none : Opens;
    gate1 : REF_TO Gate;
    a, b, c, d, e : INT;
    is_gate, is_valve : BOOL;
END_VAR
    moves1 := g;
    a := moves1.Open(5);
    opens1 := moves1;
    b := Push(opens1);
    c := Push(v);
    d := Push(none);
    e := moves1.Close();
    gate1 ?= opens1;
    is_gate := gate1 <> NULL;
    opens1 := v;
    moves1 ?= opens1;
    is_valve := moves1 = NULL;
//! moves1 := v; -> Valve does not implement Moves
//! moves1 := opens1; -> an interface does not go into an interface
//! a := opens1.Close(); -> Opens has no method CLOSE
//! a := none.Open(1); -> a reference that refers to nothing (NULL) is followed
END_PROGRAM
//! CLASS C IMPLEMENTS Closes END_CLASS -> C has no method Closes.Close of Closes
//! CLASS C IMPLEMENTS Closes METHOD PUBLIC Close : REAL Close := 1; END_METHOD END_CLASS -> Closes.Close does not take and give what Closes says it does
//! CLASS C IMPLEMENTS Gate END_CLASS -> GATE is not an interface
//! INTERFACE I EXTENDS J END_INTERFACE INTERFACE J EXTENDS I END_INTERFACE -> I extends itself
//= P.a = 5
//= P.b = 6
//= P.c = 4
//= P.d = -1
//= P.e = 6
//= P.is_gate = TRUE
//= P.is_valve = TRUE

//# parameters of methods, with EN and ENO
CLASS Lift
    VAR PUBLIC
        floor : INT;
    END_VAR
    METHOD PUBLIC Go : INT
    VAR_INPUT
        up, down : INT;
    END_VAR
    VAR_IN_OUT
        rides : INT;
    END_VAR
    VAR_OUTPUT
        below : BOOL;
    END_VAR
        floor := floor + up - down;
        rides := rides + 1;
        below := floor < 0;
        Go := floor;
    END_METHOD
    METHOD PUBLIC Put
    VAR_INPUT
        floor : INT;
    END_VAR
        THIS.floor := floor;
    END_METHOD
END_CLASS
PROGRAM P
VAR
    l : Lift;
    a, b, rides : INT;
    below, ran, idle : BOOL;
END_VAR
    a := l.Go(down := 3, rides := rides, up := 1, below => below, ENO => ran);
    b := l.Go(9, 1, rides, below);
    l.Go(EN := FALSE, up := 100, rides := rides, ENO => idle);
    l.Put(floor := l.floor * 2);
//! a := l.Go(1, 2); -> Lift.Go needs RIDES: a VAR_IN_OUT is a variable of the caller
//! a := l.Go(up := 1); -> Lift.Go needs RIDES: a VAR_IN_OUT is a variable of the caller
END_PROGRAM
//= P.a = -2
//= P.b = 6
//= P.rides = 2
//= P.ran = TRUE
//= P.idle = FALSE
//= P.l.floor = 12

//# a method of a function block keeps off what is for the statements of the block alone
FUNCTION_BLOCK Pump
VAR_INPUT
    speed : INT;
END_VAR
VAR_IN_OUT
    hours : INT;
END_VAR
VAR_TEMP
    next : INT;
END_VAR
VAR
    sum : INT;
END_VAR
    METHOD PUBLIC Sum2 : INT
        Sum2 := 2 * sum + speed;
//!     Sum2 := hours; -> hours is for the statements of its block: a method has parameters of its own
//!     Sum2 := next; -> next is for the statements of its block: a method has parameters of its own
    END_METHOD
    next := sum + speed;
    sum := next;
    hours := hours + 1;
END_FUNCTION_BLOCK
PROGRAM P
VAR
    p1 : Pump;
    hours, n : INT;
END_VAR
    p1(speed := 4, hours := hours);
    n := p1.Sum2();
END_PROGRAM
//= P.n = 12
//= P.hours = 1

//# a function block that extends a class
CLASS Store
    VAR PROTECTED
        n : INT := 4;
    END_VAR
    METHOD PUBLIC Kept : INT
        Kept := n;
    END_METHOD
END_CLASS
FUNCTION_BLOCK Filler EXTENDS Store
VAR_INPUT
    more : INT;
END_VAR
VAR_OUTPUT
    now : INT;
END_VAR
    n := n + more;
    now := Kept();
END_FUNCTION_BLOCK
PROGRAM P
VAR
    f : Filler;
    n : INT;
END_VAR
    f(more := 3, now => n);
END_PROGRAM
//! CLASS C EXTENDS Filler END_CLASS -> FILLER is not a class
//= P.n = 7

//# properties
FUNCTION_BLOCK Heater
VAR
    kelvin : REAL := 273.0;
END_VAR
    PROPERTY_GET Celsius : REAL
        Celsius := kelvin - 273.0;
    END_PROPERTY
    PROPERTY_SET Celsius : REAL
        kelvin := Celsius + 273.0;
    END_PROPERTY
    ;
END_FUNCTION_BLOCK
PROGRAM P
VAR
    h : Heater;
    before, after : REAL;
END_VAR
    before := h.Celsius;
    h.Celsius := 20.5;
    after := h.Celsius;
END_PROGRAM
//= P.before = 0
//= P.after = 20.5
